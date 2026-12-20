//! The one synchronization primitive this crate uses: a mutex that refuses, rather than deadlocks on, re-entry from
//! the thread that holds it.
//!
//! prism forbids concurrent calls on one backend instance, and forbids calling into an instance from inside a call
//! on it. Both custom backend instances and the instances that `acquire` shares between handles are guarded by an
//! [`Exclusive`], so other threads wait their turn and the holding thread gets an error.

use std::{
	cell::{Cell, RefCell},
	ptr,
	sync::{Arc, Mutex, PoisonError, Weak},
};

/// Returned when the calling thread already holds the [`Exclusive`] it tried to enter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reentered;

thread_local! {
	/// The addresses of the [`Exclusive`]s this thread holds, innermost last.
	static HELD: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// A value that one thread at a time may use, and that a thread may not use again from inside its own use.
#[derive(Debug, Default)]
pub(crate) struct Exclusive<T> {
	value: Mutex<T>,
}

impl<T> Exclusive<T> {
	pub(crate) const fn new(value: T) -> Self {
		Self { value: Mutex::new(value) }
	}

	/// Runs `f` with exclusive access, first waiting for any other thread using the value.
	///
	/// A panic in `f` propagates, and leaves the value usable: callers that must not continue after one record that
	/// themselves.
	pub(crate) fn enter<R>(&self, f: impl FnOnce(&mut T) -> R) -> Result<R, Reentered> {
		let id = ptr::from_ref(self).addr();
		// While this thread's list exists, it says whether this thread already holds the value. It is gone only during
		// thread teardown, when nothing can be running inside the value on this thread that could re-enter it, so
		// entering untracked is safe: at worst a re-entrant call waits on itself forever, which is not undefined.
		let tracked = HELD
			.try_with(|held| {
				let mut held = held.borrow_mut();
				if held.contains(&id) {
					return Err(Reentered);
				}
				held.push(id);
				Ok(())
			})
			.map_or(Ok(false), |entered| entered.map(|()| true))?;
		let _untrack = Untrack { id, tracked };
		// A panic while the lock was held already reached a caller, who decides what it means.
		let mut value = self.value.lock().unwrap_or_else(PoisonError::into_inner);
		Ok(f(&mut value))
	}
}

/// Removes an entry from [`HELD`] when the [`Exclusive`] it names is released, including by a panic.
struct Untrack {
	id: usize,
	tracked: bool,
}

impl Drop for Untrack {
	fn drop(&mut self) {
		if !self.tracked {
			return;
		}
		let _ = HELD.try_with(|held| {
			let mut held = held.borrow_mut();
			if let Some(position) = held.iter().rposition(|&id| id == self.id) {
				let _ = held.remove(position);
			}
		});
	}
}

/// What this thread is doing inside custom backends, which restricts what it may do with prism.
#[derive(Clone, Copy, Default)]
struct Inside {
	/// How many custom backend calls are running on this thread.
	calls: usize,
	/// How many of those are `initialize`.
	initializing: usize,
}

thread_local! {
	static INSIDE: Cell<Inside> = const { Cell::new(Inside { calls: 0, initializing: 0 }) };
}

/// Marks this thread as inside a custom backend call until dropped.
pub(crate) struct CustomCall {
	initializing: bool,
}

impl CustomCall {
	pub(crate) fn enter(initializing: bool) -> Self {
		let _ = INSIDE.try_with(|inside| {
			let mut now = inside.get();
			now.calls += 1;
			now.initializing += usize::from(initializing);
			inside.set(now);
		});
		Self { initializing }
	}
}

impl Drop for CustomCall {
	fn drop(&mut self) {
		let _ = INSIDE.try_with(|inside| {
			let mut now = inside.get();
			now.calls -= 1;
			now.initializing -= usize::from(self.initializing);
			inside.set(now);
		});
	}
}

/// Returns `true` if a custom backend call is running on this thread, which may be prism's availability poll thread.
pub(crate) fn in_custom_backend() -> bool {
	INSIDE.try_with(|inside| inside.get().calls > 0).unwrap_or(false)
}

/// Returns `true` if a custom backend's `initialize` is running on this thread.
///
/// prism holds a lock on the instance while initializing it, which acquiring a shared instance may take again: on the
/// same thread, that is undefined behavior in C++.
pub(crate) fn in_custom_initialize() -> bool {
	INSIDE.try_with(|inside| inside.get().initializing > 0).unwrap_or(false)
}

/// Identifies a cache slot of a registry, which every handle `acquire` returns for that backend shares.
#[derive(Debug, PartialEq, Eq)]
struct SlotKey {
	/// The serial of the registry, or zero for the global one.
	registry: u64,
	/// The name the instance reports. Two slots that report the same name share a guard, which is only stricter.
	name: Box<str>,
}

/// The guards of every shared instance with a live handle.
static SLOTS: Mutex<Vec<(SlotKey, Weak<Exclusive<()>>)>> = Mutex::new(Vec::new());

/// Returns the guard every handle to the shared instance of `name` in registry `registry` must hold to use it.
pub(crate) fn shared_slot(registry: u64, name: &str) -> Arc<Exclusive<()>> {
	let mut slots = SLOTS.lock().unwrap_or_else(PoisonError::into_inner);
	slots.retain(|(_, guard)| guard.strong_count() > 0);
	if let Some(guard) = slots
		.iter()
		.find(|(key, _)| key.registry == registry && *key.name == *name)
		.and_then(|(_, guard)| guard.upgrade())
	{
		return guard;
	}
	let guard = Arc::new(Exclusive::new(()));
	slots.push((SlotKey { registry, name: name.into() }, Arc::downgrade(&guard)));
	guard
}

#[cfg(test)]
mod tests {
	use std::{
		sync::atomic::{AtomicBool, Ordering},
		thread,
		time::Duration,
	};

	use super::*;

	#[test]
	fn reentry_on_one_thread_is_refused() {
		let exclusive = Exclusive::new(0);
		let inner = exclusive.enter(|_| exclusive.enter(|_| ()));
		assert_eq!(inner, Ok(Err(Reentered)));
		// Leaving released it, so it can be entered again.
		assert_eq!(exclusive.enter(|value| *value), Ok(0));
	}

	#[test]
	fn distinct_values_nest() {
		let outer = Exclusive::new(1);
		let inner = Exclusive::new(2);
		assert_eq!(outer.enter(|a| inner.enter(|b| *a + *b)), Ok(Ok(3)));
	}

	#[test]
	fn other_threads_wait_instead_of_failing() {
		let exclusive = Arc::new(Exclusive::new(Vec::new()));
		let inside = Arc::new(AtomicBool::new(false));
		let holder = {
			let (exclusive, inside) = (Arc::clone(&exclusive), Arc::clone(&inside));
			thread::spawn(move || {
				exclusive
					.enter(|values| {
						inside.store(true, Ordering::SeqCst);
						thread::sleep(Duration::from_millis(50));
						values.push(1);
					})
					.unwrap();
			})
		};
		while !inside.load(Ordering::SeqCst) {
			thread::yield_now();
		}
		exclusive.enter(|values| values.push(2)).unwrap();
		holder.join().unwrap();
		assert_eq!(exclusive.enter(|values| values.clone()), Ok(vec![1, 2]));
	}

	#[test]
	fn a_panic_releases_it() {
		let exclusive = Exclusive::new(());
		let result = std::panic::catch_unwind(AssertUnwindSafe(|| exclusive.enter(|()| panic!("inside"))));
		assert!(result.is_err());
		assert_eq!(exclusive.enter(|()| ()), Ok(()));
	}

	use std::panic::AssertUnwindSafe;

	#[test]
	fn slots_are_shared_per_registry_and_name() {
		let a = shared_slot(u64::MAX, "slot test");
		let b = shared_slot(u64::MAX, "slot test");
		let other_name = shared_slot(u64::MAX, "slot test 2");
		let other_registry = shared_slot(u64::MAX - 1, "slot test");
		assert!(Arc::ptr_eq(&a, &b));
		assert!(!Arc::ptr_eq(&a, &other_name));
		assert!(!Arc::ptr_eq(&a, &other_registry));
	}
}
