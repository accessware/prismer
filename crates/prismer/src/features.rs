use core::{fmt, ops};

use prism_sys as sys;

#[cfg(doc)]
use crate::{Backend, CustomBackend, Prism};

/// A set of capabilities and properties a backend reports.
///
/// Query a backend's with [`Backend::features`] or check one with [`Backend::supports`], and declare a custom
/// backend's with [`CustomBackend::FEATURES`]. Combine flags with `|`, intersect them with `&`, and remove them with
/// `-`.
///
/// prism may report bits this crate does not name. They are kept, so [`bits`](Self::bits) and the set operations see
/// them, and [`Debug`] prints them in hexadecimal.
///
/// ```
/// use prismer::Features;
///
/// let wanted = Features::SPEAK | Features::STOP;
/// assert!(wanted.contains(Features::SPEAK));
/// assert!(!wanted.contains(Features::SPEAK | Features::BRAILLE));
/// assert_eq!(wanted - Features::STOP, Features::SPEAK);
/// assert_eq!(format!("{wanted:?}"), "Features(SPEAK | STOP)");
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Features(u64);

macro_rules! features {
	($($(#[$doc:meta])* $name:ident = $raw:ident;)*) => {
		impl Features {
			$($(#[$doc])* pub const $name: Self = Self(sys::$raw);)*

			/// Every flag this crate names, with its name, for [`Debug`].
			const NAMED: &[(&str, Self)] = &[$((stringify!($name), Self::$name)),*];
		}
	};
}

features! {
	/// The engine or screen reader behind the backend is available right now.
	///
	/// This is advisory: initialization can still fail, and availability can change at any moment. prism calls this
	/// "supported at runtime".
	AVAILABLE = PRISM_BACKEND_IS_SUPPORTED_AT_RUNTIME;
	/// [`Backend::speak`] and [`Backend::speak_interrupting`] are implemented.
	SPEAK = PRISM_BACKEND_SUPPORTS_SPEAK;
	/// [`Backend::speak_to_memory`] and [`Backend::synthesize`] are implemented.
	SPEAK_TO_MEMORY = PRISM_BACKEND_SUPPORTS_SPEAK_TO_MEMORY;
	/// [`Backend::braille`] is implemented.
	BRAILLE = PRISM_BACKEND_SUPPORTS_BRAILLE;
	/// [`Backend::output`] and [`Backend::output_interrupting`] are implemented.
	OUTPUT = PRISM_BACKEND_SUPPORTS_OUTPUT;
	/// [`Backend::is_speaking`] is implemented.
	IS_SPEAKING = PRISM_BACKEND_SUPPORTS_IS_SPEAKING;
	/// [`Backend::stop`] is implemented.
	STOP = PRISM_BACKEND_SUPPORTS_STOP;
	/// [`Backend::pause`] is implemented.
	PAUSE = PRISM_BACKEND_SUPPORTS_PAUSE;
	/// [`Backend::resume`] is implemented.
	RESUME = PRISM_BACKEND_SUPPORTS_RESUME;
	/// [`Backend::set_volume`] is implemented.
	SET_VOLUME = PRISM_BACKEND_SUPPORTS_SET_VOLUME;
	/// [`Backend::volume`] is implemented.
	GET_VOLUME = PRISM_BACKEND_SUPPORTS_GET_VOLUME;
	/// [`Backend::set_rate`] is implemented.
	SET_RATE = PRISM_BACKEND_SUPPORTS_SET_RATE;
	/// [`Backend::rate`] is implemented.
	GET_RATE = PRISM_BACKEND_SUPPORTS_GET_RATE;
	/// [`Backend::set_pitch`] is implemented.
	SET_PITCH = PRISM_BACKEND_SUPPORTS_SET_PITCH;
	/// [`Backend::pitch`] is implemented.
	GET_PITCH = PRISM_BACKEND_SUPPORTS_GET_PITCH;
	/// [`Backend::refresh_voices`] is implemented.
	REFRESH_VOICES = PRISM_BACKEND_SUPPORTS_REFRESH_VOICES;
	/// [`Backend::voice_count`] is implemented.
	COUNT_VOICES = PRISM_BACKEND_SUPPORTS_COUNT_VOICES;
	/// [`Backend::voice_name`] is implemented.
	GET_VOICE_NAME = PRISM_BACKEND_SUPPORTS_GET_VOICE_NAME;
	/// [`Backend::voice_language`] is implemented.
	GET_VOICE_LANGUAGE = PRISM_BACKEND_SUPPORTS_GET_VOICE_LANGUAGE;
	/// [`Backend::voice`] is implemented.
	GET_VOICE = PRISM_BACKEND_SUPPORTS_GET_VOICE;
	/// [`Backend::set_voice`] is implemented.
	SET_VOICE = PRISM_BACKEND_SUPPORTS_SET_VOICE;
	/// [`Backend::channels`] is implemented.
	GET_CHANNELS = PRISM_BACKEND_SUPPORTS_GET_CHANNELS;
	/// [`Backend::sample_rate`] is implemented.
	GET_SAMPLE_RATE = PRISM_BACKEND_SUPPORTS_GET_SAMPLE_RATE;
	/// [`Backend::bit_depth`] is implemented.
	GET_BIT_DEPTH = PRISM_BACKEND_SUPPORTS_GET_BIT_DEPTH;
	/// The backend trims leading and trailing silence from the speech it plays.
	TRIMS_SILENCE_ON_SPEAK = PRISM_BACKEND_PERFORMS_SILENCE_TRIMMING_ON_SPEAK;
	/// The backend trims leading and trailing silence from the audio it synthesizes to memory.
	TRIMS_SILENCE_ON_SPEAK_TO_MEMORY = PRISM_BACKEND_PERFORMS_SILENCE_TRIMMING_ON_SPEAK_TO_MEMORY;
	/// The backend presents text through a screen reader. Never set together with [`SPEECH_ENGINE`](Self::SPEECH_ENGINE).
	SCREEN_READER = PRISM_BACKEND_IS_SCREEN_READER;
	/// The backend synthesizes speech itself, without a screen reader.
	SPEECH_ENGINE = PRISM_BACKEND_IS_SPEECH_ENGINE;
	/// [`Prism::create_best`] and [`Prism::acquire_best`] never choose the backend; it is used only when asked for by
	/// identifier.
	EXPLICIT_SELECTION_ONLY = PRISM_BACKEND_REQUIRES_EXPLICIT_SELECTION;
}

impl Features {
	/// The flags naming an operation, each of which a custom backend implements exactly when it declares it.
	pub(crate) const OPERATIONS: Self = Self(
		Self::SPEAK.0
			| Self::SPEAK_TO_MEMORY.0
			| Self::BRAILLE.0
			| Self::OUTPUT.0
			| Self::IS_SPEAKING.0
			| Self::STOP.0
			| Self::PAUSE.0
			| Self::RESUME.0
			| Self::SET_VOLUME.0
			| Self::GET_VOLUME.0
			| Self::SET_RATE.0
			| Self::GET_RATE.0
			| Self::SET_PITCH.0
			| Self::GET_PITCH.0
			| Self::REFRESH_VOICES.0
			| Self::COUNT_VOICES.0
			| Self::GET_VOICE_NAME.0
			| Self::GET_VOICE_LANGUAGE.0
			| Self::GET_VOICE.0
			| Self::SET_VOICE.0
			| Self::GET_CHANNELS.0
			| Self::GET_SAMPLE_RATE.0
			| Self::GET_BIT_DEPTH.0,
	);

	/// The empty set.
	#[must_use]
	pub const fn empty() -> Self {
		Self(0)
	}

	/// Makes a set from prism's raw feature bits, keeping any this crate does not name.
	#[must_use]
	pub const fn from_bits(bits: u64) -> Self {
		Self(bits)
	}

	/// Returns prism's raw feature bits.
	#[must_use]
	pub const fn bits(self) -> u64 {
		self.0
	}

	/// Returns `true` if the set is empty.
	#[must_use]
	pub const fn is_empty(self) -> bool {
		self.0 == 0
	}

	/// Returns `true` if every flag in `other` is in `self`.
	#[must_use]
	pub const fn contains(self, other: Self) -> bool {
		self.0 & other.0 == other.0
	}

	/// Returns `true` if any flag in `other` is in `self`.
	#[must_use]
	pub const fn intersects(self, other: Self) -> bool {
		self.0 & other.0 != 0
	}

	/// Returns the flags in either set.
	#[must_use]
	pub const fn union(self, other: Self) -> Self {
		Self(self.0 | other.0)
	}

	/// Returns the flags in both sets.
	#[must_use]
	pub const fn intersection(self, other: Self) -> Self {
		Self(self.0 & other.0)
	}

	/// Returns the flags in `self` but not in `other`.
	#[must_use]
	pub const fn difference(self, other: Self) -> Self {
		Self(self.0 & !other.0)
	}
}

impl ops::BitOr for Features {
	type Output = Self;
	fn bitor(self, rhs: Self) -> Self {
		self.union(rhs)
	}
}

impl ops::BitOrAssign for Features {
	fn bitor_assign(&mut self, rhs: Self) {
		*self = self.union(rhs);
	}
}

impl ops::BitAnd for Features {
	type Output = Self;
	fn bitand(self, rhs: Self) -> Self {
		self.intersection(rhs)
	}
}

impl ops::BitAndAssign for Features {
	fn bitand_assign(&mut self, rhs: Self) {
		*self = self.intersection(rhs);
	}
}

impl ops::Sub for Features {
	type Output = Self;
	fn sub(self, rhs: Self) -> Self {
		self.difference(rhs)
	}
}

impl ops::SubAssign for Features {
	fn sub_assign(&mut self, rhs: Self) {
		*self = self.difference(rhs);
	}
}

impl FromIterator<Self> for Features {
	fn from_iter<I: IntoIterator<Item = Self>>(iter: I) -> Self {
		iter.into_iter().fold(Self::empty(), Self::union)
	}
}

impl fmt::Debug for Features {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("Features(")?;
		let mut rest = *self;
		let mut first = true;
		for &(name, flag) in Self::NAMED {
			if rest.contains(flag) {
				if !first {
					f.write_str(" | ")?;
				}
				f.write_str(name)?;
				rest -= flag;
				first = false;
			}
		}
		if !rest.is_empty() {
			if !first {
				f.write_str(" | ")?;
			}
			write!(f, "{:#x}", rest.0)?;
		} else if first {
			f.write_str("empty")?;
		}
		f.write_str(")")
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unknown_bits_survive() {
		let features = Features::from_bits(1 << 40 | sys::PRISM_BACKEND_SUPPORTS_SPEAK);
		assert!(features.contains(Features::SPEAK));
		assert_eq!(features.bits(), 1 << 40 | sys::PRISM_BACKEND_SUPPORTS_SPEAK);
		assert_eq!(format!("{features:?}"), "Features(SPEAK | 0x10000000000)");
	}

	#[test]
	fn debug_of_empty() {
		assert_eq!(format!("{:?}", Features::empty()), "Features(empty)");
	}

	#[test]
	fn operations_cover_exactly_the_vtable_operations() {
		assert!(!Features::OPERATIONS.intersects(
			Features::AVAILABLE
				| Features::SCREEN_READER
				| Features::SPEECH_ENGINE
				| Features::EXPLICIT_SELECTION_ONLY
				| Features::TRIMS_SILENCE_ON_SPEAK
				| Features::TRIMS_SILENCE_ON_SPEAK_TO_MEMORY
		));
		assert_eq!(Features::OPERATIONS.bits().count_ones(), 23);
	}

	#[test]
	fn collects() {
		let features: Features = [Features::SPEAK, Features::STOP].into_iter().collect();
		assert_eq!(features, Features::SPEAK | Features::STOP);
	}
}
