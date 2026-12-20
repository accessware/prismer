//! Custom backends, driven through prism like any other.

mod common;

use std::{
	panic::{self, AssertUnwindSafe},
	sync::{
		Arc, Mutex,
		atomic::{AtomicUsize, Ordering},
	},
	thread,
};

use common::{Script, Scripted, VOICES, scripted};
use prismer::{BackendId, CustomBackend, Error, Features, Prism, RegistryBuilder, Result};

#[test]
fn operations_reach_the_backend() {
	let (script, id, _registry, prism) = scripted("Ops", 0);
	let backend = prism.create(id).unwrap();
	assert_eq!(backend.name(), "Ops");
	assert!(!backend.is_shared());
	backend.speak("one").unwrap();
	backend.speak_interrupting("two").unwrap();
	backend.output("three").unwrap();
	backend.output_interrupting("four").unwrap();
	assert_eq!(
		script.spoken(),
		[("one".into(), false), ("two".into(), true), ("three".into(), false), ("four".into(), true)]
	);
	backend.set_rate(0.25).unwrap();
	assert!((backend.rate().unwrap() - 0.25).abs() < f32::EPSILON);
	backend.stop().unwrap();
}

#[test]
fn features_are_the_declaration_plus_availability() {
	let (script, id, _registry, prism) = scripted("Features", 0);
	let backend = prism.create(id).unwrap();
	assert_eq!(backend.features().unwrap(), Scripted::FEATURES | Features::AVAILABLE);
	script.unavailable.store(true, Ordering::SeqCst);
	assert_eq!(backend.features().unwrap(), Scripted::FEATURES);
	assert!(!backend.supports(Features::AVAILABLE));
	assert!(backend.supports(Features::SPEAK | Features::STOP));
}

#[test]
fn undeclared_and_unimplemented_operations_report_not_implemented() {
	let (_script, id, _registry, prism) = scripted("Unimplemented", 0);
	let backend = prism.create(id).unwrap();
	// Not declared, so prism never calls in.
	assert_eq!(backend.braille("x"), Err(Error::NotImplemented));
	assert_eq!(backend.volume(), Err(Error::NotImplemented));
	// Declared, but left at the default.
	assert_eq!(backend.is_speaking(), Err(Error::NotImplemented));
}

#[test]
fn prism_validates_before_calling_in() {
	let (_script, id, _registry, prism) = scripted("Validation", 0);
	let backend = prism.create(id).unwrap();
	assert_eq!(backend.set_rate(1.5), Err(Error::RangeOutOfBounds));
	assert_eq!(backend.set_rate(f32::NAN), Err(Error::RangeOutOfBounds));
	assert_eq!(backend.resume(), Err(Error::NotPaused));
	backend.pause().unwrap();
	assert_eq!(backend.pause(), Err(Error::AlreadyPaused));
	backend.resume().unwrap();
}

#[test]
fn text_with_nul_is_rejected_before_prism() {
	let (script, id, _registry, prism) = scripted("Nul", 0);
	let backend = prism.create(id).unwrap();
	assert_eq!(backend.speak("a\0b"), Err(Error::InteriorNul));
	let long = format!("{}\0", "x".repeat(1000));
	assert_eq!(backend.speak(&long), Err(Error::InteriorNul));
	assert_eq!(script.spoken(), []);
	// Long text without a NUL goes through.
	backend.speak(&"y".repeat(1000)).unwrap();
	assert_eq!(script.spoken()[0].0.len(), 1000);
}

#[test]
fn voices_are_listed_and_selected() {
	let (_script, id, _registry, prism) = scripted("Voices", 0);
	let backend = prism.create(id).unwrap();
	assert_eq!(backend.voice_count(), Ok(VOICES.len()));
	assert_eq!(backend.voice_name(1).as_deref(), Ok("Beta"));
	assert_eq!(backend.voice_language(1).as_deref(), Ok("fr-FR"));
	assert_eq!(backend.voice_name(9), Err(Error::VoiceNotFound));
	// A name with a NUL cannot cross into C.
	assert_eq!(backend.voice_name(2), Err(Error::Internal));
	assert_eq!(backend.voices(), Err(Error::Internal));
	backend.set_voice(1).unwrap();
	assert_eq!(backend.voice(), Ok(1));
	assert_eq!(backend.set_voice(7), Err(Error::VoiceNotFound));
}

