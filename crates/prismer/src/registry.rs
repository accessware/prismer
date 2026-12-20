use core::{ffi::c_int, fmt, ptr::NonNull};
use std::{
	ffi::c_void,
	path::Path,
	sync::atomic::{AtomicU64, Ordering},
};

use prism_sys as sys;

use crate::{
	BackendId, CustomBackend,
	error::{Error, Result},
	ffi::to_c_string,
	vtable,
};
#[cfg(doc)]
use crate::{Prism, PrismBuilder};

/// Hands out a distinct serial to every registry built, so the guards of shared instances are per registry. Zero is
/// the global registry.
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

/// A set of backends a context can use, with prism's own plus any added with a [`RegistryBuilder`].
///
/// Use one with [`PrismBuilder::registry`]. A registry is immutable, and cheap to clone: clones share it. It stays
/// alive while any clone, context or backend still needs it.
///
/// Contexts built without one use prism's global registry, which holds prism's own backends.
pub struct Registry {
	// Invariant: a live registry this value holds one reference to, released by Drop.
	raw: NonNull<sys::PrismRegistry>,
	serial: u64,
}

// SAFETY: a frozen registry is immutable and its reference count is atomic, so prism permits retaining, releasing and
// reading it from any thread at once. Releasing the last reference runs the factories' userdata_free on the releasing
// thread, which add_backend permits by requiring the factory to be Send.
unsafe impl Send for Registry {}
// SAFETY: as for Send. No method mutates the registry.
unsafe impl Sync for Registry {}

impl Registry {
	pub(crate) const fn as_ptr(&self) -> *mut sys::PrismRegistry {
		self.raw.as_ptr()
	}

	/// Identifies this registry among those built in the process.
	pub(crate) const fn serial(&self) -> u64 {
		self.serial
	}
}

impl Clone for Registry {
	fn clone(&self) -> Self {
		// SAFETY: `raw` is live, and retaining adds a reference to it, which the clone's Drop releases. It returns the
		// same pointer.
		let _ = unsafe { sys::prism_registry_retain(self.as_ptr()) };
		Self { raw: self.raw, serial: self.serial }
	}
}

impl fmt::Debug for Registry {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Registry").field("serial", &self.serial).finish_non_exhaustive()
	}
}

impl Drop for Registry {
	fn drop(&mut self) {
		// SAFETY: releases the one reference this value holds, exactly once.
		unsafe { sys::prism_registry_release(self.as_ptr()) };
	}
}

/// Builds a [`Registry`] with custom and plugin backends added to prism's own.
///
/// ```
/// use prismer::{CustomBackend, Features, Prism, RegistryBuilder};
///
/// struct Silent;
///
/// impl CustomBackend for Silent {
///     const FEATURES: Features = Features::SPEAK.union(Features::SPEECH_ENGINE);
///
///     fn speak(&mut self, _text: &str, _interrupt: bool) -> prismer::Result<()> {
///         Ok(())
///     }
/// }
///
/// let mut builder = RegistryBuilder::new()?;
/// let id = builder.add_backend("Silent", 0, || Some(Silent))?;
/// let registry = builder.build()?;
/// let prism = Prism::builder().registry(&registry).build()?;
/// prism.create(id)?.speak("Nobody hears this")?;
/// # Ok::<(), prismer::Error>(())
/// ```
pub struct RegistryBuilder {
	// Invariant: a live, unfrozen builder this value owns, freed by Drop.
	raw: NonNull<sys::PrismRegistryBuilder>,
}

// SAFETY: a builder is a plain object prism does not tie to a thread. It is not thread safe, which `&mut self` on every
// method that touches it handles, and it holds only factories, which are Send.
unsafe impl Send for RegistryBuilder {}
// SAFETY: no &self method touches the builder.
unsafe impl Sync for RegistryBuilder {}

impl RegistryBuilder {
	/// Starts a builder holding prism's own backends.
	///
	/// # Errors
	///
	/// [`Error::MemoryFailure`] if allocation fails.
	pub fn new() -> Result<Self> {
		let raw = sys::prism_registry_builder_new();
		NonNull::new(raw).map(|raw| Self { raw }).ok_or(Error::MemoryFailure)
	}

