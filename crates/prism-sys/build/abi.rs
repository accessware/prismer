//! The ABI facts the `abi` test checks: every structure layout and constant `src/` declares, evaluated once by the C
//! compiler against `prism.h` and once by rustc against the bindings.

/// Structures and their fields, as C spells them. The bindings rename only `fn`, a Rust keyword, to `fn_`.
pub(crate) const STRUCTS: &[(&str, &[&str])] = &[
	(
		"PrismConfig",
		&[
			"version",
			"registry",
			"availability_callback",
			"availability_userdata",
			"availability_poll_interval_ms",
			"availability_debounce_samples",
			"availability_backoff_max_ms",
			"availability_auto_power_manage",
			"availability_baseline_callback",
		],
	),
	("PrismLogHandler", &["fn", "userdata"]),
	(
		"PrismBackendVTable",
		&[
			"size",
			"create",
			"destroy",
			"is_supported",
			"initialize",
			"speak",
			"speak_to_memory",
			"braille",
			"output",
			"stop",
			"pause",
			"resume",
			"is_speaking",
			"set_volume",
			"get_volume",
			"set_rate",
			"get_rate",
			"set_pitch",
			"get_pitch",
			"refresh_voices",
			"count_voices",
			"get_voice_name",
			"get_voice_language",
			"set_voice",
			"get_voice",
			"get_channels",
			"get_sample_rate",
			"get_bit_depth",
		],
	),
	("PrismPluginServices", &["struct_size", "reserved", "log"]),
	("PrismPluginInstanceContext", &["struct_size", "reserved", "services", "userdata"]),
	("PrismPluginHost", &["abi_version", "struct_size", "reserved", "log"]),
	(
		"PrismPluginBackend",
		&[
			"abi_version",
			"struct_size",
			"reserved",
			"name",
			"priority",
			"features",
			"vtable",
			"userdata",
			"plugin_version",
		],
	),
];

/// Scalar and pointer types whose size must match: C type, then the Rust type the bindings use for it.
pub(crate) const SCALARS: &[(&str, &str)] = &[
	("bool", "bool"),
	("size_t", "usize"),
	("int", "core::ffi::c_int"),
	("PrismBackendId", "PrismBackendId"),
	("PrismError", "PrismError"),
	("PrismLogLevel", "PrismLogLevel"),
	("PrismAvailabilityCallback", "PrismAvailabilityCallback"),
	("PrismAvailabilityBaselineCallback", "PrismAvailabilityBaselineCallback"),
	("PrismAudioCallback", "PrismAudioCallback"),
	("PrismLogCallback", "PrismLogCallback"),
	("PrismPluginQueryFn", "PrismPluginQueryFn"),
];

