//! Follows backends becoming available or unavailable, such as a screen reader starting or exiting, and always speaks
//! through the best one available.
//!
//! Run it, then start or quit a screen reader. Press Enter to speak through the current choice, or Ctrl+C to stop.

use std::{
	error::Error,
	io::{self, BufRead},
	sync::mpsc,
	time::Duration,
};

use prismer::{AvailabilityEvent, Backend, Prism};

fn main() -> Result<(), Box<dyn Error>> {
	let (notify, notifications) = mpsc::channel();
	let prism = Prism::builder()
		.poll_interval(Duration::from_millis(500))
		.on_availability(move |event| {
			// The hook runs on prism's poll thread, so it only reports; the main thread acts.
			if let AvailabilityEvent::Changed { name, available, .. } = event {
				println!("{name} became {}", if available { "available" } else { "unavailable" });
			}
			let _unsent = notify.send(());
		})
		.build()?;

	let mut backend = prism.create_best()?;
	println!("speaking through {}", backend.name());
	for line in io::stdin().lock().lines() {
		let line = line?;
		// The baseline, or any change since the last line, may mean a better backend is available now.
		if notifications.try_iter().count() > 0 {
			backend = choose(&prism, backend)?;
		}
		let text = if line.trim().is_empty() { "Nothing to say" } else { line.trim() };
		backend.speak_interrupting(text)?;
	}
	Ok(())
}

/// Switches to the best backend available, if it differs from the current one.
fn choose(prism: &Prism, current: Backend) -> prismer::Result<Backend> {
	let best = prism.create_best()?;
	if best.name() == current.name() {
		return Ok(current);
	}
	println!("switching from {} to {}", current.name(), best.name());
	Ok(best)
}
