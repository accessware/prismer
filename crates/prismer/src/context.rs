use core::{cell::Cell, ffi::c_char, fmt, ptr::NonNull, time::Duration};
use std::{borrow::Cow, ffi::c_void, thread};

use prism_sys as sys;

use crate::{
	Backend, BackendId, Registry, UninitializedBackend, android,
	backend::handle_name,
	error::{Error, Result},
	ffi::{self, with_c_str},
	sync::{Reentered, in_custom_backend, in_custom_initialize, shared_slot},
};

/// A change reported to the hook given to [`PrismBuilder::on_availability`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AvailabilityEvent<'a> {
	/// The poll thread has recorded every backend's availability as its baseline, and reports changes from it from
	/// now on. Sent once, before any [`Changed`](Self::Changed).
	///
	/// The baseline itself is not reported. Anything decided from availability read before this event, such as which
	/// backend to use, may rest on a state that changed before the baseline was taken without being reported, so
	/// should be checked again now.
	Baseline,
	/// A backend became available or unavailable, and stayed that way for the debounce period.
	Changed {
		/// The backend's identifier.
		id: BackendId,
		/// The backend's name.
		name: &'a str,
		/// Whether it is available now.
		available: bool,
	},
}

/// The callback given to [`PrismBuilder::on_availability`].
type AvailabilityCallback = Box<dyn FnMut(AvailabilityEvent<'_>) + Send>;

/// The availability hook, owned by the context it was given to.
struct Hook {
	callback: AvailabilityCallback,
	/// Set once the callback panics, after which it is not called again.
	broken: bool,
}

thread_local! {
	/// The hook running on this thread, if any, so that dropping its context from inside it is detected.
	static RUNNING_HOOK: Cell<*const Hook> = const { Cell::new(core::ptr::null()) };
}

/// Calls the hook with an event.
///
/// # Safety
///
/// `userdata` must be the hook of a context whose poll thread is the calling thread.
unsafe fn run_hook(userdata: *mut c_void, event: AvailabilityEvent<'_>) {
	let hook = userdata.cast::<Hook>();
	// SAFETY: the caller guarantees this is the live hook of a context, and only that context's poll thread, which is
	// this thread, calls it. The context frees it only after shutting the poll thread down, which first waits for this
	// call to return, so this is the only reference for as long as it lives.
	let hook_ref = unsafe { &mut *hook };
	if hook_ref.broken {
		return;
	}
	let previous = RUNNING_HOOK.try_with(|running| running.replace(hook)).ok();
	let completed = ffi::catch(|| (hook_ref.callback)(event)).is_some();
	if let Some(previous) = previous {
		let _ = RUNNING_HOOK.try_with(|running| running.set(previous));
	}
	if !completed {
		hook_ref.broken = true;
	}
}

/// # Safety
///
/// Called by prism's poll thread with the userdata given to `prism_init`, and a name valid for the call.
unsafe extern "C" fn on_change(userdata: *mut c_void, id: sys::PrismBackendId, name: *const c_char, available: bool) {
	let Some(id) = BackendId::from_raw(id) else {
		return;
	};
	// SAFETY: prism passes the registry's name for the backend, valid for this call.
	let name = unsafe { ffi::text(name) };
	// SAFETY: prism passes the userdata given to prism_init, the hook, on the context's poll thread.
	unsafe { run_hook(userdata, AvailabilityEvent::Changed { id, name: &name, available }) };
}

/// # Safety
///
/// Called by prism's poll thread with the userdata given to `prism_init`.
unsafe extern "C" fn on_baseline(userdata: *mut c_void) {
	// SAFETY: prism passes the userdata given to prism_init, the hook, on the context's poll thread.
	unsafe { run_hook(userdata, AvailabilityEvent::Baseline) };
}

/// Configures a [`Prism`] context. Start one with [`Prism::builder`].
#[must_use = "a builder does nothing until it is built"]
pub struct PrismBuilder {
	registry: Option<Registry>,
	poll_interval: Option<Duration>,
	debounce_samples: Option<u32>,
	backoff_max: Option<Duration>,
	auto_power_manage: bool,
	hook: Option<AvailabilityCallback>,
}

/// Converts a duration to whole milliseconds for prism, saturating, and keeping nonzero durations nonzero, since prism
/// reads zero as "use the default".
fn millis(duration: Duration) -> u32 {
	if duration.is_zero() {
		return 0;
	}
	u32::try_from(duration.as_millis()).unwrap_or(u32::MAX).max(1)
}

impl PrismBuilder {
	/// Uses `registry` instead of the global one, which holds only prism's own backends.
	pub fn registry(mut self, registry: &Registry) -> Self {
		self.registry = Some(registry.clone());
		self
	}

	/// Watches for backends becoming available or unavailable, calling `hook` for each change.
	///
	/// This starts a poll thread, which samples every backend's availability on its own instances, and calls `hook`
	/// on that thread, one event at a time, first with [`AvailabilityEvent::Baseline`]. The thread stops when the
	/// context is dropped, which waits for a running call to `hook` to return: so `hook` must not wait for anything
	/// the thread dropping the context might hold. Dropping the context from inside `hook` is fine, though `hook`
	/// may still see the rest of that sweep's changes before the thread stops.
	///
	/// A panic in `hook` is reported by the panic hook, and stops further calls.
	///
	/// If prism cannot start the thread, it logs an error and the context works without it.
	pub fn on_availability<F>(mut self, hook: F) -> Self
	where
		F: FnMut(AvailabilityEvent<'_>) + Send + 'static,
	{
		self.hook = Some(Box::new(hook));
		self
	}

	/// Sets how often the poll thread samples availability while things are changing. The default is one second.
	/// Rounded to whole milliseconds; zero selects the default.
	pub const fn poll_interval(mut self, interval: Duration) -> Self {
		self.poll_interval = Some(interval);
		self
	}

	/// Sets the longest interval the poll thread backs off to while nothing changes. The default, or any value not
	/// above the poll interval, disables backoff.
	pub const fn max_poll_backoff(mut self, interval: Duration) -> Self {
		self.backoff_max = Some(interval);
		self
	}

	/// Sets how many consecutive samples must agree before a change is reported. The default is 2; 1 reports every
	/// change at once. Zero selects the default.
	pub const fn debounce_samples(mut self, samples: u32) -> Self {
		self.debounce_samples = Some(samples);
		self
	}

	/// Pauses polling while the system sleeps, where prism supports that; see [`auto_power_management_supported`].
	/// Off by default.
	///
	/// [`auto_power_management_supported`]: crate::auto_power_management_supported
	pub const fn auto_power_manage(mut self, enabled: bool) -> Self {
		self.auto_power_manage = enabled;
		self
	}

	/// Creates the context.
	///
	/// # Errors
	///
	/// [`Error::JniNotInitialized`] on Android until prism's Java half is loaded (see
	/// [`android::assume_loaded_by_java`]), or [`Error::Internal`] if prism fails to create the context.
	pub fn build(self) -> Result<Prism> {
		android::check()?;
		let mut cfg = sys::prism_config_init();
		if let Some(registry) = &self.registry {
			cfg.registry = registry.as_ptr();
		}
		cfg.availability_poll_interval_ms = self.poll_interval.map_or(0, millis);
		cfg.availability_backoff_max_ms = self.backoff_max.map_or(0, millis);
		cfg.availability_debounce_samples = self.debounce_samples.unwrap_or(0);
		cfg.availability_auto_power_manage = self.auto_power_manage;
		let hook = self.hook.map(|callback| NonNull::from(Box::leak(Box::new(Hook { callback, broken: false }))));
		if let Some(hook) = hook {
			cfg.availability_callback = Some(on_change);
			cfg.availability_baseline_callback = Some(on_baseline);
			cfg.availability_userdata = hook.as_ptr().cast();
		}
		// SAFETY: `cfg` is a valid configuration of the current version. Its registry, if any, is live for the call
		// (prism takes its own reference). The callbacks match prism's signatures, and are only called with the hook as
		// userdata, on the poll thread, until prism_shutdown returns: the hook is freed only after that, by Drop.
		let raw = unsafe { sys::prism_init(&raw mut cfg) };
		if let Some(raw) = NonNull::new(raw) {
			return Ok(Prism { raw, registry: self.registry.as_ref().map_or(0, Registry::serial), hook });
		}
		if let Some(hook) = hook {
			// SAFETY: prism_init failed, so prism never called or kept the hook, which is still only ours.
			drop(unsafe { Box::from_raw(hook.as_ptr()) });
		}
		Err(Error::Internal)
	}
}

impl fmt::Debug for PrismBuilder {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("PrismBuilder")
			.field("registry", &self.registry)
			.field("poll_interval", &self.poll_interval)
			.field("max_poll_backoff", &self.backoff_max)
			.field("debounce_samples", &self.debounce_samples)
			.field("auto_power_manage", &self.auto_power_manage)
			.field("on_availability", &self.hook.is_some())
			.finish()
	}
}

/// A prism context: the entry point for finding and creating backends.
///
/// ```no_run
/// let prism = prismer::Prism::new()?;
/// let backend = prism.create_best()?;
/// backend.speak("Hello from Rust!")?;
/// # Ok::<(), prismer::Error>(())
/// ```
///
/// A context is [`Send`] and [`Sync`]: share one between threads with a reference or an [`Arc`](std::sync::Arc).
/// Creating several is fine too, though each with an availability hook runs its own poll thread. Backends do not
/// borrow the context, and keep working after it is dropped.
pub struct Prism {
	// Invariant: a live context this value owns, shut down by Drop.
	raw: NonNull<sys::PrismContext>,
	/// The serial of the registry the context uses, which keys the guards of its shared instances.
	registry: u64,
	/// The availability hook, owned by this value, and freed by Drop after the poll thread that calls it has stopped.
	hook: Option<NonNull<Hook>>,
}

// SAFETY: prism's registry functions and poll pause and resume are thread safe, so a context may be used from any
// thread, and from several at once, which is all &self methods do. Only prism_shutdown must be exclusive, and Drop has
// &mut self. The hook is only touched by the poll thread and by Drop, and its callback is Send.
unsafe impl Send for Prism {}
// SAFETY: as for Send.
unsafe impl Sync for Prism {}

/// Information about a backend in a context's registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendInfo<'a> {
	id: BackendId,
	name: Cow<'a, str>,
	priority: u32,
}

