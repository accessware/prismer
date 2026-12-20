//! prism's diagnostic log: receiving its messages, choosing how much it says, and adding messages of your own.
//!
//! prism discards its diagnostics until a handler is installed, and its threshold starts at [`LevelFilter::Off`], so
//! logging costs next to nothing by default. To see them:
//!
//! ```
//! use prismer::log::{self, LevelFilter};
//!
//! log::set_handler(|record| eprintln!("[{:?}] {}: {}", record.level(), record.source(), record.message()))?;
//! log::set_level(LevelFilter::Info);
//! # Ok::<(), prismer::Error>(())
//! ```
//!
//! The handler runs on a thread this crate starts, one message at a time, so it may do anything, including use
//! backends and call the functions here. prism hands messages over from its own logging thread, on which no code of
//! yours ever runs, because prism forbids most calls there.
//!
//! The `PRISM_LOG` environment variable, if set to `trace`, `debug`, `info`, `warn`, `error` or `none`, makes prism
//! print to standard error at that level from the first context on. Calling [`set_handler`], [`clear_handler`] or
//! [`set_level`] overrides it.

use core::{fmt, mem, ptr};
use std::{
	collections::VecDeque,
	ffi::{c_char, c_void},
	sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
	thread,
};

use prism_sys as sys;

use crate::{
	android,
	error::{Error, Result},
	ffi::{self, with_c_str},
};

/// The severity of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
	/// Step-by-step detail of prism's internals.
	Trace,
	/// Detail useful while developing.
	Debug,
	/// Normal operation.
	Info,
	/// Something unexpected, though not an error.
	Warn,
	/// An error.
	Error,
}

impl Level {
	const fn to_raw(self) -> sys::PrismLogLevel {
		match self {
			Self::Trace => sys::PRISM_LOG_LEVEL_TRACE,
			Self::Debug => sys::PRISM_LOG_LEVEL_DEBUG,
			Self::Info => sys::PRISM_LOG_LEVEL_INFO,
			Self::Warn => sys::PRISM_LOG_LEVEL_WARN,
			Self::Error => sys::PRISM_LOG_LEVEL_ERROR,
		}
	}

	/// A level prism reports. One this crate does not know is treated as an error, so it is not filtered out.
	const fn from_raw(raw: sys::PrismLogLevel) -> Self {
		match raw {
			sys::PRISM_LOG_LEVEL_TRACE => Self::Trace,
			sys::PRISM_LOG_LEVEL_DEBUG => Self::Debug,
			sys::PRISM_LOG_LEVEL_INFO => Self::Info,
			sys::PRISM_LOG_LEVEL_WARN => Self::Warn,
			_ => Self::Error,
		}
	}
}

/// The lowest severity prism passes on, or [`Off`](Self::Off) for none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LevelFilter {
	/// Every message.
	Trace,
	/// [`Level::Debug`] and above.
	Debug,
	/// [`Level::Info`] and above.
	Info,
	/// [`Level::Warn`] and above.
	Warn,
	/// Only [`Level::Error`].
	Error,
	/// No messages. prism's default.
	Off,
}

impl LevelFilter {
	const fn to_raw(self) -> sys::PrismLogLevel {
		match self {
			Self::Trace => sys::PRISM_LOG_LEVEL_TRACE,
			Self::Debug => sys::PRISM_LOG_LEVEL_DEBUG,
			Self::Info => sys::PRISM_LOG_LEVEL_INFO,
			Self::Warn => sys::PRISM_LOG_LEVEL_WARN,
			Self::Error => sys::PRISM_LOG_LEVEL_ERROR,
			Self::Off => sys::PRISM_LOG_LEVEL_NONE,
		}
	}

