//! Speaks a line of text through the best available backend, then waits for it to finish.
//!
//! Run with `cargo run --example speak -- "some text"`.

use std::{env, error::Error, thread, time::Duration};

use prismer::{Features, Prism};

fn main() -> Result<(), Box<dyn Error>> {
	let text = env::args().nth(1).unwrap_or_else(|| "Hello from Rust!".to_owned());
	let prism = Prism::new()?;
	println!("prism {}", prismer::version_string());
	for info in prism.backends() {
		println!("  {:<24} priority {:>3}  {}", info.name(), info.priority(), info.id());
	}
	let backend = prism.create_best()?;
	println!("using backend: {}", backend.name());
	backend.speak(&text)?;
	if backend.supports(Features::IS_SPEAKING) {
		// Give speech a moment to start, then wait for it to end.
		thread::sleep(Duration::from_millis(200));
		while backend.is_speaking()? {
			thread::sleep(Duration::from_millis(50));
		}
	} else {
		// A screen reader speaks on its own schedule; keep the process alive long enough for it to be heard.
		thread::sleep(Duration::from_secs(3));
	}
	Ok(())
}
