use core::{
	cell::Cell,
	fmt,
	mem::{self, ManuallyDrop},
	ptr::{self, NonNull},
	slice,
	sync::atomic::{AtomicUsize, Ordering},
};
use std::{
	any::Any,
	ffi::c_void,
	panic::{self, AssertUnwindSafe},
	sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use prism_sys as sys;

use crate::{
	Features,
	error::{Error, Result},
	ffi::{self, with_c_str},
	sync::{Exclusive, Reentered},
};
#[cfg(doc)]
use crate::{Prism, Registry};

/// A ready-to-use speech, braille or screen reader backend.
///
/// Get one from a [`Prism`] context: [`Prism::create_best`] for the best available backend, or one of
/// [`Prism::create`], [`Prism::acquire`] and [`Prism::acquire_best`]. Every `Backend` is initialized. Dropping it frees
/// the handle, which for most backends also stops speech it started.
///
/// Not every backend implements every operation. One that it does not fails with [`Error::NotImplemented`]; check
/// [`features`](Self::features) or [`supports`](Self::supports) first to avoid that.
///
/// # Ownership
///
/// A `Backend` owns its handle and does not borrow the context or registry it came from: either may be dropped first.
///
/// A backend is *private* (from [`Prism::create`] or [`Prism::create_best`]) or *shared* (from [`Prism::acquire`] or
/// [`Prism::acquire_best`]). A shared backend is one of possibly several handles to the same instance, cached by the
/// registry, so settings such as the voice or rate changed through one are seen through all. See
/// [`is_shared`](Self::is_shared).
///
/// # Threads
///
/// `Backend` is [`Send`] but not [`Sync`]: move it to another thread freely, but to use one from several threads, put
/// it behind a [`Mutex`](std::sync::Mutex) or give each thread its own. Handles to a shared instance serialize their
/// calls with each other, across threads and across contexts, because prism forbids concurrent calls on one instance.
///
/// Calling into a backend from inside a call on the same instance, for example from a
/// [`speak_to_memory`](Self::speak_to_memory) callback or from a custom backend, is refused with [`Error::Reentrant`].
/// If such a call comes from another thread while this one waits for it, it waits too, and the two deadlock.
///
/// Some backends restrict threads further. On Apple platforms `AVSpeech` and `VoiceOver` run every call, and their
/// destruction, on the main thread, and block until it gets there: use them off the main thread only while the main
/// thread is servicing its run loop. On Windows, the JAWS, Sense Reader, `ZoomText` and Window-Eyes backends make COM
/// objects in the apartment of the thread that initializes them; if that thread is in a single-threaded apartment, as
/// GUI threads usually are, use the backend only from it. On Android, call methods off the main thread; see the crate
/// documentation.
pub struct Backend {
	// Invariant: a live, initialized handle that this value owns. Freed by Drop, exactly once.
	raw: NonNull<sys::PrismBackend>,
	// The name the instance reports, read once: prism's backends return a string literal or a string that lives as
	// long as the instance, so it never changes.
	name: Box<str>,
	// For a shared instance, the guard every handle to it holds while calling into it. None for a private instance,
	// which no other handle can reach, so this handle's own `in_call` is all the exclusion it needs.
	shared: Option<Arc<Exclusive<()>>>,
	// Set while a call through this handle is running, to refuse a re-entrant call on it. A Cell, so Backend is !Sync,
	// which is what lets this, rather than a lock, serialize calls through one handle.
	in_call: Cell<bool>,
}

// SAFETY: prism permits a handle to be used from any thread, provided no two calls on one instance overlap (see its
// thread safety chapter). The !Sync `in_call` keeps calls through this handle on one thread at a time, and `shared`
// serializes calls through other handles to the same instance. Freeing a handle on another thread is permitted, and
// the instance is destroyed only with its last handle, when no call can be running.
unsafe impl Send for Backend {}

impl Backend {
	/// Takes ownership of an initialized handle to a private instance.
	///
	/// # Safety
	///
	/// `raw` must be a live, initialized handle the caller owns, and no other handle may reach its instance.
	pub(crate) unsafe fn from_private(raw: NonNull<sys::PrismBackend>) -> Self {
		// SAFETY: the caller passes a live handle.
		let name = unsafe { handle_name(raw) };
		Self { raw, name, shared: None, in_call: Cell::new(false) }
	}

	/// Takes ownership of an initialized handle to a shared instance.
	///
	/// # Safety
	///
	/// `raw` must be a live, initialized handle the caller owns, `name` the name its instance reports, and every
	/// handle from this crate that can reach the instance must use `guard`.
	pub(crate) const unsafe fn from_shared(
		raw: NonNull<sys::PrismBackend>,
		name: Box<str>,
		guard: Arc<Exclusive<()>>,
	) -> Self {
		Self { raw, name, shared: Some(guard), in_call: Cell::new(false) }
	}

	/// Runs `f` on the handle with this crate's exclusion rules applied: refuses re-entry, and for a shared instance
	/// waits for other handles to finish.
	fn call<R>(&self, f: impl FnOnce(*mut sys::PrismBackend) -> R) -> Result<R> {
		if self.in_call.replace(true) {
			return Err(Error::Reentrant);
		}
		let _leave = ClearOnDrop(&self.in_call);
		let raw = self.raw.as_ptr();
		match &self.shared {
			None => Ok(f(raw)),
			Some(guard) => guard.enter(|()| f(raw)).map_err(|Reentered| Error::Reentrant),
		}
	}

	/// Runs a prism call that returns only a status.
	fn status(&self, f: impl FnOnce(*mut sys::PrismBackend) -> sys::PrismError) -> Result<()> {
		self.call(f).and_then(Error::check)
	}

	/// Runs a prism getter that writes one value through an out-parameter.
	fn get<T>(
		&self,
		initial: T,
		getter: unsafe extern "C" fn(*mut sys::PrismBackend, *mut T) -> sys::PrismError,
	) -> Result<T> {
		let mut value = initial;
		// SAFETY: `call` hands over the live handle with exclusive use of its instance, and `value` is a local that
		// outlives the call, writable for a T.
		self.status(|raw| unsafe { getter(raw, &raw mut value) })?;
		Ok(value)
	}

	/// Runs a prism call taking text.
	fn with_text(
		&self,
		text: &str,
		f: impl FnOnce(*mut sys::PrismBackend, *const core::ffi::c_char) -> sys::PrismError,
	) -> Result<()> {
		with_c_str(text, |text| self.status(|raw| f(raw, text.as_ptr())))?
	}

	/// Returns the backend's name, such as `"SAPI"` or `"NVDA"`.
	#[must_use]
	pub fn name(&self) -> &str {
		&self.name
	}

	/// Returns `true` if this handle shares its instance with other handles, which it does when it came from
	/// [`Prism::acquire`] or [`Prism::acquire_best`].
	#[must_use]
	pub const fn is_shared(&self) -> bool {
		self.shared.is_some()
	}

	/// Returns what the backend can do, and whether its engine or screen reader is available right now.
	///
	/// The answer is not cached: [`Features::AVAILABLE`] in particular can change between calls.
	///
	/// # Errors
	///
	/// [`Error::Reentrant`] if called from inside a call on the same instance.
	pub fn features(&self) -> Result<Features> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.call(|raw| Features::from_bits(unsafe { sys::prism_backend_get_features(raw) }))
	}

	/// Returns `true` if the backend has every feature in `features`, and `false` if not or if they cannot be read.
	#[must_use]
	pub fn supports(&self, features: Features) -> bool {
		self.features().is_ok_and(|have| have.contains(features))
	}

	/// Speaks `text` after anything already being spoken.
	///
	/// Most backends return once speech has started, not when it ends; poll [`is_speaking`](Self::is_speaking) to
	/// wait for it.
	///
	/// # Errors
	///
	/// [`Error::InteriorNul`] if `text` contains a NUL byte, [`Error::NotImplemented`] if the backend cannot speak, or
	/// another error if speaking fails.
	pub fn speak(&self, text: &str) -> Result<()> {
		// SAFETY: a live handle with exclusive use of its instance, and a C string valid for the call.
		self.with_text(text, |raw, text| unsafe { sys::prism_backend_speak(raw, text, false) })
	}

	/// Silences any current speech, then speaks `text`. This is what a screen reader does for a new focus or
	/// announcement.
	///
	/// # Errors
	///
	/// As for [`speak`](Self::speak).
	pub fn speak_interrupting(&self, text: &str) -> Result<()> {
		// SAFETY: a live handle with exclusive use of its instance, and a C string valid for the call.
		self.with_text(text, |raw, text| unsafe { sys::prism_backend_speak(raw, text, true) })
	}

	/// Synthesizes `text` into audio instead of playing it, passing it to `on_audio` in one or more chunks, in order.
	///
	/// Blocks until synthesis finishes. `on_audio` may run on another thread, which is why it must be [`Send`], but
	/// never on two at once, and never after this returns: audio a backend delivers late is discarded. A panic in
	/// `on_audio` stops further delivery, and is resumed on this thread once the backend returns.
	///
	/// From inside `on_audio`, do not call into this backend, or any other handle to its instance: such calls are
	/// refused with [`Error::Reentrant`] or, from the thread some backends deliver on, wait forever.
	///
	/// # Errors
	///
	/// [`Error::InteriorNul`] if `text` contains a NUL byte, [`Error::NotImplemented`] if the backend cannot
	/// synthesize to memory, [`Error::InvalidAudioFormat`] if it delivered audio with zero channels, a zero sample
	/// rate, or a sample count that is not a whole number of frames (such chunks are not passed on), or another error
	/// if synthesis fails.
	///
	/// ```no_run
	/// # let prism = prismer::Prism::new()?;
	/// # let backend = prism.create_best()?;
	/// let mut frames = 0;
	/// backend.speak_to_memory("Hello", |chunk| frames += chunk.frames())?;
	/// # Ok::<(), prismer::Error>(())
	/// ```
	pub fn speak_to_memory<F>(&self, text: &str, on_audio: F) -> Result<()>
	where
		F: FnMut(AudioChunk<'_>) + Send,
	{
		let mut on_audio = on_audio;
		let delivery = Delivery::open(&mut on_audio);
		let code = with_c_str(text, |text| {
			// SAFETY: `call` hands over the live handle with exclusive use of its instance, `text` is a C string valid
			// for the call, and `deliver` accepts any userdata, at any time, from any thread: it reaches `on_audio`
			// only through the open delivery the userdata names, which `close` shuts below, before `on_audio` goes.
			self.call(|raw| unsafe {
				sys::prism_backend_speak_to_memory(raw, text.as_ptr(), Some(deliver), delivery.userdata())
			})
		});
		let (panic, invalid) = delivery.close();
		if let Some(payload) = panic {
			panic::resume_unwind(payload);
		}
		Error::check(code??)?;
		if invalid { Err(Error::InvalidAudioFormat) } else { Ok(()) }
	}

	/// Synthesizes `text` into audio instead of playing it, and returns all of it at once.
	///
	/// A convenience over [`speak_to_memory`](Self::speak_to_memory), with the same blocking behavior.
	///
	/// # Errors
	///
	/// As for [`speak_to_memory`](Self::speak_to_memory), and [`Error::InvalidAudioFormat`] if the format changes
	/// between chunks.
	pub fn synthesize(&self, text: &str) -> Result<AudioBuffer> {
		let mut buffer = AudioBuffer { samples: Vec::new(), channels: 0, sample_rate: 0 };
		let mut mixed = false;
		self.speak_to_memory(text, |chunk| {
			if buffer.samples.is_empty() && buffer.channels == 0 {
				buffer.channels = chunk.channels();
				buffer.sample_rate = chunk.sample_rate();
			} else if (buffer.channels, buffer.sample_rate) != (chunk.channels(), chunk.sample_rate()) {
				mixed = true;
				return;
			}
			buffer.samples.extend_from_slice(chunk.samples());
		})?;
		if mixed { Err(Error::InvalidAudioFormat) } else { Ok(buffer) }
	}

	/// Shows `text` on the connected braille display.
	///
	/// # Errors
	///
	/// [`Error::InteriorNul`] if `text` contains a NUL byte, [`Error::NotImplemented`] if the backend has no braille,
	/// or another error if output fails.
	pub fn braille(&self, text: &str) -> Result<()> {
		// SAFETY: a live handle with exclusive use of its instance, and a C string valid for the call.
		self.with_text(text, |raw, text| unsafe { sys::prism_backend_braille(raw, text) })
	}

	/// Presents `text` through every output the backend has, typically speech and braille, after anything already
	/// being spoken.
	///
	/// # Errors
	///
	/// [`Error::InteriorNul`] if `text` contains a NUL byte, [`Error::NotImplemented`] if the backend does not
	/// implement it, or another error if output fails.
	pub fn output(&self, text: &str) -> Result<()> {
		// SAFETY: a live handle with exclusive use of its instance, and a C string valid for the call.
		self.with_text(text, |raw, text| unsafe { sys::prism_backend_output(raw, text, false) })
	}

	/// Silences any current speech, then presents `text` through every output the backend has.
	///
	/// # Errors
	///
	/// As for [`output`](Self::output).
	pub fn output_interrupting(&self, text: &str) -> Result<()> {
		// SAFETY: a live handle with exclusive use of its instance, and a C string valid for the call.
		self.with_text(text, |raw, text| unsafe { sys::prism_backend_output(raw, text, true) })
	}

	/// Stops speech, and discards anything queued.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot stop, or another error if stopping fails. Some backends report
	/// [`Error::NotSpeaking`] when there is nothing to stop.
	pub fn stop(&self) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_stop(raw) })
	}

	/// Pauses speech.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot pause, [`Error::AlreadyPaused`], or another error if pausing
	/// fails.
	pub fn pause(&self) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_pause(raw) })
	}

	/// Resumes paused speech.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot resume, [`Error::NotPaused`], or another error if resuming
	/// fails.
	pub fn resume(&self) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_resume(raw) })
	}

	/// Returns `true` if the backend is speaking.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot tell, or another error if asking fails.
	pub fn is_speaking(&self) -> Result<bool> {
		self.get(false, sys::prism_backend_is_speaking)
	}

	/// Sets the volume, from `0.0` (silent) to `1.0` (loudest).
	///
	/// # Errors
	///
	/// [`Error::RangeOutOfBounds`] if `volume` is outside `0.0..=1.0` or not finite, [`Error::NotImplemented`] if the
	/// backend has no volume, or another error if setting it fails.
	pub fn set_volume(&self, volume: f32) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_set_volume(raw, volume) })
	}

	/// Returns the volume, from `0.0` to `1.0`.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot report it, or another error if reading it fails.
	pub fn volume(&self) -> Result<f32> {
		self.get(0.0, sys::prism_backend_get_volume)
	}

	/// Sets the speaking rate, from `0.0` (slowest) to `1.0` (fastest). Each backend maps the range onto its own.
	///
	/// # Errors
	///
	/// [`Error::RangeOutOfBounds`] if `rate` is outside `0.0..=1.0` or not finite, [`Error::NotImplemented`] if the
	/// backend has no rate, or another error if setting it fails.
	pub fn set_rate(&self, rate: f32) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_set_rate(raw, rate) })
	}

	/// Returns the speaking rate, from `0.0` to `1.0`.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot report it, or another error if reading it fails.
	pub fn rate(&self) -> Result<f32> {
		self.get(0.0, sys::prism_backend_get_rate)
	}

	/// Sets the pitch, from `0.0` (lowest) to `1.0` (highest). Each backend maps the range onto its own.
	///
	/// # Errors
	///
	/// [`Error::RangeOutOfBounds`] if `pitch` is outside `0.0..=1.0` or not finite, [`Error::NotImplemented`] if the
	/// backend has no pitch, or another error if setting it fails.
	pub fn set_pitch(&self, pitch: f32) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_set_pitch(raw, pitch) })
	}

	/// Returns the pitch, from `0.0` to `1.0`.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot report it, or another error if reading it fails.
	pub fn pitch(&self) -> Result<f32> {
		self.get(0.0, sys::prism_backend_get_pitch)
	}

	/// Rebuilds the voice list, picking up voices installed or removed since. Voice indices may change.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot refresh, or another error if refreshing fails.
	pub fn refresh_voices(&self) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_refresh_voices(raw) })
	}

	/// Returns how many voices the backend has. They are indexed from zero.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot count them, or another error if counting fails.
	pub fn voice_count(&self) -> Result<usize> {
		self.get(0, sys::prism_backend_count_voices)
	}

	/// Reads one of prism's per-handle voice strings.
	fn voice_string(
		&self,
		index: usize,
		getter: unsafe extern "C" fn(*mut sys::PrismBackend, usize, *mut *const core::ffi::c_char) -> sys::PrismError,
	) -> Result<String> {
		self.call(|raw| {
			let mut text = ptr::null();
			// SAFETY: `call` hands over the live handle with exclusive use of its instance, and `text` is a local
			// writable for a pointer.
			Error::check(unsafe { getter(raw, index, &raw mut text) })?;
			// SAFETY: on success prism points `text` at a NUL-terminated string stored in this handle, valid until the
			// next such query on it, which cannot start before `call` returns, so the copy completes first.
			Ok(unsafe { ffi::text(text) }.into_owned())
		})?
	}

	/// Returns the name of the voice at `index`. Invalid UTF-8 from the engine is replaced with U+FFFD.
	///
	/// # Errors
	///
	/// [`Error::VoiceNotFound`] if there is no such voice, [`Error::NotImplemented`] if the backend cannot name
	/// voices, or another error if reading it fails.
	pub fn voice_name(&self, index: usize) -> Result<String> {
		self.voice_string(index, sys::prism_backend_get_voice_name)
	}

	/// Returns the language of the voice at `index`, usually a BCP 47 tag such as `"en-US"`. Invalid UTF-8 from the
	/// engine is replaced with U+FFFD.
	///
	/// # Errors
	///
	/// [`Error::VoiceNotFound`] if there is no such voice, [`Error::NotImplemented`] if the backend cannot report
	/// languages, or another error if reading it fails.
	pub fn voice_language(&self, index: usize) -> Result<String> {
		self.voice_string(index, sys::prism_backend_get_voice_language)
	}

	/// Returns the index of the selected voice.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot report it, or another error if reading it fails.
	pub fn voice(&self) -> Result<usize> {
		self.get(0, sys::prism_backend_get_voice)
	}

	/// Selects the voice at `index`, as listed by [`voices`](Self::voices).
	///
	/// # Errors
	///
	/// [`Error::VoiceNotFound`] if there is no such voice, [`Error::NotImplemented`] if the backend cannot change
	/// voices, or another error if selecting it fails.
	pub fn set_voice(&self, index: usize) -> Result<()> {
		// SAFETY: `call` hands over the live handle with exclusive use of its instance.
		self.status(|raw| unsafe { sys::prism_backend_set_voice(raw, index) })
	}

	/// Lists every voice the backend has, with its name and, where the backend reports it, its language.
	///
	/// ```no_run
	/// # let prism = prismer::Prism::new()?;
	/// # let backend = prism.create_best()?;
	/// if let Some(voice) = backend.voices()?.into_iter().find(|voice| voice.language.as_deref() == Some("fr-FR")) {
	///     backend.set_voice(voice.index)?;
	/// }
	/// # Ok::<(), prismer::Error>(())
	/// ```
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot count or name its voices, or another error if reading them
	/// fails.
	pub fn voices(&self) -> Result<Vec<Voice>> {
		let has_languages = self.features()?.contains(Features::GET_VOICE_LANGUAGE);
		(0..self.voice_count()?)
			.map(|index| {
				Ok(Voice {
					index,
					name: self.voice_name(index)?,
					language: if has_languages { Some(self.voice_language(index)?) } else { None },
				})
			})
			.collect()
	}

	/// Returns the channel count of the audio the backend synthesizes.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot report it, or another error if reading it fails.
	pub fn channels(&self) -> Result<usize> {
		self.get(0, sys::prism_backend_get_channels)
	}

	/// Returns the sample rate, in hertz, of the audio the backend synthesizes.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot report it, or another error if reading it fails.
	pub fn sample_rate(&self) -> Result<usize> {
		self.get(0, sys::prism_backend_get_sample_rate)
	}

	/// Returns the bit depth of the engine's native audio. Audio from [`speak_to_memory`](Self::speak_to_memory) is
	/// always `f32` regardless.
	///
	/// # Errors
	///
	/// [`Error::NotImplemented`] if the backend cannot report it, or another error if reading it fails.
	pub fn bit_depth(&self) -> Result<usize> {
		self.get(0, sys::prism_backend_get_bit_depth)
	}

	/// Returns the raw handle, which stays owned by this value.
	///
	/// Calling into it while this value can also be used, without the exclusion this type provides, is up to you to
	/// make sound.
	#[must_use]
	pub const fn as_raw(&self) -> *mut sys::PrismBackend {
		self.raw.as_ptr()
	}

	/// Gives up ownership of the raw handle, which the caller must free with `prism_backend_free`.
	///
	/// For a shared backend, the handle no longer takes part in the exclusion between this crate's handles to its
	/// instance, so the caller must keep its calls from overlapping theirs.
	#[must_use]
	pub fn into_raw(self) -> *mut sys::PrismBackend {
		let mut this = ManuallyDrop::new(self);
		// The handle passes to the caller; the rest of this value is released as usual.
		drop(mem::take(&mut this.name));
		drop(this.shared.take());
		this.raw.as_ptr()
	}

	/// Takes ownership of a raw handle as a private backend.
	///
	/// # Safety
	///
	/// `raw` must be a live, initialized handle that the caller owns and gives up, and no other handle may reach its
	/// instance. Handles from `prism_registry_create` and `prism_registry_create_best` qualify once initialized;
	/// handles from `prism_registry_acquire`, `prism_registry_acquire_best` and `prism_registry_get` do not.
	#[must_use]
	pub unsafe fn from_raw(raw: NonNull<sys::PrismBackend>) -> Self {
		// SAFETY: the caller guarantees a live, initialized, owned handle with no other handle to its instance.
		unsafe { Self::from_private(raw) }
	}
}