	/// A threshold prism reports. One above [`Error`](Self::Error) that this crate does not know passes nothing.
	#[cfg(test)]
	const fn from_raw(raw: sys::PrismLogLevel) -> Self {
		match raw {
			sys::PRISM_LOG_LEVEL_TRACE => Self::Trace,
			sys::PRISM_LOG_LEVEL_DEBUG => Self::Debug,
			sys::PRISM_LOG_LEVEL_INFO => Self::Info,
			sys::PRISM_LOG_LEVEL_WARN => Self::Warn,
			sys::PRISM_LOG_LEVEL_ERROR => Self::Error,
			_ => Self::Off,
		}
	}
}

impl From<Level> for LevelFilter {
	fn from(level: Level) -> Self {
		match level {
			Level::Trace => Self::Trace,
			Level::Debug => Self::Debug,
			Level::Info => Self::Info,
			Level::Warn => Self::Warn,
			Level::Error => Self::Error,
		}
	}
}

/// A message, as passed to the handler.
///
/// Text that is not valid UTF-8 has been replaced with U+FFFD.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
	level: Level,
	source: &'a str,
	message: &'a str,
}

impl<'a> Record<'a> {
	/// Returns the message's severity.
	#[must_use]
	pub const fn level(&self) -> Level {
		self.level
	}

	/// Returns what produced the message, such as a backend's name or `"prism"`.
	#[must_use]
	pub const fn source(&self) -> &'a str {
		self.source
	}

	/// Returns the message text.
	#[must_use]
	pub const fn message(&self) -> &'a str {
		self.message
	}
}

impl fmt::Debug for Record<'_> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Record")
			.field("level", &self.level)
			.field("source", &self.source)
			.field("message", &self.message)
			.finish()
	}
}

type Handler = Arc<Mutex<Box<dyn FnMut(&Record<'_>) + Send>>>;

/// The installed handler. The relay clones it out before calling it, so replacing it never waits for a call to end,
/// and a replaced handler is dropped once a call already running on it returns.
static HANDLER: Mutex<Option<Handler>> = Mutex::new(None);

/// How many messages may wait for the handler before more are dropped.
const RELAY_CAPACITY: usize = 4096;

/// A message waiting for the handler.
struct Pending {
	level: Level,
	source: String,
	message: String,
}

/// The queue between prism's logging thread and the relay thread that calls the handler.
struct Relay {
	state: Mutex<RelayState>,
	/// Signalled when messages arrive.
	arrived: Condvar,
	/// Signalled when the relay has delivered a batch.
	delivered: Condvar,
}

#[derive(Default)]
struct RelayState {
	queue: VecDeque<Pending>,
	dropped: usize,
	/// How many messages have been queued, and how many delivered or discarded, for `flush` to wait on.
	queued_total: u64,
	delivered_total: u64,
}

thread_local! {
	/// Set on the relay thread while it runs the handler, so calls that would wait for the relay return at once.
	static IN_HANDLER: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	// Every lock here guards data that is consistent between statements, so a panic elsewhere leaves nothing broken.
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn in_handler() -> bool {
	IN_HANDLER.try_with(core::cell::Cell::get).unwrap_or(false)
}

/// Returns the relay, starting its thread the first time.
fn relay() -> Result<&'static Relay> {
	static RELAY: OnceLock<Option<&'static Relay>> = OnceLock::new();
	let relay = RELAY.get_or_init(|| {
		let relay: &'static Relay = Box::leak(Box::new(Relay {
			state: Mutex::new(RelayState::default()),
			arrived: Condvar::new(),
			delivered: Condvar::new(),
		}));
		thread::Builder::new().name("prismer log".into()).spawn(move || run_relay(relay)).ok().map(|_| relay)
	});
	relay.ok_or(Error::Internal)
}

fn run_relay(relay: &'static Relay) {
	loop {
		let (batch, dropped) = {
			let mut state = lock(&relay.state);
			while state.queue.is_empty() && state.dropped == 0 {
				state = relay.arrived.wait(state).unwrap_or_else(PoisonError::into_inner);
			}
			(mem::take(&mut state.queue), mem::take(&mut state.dropped))
		};
		if dropped > 0 {
			let message = format!("{dropped} log message(s) dropped because the handler fell behind");
			deliver(Record { level: Level::Warn, source: "prismer", message: &message });
		}
		let count = batch.len() as u64;
		for pending in batch {
			deliver(Record { level: pending.level, source: &pending.source, message: &pending.message });
		}
		lock(&relay.state).delivered_total += count;
		relay.delivered.notify_all();
	}
}

