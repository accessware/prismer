use core::fmt;

use prism_sys as sys;

#[cfg(doc)]
use crate::{Prism, RegistryBuilder};

/// Identifies a backend in a registry.
///
/// The associated constants name prism's own backends; whether each is present depends on the platform and on how
/// prism was built. Custom and plugin backends get their identifier from [`RegistryBuilder::add_backend`] or a lookup
/// such as [`Prism::find_backend`]. An identifier is the 64-bit FNV-1a hash of a key, so it is the same in every process
/// and every prism build.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BackendId(u64);

impl BackendId {
	/// Microsoft Speech API (Windows).
	pub const SAPI: Self = Self(sys::PRISM_BACKEND_SAPI);
	/// `AVSpeechSynthesizer` (Apple platforms).
	pub const AV_SPEECH: Self = Self(sys::PRISM_BACKEND_AV_SPEECH);
	/// `VoiceOver` (Apple platforms).
	pub const VOICE_OVER: Self = Self(sys::PRISM_BACKEND_VOICE_OVER);
	/// Speech Dispatcher (Linux and the BSDs).
	pub const SPEECH_DISPATCHER: Self = Self(sys::PRISM_BACKEND_SPEECH_DISPATCHER);
	/// NVDA (Windows).
	pub const NVDA: Self = Self(sys::PRISM_BACKEND_NVDA);
	/// JAWS (Windows).
	pub const JAWS: Self = Self(sys::PRISM_BACKEND_JAWS);
	/// Windows `OneCore` speech (Windows 10 and later).
	pub const ONE_CORE: Self = Self(sys::PRISM_BACKEND_ONE_CORE);
	/// Orca (Linux and the BSDs).
	pub const ORCA: Self = Self(sys::PRISM_BACKEND_ORCA);
	/// The running Android screen reader, such as `TalkBack`.
	pub const ANDROID_SCREEN_READER: Self = Self(sys::PRISM_BACKEND_ANDROID_SCREEN_READER);
	/// Android text to speech.
	pub const ANDROID_TTS: Self = Self(sys::PRISM_BACKEND_ANDROID_TTS);
	/// The Web Speech API (WebAssembly).
	pub const WEB_SPEECH: Self = Self(sys::PRISM_BACKEND_WEB_SPEECH);
	/// UI Automation notifications (Windows).
	pub const UIA: Self = Self(sys::PRISM_BACKEND_UIA);
	/// Zhengdu Screen Reader (Windows).
	pub const ZDSR: Self = Self(sys::PRISM_BACKEND_ZDSR);
	/// `ZoomText` (Windows).
	pub const ZOOM_TEXT: Self = Self(sys::PRISM_BACKEND_ZOOM_TEXT);
	/// `BoyPCReader` (Windows).
	pub const BOY_PC_READER: Self = Self(sys::PRISM_BACKEND_BOY_PC_READER);
	/// PC-Talker (Windows).
	pub const PC_TALKER: Self = Self(sys::PRISM_BACKEND_PC_TALKER);
	/// Sense Reader (Windows).
	pub const SENSE_READER: Self = Self(sys::PRISM_BACKEND_SENSE_READER);
	/// System Access (Windows), only in prism builds that enable it.
	pub const SYSTEM_ACCESS: Self = Self(sys::PRISM_BACKEND_SYSTEM_ACCESS);
	/// Window-Eyes (Windows), only in prism builds that enable it.
	pub const WINDOW_EYES: Self = Self(sys::PRISM_BACKEND_WINDOW_EYES);
	/// Spiel (Linux and the BSDs).
	pub const SPIEL: Self = Self(sys::PRISM_BACKEND_SPIEL);
	/// Microsoft GDK speech synthesis (Windows, Xbox), only in prism builds made with the GDK.
	pub const GDK_SPEECH: Self = Self(sys::PRISM_BACKEND_GDK_SPEECH);
	/// Puts text on the system clipboard instead of presenting it. Only used when asked for by identifier.
	pub const CLIPBOARD: Self = Self(sys::PRISM_BACKEND_CLIPBOARD);
	/// Produces no output and succeeds at everything, for testing. Only used when asked for by identifier.
	pub const NO_SPEECH: Self = Self(sys::PRISM_BACKEND_NO_SPEECH);

	/// Makes an identifier from its raw value, or returns `None` for zero, which prism reserves to mean "no backend".
	#[must_use]
	pub const fn from_raw(raw: u64) -> Option<Self> {
		if raw == sys::PRISM_BACKEND_INVALID { None } else { Some(Self(raw)) }
	}

	/// Returns the raw value.
	#[must_use]
	pub const fn as_raw(self) -> u64 {
		self.0
	}
}

impl fmt::Debug for BackendId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "BackendId({:#018x})", self.0)
	}
}

impl fmt::Display for BackendId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{:#018x}", self.0)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn zero_is_not_an_identifier() {
		assert_eq!(BackendId::from_raw(0), None);
		assert_eq!(BackendId::from_raw(sys::PRISM_BACKEND_SAPI), Some(BackendId::SAPI));
		assert_eq!(BackendId::SAPI.as_raw(), sys::PRISM_BACKEND_SAPI);
	}

	#[test]
	fn formats_as_hex() {
		assert_eq!(BackendId::SAPI.to_string(), "0x1d6df72422ceee66");
		assert_eq!(format!("{:?}", BackendId::SAPI), "BackendId(0x1d6df72422ceee66)");
	}
}