impl fmt::Debug for Backend {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Backend").field("name", &self.name).field("shared", &self.is_shared()).finish_non_exhaustive()
	}
}

impl Drop for Backend {
	fn drop(&mut self) {
		// SAFETY: `raw` is a live handle this value owns, freed only here. No call through it can be running, since
		// that would borrow self. Other handles to the instance keep it alive, and freeing this one does not touch it
		// otherwise, so it needs no guard.
		unsafe { sys::prism_backend_free(self.raw.as_ptr()) };
	}
}

/// A private backend that has not been initialized yet, from [`Prism::create_uninitialized`].
///
/// Useful to inspect a particular backend's [`features`](Self::features), such as whether it is available, before
/// committing to the work of initializing it. Call [`initialize`](Self::initialize) to get a [`Backend`].
pub struct UninitializedBackend {
	// Invariant: a live handle this value owns, to an instance no other handle can reach. Freed by Drop, exactly once.
	raw: NonNull<sys::PrismBackend>,
	name: Box<str>,
}

// SAFETY: as for Backend. The handle's instance is private, and every method needs &self while being !Sync, or self.
unsafe impl Send for UninitializedBackend {}

impl UninitializedBackend {
	/// Takes ownership of an uninitialized handle.
	///
	/// # Safety
	///
	/// `raw` must be a live handle the caller owns, to an instance no other handle can reach.
	pub(crate) unsafe fn from_handle(raw: NonNull<sys::PrismBackend>) -> Self {
		// SAFETY: the caller passes a live handle.
		let name = unsafe { handle_name(raw) };
		Self { raw, name }
	}

