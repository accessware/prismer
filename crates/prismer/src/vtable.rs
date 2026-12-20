//! The C functions prism calls to run a [`CustomBackend`], and the vtable that names them.
//!
//! prism passes each function the pointer [`create`] returned for the instance. It is a boxed [`Instance`]: the
//! backend value behind an [`Exclusive`], which turns a re-entrant call into an error, and keeps the backend value
//! itself from being reached by two calls at once. That is not enough to make concurrent calls sound, which prism
//! forbids anyway: a voice string returned by one call is only valid until the next. A panic is caught here, and marks
//! the instance broken.

use core::{ffi::c_char, mem::size_of, ptr};
use std::ffi::{CStr, CString, c_void};

use prism_sys as sys;

use crate::{
	AudioSink, CustomBackend, Features,
	error::{Error, Result},
	ffi,
	sync::{CustomCall, Exclusive},
};

/// What prism holds for each instance of a custom backend.
type Instance<B> = Exclusive<State<B>>;

struct State<B> {
	backend: B,
	/// The last voice name or language returned, which prism requires to stay valid until the next such call on the
	/// instance. prism copies it before returning to its caller.
	voice_string: Option<CString>,
	/// Set once a method panics. The backend may have been left mid-update, so it is not called again.
	broken: bool,
}

/// Returns the features to declare to prism for `B`.
///
/// # Errors
///
/// [`Error::InvalidArgument`] if the declaration has bits prism would reject.
pub(crate) fn declared_features<B: CustomBackend>() -> Result<Features> {
	let features = B::FEATURES - Features::AVAILABLE;
	let known = Features::OPERATIONS
		| Features::SCREEN_READER
		| Features::SPEECH_ENGINE
		| Features::EXPLICIT_SELECTION_ONLY
		| Features::TRIMS_SILENCE_ON_SPEAK
		| Features::TRIMS_SILENCE_ON_SPEAK_TO_MEMORY;
	if !known.contains(features) {
		return Err(Error::InvalidArgument("CustomBackend::FEATURES has bits prism does not accept"));
	}
	if features.contains(Features::SCREEN_READER | Features::SPEECH_ENGINE) {
		return Err(Error::InvalidArgument("CustomBackend::FEATURES has both SCREEN_READER and SPEECH_ENGINE"));
	}
	Ok(features)
}

/// Runs `f` on an instance's backend, with re-entry refused and panics contained.
///
/// # Safety
///
/// `instance` must have come from [`create`] for this `B`, and not yet have been passed to [`destroy`].
unsafe fn enter<B: CustomBackend, T>(instance: *mut c_void, f: impl FnOnce(&mut State<B>) -> Result<T>) -> Result<T> {
	// SAFETY: as for `enter_as`, which this forwards to, for an operation other than initialization.
	unsafe { enter_as::<B, T>(instance, false, f) }
}

/// [`enter`], noting whether the call is `initialize`.
///
/// # Safety
///
/// As for [`enter`].
unsafe fn enter_as<B: CustomBackend, T>(
	instance: *mut c_void,
	initializing: bool,
	f: impl FnOnce(&mut State<B>) -> Result<T>,
) -> Result<T> {
	let _call = CustomCall::enter(initializing);
	// SAFETY: the caller guarantees `instance` is a live Instance<B> from create. prism destroys an instance only once
	// no call on it is running, so it outlives this shared reference. Exclusive is Sync, so a shared reference is
	// sound even if a misbehaving caller makes calls concurrently.
	let instance = unsafe { &*instance.cast::<Instance<B>>() };
	let entered = instance.enter(|state| {
		if state.broken {
			return Err(Error::BackendEnteredUndefinedState);
		}
		ffi::catch(|| f(&mut *state)).unwrap_or_else(|| {
			state.broken = true;
			Err(Error::BackendEnteredUndefinedState)
		})
	});
	entered.unwrap_or(Err(Error::InvalidOperation))
}

/// Converts a result to the status prism expects.
const fn status(result: Result<()>) -> sys::PrismError {
	match result {
		Ok(()) => sys::PRISM_OK,
		Err(error) => error.to_code(),
	}
}

/// Borrows a text argument prism passes.
///
/// # Safety
///
/// `text` must be null or a NUL-terminated string valid for `'a`.
unsafe fn text_arg<'a>(text: *const c_char) -> Result<&'a str> {
	if text.is_null() {
		return Err(Error::InvalidParam);
	}
	// SAFETY: non-null, and the caller guarantees a NUL-terminated string valid for 'a.
	unsafe { CStr::from_ptr(text) }.to_str().map_err(|_| Error::InvalidUtf8)
}

