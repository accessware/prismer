//! Conversions and panic containment shared by every module that talks to prism.

use std::{
	any::Any,
	borrow::Cow,
	ffi::{CStr, CString, c_char},
	mem,
	panic::{self, AssertUnwindSafe},
};

use crate::error::{Error, Result};

/// Strings up to this many bytes, plus the terminator, are converted on the stack.
///
/// Speech is usually short, and avoiding the allocation keeps the common path of `speak` free of the heap.
const STACK_LEN: usize = 256;

/// Calls `f` with `text` as a NUL-terminated C string.
///
/// # Errors
///
/// [`Error::InteriorNul`] if `text` contains a NUL byte.
pub(crate) fn with_c_str<R>(text: &str, f: impl FnOnce(&CStr) -> R) -> Result<R> {
	let bytes = text.as_bytes();
	if bytes.len() < STACK_LEN {
		let mut buffer = [0_u8; STACK_LEN];
		buffer[..bytes.len()].copy_from_slice(bytes);
		// The byte after the text is already zero, so this finds the terminator, or an earlier NUL in the text.
		let c_str = CStr::from_bytes_until_nul(&buffer).map_err(|_| Error::InteriorNul)?;
		if c_str.count_bytes() != bytes.len() {
			return Err(Error::InteriorNul);
		}
		Ok(f(c_str))
	} else {
		let owned = to_c_string(text)?;
		Ok(f(&owned))
	}
}

/// Copies `text` into a new C string.
///
/// # Errors
///
/// [`Error::InteriorNul`] if `text` contains a NUL byte.
pub(crate) fn to_c_string(text: &str) -> Result<CString> {
	CString::new(text).map_err(|_| Error::InteriorNul)
}

/// Borrows a C string as text, replacing invalid UTF-8, and treating null as empty.
///
/// # Safety
///
/// `ptr` must be null or point at a NUL-terminated string that stays valid and unmodified for `'a`.
pub(crate) unsafe fn text<'a>(ptr: *const c_char) -> Cow<'a, str> {
	if ptr.is_null() {
		return Cow::Borrowed("");
	}
	// SAFETY: the caller guarantees a NUL-terminated string valid and unmodified for 'a.
	unsafe { CStr::from_ptr(ptr) }.to_string_lossy()
}

/// Runs `f`, which is about to return to C, and returns `None` if it panicked instead of letting the panic unwind
/// into C.
///
/// The panic has already been reported by the panic hook. Its payload is dropped here; see [`drop_payload`].
pub(crate) fn catch<R>(f: impl FnOnce() -> R) -> Option<R> {
	match panic::catch_unwind(AssertUnwindSafe(f)) {
		Ok(value) => Some(value),
		Err(payload) => {
			drop_payload(payload);
			None
		}
	}
}

/// Drops a panic payload without unwinding.
///
/// A payload's destructor can itself panic, producing another payload, which is dropped in turn. Payloads are rarely
/// anything but strings, so this ends at once in practice; a pathological chain is cut off by leaking the last one.
pub(crate) fn drop_payload(mut payload: Box<dyn Any + Send>) {
	for _ in 0..8 {
		match panic::catch_unwind(AssertUnwindSafe(move || drop(payload))) {
			Ok(()) => return,
			Err(nested) => payload = nested,
		}
	}
	mem::forget(payload);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn short_text_converts_on_the_stack() {
		let result = with_c_str("hello", |c| c.to_bytes().to_vec());
		assert_eq!(result, Ok(b"hello".to_vec()));
	}

	#[test]
	fn text_at_every_boundary_converts() {
		for len in [0, 1, STACK_LEN - 2, STACK_LEN - 1, STACK_LEN, STACK_LEN + 1, 4 * STACK_LEN] {
			let text = "a".repeat(len);
			let converted = with_c_str(&text, |c| c.to_bytes().len());
			assert_eq!(converted, Ok(len), "length {len}");
		}
	}

	#[test]
	fn interior_nul_is_rejected_in_both_paths() {
		assert_eq!(with_c_str("a\0b", |_| ()), Err(Error::InteriorNul));
		assert_eq!(with_c_str("\0", |_| ()), Err(Error::InteriorNul));
		let long = format!("{}\0", "a".repeat(STACK_LEN * 2));
		assert_eq!(with_c_str(&long, |_| ()), Err(Error::InteriorNul));
		let at_boundary = format!("{}\0", "a".repeat(STACK_LEN - 2));
		assert_eq!(with_c_str(&at_boundary, |_| ()), Err(Error::InteriorNul));
	}

	#[test]
	fn null_text_is_empty() {
		// SAFETY: null is explicitly permitted.
		assert_eq!(unsafe { text(core::ptr::null()) }, "");
	}

	#[test]
	fn invalid_utf8_is_replaced() {
		let bytes = b"ab\xFFcd\0";
		// SAFETY: a NUL-terminated array that outlives the borrow.
		assert_eq!(unsafe { text(bytes.as_ptr().cast()) }, "ab\u{FFFD}cd");
	}

	#[test]
	fn panics_are_contained() {
		assert_eq!(catch(|| 5), Some(5));
		assert_eq!(catch(|| -> i32 { panic!("boom") }), None);
	}

	#[test]
	fn a_payload_that_panics_on_drop_is_contained() {
		struct Bomb;
		impl Drop for Bomb {
			fn drop(&mut self) {
				panic!("payload destructor");
			}
		}
		assert_eq!(catch(|| -> () { panic::panic_any(Bomb) }), None);
	}
}
