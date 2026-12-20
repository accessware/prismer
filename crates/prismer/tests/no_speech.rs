//! prism's own `NoSpeech` backend, which every build has, exercises the paths through a built-in backend.

use prismer::{BackendId, Error, Features, Prism};

#[test]
fn no_speech_speaks_and_synthesizes_silence() {
	let prism = Prism::new().unwrap();
	let info = prism.backend(BackendId::NO_SPEECH).expect("every prism build has NoSpeech");
	assert!(prism.backends().iter().any(|listed| listed.id() == BackendId::NO_SPEECH));
	assert_eq!(prism.find_backend(info.name()), Some(BackendId::NO_SPEECH));
	let backend = prism.create(BackendId::NO_SPEECH).unwrap();
	assert_eq!(backend.name(), info.name());
	let features = backend.features().unwrap();
	assert!(features.contains(Features::SPEAK));
	assert!(features.contains(Features::EXPLICIT_SELECTION_ONLY));
	backend.speak("Hello").unwrap();
	backend.stop().unwrap();
	if features.contains(Features::SPEAK_TO_MEMORY) {
		let audio = backend.synthesize("Hello").unwrap();
		assert!(audio.channels() >= 1);
		assert!(audio.samples().iter().all(|&sample| sample == 0.0));
	}
	assert_eq!(backend.speak("a\0b"), Err(Error::InteriorNul));
}

#[test]
fn backends_outlive_their_context() {
	let prism = Prism::new().unwrap();
	let backend = prism.create(BackendId::NO_SPEECH).unwrap();
	let shared = prism.acquire(BackendId::NO_SPEECH).unwrap();
	drop(prism);
	backend.speak("still works").unwrap();
	shared.speak("so does this").unwrap();
}

#[test]
fn version_is_reported() {
	let version = prismer::version();
	assert_ne!(prismer::version_string(), "");
	assert!(prismer::version_string().starts_with(&version.to_string()));
}
