//! Error codes.

use core::ffi::{c_char, c_int};

/// A `PrismError` value. [`PRISM_OK`] means success and every other value a failure.
///
/// Declared as an integer, not a Rust enum, because a plugin or a newer prism may return a value outside the
/// constants below.
pub type PrismError = c_int;

/// Success.
pub const PRISM_OK: PrismError = 0;
/// The backend has not been initialized.
pub const PRISM_ERROR_NOT_INITIALIZED: PrismError = 1;
/// An argument was invalid.
pub const PRISM_ERROR_INVALID_PARAM: PrismError = 2;
/// The backend does not implement the operation.
pub const PRISM_ERROR_NOT_IMPLEMENTED: PrismError = 3;
/// The backend has no voices.
pub const PRISM_ERROR_NO_VOICES: PrismError = 4;
/// No voice has the given index.
pub const PRISM_ERROR_VOICE_NOT_FOUND: PrismError = 5;
/// Speech failed.
pub const PRISM_ERROR_SPEAK_FAILURE: PrismError = 6;
/// Allocation failed.
pub const PRISM_ERROR_MEMORY_FAILURE: PrismError = 7;
/// A value was outside its valid range.
pub const PRISM_ERROR_RANGE_OUT_OF_BOUNDS: PrismError = 8;
/// An internal error occurred.
pub const PRISM_ERROR_INTERNAL: PrismError = 9;
/// Nothing is being spoken.
pub const PRISM_ERROR_NOT_SPEAKING: PrismError = 10;
/// Speech is not paused.
pub const PRISM_ERROR_NOT_PAUSED: PrismError = 11;
/// Speech is already paused.
pub const PRISM_ERROR_ALREADY_PAUSED: PrismError = 12;
/// A string argument was not valid UTF-8.
pub const PRISM_ERROR_INVALID_UTF8: PrismError = 13;
/// The operation is not valid in the current state, for example adding to a spent builder or registering a duplicate
/// name.
pub const PRISM_ERROR_INVALID_OPERATION: PrismError = 14;
/// The backend was already initialized.
pub const PRISM_ERROR_ALREADY_INITIALIZED: PrismError = 15;
/// The system component behind the backend is unavailable.
pub const PRISM_ERROR_BACKEND_NOT_AVAILABLE: PrismError = 16;
/// An unspecified error occurred.
pub const PRISM_ERROR_UNKNOWN: PrismError = 17;
/// The engine produced an audio format prism cannot interpret.
pub const PRISM_ERROR_INVALID_AUDIO_FORMAT: PrismError = 18;
/// Another instance would exceed a limit on how many instances the backend supports at once.
pub const PRISM_ERROR_INTERNAL_BACKEND_LIMIT_EXCEEDED: PrismError = 19;
/// The backend is in an undefined state and should be recreated.
pub const PRISM_ERROR_BACKEND_ENTERED_UNDEFINED_STATE: PrismError = 20;
/// A shared library could not be opened.
pub const PRISM_ERROR_LIBRARY_LOAD_FAILED: PrismError = 21;
/// A shared library does not export the plugin entry point.
pub const PRISM_ERROR_LIBRARY_INVALID: PrismError = 22;
/// A plugin declined the host, supplied no backends, or declared an ABI generation this prism does not accept.
pub const PRISM_ERROR_INCOMPATIBLE_ABI: PrismError = 23;
/// The number of defined error codes. Not itself an error.
pub const PRISM_ERROR_COUNT: PrismError = 24;

unsafe extern "C" {
	/// Returns a static, NUL-terminated English description of `error`, or of an unknown error for a value out of
	/// range.
	pub safe fn prism_error_string(error: PrismError) -> *const c_char;
}