/// Calls the installed handler with one record.
fn deliver(record: Record<'_>) {
	let Some(handler) = lock(&HANDLER).clone() else {
		return;
	};
	let _ = IN_HANDLER.try_with(|flag| flag.set(true));
	let completed = ffi::catch(|| {
		let mut call = lock(&handler);
		(*call)(&record);
	})
	.is_some();
	let _ = IN_HANDLER.try_with(|flag| flag.set(false));
	if !completed {
		// The panic hook has reported it. A handler that panicked once will likely do so for every message, so it is
		// removed, unless it has already been replaced.
		let mut installed = lock(&HANDLER);
		if installed.as_ref().is_some_and(|current| Arc::ptr_eq(current, &handler)) {
			let removed = installed.take();
			install_native(false);
			drop(installed);
			drop(removed);
		}
	}
	let _ = ffi::catch(move || drop(handler));
}

/// Receives messages on prism's logging thread, and queues them for the relay.
///
/// # Safety
///
/// Called by prism with strings valid for the call.
unsafe extern "C" fn receive(
	_userdata: *mut c_void,
	level: sys::PrismLogLevel,
	source: *const c_char,
	message: *const c_char,
) {
	let Ok(relay) = relay() else {
		return;
	};
	// SAFETY: prism passes NUL-terminated strings valid for this call, and they are copied before it returns.
	let (source, message) = unsafe { (ffi::text(source).into_owned(), ffi::text(message).into_owned()) };
	let mut state = lock(&relay.state);
	if state.queue.len() >= RELAY_CAPACITY {
		state.dropped += 1;
	} else {
		state.queue.push_back(Pending { level: Level::from_raw(level), source, message });
		state.queued_total += 1;
	}
	drop(state);
	relay.arrived.notify_one();
}

/// Points prism at [`receive`], or at nothing.
fn install_native(enabled: bool) {
	let handler = sys::PrismLogHandler { fn_: if enabled { Some(receive) } else { None }, userdata: ptr::null_mut() };
	// SAFETY: `receive` matches prism's signature, ignores its userdata, and is a function of this crate, so it stays
	// valid for as long as prism may call it, even after being replaced.
	let _previous = unsafe { sys::prism_set_log_handler(handler) };
}

/// Makes prism apply `PRISM_LOG` now, if it has not yet, so that it cannot later replace what is set here.
///
/// prism reads the variable once, on its first `prism_init`, and that installs its own handler over any earlier one.
/// On Android, nothing is done until [`android::assume_loaded_by_java`](crate::android::assume_loaded_by_java) has
/// been called, since `prism_init` is not otherwise known to be safe there.
fn apply_environment() {
	static APPLIED: Mutex<bool> = Mutex::new(false);
	let mut applied = lock(&APPLIED);
	if *applied || android::check().is_err() {
		return;
	}
	// SAFETY: a null configuration selects the defaults, which start no availability polling and create no backends
	// (only prism's own logging thread, if `PRISM_LOG` asks for it), and the context is shut down at once, on the
	// thread that created it.
	unsafe {
		let context = sys::prism_init(ptr::null_mut());
		if !context.is_null() {
			sys::prism_shutdown(context);
		}
	}
	*applied = true;
}