impl BackendInfo<'_> {
	/// Returns the backend's identifier.
	#[must_use]
	pub const fn id(&self) -> BackendId {
		self.id
	}

	/// Returns the backend's name, such as `"SAPI"`.
	#[must_use]
	pub fn name(&self) -> &str {
		&self.name
	}

	/// Returns the backend's priority. [`Prism::create_best`] and [`Prism::acquire_best`] try backends from the
	/// highest priority down.
	#[must_use]
	pub const fn priority(&self) -> u32 {
		self.priority
	}
}

impl Prism {
	/// Creates a context using prism's own backends, with no availability polling.
	///
	/// # Errors
	///
	/// As for [`PrismBuilder::build`].
	pub fn new() -> Result<Self> {
		Self::builder().build()
	}

	/// Starts configuring a context.
	pub const fn builder() -> PrismBuilder {
		PrismBuilder {
			registry: None,
			poll_interval: None,
			debounce_samples: None,
			backoff_max: None,
			auto_power_manage: false,
			hook: None,
		}
	}

	const fn as_ptr(&self) -> *mut sys::PrismContext {
		self.raw.as_ptr()
	}

	/// Returns information about every backend in the registry, from the highest priority down.
	///
	/// Being listed does not make a backend available; check with [`create_uninitialized`](Self::create_uninitialized)
	/// and [`UninitializedBackend::features`], or just [`create`](Self::create) it.
	#[must_use]
	pub fn backends(&self) -> Vec<BackendInfo<'_>> {
		// SAFETY: a live context.
		let count = unsafe { sys::prism_registry_count(self.as_ptr()) };
		(0..count)
			.filter_map(|index| {
				// SAFETY: a live context, and an index below the count of its registry, which never changes.
				let id = unsafe { sys::prism_registry_id_at(self.as_ptr(), index) };
				self.backend(BackendId::from_raw(id)?)
			})
			.collect()
	}

	/// Returns information about the backend with this identifier, or `None` if the registry has none.
	#[must_use]
	pub fn backend(&self, id: BackendId) -> Option<BackendInfo<'_>> {
		// SAFETY: a live context. The name, if any, is the registry's, which this context keeps alive, and never
		// changes, so it is valid for as long as the borrow of self.
		let name = unsafe { sys::prism_registry_name(self.as_ptr(), id.as_raw()) };
		if name.is_null() {
			return None;
		}
		// SAFETY: as above.
		let name = unsafe { ffi::text(name) };
		// SAFETY: a live context.
		let priority = unsafe { sys::prism_registry_priority(self.as_ptr(), id.as_raw()) };
		Some(BackendInfo { id, name, priority: u32::try_from(priority).ok()? })
	}

	/// Returns the identifier of the backend named `name`, or `None` if the registry has none. Names are matched
	/// exactly.
	#[must_use]
	pub fn find_backend(&self, name: &str) -> Option<BackendId> {
		// SAFETY: a live context, and a C string valid for the call.
		let id = with_c_str(name, |name| unsafe { sys::prism_registry_id(self.as_ptr(), name.as_ptr()) }).ok()?;
		BackendId::from_raw(id)
	}

	/// Returns `true` if the registry has a backend with this identifier.
	#[must_use]
	pub fn has_backend(&self, id: BackendId) -> bool {
		// SAFETY: a live context.
		unsafe { sys::prism_registry_exists(self.as_ptr(), id.as_raw()) }
	}

	/// The error for a backend that could not be created.
	fn not_created(&self, id: BackendId) -> Error {
		if self.has_backend(id) { Error::BackendNotAvailable } else { Error::BackendNotFound }
	}

	/// Creates and initializes the backend with the highest priority that initializes successfully, leaving out
	/// those marked [`Features::EXPLICIT_SELECTION_ONLY`](crate::Features::EXPLICIT_SELECTION_ONLY).
	///
	/// This is how most applications should get a backend. The backend is private, as from [`create`](Self::create).
	///
	/// # Errors
	///
	/// [`Error::BackendNotAvailable`] if no backend initializes.
	pub fn create_best(&self) -> Result<Backend> {
		// SAFETY: a live context.
		let raw = unsafe { sys::prism_registry_create_best(self.as_ptr()) };
		let raw = NonNull::new(raw).ok_or(Error::BackendNotAvailable)?;
		// SAFETY: create_best returns a new handle the caller owns, to a new instance no other handle reaches, which
		// it has initialized.
		Ok(unsafe { Backend::from_private(raw) })
	}

	/// Creates and initializes a new instance of the backend with this identifier.
	///
	/// The backend is private: its settings, such as voice and rate, are its own, and it serializes calls only with
	/// itself.
	///
	/// # Errors
	///
	/// [`Error::BackendNotFound`] if the registry has no such backend, [`Error::BackendNotAvailable`] if it cannot be
	/// created, or the error initialization fails with, such as [`Error::BackendNotAvailable`] when its engine or
	/// screen reader is not running.
	pub fn create(&self, id: BackendId) -> Result<Backend> {
		self.create_uninitialized(id)?.initialize()
	}

	/// Creates a new instance of the backend with this identifier, without initializing it.
	///
	/// Use it to check the backend's [`features`](UninitializedBackend::features) before initializing it.
	///
	/// # Errors
	///
	/// [`Error::BackendNotFound`] if the registry has no such backend, or [`Error::BackendNotAvailable`] if it cannot
	/// be created.
	pub fn create_uninitialized(&self, id: BackendId) -> Result<UninitializedBackend> {
		// SAFETY: a live context.
		let raw = unsafe { sys::prism_registry_create(self.as_ptr(), id.as_raw()) };
		let raw = NonNull::new(raw).ok_or_else(|| self.not_created(id))?;
		// SAFETY: create returns a new handle the caller owns, to a new instance no other handle reaches.
		Ok(unsafe { UninitializedBackend::from_handle(raw) })
	}

	/// Returns a handle to the shared instance of the backend with this identifier, creating and initializing it if
	/// no handle to it is alive.
	///
	/// All handles to a shared instance, from every context using the same registry, see the same settings, and take
	/// turns: a call through one waits for a call through another to finish. Prefer [`create`](Self::create) unless
	/// that sharing is what you want, for example so that a voice chosen in one part of a program applies in all.
	///
	/// # Errors
	///
	/// As for [`create`](Self::create), and [`Error::Reentrant`] if this thread is inside a call on the shared
	/// instance, or inside a custom backend's [`initialize`](crate::CustomBackend::initialize).
	pub fn acquire(&self, id: BackendId) -> Result<Backend> {
		if in_custom_initialize() {
			return Err(Error::Reentrant);
		}
		// SAFETY: a live context.
		let raw = unsafe { sys::prism_registry_acquire(self.as_ptr(), id.as_raw()) };
		let raw = NonNull::new(raw).ok_or_else(|| self.not_created(id))?;
		// SAFETY: acquire returns a new handle the caller owns, to the registry's shared instance. If it is not yet
		// initialized, prism only ever initializes it, which it serializes, and the guard serializes this crate's
		// handles; once initialized, prism never calls into it again by itself.
		unsafe { self.share(raw, true) }
	}

	/// Returns a handle to the shared instance of the backend with the highest priority that initializes
	/// successfully, as [`acquire`](Self::acquire) does for one backend.
	///
	/// # Errors
	///
	/// [`Error::BackendNotAvailable`] if no backend initializes, or [`Error::Reentrant`] if this thread is inside a
	/// call on the instance chosen, or inside a custom backend's [`initialize`](crate::CustomBackend::initialize).
	pub fn acquire_best(&self) -> Result<Backend> {
		if in_custom_initialize() {
			return Err(Error::Reentrant);
		}
		// SAFETY: a live context.
		let raw = unsafe { sys::prism_registry_acquire_best(self.as_ptr()) };
		let raw = NonNull::new(raw).ok_or(Error::BackendNotAvailable)?;
		// SAFETY: acquire_best returns a new handle the caller owns, to an initialized shared instance.
		unsafe { self.share(raw, false) }
	}

	/// Wraps a handle to a shared instance, initializing it first if asked.
	///
	/// # Safety
	///
	/// `raw` must be a new handle the caller owns, to a shared instance of this context's registry.
	unsafe fn share(&self, raw: NonNull<sys::PrismBackend>, initialize: bool) -> Result<Backend> {
		// SAFETY: a live handle. Its instance stays alive while the handle does.
		let name = unsafe { handle_name(raw) };
		// Instances are shared per registry and registered name, which the instance reports, so this is the guard
		// every handle to this instance from this crate uses.
		let guard = shared_slot(self.registry, &name);
		let initialized = if initialize {
			// SAFETY: a live handle, initialized while holding the instance's guard, as every call on it is.
			guard.enter(|()| Error::check(unsafe { sys::prism_backend_initialize(raw.as_ptr()) }))
		} else {
			// Entering checks that this thread is not inside a call on the instance, which would make the new handle
			// unusable anyway, and to report that consistently.
			guard.enter(|()| Ok(()))
		};
		let error = match initialized {
			Ok(Ok(()) | Err(Error::AlreadyInitialized)) => {
				// SAFETY: a live, initialized handle the caller owns, and every handle from this crate to its instance
				// uses `guard`.
				return Ok(unsafe { Backend::from_shared(raw, name, guard) });
			}
			Ok(Err(error)) => error,
			Err(Reentered) => Error::Reentrant,
		};
		// SAFETY: the handle is the caller's, unused elsewhere, and freed once.
		unsafe { sys::prism_backend_free(raw.as_ptr()) };
		Err(error)
	}

	/// Pauses the availability poll thread, if there is one, until [`resume_availability_polling`](Self::resume_availability_polling).
	pub fn pause_availability_polling(&self) {
		// SAFETY: a live context; pausing is thread safe.
		unsafe { sys::prism_availability_poll_pause(self.as_ptr()) };
	}

	/// Resumes the availability poll thread after [`pause_availability_polling`](Self::pause_availability_polling).
	/// Changes made while paused are reported once it resumes.
	pub fn resume_availability_polling(&self) {
		// SAFETY: a live context; resuming is thread safe.
		unsafe { sys::prism_availability_poll_resume(self.as_ptr()) };
	}

	/// Returns the raw context, which stays owned by this value.
	#[must_use]
	pub const fn as_raw(&self) -> *mut sys::PrismContext {
		self.raw.as_ptr()
	}
}