#[test]
fn synthesized_audio_arrives_in_order() {
	let (_script, id, _registry, prism) = scripted("Memory", 0);
	let backend = prism.create(id).unwrap();
	let mut chunks = Vec::new();
	backend
		.speak_to_memory("abcde", |chunk| {
			chunks.push((chunk.samples().to_vec(), chunk.channels(), chunk.sample_rate()));
		})
		.unwrap();
	// Five stereo frames in chunks of four, and the empty write skipped.
	assert_eq!(chunks.len(), 2);
	assert!(chunks.iter().all(|&(_, channels, rate)| channels == 2 && rate == 16_000));
	let samples: Vec<f32> = chunks.into_iter().flat_map(|(samples, ..)| samples).collect();
	let expected: Vec<f32> = b"abcde".iter().flat_map(|&b| [f32::from(b) / 255.0, -f32::from(b) / 255.0]).collect();
	assert_eq!(samples, expected);

	let buffer = backend.synthesize("xyz").unwrap();
	assert_eq!((buffer.frames(), buffer.channels(), buffer.sample_rate()), (3, 2, 16_000));
}

#[test]
fn a_sink_refuses_partial_frames() {
	let (_script, id, _registry, prism) = scripted("Bad format", 0);
	let backend = prism.create(id).unwrap();
	let mut called = false;
	assert_eq!(backend.speak_to_memory("bad format", |_| called = true), Err(Error::InvalidAudioFormat));
	assert!(!called);
}

#[test]
fn a_panicking_consumer_resumes_on_the_caller() {
	let (_script, id, _registry, prism) = scripted("Consumer panic", 0);
	let backend = prism.create(id).unwrap();
	let mut calls = 0;
	let result = panic::catch_unwind(AssertUnwindSafe(|| {
		backend.speak_to_memory("a long enough text", |_| {
			calls += 1;
			panic!("consumer");
		})
	}));
	assert!(result.is_err());
	// Delivery stopped at the panic.
	assert_eq!(calls, 1);
	// The backend is unharmed.
	backend.speak("still here").unwrap();
}

#[test]
fn a_panicking_backend_is_broken_from_then_on() {
	let (script, id, _registry, prism) = scripted("Backend panic", 0);
	let backend = prism.create(id).unwrap();
	assert_eq!(backend.speak("panic"), Err(Error::BackendEnteredUndefinedState));
	assert_eq!(backend.speak("after"), Err(Error::BackendEnteredUndefinedState));
	assert!(!backend.supports(Features::AVAILABLE));
	assert_eq!(script.spoken(), []);
	// Other instances are unaffected.
	let other = prism.create(id).unwrap();
	other.speak("fine").unwrap();
	drop(backend);
	assert_eq!(script.dropped.load(Ordering::SeqCst), 1);
}

#[test]
fn reentry_from_the_audio_callback_is_refused() {
	let (_script, id, _registry, prism) = scripted("Reentry", 0);
	let backend = prism.acquire(id).unwrap();
	// The callback cannot borrow `backend`, which is not Sync, but it can own another handle to the same instance.
	let other = prism.acquire(id).unwrap();
	let mut inner = None;
	let result = &mut inner;
	backend
		.speak_to_memory("ab", move |_| {
			if result.is_none() {
				*result = Some(other.speak("inside"));
			}
		})
		.unwrap();
	assert_eq!(inner, Some(Err(Error::Reentrant)));
}