/// Constants, named the same in C and Rust.
pub(crate) const CONSTANTS: &[&str] = &[
	"PRISM_CONFIG_VERSION",
	"PRISM_PLUGIN_ABI_VERSION",
	"PRISM_OK",
	"PRISM_ERROR_NOT_INITIALIZED",
	"PRISM_ERROR_INVALID_PARAM",
	"PRISM_ERROR_NOT_IMPLEMENTED",
	"PRISM_ERROR_NO_VOICES",
	"PRISM_ERROR_VOICE_NOT_FOUND",
	"PRISM_ERROR_SPEAK_FAILURE",
	"PRISM_ERROR_MEMORY_FAILURE",
	"PRISM_ERROR_RANGE_OUT_OF_BOUNDS",
	"PRISM_ERROR_INTERNAL",
	"PRISM_ERROR_NOT_SPEAKING",
	"PRISM_ERROR_NOT_PAUSED",
	"PRISM_ERROR_ALREADY_PAUSED",
	"PRISM_ERROR_INVALID_UTF8",
	"PRISM_ERROR_INVALID_OPERATION",
	"PRISM_ERROR_ALREADY_INITIALIZED",
	"PRISM_ERROR_BACKEND_NOT_AVAILABLE",
	"PRISM_ERROR_UNKNOWN",
	"PRISM_ERROR_INVALID_AUDIO_FORMAT",
	"PRISM_ERROR_INTERNAL_BACKEND_LIMIT_EXCEEDED",
	"PRISM_ERROR_BACKEND_ENTERED_UNDEFINED_STATE",
	"PRISM_ERROR_LIBRARY_LOAD_FAILED",
	"PRISM_ERROR_LIBRARY_INVALID",
	"PRISM_ERROR_INCOMPATIBLE_ABI",
	"PRISM_ERROR_COUNT",
	"PRISM_LOG_LEVEL_TRACE",
	"PRISM_LOG_LEVEL_DEBUG",
	"PRISM_LOG_LEVEL_INFO",
	"PRISM_LOG_LEVEL_WARN",
	"PRISM_LOG_LEVEL_ERROR",
	"PRISM_LOG_LEVEL_NONE",
	"PRISM_BACKEND_IS_SUPPORTED_AT_RUNTIME",
	"PRISM_BACKEND_SUPPORTS_SPEAK",
	"PRISM_BACKEND_SUPPORTS_SPEAK_TO_MEMORY",
	"PRISM_BACKEND_SUPPORTS_BRAILLE",
	"PRISM_BACKEND_SUPPORTS_OUTPUT",
	"PRISM_BACKEND_SUPPORTS_IS_SPEAKING",
	"PRISM_BACKEND_SUPPORTS_STOP",
	"PRISM_BACKEND_SUPPORTS_PAUSE",
	"PRISM_BACKEND_SUPPORTS_RESUME",
	"PRISM_BACKEND_SUPPORTS_SET_VOLUME",
	"PRISM_BACKEND_SUPPORTS_GET_VOLUME",
	"PRISM_BACKEND_SUPPORTS_SET_RATE",
	"PRISM_BACKEND_SUPPORTS_GET_RATE",
	"PRISM_BACKEND_SUPPORTS_SET_PITCH",
	"PRISM_BACKEND_SUPPORTS_GET_PITCH",
	"PRISM_BACKEND_SUPPORTS_REFRESH_VOICES",
	"PRISM_BACKEND_SUPPORTS_COUNT_VOICES",
	"PRISM_BACKEND_SUPPORTS_GET_VOICE_NAME",
	"PRISM_BACKEND_SUPPORTS_GET_VOICE_LANGUAGE",
	"PRISM_BACKEND_SUPPORTS_GET_VOICE",
	"PRISM_BACKEND_SUPPORTS_SET_VOICE",
	"PRISM_BACKEND_SUPPORTS_GET_CHANNELS",
	"PRISM_BACKEND_SUPPORTS_GET_SAMPLE_RATE",
	"PRISM_BACKEND_SUPPORTS_GET_BIT_DEPTH",
	"PRISM_BACKEND_PERFORMS_SILENCE_TRIMMING_ON_SPEAK",
	"PRISM_BACKEND_PERFORMS_SILENCE_TRIMMING_ON_SPEAK_TO_MEMORY",
	"PRISM_BACKEND_SUPPORTS_SPEAK_SSML",
	"PRISM_BACKEND_SUPPORTS_SPEAK_TO_MEMORY_SSML",
	"PRISM_BACKEND_IS_SCREEN_READER",
	"PRISM_BACKEND_IS_SPEECH_ENGINE",
	"PRISM_BACKEND_REQUIRES_EXPLICIT_SELECTION",
	"PRISM_BACKEND_FEATURE_MAX_BIT",
	"PRISM_BACKEND_INVALID",
	"PRISM_BACKEND_SAPI",
	"PRISM_BACKEND_AV_SPEECH",
	"PRISM_BACKEND_VOICE_OVER",
	"PRISM_BACKEND_SPEECH_DISPATCHER",
	"PRISM_BACKEND_NVDA",
	"PRISM_BACKEND_JAWS",
	"PRISM_BACKEND_ONE_CORE",
	"PRISM_BACKEND_ORCA",
	"PRISM_BACKEND_ANDROID_SCREEN_READER",
	"PRISM_BACKEND_ANDROID_TTS",
	"PRISM_BACKEND_WEB_SPEECH",
	"PRISM_BACKEND_UIA",
	"PRISM_BACKEND_ZDSR",
	"PRISM_BACKEND_ZOOM_TEXT",
	"PRISM_BACKEND_BOY_PC_READER",
	"PRISM_BACKEND_PC_TALKER",
	"PRISM_BACKEND_SENSE_READER",
	"PRISM_BACKEND_SYSTEM_ACCESS",
	"PRISM_BACKEND_WINDOW_EYES",
	"PRISM_BACKEND_SPIEL",
	"PRISM_BACKEND_GDK_SPEECH",
	"PRISM_BACKEND_CLIPBOARD",
	"PRISM_BACKEND_NO_SPEECH",
];

/// Every fact as `(label, C expression, Rust expression)`, each expression a `u64`.
pub(crate) fn checks() -> Vec<(String, String, String)> {
	let mut checks = Vec::new();
	for &(name, fields) in STRUCTS {
		checks.push((format!("sizeof({name})"), format!("sizeof({name})"), format!("size_of::<{name}>()")));
		checks.push((format!("alignof({name})"), format!("_Alignof({name})"), format!("align_of::<{name}>()")));
		for &field in fields {
			let rust_field = if field == "fn" { "fn_" } else { field };
			checks.push((
				format!("offsetof({name}, {field})"),
				format!("offsetof({name}, {field})"),
				format!("offset_of!({name}, {rust_field})"),
			));
		}
	}
	for &(c, rust) in SCALARS {
		checks.push((format!("sizeof({c})"), format!("sizeof({c})"), format!("size_of::<{rust}>()")));
	}
	for &name in CONSTANTS {
		checks.push((name.to_owned(), name.to_owned(), name.to_owned()));
	}
	checks
}