	/// Adds a backend implemented in Rust, and returns its identifier, which is derived from `name`.
	///
	/// `factory` makes one backend value for each instance prism makes, and returns `None` to fail that instance's
	/// creation. It may be called from any thread, including several at once, so it must be [`Sync`]; it is dropped
	/// once the registry and every instance made from it are gone.
	///
	/// A higher `priority` makes [`Prism::create_best`] and [`Prism::acquire_best`] try the backend sooner. prism's own
	/// range from 0 to about 100.
	///
	/// # Errors
	///
	/// [`Error::InteriorNul`] if `name` contains a NUL byte, [`Error::InvalidArgument`] if `priority` is above
	/// [`i32::MAX`] or [`CustomBackend::FEATURES`] is not a valid declaration, [`Error::InvalidParam`] if `name` is
	/// empty, [`Error::InvalidOperation`] if `name` or the identifier derived from it is already taken, or another
	/// error from prism. `factory` is dropped on failure.
	pub fn add_backend<B, F>(&mut self, name: &str, priority: u32, factory: F) -> Result<BackendId>
	where
		B: CustomBackend,
		F: Fn() -> Option<B> + Send + Sync + 'static,
	{
		let features = vtable::declared_features::<B>()?;
		let name = to_c_string(name)?;
		let priority = c_int::try_from(priority).map_err(|_| Error::InvalidArgument("priority is above i32::MAX"))?;
		let table = vtable::vtable_for::<B, F>(features);
		let userdata = Box::into_raw(Box::new(factory)).cast::<c_void>();
		let mut id = sys::PRISM_BACKEND_INVALID;
		// SAFETY: `raw` is a live, unfrozen builder used exclusively through &mut self. prism copies `name` and the
		// vtable. It takes ownership of `userdata`, the boxed factory, on every path, and frees it with
		// free_factory::<F>, which matches. The vtable's functions are sound for any instance create::<B, F> made and
		// on any thread, as prism requires, and the declared features match the functions present by construction.
		let code = unsafe {
			sys::prism_registry_builder_add_backend(
				self.raw.as_ptr(),
				name.as_ptr(),
				priority,
				features.bits(),
				&raw const table,
				userdata,
				Some(vtable::free_factory::<F>),
				&raw mut id,
			)
		};
		Error::check(code)?;
		BackendId::from_raw(id).ok_or(Error::Internal)
	}

	/// Loads a prism plugin library and adds every backend it supplies, returning how many it added.
	///
	/// `priority` replaces the priority each backend declares, if given. Either every backend is added or, on failure,
	/// none is.
	///
	/// prism keeps the library loaded while any backend from it is in use.
	///
	/// # Safety
	///
	/// Loading a library runs its initialization code, and using its backends runs its code, none of which Rust can
	/// check. The caller must ensure that the library:
	///
	/// - is a prism plugin, exporting prism's plugin entry point with the signature and behavior prism's plugin
	///   chapter specifies, and supplying descriptors and vtables that are valid as that chapter requires;
	/// - meets every requirement prism places on a custom backend's vtable functions, including being sound when
	///   called from any thread, never calling a `speak_to_memory` callback after that call returns, and returning
	///   voice strings that stay valid as prism requires;
	/// - and does nothing unsound when loaded, used or unloaded, such as in its static initializers or destructors.
	///
	/// # Errors
	///
	/// [`Error::InvalidArgument`] if `path` is not valid Unicode or `priority` is above [`i32::MAX`],
	/// [`Error::InteriorNul`] if `path` contains a NUL byte, [`Error::LibraryLoadFailed`] if the library cannot be
	/// opened, [`Error::LibraryInvalid`] if it is not a prism plugin, [`Error::IncompatibleAbi`] if it declines this
	/// prism or supplies no backends, or another error if adding a backend fails.
	pub unsafe fn add_library(&mut self, path: impl AsRef<Path>, priority: Option<u32>) -> Result<usize> {
		let path = path.as_ref().to_str().ok_or(Error::InvalidArgument("plugin path is not valid Unicode"))?;
		let path = to_c_string(path)?;
		let priority = match priority {
			Some(priority) => {
				c_int::try_from(priority).map_err(|_| Error::InvalidArgument("priority is above i32::MAX"))?
			}
			None => -1,
		};
		let mut added = 0;
		// SAFETY: `raw` is a live, unfrozen builder used exclusively through &mut self, `path` is a C string valid for
		// the call, and `added` is a local writable for a usize. The library itself is the caller's obligation.
		let code = unsafe {
			sys::prism_registry_builder_add_library(self.raw.as_ptr(), path.as_ptr(), priority, &raw mut added)
		};
		Error::check(code)?;
		Ok(added)
	}

	/// Finishes the registry.
	///
	/// # Errors
	///
	/// [`Error::MemoryFailure`] if allocation fails. The backends added are released.
	pub fn build(self) -> Result<Registry> {
		// SAFETY: `raw` is a live, unfrozen builder, which this consumes, so it is frozen at most once. Drop then frees
		// the spent builder, which prism requires either way.
		let raw = unsafe { sys::prism_registry_freeze(self.raw.as_ptr()) };
		let raw = NonNull::new(raw).ok_or(Error::MemoryFailure)?;
		Ok(Registry { raw, serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed) })
	}
}

impl fmt::Debug for RegistryBuilder {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("RegistryBuilder").finish_non_exhaustive()
	}
}

impl Drop for RegistryBuilder {
	fn drop(&mut self) {
		// SAFETY: `raw` is a live builder, frozen or not, freed exactly once here.
		unsafe { sys::prism_registry_builder_free(self.raw.as_ptr()) };
	}
}