#[test]
fn reentry_from_inside_a_backend_is_refused() {
	let (script, id, _registry, prism) = scripted("Backend reentry", 0);
	let backend = Arc::new(Mutex::new(prism.acquire(id).unwrap()));
	let result = Arc::new(Mutex::new(None));
	*script.on_speak.lock().unwrap() = Some(Box::new({
		let result = Arc::clone(&result);
		let prism_registry_backend = prism.acquire(id).unwrap();
		move || *result.lock().unwrap() = Some(prism_registry_backend.speak("again"))
	}));
	backend.lock().unwrap().speak("outer").unwrap();
	assert_eq!(*result.lock().unwrap(), Some(Err(Error::Reentrant)));
	assert_eq!(script.spoken(), [("outer".into(), false)]);
}

#[test]
fn uninitialized_backends_initialize_on_request() {
	let (script, id, _registry, prism) = scripted("Uninitialized", 0);
	script.fail_initialize.store(true, Ordering::SeqCst);
	let pending = prism.create_uninitialized(id).unwrap();
	assert_eq!(pending.name(), "Uninitialized");
	assert!(pending.features().contains(Features::AVAILABLE | Features::SPEAK));
	assert_eq!(pending.initialize().err(), Some(Error::BackendNotAvailable));
	assert_eq!(prism.create(id).err(), Some(Error::BackendNotAvailable));
	script.fail_initialize.store(false, Ordering::SeqCst);
	let backend = prism.create_uninitialized(id).unwrap().initialize().unwrap();
	backend.speak("ready").unwrap();
}

#[test]
fn unknown_identifiers_are_not_found() {
	let prism = Prism::new().unwrap();
	let id = BackendId::from_raw(0x1234).unwrap();
	assert_eq!(prism.create(id).err(), Some(Error::BackendNotFound));
	assert_eq!(prism.acquire(id).err(), Some(Error::BackendNotFound));
	assert!(prism.backend(id).is_none());
	assert!(!prism.has_backend(id));
}

#[test]
fn registry_queries_find_custom_backends() {
	let (_script, id, _registry, prism) = scripted("Findable", 7);
	assert_eq!(prism.find_backend("Findable"), Some(id));
	assert_eq!(prism.find_backend("findable"), None);
	assert_eq!(prism.find_backend("Find\0able"), None);
	let info = prism.backend(id).unwrap();
	assert_eq!((info.id(), info.name(), info.priority()), (id, "Findable", 7));
	assert!(prism.backends().iter().any(|info| info.id() == id));
	assert!(prism.has_backend(id));
	// The global registry does not have it.
	assert_eq!(Prism::new().unwrap().find_backend("Findable"), None);
}

/// A backend that always initializes, registered under the backends a test is about so that `create_best` never
/// falls through to a built-in one: on macOS, those wait for the main thread, which `cargo test` never lets run.
struct Fallback;

impl CustomBackend for Fallback {
	const FEATURES: Features = Features::SPEAK;

	fn speak(&mut self, _text: &str, _interrupt: bool) -> Result<()> {
		Ok(())
	}
}

#[test]
fn create_best_takes_the_highest_priority_that_initializes() {
	let script = Arc::new(Script::default());
	let mut builder = RegistryBuilder::new().unwrap();
	let _best = builder
		.add_backend("Best", 100_000, {
			let script = Arc::clone(&script);
			move || Some(Scripted { script: Arc::clone(&script), rate: 0.5, voice: 0 })
		})
		.unwrap();
	let _fallback = builder.add_backend("Fallback", 50_000, || Some(Fallback)).unwrap();
	let registry = builder.build().unwrap();
	let prism = Prism::builder().registry(&registry).build().unwrap();
	assert_eq!(prism.create_best().unwrap().name(), "Best");
	script.fail_initialize.store(true, Ordering::SeqCst);
	assert_eq!(prism.create_best().unwrap().name(), "Fallback");
}