/// Installs `handler` to receive prism's messages, replacing any handler installed before.
///
/// The handler runs on a thread of this crate, one message at a time, in the order prism produced them. If it falls
/// far behind, messages are dropped, and it is told how many. A message already on its way may still reach a replaced
/// handler; the replaced handler is dropped once it has no more calls to finish.
///
/// A panic in the handler removes it.
///
/// Remember that prism's threshold starts at [`LevelFilter::Off`]: see [`set_level`].
///
/// # Errors
///
/// [`Error::Internal`] if the thread that runs the handler cannot be started.
pub fn set_handler<F>(handler: F) -> Result<()>
where
	F: FnMut(&Record<'_>) + Send + 'static,
{
	let _relay = relay()?;
	apply_environment();
	let handler: Handler = Arc::new(Mutex::new(Box::new(handler)));
	let mut installed = lock(&HANDLER);
	let previous = installed.replace(handler);
	install_native(true);
	drop(installed);
	drop(previous);
	Ok(())
}

/// Removes the handler, so that prism discards its messages again. Messages already on their way are discarded.
pub fn clear_handler() {
	apply_environment();
	let mut installed = lock(&HANDLER);
	let previous = installed.take();
	install_native(false);
	drop(installed);
	drop(previous);
}

/// Sets the lowest severity prism passes on.
///
/// The threshold is checked where a message is made, so a message below it costs almost nothing.
pub fn set_level(filter: LevelFilter) {
	apply_environment();
	let _previous = sys::prism_set_log_level(filter.to_raw());
}

/// Sends a message of your own through prism's log, to the handler, if `level` passes the threshold.
///
/// The message is copied and queued; this neither waits for delivery nor calls the handler.
///
/// # Errors
///
/// [`Error::InteriorNul`] if `source` or `message` contains a NUL byte.
pub fn emit(level: Level, source: &str, message: &str) -> Result<()> {
	with_c_str(source, |source| {
		with_c_str(message, |message| {
			// SAFETY: two C strings valid for the call. This thread is not prism's logging thread, which runs only
			// prism's code and `receive`, which does not call this.
			unsafe { sys::prism_log(level.to_raw(), source.as_ptr(), message.as_ptr()) };
		})
	})?
}

/// Waits until every message produced before the call has been passed to the handler, if one is installed.
///
/// Called from inside the handler, this returns at once, since waiting there would never end.
pub fn flush() {
	if in_handler() {
		return;
	}
	// SAFETY: this thread is not prism's logging thread, which runs only prism's code and `receive`.
	unsafe { sys::prism_log_flush() };
	wait_for_relay();
}

/// Waits until the relay has passed on every message queued so far.
#[expect(clippy::significant_drop_tightening, reason = "a false positive: the guard moves into wait_while")]
fn wait_for_relay() {
	let Ok(relay) = relay() else {
		return;
	};
	let state = lock(&relay.state);
	let target = state.queued_total;
	drop(
		relay
			.delivered
			.wait_while(state, |state| state.delivered_total < target)
			.unwrap_or_else(PoisonError::into_inner),
	);
}

/// Stops prism's logging for the rest of the process, after delivering what is queued. Messages produced after it are
/// discarded, and the handler is not called again.
///
/// Useful before the process exits, to be sure every message has been handled.
pub fn shutdown() {
	// SAFETY: this thread is not prism's logging thread, which runs only prism's code and `receive`.
	unsafe { sys::prism_log_shutdown() };
	if !in_handler() {
		wait_for_relay();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn levels_convert_both_ways() {
		for level in [Level::Trace, Level::Debug, Level::Info, Level::Warn, Level::Error] {
			assert_eq!(Level::from_raw(level.to_raw()), level);
			let filter = LevelFilter::from(level);
			assert_eq!(LevelFilter::from_raw(filter.to_raw()), filter);
		}
		assert_eq!(LevelFilter::from_raw(LevelFilter::Off.to_raw()), LevelFilter::Off);
	}

	#[test]
	fn unknown_levels_are_not_lost() {
		assert_eq!(Level::from_raw(99), Level::Error);
		assert_eq!(Level::from_raw(-1), Level::Error);
		assert_eq!(LevelFilter::from_raw(99), LevelFilter::Off);
	}

	#[test]
	fn filters_order_by_severity() {
		assert!(LevelFilter::Trace < LevelFilter::Error);
		assert!(LevelFilter::Error < LevelFilter::Off);
		assert!(Level::Debug < Level::Warn);
	}
}