/// Runs `f` on an instance with a text argument.
///
/// # Safety
///
/// As for [`enter`] and [`text_arg`].
unsafe fn with_text<B: CustomBackend>(
	instance: *mut c_void,
	text: *const c_char,
	f: impl FnOnce(&mut B, &str) -> Result<()>,
) -> sys::PrismError {
	// SAFETY: the caller passes a string valid for this call, and an instance as `enter` requires.
	status(
		unsafe { text_arg(text) }
			.and_then(|text| unsafe { enter::<B, _>(instance, |state| f(&mut state.backend, text)) }),
	)
}

/// Runs a getter on an instance, writing its value through `out` on success.
///
/// # Safety
///
/// As for [`enter`], and `out` must be valid for a write of a `T`.
unsafe fn get<B: CustomBackend, T>(
	instance: *mut c_void,
	out: *mut T,
	f: impl FnOnce(&mut State<B>) -> Result<T>,
) -> sys::PrismError {
	// SAFETY: the caller passes an instance as `enter` requires.
	match unsafe { enter::<B, T>(instance, f) } {
		Ok(value) => {
			// SAFETY: the caller guarantees `out` is valid for a write.
			unsafe { out.write(value) };
			sys::PRISM_OK
		}
		Err(error) => error.to_code(),
	}
}

/// Stores a voice string in the instance and returns a pointer to it, valid until the next one is stored.
fn park_voice_string<B>(state: &mut State<B>, text: String) -> Result<*const c_char> {
	let text = CString::new(text).map_err(|_| Error::Internal)?;
	Ok(state.voice_string.insert(text).as_ptr())
}

/// # Safety
///
/// `userdata` must be the `F` that `add_backend` boxed for this registration, not yet freed.
unsafe extern "C" fn create<B, F>(userdata: *mut c_void) -> *mut c_void
where
	B: CustomBackend,
	F: Fn() -> Option<B> + Send + Sync + 'static,
{
	// SAFETY: the caller guarantees `userdata` is the live boxed factory. prism frees it only after the registration
	// is unreferenced, which cannot happen during a call that creates from it. F is Sync, so the shared reference is
	// sound while other threads call create too, as prism allows.
	let factory = unsafe { &*userdata.cast::<F>() };
	let made = ffi::catch(|| {
		factory().map(|backend| Box::new(Exclusive::new(State { backend, voice_string: None, broken: false })))
	});
	made.flatten().map_or(ptr::null_mut(), |instance| Box::into_raw(instance).cast())
}

/// # Safety
///
/// `instance` must have come from [`create`] for this `B`, and must not be used again.
unsafe extern "C" fn destroy<B: CustomBackend>(instance: *mut c_void) {
	// SAFETY: the caller guarantees the pointer came from Box::into_raw in create::<B, _>, and prism destroys each
	// instance exactly once, after every call on it has returned.
	let instance = unsafe { Box::from_raw(instance.cast::<Instance<B>>()) };
	let _ = ffi::catch(move || drop(instance));
}

/// # Safety
///
/// `userdata` must be the `F` that `add_backend` boxed, and must not be used again.
pub(crate) unsafe extern "C" fn free_factory<F: Send + 'static>(userdata: *mut c_void) {
	// SAFETY: the caller guarantees the pointer came from Box::into_raw in add_backend. prism frees it exactly once,
	// after every instance made from it is destroyed, and F is Send, so dropping it on whichever thread prism uses is
	// sound.
	let factory = unsafe { Box::from_raw(userdata.cast::<F>()) };
	let _ = ffi::catch(move || drop(factory));
}

// Every function below is called by prism with an `instance` from create::<B, _> that has not been destroyed, with
// text arguments that are NUL-terminated and valid for the call, and with out-parameters valid for a write. That is
// the contract of a custom backend's vtable, in prism's custom backends chapter, and each function's SAFETY comment
// relies on it.

/// # Safety
///
/// See the contract above.
unsafe extern "C" fn is_supported<B: CustomBackend>(instance: *mut c_void) -> bool {
	// SAFETY: prism passes a live instance, per the contract above.
	unsafe { enter::<B, _>(instance, |state| Ok(state.backend.is_available())) }.unwrap_or(false)
}

