//! prism's process-wide logger.
//!
//! Messages are queued and delivered to the handler on a single logging thread that prism starts on first use and that
//! runs until [`prism_log_shutdown`].

use core::ffi::{c_char, c_int, c_void};

/// A `PrismLogLevel` value: the severity of a message, or a delivery threshold.
pub type PrismLogLevel = c_int;

/// Fine-grained tracing of internal operations.
pub const PRISM_LOG_LEVEL_TRACE: PrismLogLevel = 0;
/// Diagnostics useful during development.
pub const PRISM_LOG_LEVEL_DEBUG: PrismLogLevel = 1;
/// Normal operation.
pub const PRISM_LOG_LEVEL_INFO: PrismLogLevel = 2;
/// Conditions that may indicate a problem.
pub const PRISM_LOG_LEVEL_WARN: PrismLogLevel = 3;
/// Errors.
pub const PRISM_LOG_LEVEL_ERROR: PrismLogLevel = 4;
/// Not a severity. As a threshold, suppresses every message. The default threshold.
pub const PRISM_LOG_LEVEL_NONE: PrismLogLevel = 5;

/// Delivers one message. Both strings are NUL-terminated and valid only for the call. They are usually UTF-8, but a
/// plugin can log arbitrary bytes.
pub type PrismLogCallback = Option<
	unsafe extern "C" fn(userdata: *mut c_void, level: PrismLogLevel, source: *const c_char, message: *const c_char),
>;

/// A log callback with the pointer passed to it.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PrismLogHandler {
	/// The callback, or null to discard messages.
	pub fn_: PrismLogCallback,
	/// Passed unchanged to `fn_`.
	pub userdata: *mut c_void,
}

unsafe extern "C" {
	/// Installs `handler` and returns the one it replaces.
	///
	/// prism copies the installed handler before delivering each batch of messages and calls the copy without holding
	/// a lock, so the replaced handler may still be called after this returns. No call to prism reliably waits for
	/// that to finish: [`prism_log_flush`] waits for queued messages, but not for the drop report prism can deliver
	/// between batches.
	///
	/// # Safety
	///
	/// `handler.fn_`, if set, must be sound to call with `handler.userdata` from the logging thread, and remain so
	/// indefinitely, since no point is known after which prism has stopped calling it.
	pub fn prism_set_log_handler(handler: PrismLogHandler) -> PrismLogHandler;
	/// Sets the threshold below which messages are discarded, and returns the previous one. Thread-safe.
	pub safe fn prism_set_log_level(level: PrismLogLevel) -> PrismLogLevel;
	/// Queues a message. The strings are copied.
	///
	/// # Safety
	///
	/// `source` and `message` must be NUL-terminated strings valid for the call.
	pub fn prism_log(level: PrismLogLevel, source: *const c_char, message: *const c_char);
	/// Blocks until every message queued before the call has been delivered.
	///
	/// # Safety
	///
	/// Must not be called on the logging thread, which it would wait for forever.
	pub fn prism_log_flush();
	/// Delivers what is queued, then stops the logging thread for good.
	///
	/// # Safety
	///
	/// Must not be called on the logging thread, which it would try to join.
	pub fn prism_log_shutdown();
}