#[test]
fn explicit_selection_only_backends_are_never_best() {
	struct Hidden;
	impl CustomBackend for Hidden {
		const FEATURES: Features = Features::SPEAK.union(Features::EXPLICIT_SELECTION_ONLY);
		fn speak(&mut self, _text: &str, _interrupt: bool) -> Result<()> {
			Ok(())
		}
	}
	let mut builder = RegistryBuilder::new().unwrap();
	let hidden = builder.add_backend("Hidden", 200_000, || Some(Hidden)).unwrap();
	let _visible = builder.add_backend("Visible", 100_000, || Some(Fallback)).unwrap();
	let registry = builder.build().unwrap();
	let prism = Prism::builder().registry(&registry).build().unwrap();
	assert_eq!(prism.create_best().unwrap().name(), "Visible");
	assert_eq!(prism.create(hidden).unwrap().name(), "Hidden");
}

#[test]
fn a_factory_that_declines_or_panics_fails_creation() {
	struct Never;
	impl CustomBackend for Never {
		const FEATURES: Features = Features::SPEAK;
	}
	let mut builder = RegistryBuilder::new().unwrap();
	let declines = builder.add_backend("Declines", 0, || None::<Never>).unwrap();
	let panics = builder.add_backend("Panics", 0, || -> Option<Never> { panic!("factory") }).unwrap();
	let registry = builder.build().unwrap();
	let prism = Prism::builder().registry(&registry).build().unwrap();
	assert_eq!(prism.create(declines).err(), Some(Error::BackendNotAvailable));
	assert_eq!(prism.create(panics).err(), Some(Error::BackendNotAvailable));
	assert_eq!(prism.acquire(panics).err(), Some(Error::BackendNotAvailable));
}

/// Counts drops of a factory.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
	fn drop(&mut self) {
		let _ = self.0.fetch_add(1, Ordering::SeqCst);
	}
}

