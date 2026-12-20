use core::{fmt, marker::PhantomData};
use std::ffi::c_void;

use prism_sys as sys;

#[cfg(doc)]
use crate::{Backend, RegistryBuilder};
use crate::{
	Features,
	error::{Error, Result},
};

/// Where a [`CustomBackend`] delivers the audio it synthesizes in [`CustomBackend::speak_to_memory`].
///
/// The sink is only valid during that call, which its lifetime enforces. It may be moved to and written from another
/// thread within the call, for example with [`std::thread::scope`], since the consumer accepts audio on any thread.
pub struct AudioSink<'a> {
	callback: sys::PrismAudioCallback,
	userdata: *mut c_void,
	_call: PhantomData<&'a mut ()>,
}

// SAFETY: prism permits the audio callback to be invoked from any thread (see its audio callback chapter), and
// `write` takes &mut self, so invocations through one sink never overlap.
unsafe impl Send for AudioSink<'_> {}

impl AudioSink<'_> {
	/// # Safety
	///
	/// `callback` and `userdata` must be what prism passed to the vtable's `speak_to_memory`, and the sink must not
	/// outlive that call.
	pub(crate) const unsafe fn new(callback: sys::PrismAudioCallback, userdata: *mut c_void) -> Self {
		Self { callback, userdata, _call: PhantomData }
	}

	/// Delivers a chunk of interleaved `f32` samples, nominally within `-1.0..=1.0`.
	///
	/// prism clamps out-of-range samples and replaces non-finite ones with silence. Empty chunks are skipped.
	///
	/// # Errors
	///
	/// [`Error::InvalidAudioFormat`] if `channels` or `sample_rate` is zero, or `samples` is not a whole number of
	/// frames. Nothing is delivered then.
	pub fn write(&mut self, samples: &[f32], channels: usize, sample_rate: usize) -> Result<()> {
		if channels == 0 || sample_rate == 0 || !samples.len().is_multiple_of(channels) {
			return Err(Error::InvalidAudioFormat);
		}
		if samples.is_empty() {
			return Ok(());
		}
		if let Some(callback) = self.callback {
			// SAFETY: prism passed this callback and userdata for the duration of the speak_to_memory call, which the
			// lifetime keeps this sink within, and `samples` is readable for its length for the duration of the call.
			unsafe { callback(self.userdata, samples.as_ptr(), samples.len(), channels, sample_rate) };
		}
		Ok(())
	}
}

impl fmt::Debug for AudioSink<'_> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("AudioSink").finish_non_exhaustive()
	}
}

