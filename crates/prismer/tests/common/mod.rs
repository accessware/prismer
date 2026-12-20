//! A scriptable custom backend shared by the integration tests.

#![allow(dead_code, reason = "each test binary uses part of this module")]

use std::sync::{
	Arc, Mutex, PoisonError,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

use prismer::{AudioSink, CustomBackend, Error, Features, Prism, Registry, RegistryBuilder, Result};

/// What a [`Scripted`] backend records, and how it behaves, shared with the test that registered it.
#[derive(Default)]
pub(crate) struct Script {
	/// Every text spoken, with whether it interrupted.
	pub(crate) spoken: Mutex<Vec<(String, bool)>>,
	/// Whether `is_available` reports the backend available.
	pub(crate) unavailable: AtomicBool,
	/// Whether `initialize` fails.
	pub(crate) fail_initialize: AtomicBool,
	/// How many instances the factory has made.
	pub(crate) made: AtomicUsize,
	/// How many backend values have been dropped.
	pub(crate) dropped: AtomicUsize,
	/// Set while a method runs, to detect overlapping calls on one instance.
	pub(crate) busy: AtomicBool,
	/// Set if two calls on one instance ever overlapped.
	pub(crate) overlapped: AtomicBool,
	/// Run inside `speak`, to try things from inside a backend.
	pub(crate) on_speak: Mutex<Option<Box<dyn FnMut() + Send>>>,
}

impl Script {
	pub(crate) fn spoken(&self) -> Vec<(String, bool)> {
		self.spoken.lock().unwrap_or_else(PoisonError::into_inner).clone()
	}
}

/// A custom backend that records what it is asked to do, per [`Script`].
pub(crate) struct Scripted {
	pub(crate) script: Arc<Script>,
	pub(crate) rate: f32,
	pub(crate) voice: usize,
}

impl Drop for Scripted {
	fn drop(&mut self) {
		let _ = self.script.dropped.fetch_add(1, Ordering::SeqCst);
	}
}

/// Voices the scripted backend offers: a name and a language each. The third has a NUL in its name.
pub(crate) const VOICES: [(&str, &str); 3] = [("Alpha", "en-US"), ("Beta", "fr-FR"), ("Gam\0ma", "de-DE")];

/// Marks a script busy for the life of the returned guard, noting any overlap.
fn enter(script: &Script) -> Busy<'_> {
	if script.busy.swap(true, Ordering::SeqCst) {
		script.overlapped.store(true, Ordering::SeqCst);
	}
	Busy(&script.busy)
}

struct Busy<'a>(&'a AtomicBool);

impl Drop for Busy<'_> {
	fn drop(&mut self) {
		self.0.store(false, Ordering::SeqCst);
	}
}

impl CustomBackend for Scripted {
	const FEATURES: Features = Features::SPEAK
		.union(Features::SPEAK_TO_MEMORY)
		.union(Features::OUTPUT)
		.union(Features::STOP)
		.union(Features::PAUSE)
		.union(Features::RESUME)
		.union(Features::SET_RATE)
		.union(Features::GET_RATE)
		.union(Features::COUNT_VOICES)
		.union(Features::GET_VOICE_NAME)
		.union(Features::GET_VOICE_LANGUAGE)
		.union(Features::SET_VOICE)
		.union(Features::GET_VOICE)
		// Declared but left at the default implementation.
		.union(Features::IS_SPEAKING)
		.union(Features::SPEECH_ENGINE);

	fn is_available(&mut self) -> bool {
		!self.script.unavailable.load(Ordering::SeqCst)
	}

	fn initialize(&mut self) -> Result<()> {
		if self.script.fail_initialize.load(Ordering::SeqCst) { Err(Error::BackendNotAvailable) } else { Ok(()) }
	}

	fn speak(&mut self, text: &str, interrupt: bool) -> Result<()> {
		let _busy = enter(&self.script);
		assert_ne!(text, "panic", "asked to panic");
		let hook = self.script.on_speak.lock().unwrap_or_else(PoisonError::into_inner).take();
		if let Some(mut hook) = hook {
			hook();
		}
		std::thread::yield_now();
		self.script.spoken.lock().unwrap_or_else(PoisonError::into_inner).push((text.to_owned(), interrupt));
		Ok(())
	}

	fn speak_to_memory(&mut self, text: &str, sink: &mut AudioSink<'_>) -> Result<()> {
		let _busy = enter(&self.script);
		if text == "bad format" {
			return sink.write(&[0.0; 3], 2, 16_000);
		}
		// One stereo frame per byte of text, in chunks of up to four frames.
		let frames: Vec<f32> = text.bytes().flat_map(|b| [f32::from(b) / 255.0, -f32::from(b) / 255.0]).collect();
		for chunk in frames.chunks(8) {
			sink.write(chunk, 2, 16_000)?;
		}
		sink.write(&[], 2, 16_000)
	}

	fn output(&mut self, text: &str, interrupt: bool) -> Result<()> {
		self.speak(text, interrupt)
	}

	fn stop(&mut self) -> Result<()> {
		Ok(())
	}

	fn pause(&mut self) -> Result<()> {
		Ok(())
	}

	fn resume(&mut self) -> Result<()> {
		Ok(())
	}

	fn set_rate(&mut self, rate: f32) -> Result<()> {
		let _busy = enter(&self.script);
		self.rate = rate;
		Ok(())
	}

	fn rate(&mut self) -> Result<f32> {
		let _busy = enter(&self.script);
		Ok(self.rate)
	}

	fn voice_count(&mut self) -> Result<usize> {
		Ok(VOICES.len())
	}

	fn voice_name(&mut self, index: usize) -> Result<String> {
		VOICES.get(index).map(|voice| voice.0.to_owned()).ok_or(Error::VoiceNotFound)
	}

	fn voice_language(&mut self, index: usize) -> Result<String> {
		VOICES.get(index).map(|voice| voice.1.to_owned()).ok_or(Error::VoiceNotFound)
	}

	fn set_voice(&mut self, index: usize) -> Result<()> {
		if index < VOICES.len() {
			self.voice = index;
			Ok(())
		} else {
			Err(Error::VoiceNotFound)
		}
	}

	fn voice(&mut self) -> Result<usize> {
		Ok(self.voice)
	}
}

/// Builds a registry holding one scripted backend, and a context using it.
pub(crate) fn scripted(name: &str, priority: u32) -> (Arc<Script>, prismer::BackendId, Registry, Prism) {
	let script = Arc::new(Script::default());
	let mut builder = RegistryBuilder::new().unwrap();
	let id = builder
		.add_backend(name, priority, {
			let script = Arc::clone(&script);
			move || {
				let _ = script.made.fetch_add(1, Ordering::SeqCst);
				Some(Scripted { script: Arc::clone(&script), rate: 0.5, voice: 0 })
			}
		})
		.unwrap();
	let registry = builder.build().unwrap();
	let prism = Prism::builder().registry(&registry).build().unwrap();
	(script, id, registry, prism)
}