#[test]
fn the_factory_lives_until_the_registry_and_its_instances_are_gone() {
	let drops = Arc::new(AtomicUsize::new(0));
	let script = Arc::new(Script::default());
	let mut builder = RegistryBuilder::new().unwrap();
	let id = builder
		.add_backend("Lifetimes", 0, {
			let counted = Counted(Arc::clone(&drops));
			let script = Arc::clone(&script);
			move || {
				let _keep = &counted;
				Some(Scripted { script: Arc::clone(&script), rate: 0.5, voice: 0 })
			}
		})
		.unwrap();
	let registry = builder.build().unwrap();
	let prism = Prism::builder().registry(&registry).build().unwrap();
	let backend = prism.create(id).unwrap();
	drop(prism);
	drop(registry);
	// The backend outlives the context and registry, and the factory outlives the backend.
	backend.speak("after the context").unwrap();
	assert_eq!(drops.load(Ordering::SeqCst), 0);
	drop(backend);
	assert_eq!(script.dropped.load(Ordering::SeqCst), 1);
	assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn rejected_registrations_drop_the_factory_at_once() {
	struct BothKinds;
	impl CustomBackend for BothKinds {
		const FEATURES: Features = Features::SCREEN_READER.union(Features::SPEECH_ENGINE);
	}
	struct Plain;
	impl CustomBackend for Plain {
		const FEATURES: Features = Features::empty();
	}
	let drops = Arc::new(AtomicUsize::new(0));
	let factory = |drops: &Arc<AtomicUsize>| {
		let counted = Counted(Arc::clone(drops));
		move || {
			let _keep = &counted;
			Some(Plain)
		}
	};
	let mut builder = RegistryBuilder::new().unwrap();
	let _first = builder.add_backend("Taken", 0, factory(&drops)).unwrap();
	assert_eq!(builder.add_backend("Taken", 0, factory(&drops)), Err(Error::InvalidOperation));
	assert_eq!(drops.load(Ordering::SeqCst), 1);
	assert_eq!(builder.add_backend("", 0, factory(&drops)), Err(Error::InvalidParam));
	assert_eq!(builder.add_backend("Na\0me", 0, factory(&drops)), Err(Error::InteriorNul));
	assert!(matches!(builder.add_backend("Too high", u32::MAX, factory(&drops)), Err(Error::InvalidArgument(_))));
	assert!(matches!(builder.add_backend("Both", 0, || Some(BothKinds)), Err(Error::InvalidArgument(_))));
	assert_eq!(drops.load(Ordering::SeqCst), 4);
	// The builder still works, and dropping it releases the one registration that succeeded.
	drop(builder);
	assert_eq!(drops.load(Ordering::SeqCst), 5);
}

#[test]
fn shared_handles_share_one_instance() {
	let (script, id, registry, prism) = scripted("Shared", 0);
	let first = prism.acquire(id).unwrap();
	let second = prism.acquire(id).unwrap();
	assert!(first.is_shared() && second.is_shared());
	first.set_rate(0.75).unwrap();
	assert!((second.rate().unwrap() - 0.75).abs() < f32::EPSILON);
	assert_eq!(script.made.load(Ordering::SeqCst), 1);
	// A second context on the same registry shares it too.
	let other_context = Prism::builder().registry(&registry).build().unwrap();
	let third = other_context.acquire(id).unwrap();
	assert!((third.rate().unwrap() - 0.75).abs() < f32::EPSILON);
	// A created backend is separate.
	let private = prism.create(id).unwrap();
	assert!((private.rate().unwrap() - 0.5).abs() < f32::EPSILON);
	drop((first, second, third));
	// With every handle gone, the next acquire makes a new instance.
	let fresh = prism.acquire(id).unwrap();
	assert!((fresh.rate().unwrap() - 0.5).abs() < f32::EPSILON);
}

#[test]
fn acquire_best_shares_with_acquire() {
	let (script, id, _registry, prism) = scripted("Shared best", 100_000);
	let best = prism.acquire_best().unwrap();
	let by_id = prism.acquire(id).unwrap();
	assert_eq!(best.name(), "Shared best");
	best.set_rate(0.1).unwrap();
	assert!((by_id.rate().unwrap() - 0.1).abs() < f32::EPSILON);
	assert_eq!(script.made.load(Ordering::SeqCst), 1);
}

#[test]
fn calls_through_shared_handles_on_many_threads_never_overlap() {
	let (script, id, registry, _prism) = scripted("Concurrent", 0);
	thread::scope(|scope| {
		for thread_index in 0..8 {
			let registry = &registry;
			let _thread = scope.spawn(move || {
				// Each thread with its own context and handle, all to one instance.
				let prism = Prism::builder().registry(registry).build().unwrap();
				let backend = prism.acquire(id).unwrap();
				for i in 0..50 {
					backend.speak(&format!("{thread_index}/{i}")).unwrap();
					let _ = backend.rate().unwrap();
				}
			});
		}
	});
	assert!(!script.overlapped.load(Ordering::SeqCst));
	assert_eq!(script.spoken().len(), 8 * 50);
}

#[test]
fn factories_run_concurrently_and_instances_stay_separate() {
	let (script, id, registry, _prism) = scripted("Factories", 0);
	thread::scope(|scope| {
		for _ in 0..8 {
			let registry = &registry;
			let _thread = scope.spawn(move || {
				let prism = Prism::builder().registry(registry).build().unwrap();
				for _ in 0..20 {
					prism.create(id).unwrap().speak("x").unwrap();
				}
			});
		}
	});
	assert_eq!(script.made.load(Ordering::SeqCst), 160);
	assert_eq!(script.dropped.load(Ordering::SeqCst), 160);
}

#[test]
fn a_backend_moves_between_threads() {
	let (script, id, _registry, prism) = scripted("Moving", 0);
	let backend = prism.create(id).unwrap();
	let backend = thread::spawn(move || {
		backend.speak("there").unwrap();
		backend
	})
	.join()
	.unwrap();
	backend.speak("back").unwrap();
	thread::spawn(move || drop(backend)).join().unwrap();
	assert_eq!(script.spoken().len(), 2);
	assert_eq!(script.dropped.load(Ordering::SeqCst), 1);
}

#[test]
fn raw_handles_round_trip() {
	let (script, id, _registry, prism) = scripted("Raw", 0);
	let backend = prism.create(id).unwrap();
	let raw = core::ptr::NonNull::new(backend.into_raw()).unwrap();
	// SAFETY: the handle came from into_raw on a private backend, and is given back once.
	let backend = unsafe { prismer::Backend::from_raw(raw) };
	backend.speak("round trip").unwrap();
	drop(backend);
	assert_eq!(script.dropped.load(Ordering::SeqCst), 1);
}

#[test]
fn acquiring_inside_initialize_is_refused() {
	use std::sync::OnceLock;

	static CONTEXT: OnceLock<Prism> = OnceLock::new();
	static OUTCOME: Mutex<Vec<Option<Error>>> = Mutex::new(Vec::new());

	struct Greedy;
	impl CustomBackend for Greedy {
		const FEATURES: Features = Features::SPEAK;

		fn initialize(&mut self) -> Result<()> {
			let prism = CONTEXT.get().unwrap();
			let id = prism.find_backend("Greedy").unwrap();
			// prism holds this instance's initialization lock: acquiring would take it again.
			let best = prism.acquire_best().err();
			let by_id = prism.acquire(id).err();
			// Making new instances takes no lock this thread holds.
			let created = prism.create(BackendId::NO_SPEECH).err();
			OUTCOME.lock().unwrap().extend([best, by_id, created]);
			Ok(())
		}

		fn speak(&mut self, _text: &str, _interrupt: bool) -> Result<()> {
			Ok(())
		}
	}

	let mut builder = RegistryBuilder::new().unwrap();
	let id = builder.add_backend("Greedy", 300_000, || Some(Greedy)).unwrap();
	let registry = builder.build().unwrap();
	assert!(CONTEXT.set(Prism::builder().registry(&registry).build().unwrap()).is_ok());
	let backend = CONTEXT.get().unwrap().acquire(id).unwrap();
	backend.speak("initialized").unwrap();
	assert_eq!(*OUTCOME.lock().unwrap(), [Some(Error::Reentrant), Some(Error::Reentrant), None]);
}

#[test]
fn a_context_dropped_inside_a_backend_shuts_down_elsewhere() {
	static SLOT: Mutex<Option<Prism>> = Mutex::new(None);

	struct Dropper;
	impl CustomBackend for Dropper {
		const FEATURES: Features = Features::SPEAK;

		fn is_available(&mut self) -> bool {
			// The availability poll thread calls this: dropping the context here must not join that thread from
			// itself.
			drop(SLOT.lock().unwrap().take());
			true
		}
	}

	let mut builder = RegistryBuilder::new().unwrap();
	let _id = builder.add_backend("Dropper", 0, || Some(Dropper)).unwrap();
	let registry = builder.build().unwrap();
	let prism = Prism::builder()
		.registry(&registry)
		.poll_interval(std::time::Duration::from_millis(5))
		.on_availability(|_| {})
		.build()
		.unwrap();
	*SLOT.lock().unwrap() = Some(prism);
	let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
	while SLOT.lock().unwrap().is_some() {
		assert!(std::time::Instant::now() < deadline);
		thread::sleep(std::time::Duration::from_millis(5));
	}
	// Give the shutdown thread time to finish, which it would not if it had been the poll thread.
	thread::sleep(std::time::Duration::from_millis(100));
}

#[test]
fn reporting_already_initialized_counts_as_success() {
	struct Eager;
	impl CustomBackend for Eager {
		const FEATURES: Features = Features::SPEAK;

		fn initialize(&mut self) -> Result<()> {
			Err(Error::AlreadyInitialized)
		}

		fn speak(&mut self, _text: &str, _interrupt: bool) -> Result<()> {
			Ok(())
		}
	}

	let mut builder = RegistryBuilder::new().unwrap();
	let id = builder.add_backend("Eager", 0, || Some(Eager)).unwrap();
	let registry = builder.build().unwrap();
	let prism = Prism::builder().registry(&registry).build().unwrap();
	prism.create(id).unwrap().speak("usable").unwrap();
	prism.acquire(id).unwrap().speak("usable").unwrap();
}
