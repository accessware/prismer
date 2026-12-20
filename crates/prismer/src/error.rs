use core::{fmt, result};
use std::error::Error as StdError;

use prism_sys as sys;

/// An error from prism, one of its backends, or this wrapper.
///
/// Most variants correspond to one of prism's error codes. A few, documented as such, come from this crate itself and
/// never from prism. Codes this crate does not know, for example from a newer prism or a plugin, arrive as
/// [`Error::Unrecognized`] with the code intact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Error {
	/// The backend has not been initialized. Backends from this crate are always initialized, so this means a backend
	/// lost its initialization, or a custom backend reported it.
	NotInitialized,
	/// prism rejected an argument.
	InvalidParam,
	/// The backend does not implement the operation. Check [`Backend::features`](crate::Backend::features) first to
	/// avoid it.
	NotImplemented,
	/// The backend has no voices.
	NoVoices,
	/// No voice has the given index.
	VoiceNotFound,
	/// Speech failed.
	SpeakFailure,
	/// Allocation failed.
	MemoryFailure,
	/// A value, such as a volume, rate or pitch, was outside `0.0..=1.0`.
	RangeOutOfBounds,
	/// An internal error occurred in prism or the backend.
	Internal,
	/// Nothing is being spoken.
	NotSpeaking,
	/// Speech is not paused.
	NotPaused,
	/// Speech is already paused.
	AlreadyPaused,
	/// Text was not valid UTF-8. Text from this crate always is, so this comes only from a custom backend.
	InvalidUtf8,
	/// The operation is not valid in the current state. A custom backend also reports this when it is re-entered on a
	/// thread that is already inside it.
	InvalidOperation,
	/// The backend was already initialized. Backends from this crate never report it, since this crate treats it as
	/// success.
	AlreadyInitialized,
	/// The backend's underlying engine or screen reader is not available, or no backend could be created.
	BackendNotAvailable,
	/// prism reported an unspecified error.
	Unknown,
	/// The engine produced audio in a format that cannot be interpreted, such as zero channels.
	InvalidAudioFormat,
	/// The backend supports no more instances at once.
	InternalBackendLimitExceeded,
	/// The backend is in an undefined state and should be recreated. A custom backend that panicked reports this from
	/// then on.
	BackendEnteredUndefinedState,
	/// A plugin library could not be opened.
	LibraryLoadFailed,
	/// A library is not a prism plugin.
	LibraryInvalid,
	/// A plugin declined this version of prism, supplied no backends, or was built for an incompatible plugin ABI.
	IncompatibleAbi,
	/// An error code this crate does not know, with its value.
	Unrecognized(i32),
	/// A string passed to prism contained a NUL byte, which C strings cannot hold. Raised by this crate.
	InteriorNul,
	/// No backend with the given identifier or name is in the registry. Raised by this crate.
	BackendNotFound,
	/// The call would have re-entered a backend instance that this thread is already using, for example from inside
	/// a custom backend or an audio callback, which prism does not permit. Raised by this crate.
	Reentrant,
	/// An argument was outside what prism can accept, for example a priority above [`i32::MAX`] or a path that is
	/// not valid Unicode. Raised by this crate; the message names the argument.
	InvalidArgument(&'static str),
	/// prism's Java half has not been loaded, so its Android backends cannot be used. See
	/// [`android::assume_loaded_by_java`](crate::android::assume_loaded_by_java). Raised by this crate.
	JniNotInitialized,
}

/// A [`Result`](core::result::Result) whose error is [`Error`].
pub type Result<T, E = Error> = result::Result<T, E>;

impl Error {
	/// Converts a prism status code to a result.
	pub(crate) const fn check(code: sys::PrismError) -> Result<()> {
		match Self::from_code(code) {
			None => Ok(()),
			Some(error) => Err(error),
		}
	}

	/// Returns the error a status code reports, or `None` for success.
	pub(crate) const fn from_code(code: sys::PrismError) -> Option<Self> {
		Some(match code {
			sys::PRISM_OK => return None,
			sys::PRISM_ERROR_NOT_INITIALIZED => Self::NotInitialized,
			sys::PRISM_ERROR_INVALID_PARAM => Self::InvalidParam,
			sys::PRISM_ERROR_NOT_IMPLEMENTED => Self::NotImplemented,
			sys::PRISM_ERROR_NO_VOICES => Self::NoVoices,
			sys::PRISM_ERROR_VOICE_NOT_FOUND => Self::VoiceNotFound,
			sys::PRISM_ERROR_SPEAK_FAILURE => Self::SpeakFailure,
			sys::PRISM_ERROR_MEMORY_FAILURE => Self::MemoryFailure,
			sys::PRISM_ERROR_RANGE_OUT_OF_BOUNDS => Self::RangeOutOfBounds,
			sys::PRISM_ERROR_INTERNAL => Self::Internal,
			sys::PRISM_ERROR_NOT_SPEAKING => Self::NotSpeaking,
			sys::PRISM_ERROR_NOT_PAUSED => Self::NotPaused,
			sys::PRISM_ERROR_ALREADY_PAUSED => Self::AlreadyPaused,
			sys::PRISM_ERROR_INVALID_UTF8 => Self::InvalidUtf8,
			sys::PRISM_ERROR_INVALID_OPERATION => Self::InvalidOperation,
			sys::PRISM_ERROR_ALREADY_INITIALIZED => Self::AlreadyInitialized,
			sys::PRISM_ERROR_BACKEND_NOT_AVAILABLE => Self::BackendNotAvailable,
			sys::PRISM_ERROR_UNKNOWN => Self::Unknown,
			sys::PRISM_ERROR_INVALID_AUDIO_FORMAT => Self::InvalidAudioFormat,
			sys::PRISM_ERROR_INTERNAL_BACKEND_LIMIT_EXCEEDED => Self::InternalBackendLimitExceeded,
			sys::PRISM_ERROR_BACKEND_ENTERED_UNDEFINED_STATE => Self::BackendEnteredUndefinedState,
			sys::PRISM_ERROR_LIBRARY_LOAD_FAILED => Self::LibraryLoadFailed,
			sys::PRISM_ERROR_LIBRARY_INVALID => Self::LibraryInvalid,
			sys::PRISM_ERROR_INCOMPATIBLE_ABI => Self::IncompatibleAbi,
			other => Self::Unrecognized(other),
		})
	}

