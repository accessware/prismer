//! Which types may cross or be shared between threads, checked at compile time.
//!
//! Each negative check fails to compile, with an ambiguity error, if the type gains the trait.

#![allow(dead_code, reason = "the checks are only compiled")]

use prismer::{
	AudioBuffer, AudioChunk, AudioSink, AvailabilityEvent, Backend, BackendId, BackendInfo, Error, Features, Prism,
	PrismBuilder, Registry, RegistryBuilder, UninitializedBackend, Voice, log,
};

const fn send<T: Send + ?Sized>() {}
const fn sync<T: Sync + ?Sized>() {}

const _: () = {
	send::<Prism>();
	sync::<Prism>();
	send::<PrismBuilder>();
	send::<Registry>();
	sync::<Registry>();
	send::<RegistryBuilder>();
	sync::<RegistryBuilder>();
	send::<Backend>();
	send::<UninitializedBackend>();
	send::<AudioSink<'static>>();
	send::<AudioChunk<'static>>();
	sync::<AudioChunk<'static>>();
	send::<AudioBuffer>();
	sync::<AudioBuffer>();
	send::<Error>();
	sync::<Error>();
	send::<Features>();
	sync::<Features>();
	send::<BackendId>();
	sync::<BackendId>();
	send::<BackendInfo<'static>>();
	sync::<BackendInfo<'static>>();
	send::<AvailabilityEvent<'static>>();
	sync::<AvailabilityEvent<'static>>();
	send::<Voice>();
	sync::<Voice>();
	send::<log::Record<'static>>();
	sync::<log::Record<'static>>();
};

/// Implemented for every type with `()`, and for `Sync` types also with `Invalid`, so naming the method without the
/// parameter is ambiguous exactly when the type is `Sync`.
trait AmbiguousIfSync<A> {
	fn check() {}
}
impl<T: ?Sized> AmbiguousIfSync<()> for T {}
struct Invalid;
impl<T: ?Sized + Sync> AmbiguousIfSync<Invalid> for T {}

/// As [`AmbiguousIfSync`], for `Send`.
trait AmbiguousIfSend<A> {
	fn check() {}
}
impl<T: ?Sized> AmbiguousIfSend<()> for T {}
impl<T: ?Sized + Send> AmbiguousIfSend<Invalid> for T {}

const _: fn() = || {
	// One thread at a time uses a backend: its calls are serialized by being !Sync.
	<Backend as AmbiguousIfSync<_>>::check();
	<UninitializedBackend as AmbiguousIfSync<_>>::check();
	// Writes to a sink must not overlap.
	<AudioSink<'static> as AmbiguousIfSync<_>>::check();
	// The builder holds a hook that is only Send.
	<PrismBuilder as AmbiguousIfSync<_>>::check();
};

#[test]
fn compiles() {
	// Every check above is compile time.
	let _ = <() as AmbiguousIfSend<()>>::check;
}
