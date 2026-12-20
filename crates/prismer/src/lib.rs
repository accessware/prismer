//! Speech, braille and screen reader output for Rust, through [prism](https://github.com/ethindp/prism).
//!
//! prism speaks through whatever the platform offers: the running screen reader, such as NVDA, JAWS, `VoiceOver`,
//! Orca or `TalkBack`, or a speech engine, such as SAPI, `OneCore`, `AVSpeech` or Speech Dispatcher. A context picks the
//! best one available:
//!
//! ```no_run
//! let prism = prismer::Prism::new()?;
//! let backend = prism.create_best()?;
//! backend.speak("Hello from Rust!")?;
//! # Ok::<(), prismer::Error>(())
//! ```
//!
//! # Concepts
//!
//! - A [`Prism`] context finds and creates backends from a [`Registry`], by default the global one of prism's own.
//! - A [`Backend`] is a ready-to-use instance of one backend. Get one with [`Prism::create_best`], or by identifier
//!   with [`Prism::create`]. Not every backend implements every operation: see [`Backend::features`].
//! - [`Prism::acquire`] and [`Prism::acquire_best`] return handles to an instance shared across the program instead
//!   of a private one.
//! - [`RegistryBuilder`] makes a registry with backends of your own, written in Rust with [`CustomBackend`], or
//!   loaded from plugin libraries.
//! - [`PrismBuilder::on_availability`] reports backends becoming available or unavailable, for example a screen reader
//!   starting.
//! - [`log`] receives prism's diagnostics.
//!
//! # Threads
//!
//! [`Prism`] and [`Registry`] are [`Send`] and [`Sync`]. [`Backend`] is [`Send`] but not [`Sync`]: one thread uses it
//! at a time, and calls through handles to a shared instance take turns. Some platforms restrict backends further,
//! such as to the main thread; see [`Backend`].
//!
//! # Platforms
//!
//! On Android, prism's Java half must be loaded before a context can be made: see
//! [`android::assume_loaded_by_java`].
//!
//! # Raw access
//!
//! [`sys`] re-exports the raw bindings, and [`Backend::as_raw`], [`Backend::into_raw`], [`Backend::from_raw`] and
//! [`Prism::as_raw`] convert to and from them.

mod backend;
mod context;
mod custom_backend;
mod error;
mod features;
mod ffi;
mod id;
pub mod log;
mod registry;
mod sync;
mod vtable;

pub use prism_sys as sys;

pub use crate::{
	backend::{AudioBuffer, AudioChunk, Backend, UninitializedBackend, Voice},
	context::{AvailabilityEvent, BackendInfo, Prism, PrismBuilder},
	custom_backend::{AudioSink, CustomBackend},
	error::{Error, Result},
	features::Features,
	id::BackendId,
	registry::{Registry, RegistryBuilder},
};

/// prism's version, as [`version`] returns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct Version {
	/// The major version.
	pub major: u8,
	/// The minor version.
	pub minor: u8,
	/// The patch version.
	pub patch: u8,
}

impl core::fmt::Display for Version {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
	}
}

/// Returns the version of the prism library in use.
#[must_use]
pub fn version() -> Version {
	let [_, major, minor, patch] = sys::prism_version().to_be_bytes();
	Version { major, minor, patch }
}

/// Returns the version of the prism library in use as text, which may carry more than [`version`], such as a
/// pre-release tag.
#[must_use]
pub fn version_string() -> &'static str {
	// SAFETY: prism returns a pointer to a NUL-terminated string literal, valid and unchanged for the whole program.
	match unsafe { ffi::text(sys::prism_version_string()) } {
		std::borrow::Cow::Borrowed(text) => text,
		std::borrow::Cow::Owned(_) => "",
	}
}

/// Returns `true` if prism can pause availability polling while the system sleeps on this platform, which
/// [`PrismBuilder::auto_power_manage`] enables.
#[must_use]
pub fn auto_power_management_supported() -> bool {
	sys::prism_availability_auto_power_supported()
}

/// Android support.
pub mod android {
	use core::sync::atomic::{AtomicBool, Ordering};

	use crate::error::{Error, Result};

	static LOADED: AtomicBool = AtomicBool::new(false);

	/// Declares that prism's Java half is loaded, which lets contexts be made on Android. Does nothing elsewhere.
	///
	/// prism's Android backends call into Java through the JVM that prism's `JNI_OnLoad` records when Java loads its
	/// library. Without that, any use of them dereferences a null pointer, so until this is called,
	/// [`PrismBuilder::build`](crate::PrismBuilder::build) fails with [`Error::JniNotInitialized`]
	/// on Android.
	///
	/// # Safety
	///
	/// On Android, prism's shared library, `libprism.so`, must have been loaded into this process by Java, with
	/// `System.loadLibrary("prism")`, from an app that includes prism's Java classes, before any context is used. On
	/// other platforms there is no requirement.
	///
	/// ```java
	/// static {
	///     System.loadLibrary("prism");
	///     System.loadLibrary("your_rust_library");
	/// }
	/// ```
	pub unsafe fn assume_loaded_by_java() {
		LOADED.store(true, Ordering::Release);
	}

	/// Checks that contexts may be made.
	pub(crate) fn check() -> Result<()> {
		if cfg!(target_os = "android") && !LOADED.load(Ordering::Acquire) {
			Err(Error::JniNotInitialized)
		} else {
			Ok(())
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	#[cfg_attr(miri, ignore = "calls into prism, which Miri cannot run")]
	fn version_matches_the_string() {
		let version = version();
		assert!(version_string().starts_with(&version.to_string()), "{} vs {version}", version_string());
	}
}
