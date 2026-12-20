//! Checks the bindings against the vendored `prism.h`: every structure size, alignment and field offset, the sizes of
//! the scalar and function pointer types, and every constant. The build script has the C compiler evaluate the same
//! list, so a change to prism that these bindings do not follow fails here.
#![cfg(prism_sys_abi_probe)]

use core::mem::offset_of;

use prism_sys::*;

/// Widens any integer fact to `u64`, or to `u64::MAX`, which no fact equals, if it is negative.
fn abi_value<T: TryInto<u64>>(value: T) -> u64 {
	value.try_into().unwrap_or(u64::MAX)
}

include!(concat!(env!("OUT_DIR"), "/abi_checks.rs"));

#[test]
fn bindings_match_the_header() {
	// SAFETY: the probe defines this array with exactly as many elements as checks() returns, which the build script writes into both
	// declarations, and it is immutable data initialized at compile time.
	let values = unsafe { prism_sys_abi_values };
	let checks = checks();
	assert_eq!(checks.len(), values.len());
	let mismatches: Vec<String> = checks
		.iter()
		.zip(values)
		.filter(|((_, rust), c)| rust != c)
		.map(|((label, rust), c)| format!("{label}: the bindings say {rust}, prism.h says {c}"))
		.collect();
	assert!(mismatches.is_empty(), "the bindings disagree with prism.h:\n{}", mismatches.join("\n"));
}