	/// Returns the backend's name.
	#[must_use]
	pub fn name(&self) -> &str {
		&self.name
	}

	/// Returns what the backend can do, and whether its engine or screen reader is available right now.
	#[must_use]
	pub fn features(&self) -> Features {
		// SAFETY: a live handle to a private instance, used from one thread at a time since this type is !Sync. A
		// re-entrant call, possible only from a custom backend, is refused by that backend's own guard.
		Features::from_bits(unsafe { sys::prism_backend_get_features(self.raw.as_ptr()) })
	}

	/// Initializes the backend, making it ready to use.
	///
	/// # Errors
	///
	/// Whatever error the backend reports, for example [`Error::BackendNotAvailable`] if its engine or screen reader is
	/// not running. The backend is freed.
	pub fn initialize(mut self) -> Result<Backend> {
		// SAFETY: a live handle to a private instance, owned by `self`, so nothing else can be using it.
		match Error::check(unsafe { sys::prism_backend_initialize(self.raw.as_ptr()) }) {
			Ok(()) | Err(Error::AlreadyInitialized) => {}
			Err(error) => return Err(error),
		}
		// The handle passes to the Backend, so self must not free it. Taking the name first leaves nothing to leak.
		let name = mem::take(&mut self.name);
		let raw = self.raw;
		mem::forget(self);
		Ok(Backend { raw, name, shared: None, in_call: Cell::new(false) })
	}
}