impl fmt::Debug for Prism {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Prism")
			.field("registry", &self.registry)
			.field("availability_hook", &self.hook.is_some())
			.finish_non_exhaustive()
	}
}

/// What shutting a context down needs, to do it on another thread.
struct Teardown {
	raw: NonNull<sys::PrismContext>,
	hook: Option<NonNull<Hook>>,
}

// SAFETY: shutting a context down may happen on any thread but its own poll thread, and the hook's callback is Send.
unsafe impl Send for Teardown {}

impl Teardown {
	/// # Safety
	///
	/// `raw` must be a live context, never used again, and `hook` its hook. Must not run on its poll thread.
	unsafe fn run(self) {
		// SAFETY: a live context used by nothing else. Shutdown stops and joins the poll thread first, which is not
		// this thread, so after it the hook is no longer called.
		unsafe { sys::prism_shutdown(self.raw.as_ptr()) };
		if let Some(hook) = self.hook {
			// SAFETY: the hook came from Box::leak in build, and nothing uses it now that the poll thread is gone.
			let hook = unsafe { Box::from_raw(hook.as_ptr()) };
			let _ = ffi::catch(move || drop(hook));
		}
	}
}

impl Drop for Prism {
	fn drop(&mut self) {
		let teardown = Teardown { raw: self.raw, hook: self.hook };
		let in_own_hook = self.hook.is_some_and(|hook| {
			RUNNING_HOOK.try_with(|running| running.get() == hook.as_ptr().cast_const()).unwrap_or(false)
		});
		// The poll thread calls into Rust only through the hook and custom backends, so this may be the poll thread
		// only if one of them is running.
		if in_own_hook || in_custom_backend() {
			// Shutting down here might join the poll thread from itself, so it is done on a new thread, once the poll
			// thread is free to stop. If no thread can be started, the context is leaked instead.
			// SAFETY: a live context this value owned, never used again, and its hook, torn down off the poll thread.
			let spawned =
				thread::Builder::new().name("prismer shutdown".into()).spawn(move || unsafe { teardown.run() });
			// The thread is detached: nothing needs to wait for it.
			drop(spawned);
		} else {
			// SAFETY: as above. This thread is not the poll thread, which calls into Rust only through the hook and
			// custom backends, and neither is running here.
			unsafe { teardown.run() };
		}
	}
}
