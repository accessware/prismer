//! Synthesizes text to a WAV file with the first backend that can.
//!
//! Run with `cargo run --example synthesize -- "some text" out.wav`.

use std::{env, error::Error, fs::File, io::Write};

use prismer::{Features, Prism};

fn main() -> Result<(), Box<dyn Error>> {
	let mut args = env::args().skip(1);
	let text = args.next().unwrap_or_else(|| "Hello from Rust!".to_owned());
	let path = args.next().unwrap_or_else(|| "speech.wav".to_owned());

	let prism = Prism::new()?;
	// Only some backends synthesize to memory; screen readers never do. Try them in priority order.
	let backend = prism
		.backends()
		.iter()
		.filter_map(|info| prism.create_uninitialized(info.id()).ok())
		.filter(|backend| backend.features().contains(Features::SPEAK_TO_MEMORY | Features::AVAILABLE))
		.find_map(|backend| backend.initialize().ok())
		.ok_or("no backend here can synthesize to memory")?;
	println!("synthesizing with {}", backend.name());

	let audio = backend.synthesize(&text)?;
	if audio.is_empty() {
		return Err("the backend produced no audio".into());
	}
	println!("{} frames, {} channel(s), {} Hz", audio.frames(), audio.channels(), audio.sample_rate());
	write_wav(&path, audio.samples(), audio.channels(), audio.sample_rate())?;
	println!("wrote {path}");
	Ok(())
}

/// Writes 32-bit float samples as a WAV file.
fn write_wav(path: &str, samples: &[f32], channels: usize, sample_rate: usize) -> Result<(), Box<dyn Error>> {
	let channels = u16::try_from(channels)?;
	let sample_rate = u32::try_from(sample_rate)?;
	let data_len = u32::try_from(samples.len() * 4)?;
	let mut file = File::create(path)?;
	file.write_all(b"RIFF")?;
	file.write_all(&(36 + data_len).to_le_bytes())?;
	file.write_all(b"WAVEfmt ")?;
	file.write_all(&16_u32.to_le_bytes())?;
	// Format 3 is IEEE float.
	file.write_all(&3_u16.to_le_bytes())?;
	file.write_all(&channels.to_le_bytes())?;
	file.write_all(&sample_rate.to_le_bytes())?;
	file.write_all(&(sample_rate * u32::from(channels) * 4).to_le_bytes())?;
	file.write_all(&(channels * 4).to_le_bytes())?;
	file.write_all(&32_u16.to_le_bytes())?;
	file.write_all(b"data")?;
	file.write_all(&data_len.to_le_bytes())?;
	for sample in samples {
		file.write_all(&sample.to_le_bytes())?;
	}
	Ok(())
}