impl fmt::Debug for UninitializedBackend {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("UninitializedBackend").field("name", &self.name).finish_non_exhaustive()
	}
}

impl Drop for UninitializedBackend {
	fn drop(&mut self) {
		// SAFETY: `raw` is a live handle this value owns, freed only here, with no call running through it.
		unsafe { sys::prism_backend_free(self.raw.as_ptr()) };
	}
}

/// Reads the name a handle's instance reports.
///
/// # Safety
///
/// `raw` must be a live handle.
pub(crate) unsafe fn handle_name(raw: NonNull<sys::PrismBackend>) -> Box<str> {
	// SAFETY: a live handle, and this is the one call prism-sys allows concurrently with others on the instance: every
	// backend implements it as a read of a string literal or of a string fixed at registration, which the instance
	// keeps alive. The result is copied before returning.
	unsafe { ffi::text(sys::prism_backend_name(raw.as_ptr())) }.into()
}

/// The `speak_to_memory` calls in progress, by id.
///
/// prism's documentation allows a built-in backend to deliver audio after `prism_backend_speak_to_memory` returns,
/// although none does today. So the callback's userdata is not a pointer to the caller's closure, which may be gone by
/// then, but an id, never reused, that [`deliver`] looks up here: a late delivery finds its call closed, or gone.
static DELIVERIES: Mutex<Vec<(usize, Arc<Mutex<DeliveryState>>)>> = Mutex::new(Vec::new());