/// # Safety
///
/// See the contract above.
unsafe extern "C" fn initialize<B: CustomBackend>(instance: *mut c_void) -> sys::PrismError {
	// SAFETY: prism passes a live instance, per the contract above.
	let result = unsafe { enter_as::<B, _>(instance, true, |state| state.backend.initialize()) };
	// prism marks the instance initialized only on success, so this error would leave it unusable, which is not what
	// a backend reporting it means.
	status(if result == Err(Error::AlreadyInitialized) { Ok(()) } else { result })
}

/// # Safety
///
/// See the contract above.
unsafe extern "C" fn speak<B: CustomBackend>(
	instance: *mut c_void,
	text: *const c_char,
	interrupt: bool,
) -> sys::PrismError {
	// SAFETY: prism passes a live instance and valid text, per the contract above.
	unsafe { with_text::<B>(instance, text, |backend, text| backend.speak(text, interrupt)) }
}

/// # Safety
///
/// See the contract above. `callback` and `userdata` must be valid until this returns.
unsafe extern "C" fn speak_to_memory<B: CustomBackend>(
	instance: *mut c_void,
	text: *const c_char,
	callback: sys::PrismAudioCallback,
	userdata: *mut c_void,
) -> sys::PrismError {
	// SAFETY: prism passes this callback and userdata for this call only, and the sink cannot outlive the closure,
	// which runs within it.
	let mut sink = unsafe { AudioSink::new(callback, userdata) };
	// SAFETY: prism passes a live instance and valid text, per the contract above.
	unsafe { with_text::<B>(instance, text, |backend, text| backend.speak_to_memory(text, &mut sink)) }
}

/// # Safety
///
/// See the contract above.
unsafe extern "C" fn braille<B: CustomBackend>(instance: *mut c_void, text: *const c_char) -> sys::PrismError {
	// SAFETY: prism passes a live instance and valid text, per the contract above.
	unsafe { with_text::<B>(instance, text, CustomBackend::braille) }
}

/// # Safety
///
/// See the contract above.
unsafe extern "C" fn output<B: CustomBackend>(
	instance: *mut c_void,
	text: *const c_char,
	interrupt: bool,
) -> sys::PrismError {
	// SAFETY: prism passes a live instance and valid text, per the contract above.
	unsafe { with_text::<B>(instance, text, |backend, text| backend.output(text, interrupt)) }
}

/// Defines vtable functions that take only the instance and return a status.
macro_rules! actions {
	($($name:ident => $method:ident;)*) => {$(
		/// # Safety
		///
		/// See the contract above.
		unsafe extern "C" fn $name<B: CustomBackend>(instance: *mut c_void) -> sys::PrismError {
			// SAFETY: prism passes a live instance, per the contract above.
			status(unsafe { enter::<B, _>(instance, |state| state.backend.$method()) })
		}
	)*};
}

actions! {
	stop => stop;
	pause => pause;
	resume => resume;
	refresh_voices => refresh_voices;
}

/// Defines vtable functions that pass one value to the backend and return a status.
macro_rules! setters {
	($($name:ident => $method:ident($ty:ty);)*) => {$(
		/// # Safety
		///
		/// See the contract above.
		unsafe extern "C" fn $name<B: CustomBackend>(instance: *mut c_void, value: $ty) -> sys::PrismError {
			// SAFETY: prism passes a live instance, per the contract above.
			status(unsafe { enter::<B, _>(instance, |state| state.backend.$method(value)) })
		}
	)*};
}

setters! {
	set_volume => set_volume(f32);
	set_rate => set_rate(f32);
	set_pitch => set_pitch(f32);
	set_voice => set_voice(usize);
}

/// Defines vtable functions that write one value from the backend through an out-parameter.
macro_rules! getters {
	($($name:ident => $method:ident -> $ty:ty;)*) => {$(
		/// # Safety
		///
		/// See the contract above.
		unsafe extern "C" fn $name<B: CustomBackend>(instance: *mut c_void, out: *mut $ty) -> sys::PrismError {
			// SAFETY: prism passes a live instance and a writable out-parameter, per the contract above.
			unsafe { get::<B, $ty>(instance, out, |state| state.backend.$method()) }
		}
	)*};
}

getters! {
	is_speaking => is_speaking -> bool;
	get_volume => volume -> f32;
	get_rate => rate -> f32;
	get_pitch => pitch -> f32;
	count_voices => voice_count -> usize;
	get_voice => voice -> usize;
	get_channels => channels -> usize;
	get_sample_rate => sample_rate -> usize;
	get_bit_depth => bit_depth -> usize;
}

