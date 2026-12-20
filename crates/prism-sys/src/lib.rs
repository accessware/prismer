//! Raw FFI bindings to [prism](https://github.com/ethindp/prism), a platform-agnostic speech and screen reader
//! output library.
//!
//! These declarations mirror `prism.h` one to one. They are written by hand rather than generated, so building them
//! needs no libclang, and the `abi` integration test checks every structure layout and constant against the vendored
//! header with the C compiler, so drift is caught when prism is updated.
//!
//! Most applications want the safe [`prismer`](https://docs.rs/prismer) crate instead.
//!
//! # Conventions
//!
//! * Every function uses the platform C calling convention (`PRISM_CALL` is `__cdecl` on Windows and the default
//!   elsewhere), which is what `extern "C"` means on every target Rust supports.
//! * Functions with no preconditions are declared `safe`. Everything else is `unsafe` and lists what the caller must
//!   uphold in its `# Safety` section.
//! * C enumerations are declared as integer type aliases with constants, never as Rust enums, because prism and
//!   plugins may produce values this binding does not know about.
//! * No function lets a C++ exception escape: every one is `noexcept` in prism's implementation.
//! * Handles are opaque types that are neither [`Send`], [`Sync`], nor [`Unpin`]: only ever use them
//!   behind pointers.
//!
//! # Backend handles
//!
//! Every `prism_backend_*` function requires a live handle. Except for [`prism_backend_name`], which reads a name
//! fixed when the instance was made, and [`prism_backend_free`], none may run concurrently with any other call on the
//! same underlying instance, through this handle or any other handle to it.
//! Handles from [`prism_registry_acquire`], [`prism_registry_acquire_best`] and [`prism_registry_get`] can share an
//! instance; handles from [`prism_registry_create`] and [`prism_registry_create_best`] never do.
//!
//! Every operation other than [`prism_backend_name`], [`prism_backend_get_features`], [`prism_backend_initialize`] and
//! [`prism_backend_free`] requires an initialized instance. Most backends report [`PRISM_ERROR_NOT_INITIALIZED`]
//! otherwise, but not all of them check, so treat it as a precondition.
//!
//! Functions that write through an out-parameter write it only when they return [`PRISM_OK`].
#![no_std]
#![allow(non_camel_case_types)]

mod backend;
mod context;
mod custom_backend;
mod error;
mod features;
mod id;
mod log;
mod plugin;
mod registry;

use core::ffi::c_char;

pub use crate::{
	backend::*, context::*, custom_backend::*, error::*, features::*, id::*, log::*, plugin::*, registry::*,
};

/// Declares an opaque native type that is only ever used behind a pointer.
macro_rules! opaque {
	($(#[$meta:meta])* $name:ident) => {
		$(#[$meta])*
		#[repr(C)]
		#[derive(Debug)]
		pub struct $name {
			_data: [u8; 0],
			_marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
		}
	};
}
pub(crate) use opaque;

unsafe extern "C" {
	/// Returns the version of the loaded prism library, encoded as `major << 16 | minor << 8 | patch`.
	pub safe fn prism_version() -> u32;
	/// Returns the version of the loaded prism library as a static, NUL-terminated string that is never freed.
	pub safe fn prism_version_string() -> *const c_char;
}