/// The id of the next `speak_to_memory` call.
static NEXT_DELIVERY: AtomicUsize = AtomicUsize::new(1);

/// One `speak_to_memory` call, from opening it to closing it.
struct Delivery {
	id: usize,
	state: Arc<Mutex<DeliveryState>>,
	closed: bool,
}

/// What a `speak_to_memory` call shares with its deliveries.
struct DeliveryState {
	/// The caller's closure, and how to call it, while the call is open. `None` once it is closed, after which the
	/// closure may be gone.
	target: Option<(NonNull<c_void>, CallClosure)>,
	/// A panic from the closure, to resume on the caller's thread.
	panic: Option<Box<dyn Any + Send>>,
	/// Whether a chunk was dropped for an invalid format.
	invalid: bool,
}

// SAFETY: `target` points at a closure that is Send (speak_to_memory requires it), and is only called with the mutex
// around this state held, so never from two threads at once. Everything else is Send.
unsafe impl Send for DeliveryState {}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	// Each lock here guards data left consistent between statements, so a panic elsewhere breaks nothing.
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The type of [`call_closure`] for some closure type.
type CallClosure = unsafe fn(NonNull<c_void>, AudioChunk<'_>);

/// Calls a closure of type `F` through a type-erased pointer.
///
/// # Safety
///
/// `closure` must point at a live `F` that nothing else is using.
unsafe fn call_closure<F: FnMut(AudioChunk<'_>)>(closure: NonNull<c_void>, chunk: AudioChunk<'_>) {
	// SAFETY: the caller guarantees a live F used by nothing else.
	unsafe { (*closure.cast::<F>().as_ptr())(chunk) };
}

impl Delivery {
	/// Opens a delivery to `on_audio`, which must not be used again until [`close`](Self::close) returns.
	fn open<F: FnMut(AudioChunk<'_>) + Send>(on_audio: &mut F) -> Self {
		let call: CallClosure = call_closure::<F>;
		let target = (NonNull::from(on_audio).cast::<c_void>(), call);
		let state = Arc::new(Mutex::new(DeliveryState { target: Some(target), panic: None, invalid: false }));
		let id = NEXT_DELIVERY.fetch_add(1, Ordering::Relaxed);
		lock(&DELIVERIES).push((id, Arc::clone(&state)));
		Self { id, state, closed: false }
	}

	/// The userdata naming this delivery.
	const fn userdata(&self) -> *mut c_void {
		ptr::without_provenance_mut(self.id)
	}

	/// Closes the delivery, waiting for a delivery in progress to finish, and returns a panic from the closure and
	/// whether a chunk was invalid. The closure is never called after this returns.
	fn close(mut self) -> (Option<Box<dyn Any + Send>>, bool) {
		self.shut();
		let mut state = lock(&self.state);
		(state.panic.take(), state.invalid)
	}

	fn shut(&mut self) {
		if self.closed {
			return;
		}
		self.closed = true;
		lock(&DELIVERIES).retain(|(id, _)| *id != self.id);
		// A delivery holds this lock for as long as it uses the closure, so once it is taken, none is running, and
		// none can start.
		lock(&self.state).target = None;
	}
}

impl Drop for Delivery {
	fn drop(&mut self) {
		self.shut();
	}
}

/// The audio callback given to every `speak_to_memory` call. Safe to call with any userdata, at any time.
///
/// # Safety
///
/// If `sample_count` is non-zero, `samples` must point at that many `f32`s, valid for the call.
unsafe extern "C" fn deliver(
	userdata: *mut c_void,
	samples: *const f32,
	sample_count: usize,
	channels: usize,
	sample_rate: usize,
) {
	let id = userdata.addr();
	let found = lock(&DELIVERIES).iter().find(|(open, _)| *open == id).map(|(_, state)| Arc::clone(state));
	let Some(state) = found else {
		return;
	};
	let mut state = lock(&state);
	let Some((closure, call)) = state.target else {
		return;
	};
	if state.panic.is_some() {
		return;
	}
	// SAFETY: the caller guarantees `samples` points at `sample_count` floats valid for this call.
	match unsafe { AudioChunk::from_raw(samples, sample_count, channels, sample_rate) } {
		Ok(None) => {}
		Ok(Some(chunk)) => {
			// SAFETY: the delivery is open, so the closure is alive, and its caller does not use it until closing,
			// which waits for this lock, held for the whole call: nothing else uses the closure meanwhile.
			if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(|| unsafe { call(closure, chunk) })) {
				state.panic = Some(payload);
			}
		}
		Err(()) => state.invalid = true,
	}
}