/// # Safety
///
/// See the contract above.
unsafe extern "C" fn get_voice_name<B: CustomBackend>(
	instance: *mut c_void,
	index: usize,
	out: *mut *const c_char,
) -> sys::PrismError {
	// SAFETY: prism passes a live instance and a writable out-parameter, per the contract above. The string stays in
	// the instance until the next voice string call on it, and prism copies it before making another call.
	unsafe {
		get::<B, _>(instance, out, |state| {
			let name = state.backend.voice_name(index)?;
			park_voice_string(state, name)
		})
	}
}

/// # Safety
///
/// See the contract above.
unsafe extern "C" fn get_voice_language<B: CustomBackend>(
	instance: *mut c_void,
	index: usize,
	out: *mut *const c_char,
) -> sys::PrismError {
	// SAFETY: as for get_voice_name.
	unsafe {
		get::<B, _>(instance, out, |state| {
			let language = state.backend.voice_language(index)?;
			park_voice_string(state, language)
		})
	}
}

/// Builds the vtable for `B` made by `F`, with a function for each operation `features` declares and none for the
/// rest, which is the consistency prism requires.
pub(crate) fn vtable_for<B, F>(features: Features) -> sys::PrismBackendVTable
where
	B: CustomBackend,
	F: Fn() -> Option<B> + Send + Sync + 'static,
{
	macro_rules! declared {
		($flag:ident, $function:expr) => {
			if features.contains(Features::$flag) { Some($function) } else { None }
		};
	}
	sys::PrismBackendVTable {
		size: size_of::<sys::PrismBackendVTable>(),
		create: Some(create::<B, F>),
		destroy: Some(destroy::<B>),
		is_supported: Some(is_supported::<B>),
		initialize: Some(initialize::<B>),
		speak: declared!(SPEAK, speak::<B>),
		speak_to_memory: declared!(SPEAK_TO_MEMORY, speak_to_memory::<B>),
		braille: declared!(BRAILLE, braille::<B>),
		output: declared!(OUTPUT, output::<B>),
		stop: declared!(STOP, stop::<B>),
		pause: declared!(PAUSE, pause::<B>),
		resume: declared!(RESUME, resume::<B>),
		is_speaking: declared!(IS_SPEAKING, is_speaking::<B>),
		set_volume: declared!(SET_VOLUME, set_volume::<B>),
		get_volume: declared!(GET_VOLUME, get_volume::<B>),
		set_rate: declared!(SET_RATE, set_rate::<B>),
		get_rate: declared!(GET_RATE, get_rate::<B>),
		set_pitch: declared!(SET_PITCH, set_pitch::<B>),
		get_pitch: declared!(GET_PITCH, get_pitch::<B>),
		refresh_voices: declared!(REFRESH_VOICES, refresh_voices::<B>),
		count_voices: declared!(COUNT_VOICES, count_voices::<B>),
		get_voice_name: declared!(GET_VOICE_NAME, get_voice_name::<B>),
		get_voice_language: declared!(GET_VOICE_LANGUAGE, get_voice_language::<B>),
		set_voice: declared!(SET_VOICE, set_voice::<B>),
		get_voice: declared!(GET_VOICE, get_voice::<B>),
		get_channels: declared!(GET_CHANNELS, get_channels::<B>),
		get_sample_rate: declared!(GET_SAMPLE_RATE, get_sample_rate::<B>),
		get_bit_depth: declared!(GET_BIT_DEPTH, get_bit_depth::<B>),
	}
}

#[cfg(test)]
mod tests {
	//! Drives the vtable as prism would, without prism, so that Miri can check the unsafe code here.

