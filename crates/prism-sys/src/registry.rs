//! Registries, and the builders that make them.

use core::ffi::{c_char, c_int, c_void};

use crate::{PrismBackendId, PrismBackendVTable, PrismError, opaque};

opaque! {
	/// An immutable, reference-counted set of backend registrations with a cache of shared instances.
	///
	/// Thread-safe. The last release, which may happen inside `prism_shutdown` of the last context bound to it,
	/// finalizes it on the releasing thread.
	PrismRegistry
}

opaque! {
	/// A mutable collection of backend registrations, seeded with the compiled-in backends. Not thread-safe.
	PrismRegistryBuilder
}

unsafe extern "C" {
	/// Creates a builder, or returns null if allocation fails.
	pub safe fn prism_registry_builder_new() -> *mut PrismRegistryBuilder;
	/// Registers a custom backend.
	///
	/// On every path, success or failure, ownership of `userdata` passes to prism: if registration fails,
	/// `userdata_free` (if set) is called before this returns; if it succeeds, it is called once the registration is
	/// unreferenced, after every `destroy` of an instance made from it, on whichever thread drops the last reference.
	///
	/// Fails with `PRISM_ERROR_INVALID_PARAM` if the declared `features` disagree with the vtable, contain bits prism
	/// does not know, or claim both a screen reader and a speech engine, or if `name` is empty, `priority` negative, or
	/// the vtable's `size` zero; with `PRISM_ERROR_INVALID_UTF8` if `name` is not UTF-8; and with
	/// `PRISM_ERROR_INVALID_OPERATION` if the builder is spent or the name or its identifier is taken.
	///
	/// # Safety
	///
	/// * `builder` must be a live builder, `name` a NUL-terminated string, and `vtable` a valid vtable whose `size` is
	///   set. The vtable is copied; `name` is copied.
	/// * `out_id` must be null or writable.
	/// * Every function in the vtable must uphold the custom backend contract of prism's documentation for as long as
	///   the registration is referenced: no unwinding, synchronous `speak_to_memory`, and soundness when called from
	///   any thread. `create` (or, without `create`, the functions taking `userdata` as their instance) and
	///   `userdata_free` must be sound to call concurrently from several threads.
	pub fn prism_registry_builder_add_backend(
		builder: *mut PrismRegistryBuilder,
		name: *const c_char,
		priority: c_int,
		features: u64,
		vtable: *const PrismBackendVTable,
		userdata: *mut c_void,
		userdata_free: Option<unsafe extern "C" fn(*mut c_void)>,
		out_id: *mut PrismBackendId,
	) -> PrismError;
	/// Loads a plugin library and registers every backend it supplies, all or none. A negative `priority_override`
	/// keeps the priorities the plugin declares.
	///
	/// The library stays loaded while any registration or instance from it is alive.
	///
	/// # Safety
	///
	/// `builder` must be a live builder, `path` a NUL-terminated string, and `out_count` null or writable. Loading runs
	/// the library's initialization code and entry point, and prism trusts every vtable the plugin supplies, so the
	/// library must be a correct prism plugin; see [`prism_registry_builder_add_backend`] for what that means.
	pub fn prism_registry_builder_add_library(
		builder: *mut PrismRegistryBuilder,
		path: *const c_char,
		priority_override: c_int,
		out_count: *mut usize,
	) -> PrismError;
	/// Produces a registry holding one reference for the caller, and spends the builder. Returns null if the builder is
	/// already spent or allocation fails. The builder must still be freed.
	///
	/// # Safety
	///
	/// `builder` must be a live builder.
	pub fn prism_registry_freeze(builder: *mut PrismRegistryBuilder) -> *mut PrismRegistry;
	/// Frees a builder, live or spent, with any registrations it still holds. A no-op for null.
	///
	/// # Safety
	///
	/// `builder` must be null or a live builder, and must not be used afterwards.
	pub fn prism_registry_builder_free(builder: *mut PrismRegistryBuilder);
	/// Adds a reference to a registry and returns it. A no-op for null.
	///
	/// # Safety
	///
	/// `registry` must be null or a registry the caller holds a reference to.
	pub fn prism_registry_retain(registry: *mut PrismRegistry) -> *mut PrismRegistry;
	/// Releases a reference to a registry. A no-op for null.
	///
	/// # Safety
	///
	/// `registry` must be null or a registry the caller holds a reference to, which it gives up.
	pub fn prism_registry_release(registry: *mut PrismRegistry);
}