/// Resets a flag when dropped, including during a panic.
struct ClearOnDrop<'a>(&'a Cell<bool>);

impl Drop for ClearOnDrop<'_> {
	fn drop(&mut self) {
		self.0.set(false);
	}
}

/// A voice a backend offers, as listed by [`Backend::voices`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Voice {
	/// The voice's index, for [`Backend::set_voice`]. Valid until the voice list changes, for example through
	/// [`Backend::refresh_voices`].
	pub index: usize,
	/// The voice's name.
	pub name: String,
	/// The voice's language, usually a BCP 47 tag such as `"en-US"`, or `None` if the backend does not report
	/// languages.
	pub language: Option<String>,
}

/// One piece of synthesized audio, passed to the callback of [`Backend::speak_to_memory`].
///
/// Samples are `f32`, nominally within `-1.0..=1.0`, interleaved by channel: for stereo, left then right for each
/// frame. A chunk always has at least one channel, a sample rate above zero, and a whole number of frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioChunk<'a> {
	samples: &'a [f32],
	channels: usize,
	sample_rate: usize,
}

impl<'a> AudioChunk<'a> {
	/// Validates a chunk as prism delivers it. Returns `Ok(None)` for an empty chunk, and `Err(())` for one in an
	/// invalid format.
	///
	/// # Safety
	///
	/// If `count` is non-zero, `samples` must point at `count` initialized, aligned `f32`s valid and unmodified for
	/// `'a`.
	const unsafe fn from_raw(
		samples: *const f32,
		count: usize,
		channels: usize,
		sample_rate: usize,
	) -> Result<Option<Self>, ()> {
		if count == 0 {
			return Ok(None);
		}
		if samples.is_null() || channels == 0 || sample_rate == 0 || !count.is_multiple_of(channels) {
			return Err(());
		}
		// SAFETY: non-null, and the caller guarantees `count` readable floats valid for 'a.
		let samples = unsafe { slice::from_raw_parts(samples, count) };
		Ok(Some(Self { samples, channels, sample_rate }))
	}

