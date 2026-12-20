//! Registers a backend written in Rust, then uses it through prism like any other.

use std::{
	error::Error,
	sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	},
};

use prismer::{AudioSink, CustomBackend, Features, Prism, RegistryBuilder};

/// A backend that prints instead of speaking, and "synthesizes" a short tone.
struct Printer {
	rate: f32,
}

impl CustomBackend for Printer {
	// Exactly the operations implemented below, and what kind of backend this is.
	const FEATURES: Features = Features::SPEAK
		.union(Features::SPEAK_TO_MEMORY)
		.union(Features::STOP)
		.union(Features::SET_RATE)
		.union(Features::GET_RATE)
		.union(Features::SPEECH_ENGINE);

	fn speak(&mut self, text: &str, interrupt: bool) -> prismer::Result<()> {
		println!("[printer, rate {:.2}{}] {text}", self.rate, if interrupt { ", interrupting" } else { "" });
		Ok(())
	}

	fn speak_to_memory(&mut self, text: &str, sink: &mut AudioSink<'_>) -> prismer::Result<()> {
		// One 10 ms beep per character, at 16 kHz mono.
		let beep: Vec<f32> = (0..160_u16).map(|i| (f32::from(i) * 0.2).sin() * 0.5).collect();
		for _ in text.chars() {
			sink.write(&beep, 1, 16_000)?;
		}
		Ok(())
	}

	fn stop(&mut self) -> prismer::Result<()> {
		println!("[printer] stop");
		Ok(())
	}

	fn set_rate(&mut self, rate: f32) -> prismer::Result<()> {
		self.rate = rate;
		Ok(())
	}

	fn rate(&mut self) -> prismer::Result<f32> {
		Ok(self.rate)
	}
}

fn main() -> Result<(), Box<dyn Error>> {
	let instances = Arc::new(AtomicUsize::new(0));
	let mut builder = RegistryBuilder::new()?;
	let id = builder.add_backend("Example Printer", 10, {
		let instances = Arc::clone(&instances);
		move || {
			let _ = instances.fetch_add(1, Ordering::Relaxed);
			Some(Printer { rate: 0.5 })
		}
	})?;
	let registry = builder.build()?;
	let prism = Prism::builder().registry(&registry).build()?;
	println!("registered {id} among {} backends", prism.backends().len());

	let backend = prism.create(id)?;
	println!("using {}, which supports {:?}", backend.name(), backend.features()?);
	backend.set_rate(0.8)?;
	backend.speak_interrupting("Hello from a custom backend")?;
	backend.speak("Written in Rust")?;
	backend.stop()?;

	let audio = backend.synthesize("Beep")?;
	println!("synthesized {} frames at {} Hz", audio.frames(), audio.sample_rate());
	println!("the factory made {} instance(s)", instances.load(Ordering::Relaxed));
	Ok(())
}