/// A backend written in Rust, registered with [`RegistryBuilder::add_backend`].
///
/// Declare the operations the backend implements in [`FEATURES`](Self::FEATURES), and implement exactly those
/// methods: prism calls only the declared ones, so an undeclared method is never called, and a declared one left at its
/// default reports [`Error::NotImplemented`]. prism handles some cases itself before calling in: it refuses every
/// operation but [`is_available`](Self::is_available) and [`initialize`](Self::initialize) until initialization
/// succeeds, rejects volumes, rates and pitches outside `0.0..=1.0`, and tracks the paused state, so `pause` is not
/// called while paused, nor `resume` while not.
///
/// # Instances
///
/// The factory given to [`RegistryBuilder::add_backend`] makes one value per instance. prism makes instances when an
/// application creates or acquires the backend, and its availability poll thread makes its own, which it never
/// initializes, to call [`is_available`](Self::is_available) on.
///
/// # Threads and re-entry
///
/// The methods of one instance are never called concurrently, but they may be called from any thread, including the
/// availability poll thread, which is why the trait requires [`Send`]. A call through prismer that would re-enter an
/// instance from inside one of its own methods fails with [`Error::Reentrant`] or [`Error::InvalidOperation`] instead
/// of reaching it, as does acquiring a shared backend from inside [`initialize`](Self::initialize).
///
/// Re-entry is caught only on one thread. Two backends whose methods call into each other's shared instances, on two
/// threads at once, can wait for each other forever, as with any pair of locks.
///
/// # Panics
///
/// A panic in a method is caught at the boundary with prism, after the panic hook has reported it, and the instance is
/// considered broken: that call and every later one fails with [`Error::BackendEnteredUndefinedState`], and
/// [`is_available`](Self::is_available) reports `false`. The value is still dropped normally. A panic in the factory
/// fails that instance's creation, and a panic while dropping is contained.
///
/// ```
/// use prismer::{CustomBackend, Features, Result};
///
/// struct Recorder(Vec<String>);
///
/// impl CustomBackend for Recorder {
///     const FEATURES: Features = Features::SPEAK.union(Features::SPEECH_ENGINE);
///
///     fn speak(&mut self, text: &str, _interrupt: bool) -> Result<()> {
///         self.0.push(text.to_owned());
///         Ok(())
///     }
/// }
/// ```
pub trait CustomBackend: Send + 'static {
	/// The operations the backend implements, and what kind of backend it is.
	///
	/// Each operation flag, such as [`Features::SPEAK`], declares the method of the same name. Add
	/// [`Features::SCREEN_READER`] or [`Features::SPEECH_ENGINE`] (not both) to say what the backend is,
	/// [`Features::EXPLICIT_SELECTION_ONLY`] to keep `create_best` and `acquire_best` from choosing it, and the
	/// silence-trimming flags if they apply. [`Features::AVAILABLE`] is ignored here: availability comes from
	/// [`is_available`](Self::is_available).
	const FEATURES: Features;

	/// Reports whether the backend is usable right now. Defaults to `true`.
	///
	/// Called for [`Backend::features`], and by the availability poll thread, possibly before
	/// [`initialize`](Self::initialize) and on an instance that is never initialized. Keep it quick: the poll thread
	/// calls it for every instance on every sweep.
	fn is_available(&mut self) -> bool {
		true
	}

	/// Prepares the backend for use. Called before any operation, until it succeeds. Defaults to succeeding.
	///
	/// prism holds a lock on the instance meanwhile, which acquiring a shared backend could take again, so
	/// [`Prism::acquire`](crate::Prism::acquire) and [`Prism::acquire_best`](crate::Prism::acquire_best) fail with
	/// [`Error::Reentrant`] when called from here.
	///
	/// # Errors
	///
	/// The error to report if setup fails. prism calls it again on the next attempt.
	fn initialize(&mut self) -> Result<()> {
		Ok(())
	}

	/// Speaks `text`, first silencing current speech if `interrupt` is `true`. Declared by [`Features::SPEAK`].
	///
	/// # Errors
	///
	/// The error to report if speaking fails.
	fn speak(&mut self, text: &str, interrupt: bool) -> Result<()> {
		let _ = (text, interrupt);
		Err(Error::NotImplemented)
	}

	/// Synthesizes `text`, delivering the audio to `sink`. Declared by [`Features::SPEAK_TO_MEMORY`].
	///
	/// Every write must happen before this returns, which the sink's lifetime enforces.
	///
	/// # Errors
	///
	/// The error to report if synthesis fails.
	fn speak_to_memory(&mut self, text: &str, sink: &mut AudioSink<'_>) -> Result<()> {
		let _ = (text, sink);
		Err(Error::NotImplemented)
	}

	/// Shows `text` on a braille display. Declared by [`Features::BRAILLE`].
	///
	/// # Errors
	///
	/// The error to report if output fails.
	fn braille(&mut self, text: &str) -> Result<()> {
		let _ = text;
		Err(Error::NotImplemented)
	}

	/// Presents `text` through every output the backend has, first silencing current speech if `interrupt` is
	/// `true`. Declared by [`Features::OUTPUT`].
	///
	/// # Errors
	///
	/// The error to report if output fails.
	fn output(&mut self, text: &str, interrupt: bool) -> Result<()> {
		let _ = (text, interrupt);
		Err(Error::NotImplemented)
	}

	/// Stops speech. Declared by [`Features::STOP`].
	///
	/// # Errors
	///
	/// The error to report if stopping fails.
	fn stop(&mut self) -> Result<()> {
		Err(Error::NotImplemented)
	}

	/// Pauses speech. Declared by [`Features::PAUSE`]. Not called while prism considers the instance paused.
	///
	/// # Errors
	///
	/// The error to report if pausing fails.
	fn pause(&mut self) -> Result<()> {
		Err(Error::NotImplemented)
	}

	/// Resumes speech. Declared by [`Features::RESUME`]. Only called while prism considers the instance paused.
	///
	/// # Errors
	///
	/// The error to report if resuming fails.
	fn resume(&mut self) -> Result<()> {
		Err(Error::NotImplemented)
	}

	/// Reports whether the backend is speaking. Declared by [`Features::IS_SPEAKING`].
	///
	/// # Errors
	///
	/// The error to report if the state cannot be read.
	fn is_speaking(&mut self) -> Result<bool> {
		Err(Error::NotImplemented)
	}

	/// Sets the volume, which prism has checked is within `0.0..=1.0`. Declared by [`Features::SET_VOLUME`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be set.
	fn set_volume(&mut self, volume: f32) -> Result<()> {
		let _ = volume;
		Err(Error::NotImplemented)
	}

	/// Returns the volume, within `0.0..=1.0`. prism clamps a value outside it, and reports a non-finite one as
	/// [`Error::BackendEnteredUndefinedState`]. Declared by [`Features::GET_VOLUME`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be read.
	fn volume(&mut self) -> Result<f32> {
		Err(Error::NotImplemented)
	}

	/// Sets the speaking rate, which prism has checked is within `0.0..=1.0`. Declared by [`Features::SET_RATE`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be set.
	fn set_rate(&mut self, rate: f32) -> Result<()> {
		let _ = rate;
		Err(Error::NotImplemented)
	}

	/// Returns the speaking rate, within `0.0..=1.0`, treated as for [`volume`](Self::volume). Declared by
	/// [`Features::GET_RATE`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be read.
	fn rate(&mut self) -> Result<f32> {
		Err(Error::NotImplemented)
	}

	/// Sets the pitch, which prism has checked is within `0.0..=1.0`. Declared by [`Features::SET_PITCH`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be set.
	fn set_pitch(&mut self, pitch: f32) -> Result<()> {
		let _ = pitch;
		Err(Error::NotImplemented)
	}

	/// Returns the pitch, within `0.0..=1.0`, treated as for [`volume`](Self::volume). Declared by
	/// [`Features::GET_PITCH`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be read.
	fn pitch(&mut self) -> Result<f32> {
		Err(Error::NotImplemented)
	}

	/// Rebuilds the voice list. Declared by [`Features::REFRESH_VOICES`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be rebuilt.
	fn refresh_voices(&mut self) -> Result<()> {
		Err(Error::NotImplemented)
	}

	/// Returns how many voices the backend has. Declared by [`Features::COUNT_VOICES`].
	///
	/// # Errors
	///
	/// The error to report if they cannot be counted.
	fn voice_count(&mut self) -> Result<usize> {
		Err(Error::NotImplemented)
	}

	/// Returns the name of the voice at `index`. Declared by [`Features::GET_VOICE_NAME`].
	///
	/// A name containing a NUL byte is reported to the caller as [`Error::Internal`].
	///
	/// # Errors
	///
	/// [`Error::VoiceNotFound`] if there is no such voice, or the error to report if it cannot be read.
	fn voice_name(&mut self, index: usize) -> Result<String> {
		let _ = index;
		Err(Error::NotImplemented)
	}

	/// Returns the language of the voice at `index`, preferably a BCP 47 tag. Declared by
	/// [`Features::GET_VOICE_LANGUAGE`].
	///
	/// A language containing a NUL byte is reported to the caller as [`Error::Internal`].
	///
	/// # Errors
	///
	/// [`Error::VoiceNotFound`] if there is no such voice, or the error to report if it cannot be read.
	fn voice_language(&mut self, index: usize) -> Result<String> {
		let _ = index;
		Err(Error::NotImplemented)
	}

	/// Selects the voice at `index`. Declared by [`Features::SET_VOICE`].
	///
	/// # Errors
	///
	/// [`Error::VoiceNotFound`] if there is no such voice, or the error to report if it cannot be selected.
	fn set_voice(&mut self, index: usize) -> Result<()> {
		let _ = index;
		Err(Error::NotImplemented)
	}

	/// Returns the index of the selected voice. Declared by [`Features::GET_VOICE`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be read.
	fn voice(&mut self) -> Result<usize> {
		Err(Error::NotImplemented)
	}

	/// Returns the channel count of the audio the backend makes. Declared by [`Features::GET_CHANNELS`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be read.
	fn channels(&mut self) -> Result<usize> {
		Err(Error::NotImplemented)
	}

	/// Returns the sample rate of the audio the backend makes. Declared by [`Features::GET_SAMPLE_RATE`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be read.
	fn sample_rate(&mut self) -> Result<usize> {
		Err(Error::NotImplemented)
	}

	/// Returns the bit depth of the backend's native audio. Declared by [`Features::GET_BIT_DEPTH`].
	///
	/// # Errors
	///
	/// The error to report if it cannot be read.
	fn bit_depth(&mut self) -> Result<usize> {
		Err(Error::NotImplemented)
	}
}