	/// The status code a custom backend reports to prism for this error.
	///
	/// Errors raised by this crate map to the nearest prism code.
	pub(crate) const fn to_code(self) -> sys::PrismError {
		match self {
			Self::NotInitialized | Self::JniNotInitialized => sys::PRISM_ERROR_NOT_INITIALIZED,
			Self::InvalidParam | Self::InteriorNul | Self::InvalidArgument(_) => sys::PRISM_ERROR_INVALID_PARAM,
			Self::NotImplemented => sys::PRISM_ERROR_NOT_IMPLEMENTED,
			Self::NoVoices => sys::PRISM_ERROR_NO_VOICES,
			Self::VoiceNotFound => sys::PRISM_ERROR_VOICE_NOT_FOUND,
			Self::SpeakFailure => sys::PRISM_ERROR_SPEAK_FAILURE,
			Self::MemoryFailure => sys::PRISM_ERROR_MEMORY_FAILURE,
			Self::RangeOutOfBounds => sys::PRISM_ERROR_RANGE_OUT_OF_BOUNDS,
			Self::Internal => sys::PRISM_ERROR_INTERNAL,
			Self::NotSpeaking => sys::PRISM_ERROR_NOT_SPEAKING,
			Self::NotPaused => sys::PRISM_ERROR_NOT_PAUSED,
			Self::AlreadyPaused => sys::PRISM_ERROR_ALREADY_PAUSED,
			Self::InvalidUtf8 => sys::PRISM_ERROR_INVALID_UTF8,
			Self::InvalidOperation | Self::Reentrant => sys::PRISM_ERROR_INVALID_OPERATION,
			Self::AlreadyInitialized => sys::PRISM_ERROR_ALREADY_INITIALIZED,
			Self::BackendNotAvailable | Self::BackendNotFound => sys::PRISM_ERROR_BACKEND_NOT_AVAILABLE,
			Self::Unknown => sys::PRISM_ERROR_UNKNOWN,
			Self::InvalidAudioFormat => sys::PRISM_ERROR_INVALID_AUDIO_FORMAT,
			Self::InternalBackendLimitExceeded => sys::PRISM_ERROR_INTERNAL_BACKEND_LIMIT_EXCEEDED,
			Self::BackendEnteredUndefinedState => sys::PRISM_ERROR_BACKEND_ENTERED_UNDEFINED_STATE,
			Self::LibraryLoadFailed => sys::PRISM_ERROR_LIBRARY_LOAD_FAILED,
			Self::LibraryInvalid => sys::PRISM_ERROR_LIBRARY_INVALID,
			Self::IncompatibleAbi => sys::PRISM_ERROR_INCOMPATIBLE_ABI,
			// prism replaces anything outside its own range with PRISM_ERROR_UNKNOWN, and passes the rest through.
			Self::Unrecognized(code) => code,
		}
	}
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let message = match self {
			Self::NotInitialized => "the backend is not initialized",
			Self::InvalidParam => "invalid parameter",
			Self::NotImplemented => "the backend does not implement this operation",
			Self::NoVoices => "the backend has no voices",
			Self::VoiceNotFound => "no voice has that index",
			Self::SpeakFailure => "speech failed",
			Self::MemoryFailure => "memory allocation failed",
			Self::RangeOutOfBounds => "value out of range",
			Self::Internal => "internal error",
			Self::NotSpeaking => "nothing is being spoken",
			Self::NotPaused => "speech is not paused",
			Self::AlreadyPaused => "speech is already paused",
			Self::InvalidUtf8 => "text is not valid UTF-8",
			Self::InvalidOperation => "operation not valid in the current state",
			Self::AlreadyInitialized => "the backend is already initialized",
			Self::BackendNotAvailable => "backend not available",
			Self::Unknown => "unspecified error",
			Self::InvalidAudioFormat => "the backend produced audio in an invalid format",
			Self::InternalBackendLimitExceeded => "the backend supports no more instances",
			Self::BackendEnteredUndefinedState => "the backend entered an undefined state and should be recreated",
			Self::LibraryLoadFailed => "the plugin library could not be loaded",
			Self::LibraryInvalid => "the library is not a prism plugin",
			Self::IncompatibleAbi => "the plugin is incompatible with this prism",
			Self::Unrecognized(code) => return write!(f, "unrecognized prism error code {code}"),
			Self::InteriorNul => "string contains a NUL byte",
			Self::BackendNotFound => "no such backend in the registry",
			Self::Reentrant => "the call would re-enter a backend already in use on this thread",
			Self::InvalidArgument(what) => return write!(f, "invalid argument: {what}"),
			Self::JniNotInitialized => "prism's Java half has not been loaded",
		};
		f.write_str(message)
	}
}

impl StdError for Error {}
