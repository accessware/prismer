# Prismer

Rust bindings to [prism](https://github.com/ethindp/prism), the platform-agnostic reader interface for speech and messages. Prism unifies screen readers and TTS engines (SAPI, NVDA, JAWS, VoiceOver, AVSpeech, speech-dispatcher, Orca, Android TTS, WebSpeech, and more) behind one API, so this crate gives your Rust application speech, braille, and screen reader output on every major platform.

## Crates

- `prismer`: the safe wrapper. Use this one.
- `prism-sys`: the raw bindings to prism's C API, `no_std`.

## Quick start

```rust
let prism = prismer::Prism::new()?;
let backend = prism.create_best()?;
backend.speak("Hello from Rust!")?;
```

`speak` queues after whatever is being spoken; `speak_interrupting` silences it first, which is what a screen reader does for a new announcement. See `crates/prismer/examples/speak.rs` for a fuller example, including listing backends and waiting for speech to finish.

## Getting a backend

Every method returns a ready-to-use, initialized `Backend`:

| Method | Which backend | Instance |
| --- | --- | --- |
| `create_best()` | the highest priority one that initializes | private |
| `create(id)` | the one with that `BackendId` | private |
| `acquire_best()` | the highest priority one that initializes | shared |
| `acquire(id)` | the one with that `BackendId` | shared |

Use `create_best()` unless you have a reason not to. A private instance's settings, such as voice and rate, are its own. A shared instance is cached by the registry: every handle to it sees the same settings, and calls through different handles take turns. `create_uninitialized(id)` returns an `UninitializedBackend`, to check a backend's features before committing to initializing it.

Not every backend implements every operation; those it doesn't fail with `Error::NotImplemented`. Check `backend.features()` or `backend.supports(Features::...)` first.

## Threads

`Prism` and `Registry` are `Send` and `Sync`. `Backend` is `Send` but not `Sync`: move it between threads freely, and put it behind a `Mutex` to share it. Calling into a backend from inside one of its own calls, such as from a `speak_to_memory` callback, fails with `Error::Reentrant` instead of deadlocking or corrupting the backend.

Some platforms restrict backends further:

- On Apple platforms, AVSpeech and VoiceOver run on the main thread and block until it gets to them, so only use them off the main thread while the main thread services its run loop.
- On Windows, the JAWS, Sense Reader, ZoomText and Window-Eyes backends create COM objects in the apartment of the thread that initializes them. If that thread is single-threaded, as GUI threads usually are, use the backend only from it.
- On Android, create and use backends off the main thread; see below.

## Building

Prism is vendored as a git submodule and built automatically by `prism-sys`'s build script, so all you need is a C++23 toolchain and CMake 3.24+:

```sh
git clone --recurse-submodules https://github.com/accessware/prismer
cd prismer
cargo build
```

If you cloned without `--recurse-submodules`, run `git submodule update --init` first.

To link against a prebuilt prism instead (skipping the CMake build), set `PRISM_LIB_DIR` to the directory containing the library:

```sh
set PRISM_LIB_DIR=path\to\prism\build
cargo build
```

By default prism is built and linked as a shared library; note that your application must be able to find it (next to the executable on Windows, or on the loader path elsewhere) at runtime. Enable the `static` feature to build and link it statically instead. iOS, tvOS, watchOS and visionOS always link it statically, and Android always links it shared, whatever the feature says. The build script links the C++ runtime and the system libraries prism needs for you.

On Apple platforms that only holds when cargo does the final link. If you build a Rust `staticlib` and link it from Xcode, add the system frameworks to your Xcode target yourself: Foundation and AVFoundation everywhere, plus AppKit, CoreServices, Security, IOKit and CoreFoundation on macOS, UIKit on iOS, tvOS and visionOS, or WatchKit on watchOS. prism's Objective-C++ also needs `libobjc`, which Xcode links for any target with Objective-C or Swift code of its own.

## Platforms

CI builds and tests every target below, and runs the iOS and Android examples in a simulator and an emulator.

| Platform | Targets | Backends | Oldest version |
| --- | --- | --- | --- |
| Windows | `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `i686-pc-windows-msvc` | NVDA, JAWS, ZoomText, SAPI, OneCore, UI Automation and more | Windows 10 |
| macOS | `aarch64-apple-darwin`, `x86_64-apple-darwin` | VoiceOver, AVSpeech | macOS 11 |
| iOS | `aarch64-apple-ios`, `aarch64-apple-ios-sim` | VoiceOver, AVSpeech | iOS 14 |
| Linux | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | Speech Dispatcher, Orca | The build machine's glibc |
| Android | `aarch64-linux-android`, `x86_64-linux-android` | The running screen reader, such as TalkBack, and Android text to speech | Android 8 (API 26) |

### Apple

prism needs `std::jthread`, which Apple's C++ library only has from macOS 11 and iOS 14 on, so prism is built for those or for whatever `MACOSX_DEPLOYMENT_TARGET` or `IPHONEOS_DEPLOYMENT_TARGET` asks for. rustc links iOS devices for iOS 10 and Intel Macs for macOS 10.12 unless told otherwise, so set the variable for those, for example `IPHONEOS_DEPLOYMENT_TARGET=14.0`. Without it an iOS device build fails to link, and the build script warns you. Xcode sets it for you when it runs cargo from a build phase.

### Linux

prism uses `libdbus-1`, and talks to Speech Dispatcher, which has to be installed with a voice, as it is on most desktops. Building needs the development files for D-Bus and Speech Dispatcher, `libdbus-1-dev` and `libspeechd-dev` on Ubuntu, and prism's Clipboard backend also wants `libxcb1-dev` and `libwayland-dev`.

### Android

prism's Android backends are written in Java as much as C++, so an Android app needs prism's library archive as well as your Rust library:

1. Build your Rust library with [cargo-ndk](https://github.com/bbqsrc/cargo-ndk), which hands prism-sys the NDK. On Windows, `ninja` has to be on `PATH`.
2. Build prism's archive from the same prism prism-sys was built from, with `gradlew assembleRelease` in the `prism` submodule, and add it to your app with core library desugaring enabled. Besides the Java backends, it carries `libprism.so` for each ABI, and a manifest entry that hands prism the application context when the app starts.
3. Load prism from a Java or Kotlin class of your app before your Rust library, with `System.loadLibrary("prism")`. prism finds its Java classes through the class loader of whatever loads it.
4. Call `prismer::android::assume_loaded_by_java()` once that is done. Until then, making a `Prism` fails with `Error::JniNotInitialized`, because prism's Android backends would otherwise dereference a null pointer.
5. Create and use backends from a thread other than the main one. Starting Android's speech engine waits on a callback that arrives on the main thread, so on the main thread it times out and the backend fails to start.

`examples/android` is a complete app doing all of this. With prism's archive built, `gradlew assembleDebug` there builds the Rust library and the app together.

## Custom backends

You can write a backend in Rust and register it alongside prism's own. Implement `CustomBackend`, declaring in `FEATURES` exactly the operations you implement, and build a registry:

```rust
use prismer::{CustomBackend, Features, Prism, RegistryBuilder};

struct Printer;

impl CustomBackend for Printer {
	const FEATURES: Features = Features::SPEAK.union(Features::SPEECH_ENGINE);

	fn speak(&mut self, text: &str, _interrupt: bool) -> prismer::Result<()> {
		println!("{text}");
		Ok(())
	}
}

let mut builder = RegistryBuilder::new()?;
let id = builder.add_backend("Example Printer", 10, || Some(Printer))?;
let registry = builder.build()?;
let prism = Prism::builder().registry(&registry).build()?;
prism.create(id)?.speak("Hello")?;
```

prism calls only the operations `FEATURES` declares. The factory runs once per instance, on any thread, so instances never share state. A panic in a backend is caught, and marks that instance broken rather than unwinding into C. See `crates/prismer/examples/custom_backend.rs` for a fuller program, including synthesis to memory.

`RegistryBuilder::add_library` loads a prism plugin library. It is `unsafe`, because loading a library runs its code and Rust cannot check what that code does.

## Availability

`PrismBuilder::on_availability` starts a poll thread that reports backends becoming available or unavailable, for example a screen reader starting or exiting:

```rust
use prismer::{AvailabilityEvent, Prism};

let prism = Prism::builder()
	.on_availability(|event| {
		if let AvailabilityEvent::Changed { name, available, .. } = event {
			println!("{name} is now {}", if available { "available" } else { "unavailable" });
		}
	})
	.build()?;
```

## Logging

prism's diagnostics are off by default. To see them:

```rust
use prismer::log::{self, LevelFilter};

log::set_handler(|record| eprintln!("[{:?}] {}: {}", record.level(), record.source(), record.message()))?;
log::set_level(LevelFilter::Info);
```

The handler runs on a thread of prismer's, so it may do anything, including use backends. The `PRISM_LOG` environment variable (`trace`, `debug`, `info`, `warn`, `error`) makes prism print to standard error instead.

## Raw bindings

`prismer::sys` re-exports `prism-sys`, the raw `no_std` bindings, which are written by hand and checked against the vendored `prism.h` by a test that has the C compiler evaluate every structure layout and constant. `Backend::as_raw`, `into_raw` and `from_raw` convert between the two.

## License

MIT. Prism itself is MPL-2.0.
