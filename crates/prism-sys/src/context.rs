//! Contexts, their configuration, and the registry queries made through them.

use core::ffi::{c_char, c_int, c_void};

use crate::{PrismBackend, PrismBackendId, PrismRegistry, opaque};

opaque! {
	/// A prism context, bound to one registry. Created by [`prism_init`] and destroyed by [`prism_shutdown`].
	///
	/// A context holds a reference to its registry. If it was configured with an availability callback, it also owns
	/// a poll thread, which [`prism_shutdown`] stops and joins.
	PrismContext
}

/// The `PrismConfig` layout version this binding describes.
pub const PRISM_CONFIG_VERSION: u8 = 4;

/// Called on a context's poll thread when a backend's runtime availability changes.
///
/// `name` is the backend's registered name, NUL-terminated and valid for the duration of the call.
pub type PrismAvailabilityCallback =
	Option<unsafe extern "C" fn(userdata: *mut c_void, backend: PrismBackendId, name: *const c_char, available: bool)>;

/// Called once on a context's poll thread, after its first availability scan and before the first
/// [`PrismAvailabilityCallback`].
pub type PrismAvailabilityBaselineCallback = Option<unsafe extern "C" fn(userdata: *mut c_void)>;

/// Configuration for [`prism_init`]. Obtain one from [`prism_config_init`], which sets [`version`](Self::version).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PrismConfig {
	/// The layout version of this structure. [`prism_config_init`] sets it to [`PRISM_CONFIG_VERSION`]; do not change
	/// it.
	pub version: u8,
	/// The registry to bind the context to, or null for the global registry of compiled-in backends. Must be a live
	/// registry from `prism_registry_freeze`; the context takes its own reference.
	pub registry: *mut PrismRegistry,
	/// Called on transitions in backend availability, or null. When null, the context starts no poll thread and the
	/// other `availability_*` members are ignored.
	pub availability_callback: PrismAvailabilityCallback,
	/// Passed unchanged to both availability callbacks. prism neither reads nor frees it, and it must stay valid until
	/// [`prism_shutdown`] returns.
	pub availability_userdata: *mut c_void,
	/// The base interval between scans, in milliseconds. Zero selects the default of 1000.
	pub availability_poll_interval_ms: u32,
	/// How many consecutive agreeing samples confirm a change. Zero selects the default of 2; one disables
	/// debouncing.
	pub availability_debounce_samples: u32,
	/// The ceiling, in milliseconds, of the adaptive backoff applied while nothing changes. Zero, or any value not
	/// above the base interval, disables backoff.
	pub availability_backoff_max_ms: u32,
	/// Whether the poll thread pauses while the system sleeps, on builds that support it (see
	/// [`prism_availability_auto_power_supported`]).
	pub availability_auto_power_manage: bool,
	/// Called once after the first scan, or null.
	pub availability_baseline_callback: PrismAvailabilityBaselineCallback,
}

unsafe extern "C" {
	/// Returns a configuration with every member zeroed except [`PrismConfig::version`].
	pub safe fn prism_config_init() -> PrismConfig;
	/// Creates a context. Returns null if `cfg` has an unsupported version or allocation fails.
	///
	/// If the configuration names an availability callback, the context starts a poll thread that invokes it until
	/// [`prism_shutdown`]. Failing to start that thread is logged and otherwise ignored: the context is still returned.
	///
	/// # Safety
	///
	/// `cfg` must be null or point to a valid `PrismConfig` whose `registry` is null or a live registry, and whose
	/// callbacks, if set, are sound to call with `availability_userdata` from another thread until `prism_shutdown`
	/// returns.
	pub fn prism_init(cfg: *mut PrismConfig) -> *mut PrismContext;
	/// Destroys a context: stops and joins its poll thread, then releases its registry reference.
	///
	/// Backends created through the context are unaffected and remain valid until freed.
	///
	/// # Safety
	///
	/// `ctx` must be a live context that no other thread is using, and must not be used afterwards. It must not be
	/// called from the context's own poll thread, which it joins.
	pub fn prism_shutdown(ctx: *mut PrismContext);
	/// Pauses the context's availability poll thread. A no-op without one. Thread-safe.
	///
	/// # Safety
	///
	/// `ctx` must be null or a live context.
	pub fn prism_availability_poll_pause(ctx: *mut PrismContext);
	/// Resumes the context's availability poll thread. A no-op without one. Thread-safe.
	///
	/// # Safety
	///
	/// `ctx` must be null or a live context.
	pub fn prism_availability_poll_resume(ctx: *mut PrismContext);
	/// Reports whether this build can pause polling automatically across system sleep.
	pub safe fn prism_availability_auto_power_supported() -> bool;
	/// Returns the number of backends in the context's registry. Constant for the registry's lifetime.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_count(ctx: *mut PrismContext) -> usize;
	/// Returns the identifier of the backend at `index`, in descending priority order, or
	/// [`PRISM_BACKEND_INVALID`](crate::PRISM_BACKEND_INVALID) if `index` is out of range.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_id_at(ctx: *mut PrismContext, index: usize) -> PrismBackendId;
	/// Returns the identifier of the backend registered under `name`, or
	/// [`PRISM_BACKEND_INVALID`](crate::PRISM_BACKEND_INVALID).
	///
	/// # Safety
	///
	/// `ctx` must be a live context, and `name` a NUL-terminated string valid for the call.
	pub fn prism_registry_id(ctx: *mut PrismContext, name: *const c_char) -> PrismBackendId;
	/// Returns the registered name of a backend, or null if `id` is not in the registry.
	///
	/// The string is NUL-terminated UTF-8, owned by the registry, and valid while the registry is alive.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_name(ctx: *mut PrismContext, id: PrismBackendId) -> *const c_char;
	/// Returns the priority of a backend, or -1 if `id` is not in the registry.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_priority(ctx: *mut PrismContext, id: PrismBackendId) -> c_int;
	/// Reports whether `id` is in the registry.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_exists(ctx: *mut PrismContext, id: PrismBackendId) -> bool;
	/// Returns a new handle to the registry's cached instance of `id`, or null if none is alive.
	///
	/// The instance is shared with every other handle to it, including handles held through other contexts bound to
	/// the same registry.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_get(ctx: *mut PrismContext, id: PrismBackendId) -> *mut PrismBackend;
	/// Creates a new, uninitialized instance of `id` that is not cached, so this handle is its only one. Returns null if
	/// `id` is unknown or its factory fails.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_create(ctx: *mut PrismContext, id: PrismBackendId) -> *mut PrismBackend;
	/// Creates and initializes a new, uncached instance of the highest-priority backend that initializes, skipping
	/// backends that require explicit selection. Returns null if none does.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_create_best(ctx: *mut PrismContext) -> *mut PrismBackend;
	/// Returns a handle to the registry's cached instance of `id`, creating and caching an uninitialized one if none is
	/// alive. Returns null if `id` is unknown or its factory fails.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_acquire(ctx: *mut PrismContext, id: PrismBackendId) -> *mut PrismBackend;
	/// Returns a handle to the cached instance of the highest-priority backend that initializes, creating, initializing
	/// and caching one where needed. Returns null if none does.
	///
	/// # Safety
	///
	/// `ctx` must be a live context.
	pub fn prism_registry_acquire_best(ctx: *mut PrismContext) -> *mut PrismBackend;
}