	/// Returns the interleaved samples.
	#[must_use]
	pub const fn samples(&self) -> &'a [f32] {
		self.samples
	}

	/// Returns the number of channels, at least one.
	#[must_use]
	pub const fn channels(&self) -> usize {
		self.channels
	}

	/// Returns the sample rate in hertz, above zero.
	#[must_use]
	pub const fn sample_rate(&self) -> usize {
		self.sample_rate
	}

	/// Returns the number of frames: samples per channel.
	#[must_use]
	pub const fn frames(&self) -> usize {
		self.samples.len() / self.channels
	}
}

/// All the audio synthesized for some text, from [`Backend::synthesize`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AudioBuffer {
	samples: Vec<f32>,
	channels: usize,
	sample_rate: usize,
}

impl AudioBuffer {
	/// Returns the interleaved samples.
	#[must_use]
	pub fn samples(&self) -> &[f32] {
		&self.samples
	}

	/// Returns the samples, giving up the buffer.
	#[must_use]
	pub fn into_samples(self) -> Vec<f32> {
		self.samples
	}

	/// Returns the number of channels, or zero if the backend produced no audio.
	#[must_use]
	pub const fn channels(&self) -> usize {
		self.channels
	}

	/// Returns the sample rate in hertz, or zero if the backend produced no audio.
	#[must_use]
	pub const fn sample_rate(&self) -> usize {
		self.sample_rate
	}

