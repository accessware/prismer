//! The availability hook, driven by a custom backend whose availability the test controls.

mod common;

use std::{
	sync::{
		Arc, Mutex,
		atomic::{AtomicUsize, Ordering},
		mpsc,
	},
	time::{Duration, Instant},
};

use common::{Script, Scripted};
use prismer::{AvailabilityEvent, BackendId, Prism, PrismBuilder, Registry, RegistryBuilder};

const WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
enum Seen {
	Baseline,
	Changed(BackendId, String, bool),
}

fn registry(name: &str) -> (Arc<Script>, BackendId, Registry) {
	let script = Arc::new(Script::default());
	let mut builder = RegistryBuilder::new().unwrap();
	let id = builder
		.add_backend(name, 0, {
			let script = Arc::clone(&script);
			move || Some(Scripted { script: Arc::clone(&script), rate: 0.5, voice: 0 })
		})
		.unwrap();
	(script, id, builder.build().unwrap())
}

fn fast(registry: &Registry) -> PrismBuilder {
	Prism::builder().registry(registry).poll_interval(Duration::from_millis(5)).debounce_samples(1)
}

/// Waits for an event about `id`, or the baseline, skipping changes to other backends.
fn next(events: &mpsc::Receiver<Seen>, id: BackendId) -> Seen {
	let deadline = Instant::now() + WAIT;
	loop {
		let left = deadline.saturating_duration_since(Instant::now());
		match events.recv_timeout(left).expect("no availability event arrived") {
			Seen::Changed(other, ..) if other != id => {}
			seen => return seen,
		}
	}
}

#[test]
fn changes_are_reported_after_the_baseline() {
	let (script, id, registry) = registry("Toggling");
	let (sender, events) = mpsc::channel();
	let prism = fast(&registry)
		.on_availability(move |event| {
			let seen = match event {
				AvailabilityEvent::Baseline => Seen::Baseline,
				AvailabilityEvent::Changed { id, name, available } => Seen::Changed(id, name.to_owned(), available),
				_ => return,
			};
			let _unsent = sender.send(seen);
		})
		.build()
		.unwrap();
	assert_eq!(next(&events, id), Seen::Baseline);
	script.unavailable.store(true, Ordering::SeqCst);
	assert_eq!(next(&events, id), Seen::Changed(id, "Toggling".into(), false));
	script.unavailable.store(false, Ordering::SeqCst);
	assert_eq!(next(&events, id), Seen::Changed(id, "Toggling".into(), true));
	drop(prism);
}

#[test]
fn polling_pauses_and_resumes() {
	let (script, id, registry) = registry("Pausing");
	let (sender, events) = mpsc::channel();
	let prism = fast(&registry)
		.on_availability(move |event| {
			if let AvailabilityEvent::Changed { id, available, .. } = event {
				let _unsent = sender.send(Seen::Changed(id, String::new(), available));
			} else {
				let _unsent = sender.send(Seen::Baseline);
			}
		})
		.build()
		.unwrap();
	assert_eq!(next(&events, id), Seen::Baseline);
	prism.pause_availability_polling();
	script.unavailable.store(true, Ordering::SeqCst);
	std::thread::sleep(Duration::from_millis(100));
	assert!(events.try_iter().all(|seen| !matches!(seen, Seen::Changed(other, ..) if other == id)));
	prism.resume_availability_polling();
	assert_eq!(next(&events, id), Seen::Changed(id, String::new(), false));
}

/// Counts drops of the hook.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
	fn drop(&mut self) {
		let _ = self.0.fetch_add(1, Ordering::SeqCst);
	}
}

fn wait_for(count: &AtomicUsize, value: usize) {
	let deadline = Instant::now() + WAIT;
	while count.load(Ordering::SeqCst) != value {
		assert!(Instant::now() < deadline, "timed out waiting for {value}");
		std::thread::sleep(Duration::from_millis(5));
	}
}

#[test]
fn the_hook_may_drop_its_own_context() {
	let (_script, _id, registry) = registry("Self drop");
	let drops = Arc::new(AtomicUsize::new(0));
	let slot: Arc<Mutex<Option<Prism>>> = Arc::new(Mutex::new(None));
	let (sender, dropped) = mpsc::channel();
	let prism = fast(&registry)
		.on_availability({
			let slot = Arc::clone(&slot);
			let counted = Counted(Arc::clone(&drops));
			move |_| {
				let _keep = &counted;
				let prism = slot.lock().unwrap().take();
				if prism.is_some() {
					drop(prism);
					let _unsent = sender.send(());
				}
			}
		})
		.build()
		.unwrap();
	*slot.lock().unwrap() = Some(prism);
	dropped.recv_timeout(WAIT).unwrap();
	// The context shuts down on another thread once the hook returns, and frees the hook.
	wait_for(&drops, 1);
}

#[test]
fn a_panicking_hook_is_not_called_again() {
	let (script, _id, registry) = registry("Panicking hook");
	let calls = Arc::new(AtomicUsize::new(0));
	let drops = Arc::new(AtomicUsize::new(0));
	let prism = fast(&registry)
		.on_availability({
			let calls = Arc::clone(&calls);
			let counted = Counted(Arc::clone(&drops));
			move |_| {
				let _keep = &counted;
				let _ = calls.fetch_add(1, Ordering::SeqCst);
				panic!("hook");
			}
		})
		.build()
		.unwrap();
	wait_for(&calls, 1);
	script.unavailable.store(true, Ordering::SeqCst);
	std::thread::sleep(Duration::from_millis(100));
	assert_eq!(calls.load(Ordering::SeqCst), 1);
	drop(prism);
	assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn dropping_the_context_frees_the_hook() {
	let (_script, _id, registry) = registry("Hook drop");
	let drops = Arc::new(AtomicUsize::new(0));
	let prism = fast(&registry)
		.on_availability({
			let counted = Counted(Arc::clone(&drops));
			move |_| {
				let _keep = &counted;
			}
		})
		.build()
		.unwrap();
	drop(prism);
	assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn the_context_is_shared_between_threads() {
	let (_script, id, registry) = registry("Shared context");
	let prism = fast(&registry).on_availability(|_| {}).build().unwrap();
	std::thread::scope(|scope| {
		for _ in 0..4 {
			let _thread = scope.spawn(|| {
				for _ in 0..10 {
					prism.create(id).unwrap().speak("x").unwrap();
					prism.acquire(id).unwrap().speak("y").unwrap();
				}
			});
		}
	});
}
