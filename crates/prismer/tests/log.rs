//! Logging is process-wide, so these tests take turns.

use std::{
	sync::{
		Arc, Mutex, MutexGuard, PoisonError,
		atomic::{AtomicUsize, Ordering},
	},
	time::{Duration, Instant},
};

use prismer::{
	BackendId, Error, Prism,
	log::{self, Level, LevelFilter},
};

static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
	TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

type Seen = Arc<Mutex<Vec<(Level, String, String)>>>;

fn collect() -> Seen {
	let seen: Seen = Arc::default();
	let sink = Arc::clone(&seen);
	log::set_handler(move |record| {
		sink.lock().unwrap().push((record.level(), record.source().to_owned(), record.message().to_owned()));
	})
	.unwrap();
	seen
}

fn contains(seen: &Seen, source: &str, message: &str) -> bool {
	seen.lock().unwrap().iter().any(|(_, s, m)| s == source && m == message)
}

#[test]
fn messages_reach_the_handler() {
	let _turn = turn();
	let seen = collect();
	log::set_level(LevelFilter::Info);
	log::emit(Level::Warn, "test", "hello").unwrap();
	log::emit(Level::Debug, "test", "filtered").unwrap();
	log::flush();
	assert!(contains(&seen, "test", "hello"));
	assert!(!contains(&seen, "test", "filtered"));
	assert_eq!(log::emit(Level::Info, "te\0st", "x"), Err(Error::InteriorNul));
	log::clear_handler();
	log::emit(Level::Warn, "test", "after clear").unwrap();
	log::flush();
	assert!(!contains(&seen, "test", "after clear"));
}

/// Counts drops of a handler.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
	fn drop(&mut self) {
		let _ = self.0.fetch_add(1, Ordering::SeqCst);
	}
}

#[test]
fn a_replaced_handler_is_dropped() {
	let _turn = turn();
	let drops = Arc::new(AtomicUsize::new(0));
	let counted = Counted(Arc::clone(&drops));
	log::set_handler(move |_| {
		let _keep = &counted;
	})
	.unwrap();
	log::set_level(LevelFilter::Trace);
	log::emit(Level::Info, "test", "to the first").unwrap();
	log::flush();
	let seen = collect();
	log::flush();
	assert_eq!(drops.load(Ordering::SeqCst), 1);
	log::emit(Level::Info, "test", "to the second").unwrap();
	log::flush();
	assert!(contains(&seen, "test", "to the second"));
	log::clear_handler();
}

#[test]
fn the_handler_may_call_into_prism() {
	let _turn = turn();
	let prism = Prism::new().unwrap();
	let backend = Mutex::new(prism.create(BackendId::NO_SPEECH).unwrap());
	let handled = Arc::new(AtomicUsize::new(0));
	log::set_handler({
		let handled = Arc::clone(&handled);
		move |record| {
			if record.source() != "reentry" {
				return;
			}
			// Everything prism forbids on its own logging thread is fine here.
			log::flush();
			log::emit(Level::Info, "from the handler", "nested").unwrap();
			log::set_level(LevelFilter::Trace);
			backend.lock().unwrap().speak("from the log handler").unwrap();
			let _ = handled.fetch_add(1, Ordering::SeqCst);
		}
	})
	.unwrap();
	log::set_level(LevelFilter::Trace);
	log::emit(Level::Info, "reentry", "go").unwrap();
	log::flush();
	assert_eq!(handled.load(Ordering::SeqCst), 1);
	log::clear_handler();
}

#[test]
fn a_panicking_handler_is_removed() {
	let _turn = turn();
	let drops = Arc::new(AtomicUsize::new(0));
	let calls = Arc::new(AtomicUsize::new(0));
	log::set_handler({
		let counted = Counted(Arc::clone(&drops));
		let calls = Arc::clone(&calls);
		move |record| {
			let _keep = &counted;
			if record.source() == "panic" {
				let _ = calls.fetch_add(1, Ordering::SeqCst);
				panic!("handler");
			}
		}
	})
	.unwrap();
	log::set_level(LevelFilter::Trace);
	log::emit(Level::Error, "panic", "first").unwrap();
	log::flush();
	log::emit(Level::Error, "panic", "second").unwrap();
	log::flush();
	assert_eq!(calls.load(Ordering::SeqCst), 1);
	let deadline = Instant::now() + Duration::from_secs(5);
	while drops.load(Ordering::SeqCst) == 0 {
		assert!(Instant::now() < deadline);
		std::thread::sleep(Duration::from_millis(5));
	}
}