	/// Returns `true` if the backend produced no audio.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.samples.is_empty()
	}

	/// Returns the number of frames: samples per channel.
	#[must_use]
	pub fn frames(&self) -> usize {
		self.samples.len().checked_div(self.channels).unwrap_or(0)
	}
}

#[cfg(test)]
mod tests {
	use core::ptr;

	use super::*;

	#[test]
	fn empty_chunks_are_skipped_whatever_the_pointer() {
		// SAFETY: a zero count reads nothing.
		unsafe {
			assert_eq!(AudioChunk::from_raw(ptr::null(), 0, 1, 22050), Ok(None));
			assert_eq!(AudioChunk::from_raw(ptr::dangling(), 0, 0, 0), Ok(None));
		}
	}

	#[test]
	fn invalid_formats_are_rejected() {
		let samples = [0.0_f32; 6];
		// SAFETY: every pointer is to `samples`, readable for six floats, or null, which is rejected before reading.
		unsafe {
			assert_eq!(AudioChunk::from_raw(ptr::null(), 6, 1, 22050), Err(()));
			assert_eq!(AudioChunk::from_raw(samples.as_ptr(), 6, 0, 22050), Err(()));
			assert_eq!(AudioChunk::from_raw(samples.as_ptr(), 6, 1, 0), Err(()));
			assert_eq!(AudioChunk::from_raw(samples.as_ptr(), 6, 4, 22050), Err(()));
			let chunk = AudioChunk::from_raw(samples.as_ptr(), 6, 2, 48000).unwrap().unwrap();
			assert_eq!((chunk.frames(), chunk.channels(), chunk.sample_rate()), (3, 2, 48000));
		}
	}

	#[test]
	fn empty_buffer_has_no_frames() {
		assert_eq!(AudioBuffer::default().frames(), 0);
	}

	#[test]
	fn audio_delivered_late_is_discarded() {
		let samples = [0.5_f32, -0.5];
		let mut received = Vec::new();
		let mut on_audio = |chunk: AudioChunk<'_>| received.extend_from_slice(chunk.samples());
		let delivery = Delivery::open(&mut on_audio);
		let userdata = delivery.userdata();
		// SAFETY: `samples` holds two floats for each call.
		unsafe { deliver(userdata, samples.as_ptr(), 2, 1, 16_000) };
		// Malformed audio is flagged, not passed on.
		// SAFETY: as above.
		unsafe { deliver(userdata, samples.as_ptr(), 2, 0, 16_000) };
		let (panic, invalid) = delivery.close();
		assert!(panic.is_none());
		assert!(invalid);
		// A backend delivering after the call returned reaches nothing, and an unknown id is ignored.
		// SAFETY: as above.
		unsafe { deliver(userdata, samples.as_ptr(), 2, 1, 16_000) };
		// SAFETY: as above.
		unsafe { deliver(ptr::without_provenance_mut(usize::MAX), samples.as_ptr(), 2, 1, 16_000) };
		drop(on_audio);
		assert_eq!(received, samples);
	}

	#[test]
	fn a_panic_in_on_audio_stops_delivery() {
		let samples = [0.0_f32];
		let mut calls = 0;
		let mut on_audio = |_: AudioChunk<'_>| {
			calls += 1;
			panic!("on_audio");
		};
		let delivery = Delivery::open(&mut on_audio);
		// SAFETY: `samples` holds one float for each call.
		unsafe { deliver(delivery.userdata(), samples.as_ptr(), 1, 1, 8_000) };
		// SAFETY: as above.
		unsafe { deliver(delivery.userdata(), samples.as_ptr(), 1, 1, 8_000) };
		let (panic, _) = delivery.close();
		assert!(panic.is_some());
		drop(on_audio);
		assert_eq!(calls, 1);
	}
}
