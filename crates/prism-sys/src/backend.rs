//! Backend handles and the operations on them. Their shared contract is in the
//! [crate documentation](crate#backend-handles).

use core::ffi::{c_char, c_void};

use crate::{PrismError, opaque};

opaque! {
	/// A handle to a backend instance.
	///
	/// A handle keeps its instance alive. It does not depend on the context or registry it came from, and stays valid
	/// after both are gone, until [`prism_backend_free`].
	PrismBackend
}

/// Receives synthesized audio from [`prism_backend_speak_to_memory`].
///
/// `samples` points at `sample_count` interleaved `f32` samples, valid only for the duration of the call; it may be
/// null when `sample_count` is zero.
pub type PrismAudioCallback = Option<
	unsafe extern "C" fn(
		userdata: *mut c_void,
		samples: *const f32,
		sample_count: usize,
		channels: usize,
		sample_rate: usize,
	),
>;

unsafe extern "C" {
	/// Frees a handle. The instance is destroyed with its last handle. A no-op for null.
	///
	/// # Safety
	///
	/// `backend` must be null or a live handle, not in use by a call on another thread, and not used afterwards.
	pub fn prism_backend_free(backend: *mut PrismBackend);
	/// Returns the backend's name: NUL-terminated, owned by the instance, and valid while the handle is.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_name(backend: *mut PrismBackend) -> *const c_char;
	/// Returns the backend's feature bits, including whether it is available right now. Valid before initialization.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_get_features(backend: *mut PrismBackend) -> u64;
	/// Initializes the instance.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_initialize(backend: *mut PrismBackend) -> PrismError;
	/// Speaks `text`, first silencing current speech if `interrupt` is set.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `text` must be a NUL-terminated string valid for the call.
	pub fn prism_backend_speak(backend: *mut PrismBackend, text: *const c_char, interrupt: bool) -> PrismError;
	/// Synthesizes `text` and delivers the audio to `callback` with `userdata`.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `text` must be a NUL-terminated string valid for the call. `callback` must
	/// be non-null and sound to call with `userdata` from any thread, for as long as the backend may call it, which
	/// for some backends is beyond the return of this function.
	pub fn prism_backend_speak_to_memory(
		backend: *mut PrismBackend,
		text: *const c_char,
		callback: PrismAudioCallback,
		userdata: *mut c_void,
	) -> PrismError;
	/// Shows `text` on a braille display.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `text` must be a NUL-terminated string valid for the call.
	pub fn prism_backend_braille(backend: *mut PrismBackend, text: *const c_char) -> PrismError;
	/// Presents `text` through every modality the backend has, first silencing current speech if `interrupt` is set.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `text` must be a NUL-terminated string valid for the call.
	pub fn prism_backend_output(backend: *mut PrismBackend, text: *const c_char, interrupt: bool) -> PrismError;
	/// Stops speech.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_stop(backend: *mut PrismBackend) -> PrismError;
	/// Pauses speech.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_pause(backend: *mut PrismBackend) -> PrismError;
	/// Resumes paused speech.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_resume(backend: *mut PrismBackend) -> PrismError;
	/// Reports whether the backend is speaking.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_speaking` must be writable.
	pub fn prism_backend_is_speaking(backend: *mut PrismBackend, out_speaking: *mut bool) -> PrismError;
	/// Sets the volume, from 0.0 to 1.0.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_set_volume(backend: *mut PrismBackend, volume: f32) -> PrismError;
	/// Reads the volume, from 0.0 to 1.0.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_volume` must be writable.
	pub fn prism_backend_get_volume(backend: *mut PrismBackend, out_volume: *mut f32) -> PrismError;
	/// Sets the rate, from 0.0 to 1.0.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_set_rate(backend: *mut PrismBackend, rate: f32) -> PrismError;
	/// Reads the rate, from 0.0 to 1.0.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_rate` must be writable.
	pub fn prism_backend_get_rate(backend: *mut PrismBackend, out_rate: *mut f32) -> PrismError;
	/// Sets the pitch, from 0.0 to 1.0.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_set_pitch(backend: *mut PrismBackend, pitch: f32) -> PrismError;
	/// Reads the pitch, from 0.0 to 1.0.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_pitch` must be writable.
	pub fn prism_backend_get_pitch(backend: *mut PrismBackend, out_pitch: *mut f32) -> PrismError;
	/// Re-enumerates the backend's voices.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_refresh_voices(backend: *mut PrismBackend) -> PrismError;
	/// Counts the backend's voices.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_count` must be writable.
	pub fn prism_backend_count_voices(backend: *mut PrismBackend, out_count: *mut usize) -> PrismError;
	/// Reads the name of a voice.
	///
	/// On success `*out_name` points at a NUL-terminated string stored in this handle, valid until the next
	/// `prism_backend_get_voice_name` on it or its free.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_name` must be writable.
	pub fn prism_backend_get_voice_name(
		backend: *mut PrismBackend,
		voice_id: usize,
		out_name: *mut *const c_char,
	) -> PrismError;
	/// Reads the language of a voice.
	///
	/// On success `*out_language` points at a NUL-terminated string stored in this handle, valid until the next
	/// `prism_backend_get_voice_language` on it or its free.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_language` must be writable.
	pub fn prism_backend_get_voice_language(
		backend: *mut PrismBackend,
		voice_id: usize,
		out_language: *mut *const c_char,
	) -> PrismError;
	/// Selects a voice.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles).
	pub fn prism_backend_set_voice(backend: *mut PrismBackend, voice_id: usize) -> PrismError;
	/// Reads the index of the selected voice.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_voice_id` must be writable.
	pub fn prism_backend_get_voice(backend: *mut PrismBackend, out_voice_id: *mut usize) -> PrismError;
	/// Reads the channel count of synthesized audio.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_channels` must be writable.
	pub fn prism_backend_get_channels(backend: *mut PrismBackend, out_channels: *mut usize) -> PrismError;
	/// Reads the sample rate of synthesized audio, in hertz.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_sample_rate` must be writable.
	pub fn prism_backend_get_sample_rate(backend: *mut PrismBackend, out_sample_rate: *mut usize) -> PrismError;
	/// Reads the engine's native bit depth. Audio is always delivered as `f32` regardless.
	///
	/// # Safety
	///
	/// See [backend handles](crate#backend-handles). `out_bit_depth` must be writable.
	pub fn prism_backend_get_bit_depth(backend: *mut PrismBackend, out_bit_depth: *mut usize) -> PrismError;
}