	use core::ffi::CStr;
	use std::sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	};

	use super::*;

	struct Test {
		drops: Arc<AtomicUsize>,
		volume: f32,
	}

	impl Drop for Test {
		fn drop(&mut self) {
			let _ = self.drops.fetch_add(1, Ordering::SeqCst);
		}
	}

	impl CustomBackend for Test {
		const FEATURES: Features = Features::SPEAK
			.union(Features::SPEAK_TO_MEMORY)
			.union(Features::GET_VOLUME)
			.union(Features::SET_VOLUME)
			.union(Features::GET_VOICE_NAME);

		fn speak(&mut self, text: &str, _interrupt: bool) -> Result<()> {
			assert_ne!(text, "panic", "asked to");
			Ok(())
		}

		fn speak_to_memory(&mut self, text: &str, sink: &mut AudioSink<'_>) -> Result<()> {
			let samples: Vec<f32> = text.bytes().map(f32::from).collect();
			sink.write(&samples, 1, 8000)
		}

		fn set_volume(&mut self, volume: f32) -> Result<()> {
			self.volume = volume;
			Ok(())
		}

		fn volume(&mut self) -> Result<f32> {
			Ok(self.volume)
		}

		fn voice_name(&mut self, index: usize) -> Result<String> {
			Ok(format!("voice {index}"))
		}
	}

	unsafe extern "C" fn collect(
		userdata: *mut c_void,
		samples: *const f32,
		count: usize,
		channels: usize,
		rate: usize,
	) {
		// SAFETY: the test passes a Vec<f32> as userdata, and the sink passes `count` samples valid for the call.
		let (out, samples) =
			unsafe { (&mut *userdata.cast::<Vec<f32>>(), core::slice::from_raw_parts(samples, count)) };
		assert_eq!((channels, rate), (1, 8000));
		out.extend_from_slice(samples);
	}

	#[test]
	fn a_vtable_runs_an_instance_from_creation_to_freeing() {
		let drops = Arc::new(AtomicUsize::new(0));
		let factory = {
			let drops = Arc::clone(&drops);
			move || Some(Test { drops: Arc::clone(&drops), volume: 0.5 })
		};
		exercise(factory, &drops);
		assert_eq!(Arc::strong_count(&drops), 1, "the factory was freed");
	}

	fn exercise<F: Fn() -> Option<Test> + Send + Sync + 'static>(factory: F, drops: &AtomicUsize) {
		let features = declared_features::<Test>().unwrap();
		let table = vtable_for::<Test, F>(features);
		assert!(table.braille.is_none() && table.speak.is_some());
		let userdata = Box::into_raw(Box::new(factory)).cast::<c_void>();
		// SAFETY: every call below follows the contract prism keeps: the instance comes from create, out-parameters
		// are locals, strings are C string literals, and destroy and free_factory run once, last.
		unsafe {
			let instance = table.create.unwrap()(userdata);
			assert!(!instance.is_null());
			assert!(table.is_supported.unwrap()(instance));
			assert_eq!(table.initialize.unwrap()(instance), sys::PRISM_OK);
			assert_eq!(table.speak.unwrap()(instance, c"hello".as_ptr(), false), sys::PRISM_OK);
			assert_eq!(table.speak.unwrap()(instance, ptr::null(), false), sys::PRISM_ERROR_INVALID_PARAM);
			assert_eq!(table.speak.unwrap()(instance, c"\xFF".as_ptr(), false), sys::PRISM_ERROR_INVALID_UTF8);

			assert_eq!(table.set_volume.unwrap()(instance, 0.25), sys::PRISM_OK);
			let mut volume = 0.0;
			assert_eq!(table.get_volume.unwrap()(instance, &raw mut volume), sys::PRISM_OK);
			assert!((volume - 0.25).abs() < f32::EPSILON);

			let mut name = ptr::null();
			assert_eq!(table.get_voice_name.unwrap()(instance, 3, &raw mut name), sys::PRISM_OK);
			assert_eq!(CStr::from_ptr(name).to_str(), Ok("voice 3"));
			// The next query replaces the string, as prism allows.
			assert_eq!(table.get_voice_name.unwrap()(instance, 4, &raw mut name), sys::PRISM_OK);
			assert_eq!(CStr::from_ptr(name).to_str(), Ok("voice 4"));

			let mut audio = Vec::<f32>::new();
			let code = table.speak_to_memory.unwrap()(instance, c"ab".as_ptr(), Some(collect), (&raw mut audio).cast());
			assert_eq!(code, sys::PRISM_OK);
			assert_eq!(audio, [97.0, 98.0]);

			// A panic breaks the instance for good.
			assert_eq!(
				table.speak.unwrap()(instance, c"panic".as_ptr(), false),
				sys::PRISM_ERROR_BACKEND_ENTERED_UNDEFINED_STATE
			);
			assert_eq!(
				table.speak.unwrap()(instance, c"hello".as_ptr(), false),
				sys::PRISM_ERROR_BACKEND_ENTERED_UNDEFINED_STATE
			);
			assert!(!table.is_supported.unwrap()(instance));

			let second = table.create.unwrap()(userdata);
			assert_eq!(table.speak.unwrap()(second, c"hello".as_ptr(), false), sys::PRISM_OK);
			table.destroy.unwrap()(second);
			table.destroy.unwrap()(instance);
			assert_eq!(drops.load(Ordering::SeqCst), 2);
			free_factory::<F>(userdata);
		}
	}
}
