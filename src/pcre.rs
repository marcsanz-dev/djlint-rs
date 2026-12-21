//! A minimal, safe binding to PCRE2 (through `pcre2-sys`), made for this
//! linter's needs:
//!
//! - **No artificial limits.** Python's `regex` module, which djLint's
//!   patterns are written for, has no match limit. PCRE2's default of ten
//!   million steps made a few pathological inputs fail silently, so the
//!   limits are raised as far as they go. A match that still exhausts the
//!   JIT stack is retried with the interpreter, which uses the heap.
//! - **One JIT stack and one match buffer per thread**, shared by every
//!   pattern, so matching never allocates and threads never contend.
//! - **Long lookbehinds.** A variable-length lookbehind may reach back as
//!   far as PCRE2 allows (`MAX_LOOKBEHIND` characters) rather than its
//!   default of 255.
//! - **No UTF-8 re-validation.** Subjects are `&str`, valid by
//!   construction; PCRE2 is told not to check them again on every call,
//!   which would otherwise cost time proportional to the subject.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{self, NonNull};

use pcre2_sys::*;

/// Compile options, PCRE2's own values.
pub mod options {
    pub const CASELESS: u32 = pcre2_sys::PCRE2_CASELESS;
    pub const MULTILINE: u32 = pcre2_sys::PCRE2_MULTILINE;
    pub const ALT_CIRCUMFLEX: u32 = pcre2_sys::PCRE2_ALT_CIRCUMFLEX;
    pub const DOTALL: u32 = pcre2_sys::PCRE2_DOTALL;
    pub const EXTENDED: u32 = pcre2_sys::PCRE2_EXTENDED;
}

/// How far a variable-length lookbehind may reach, in characters: the most
/// PCRE2 accepts.
pub const MAX_LOOKBEHIND: u32 = 65535;

/// The largest JIT stack one match may grow to. It is reserved, not
/// committed, so an unused one costs only address space.
const MAX_JIT_STACK: usize = 256 * 1024 * 1024;
/// The interpreter's heap limit, in KiB.
const HEAP_LIMIT_KIB: u32 = 4 * 1024 * 1024;

/// A compiled pattern.
pub struct Code {
    ptr: NonNull<pcre2_code_8>,
    capture_count: usize,
    names: Vec<Option<String>>,
}

// SAFETY: a compiled PCRE2 pattern is immutable after compilation and JIT
// compilation, both done in `compile`; matching only reads it.
unsafe impl Send for Code {}
unsafe impl Sync for Code {}

impl Drop for Code {
    fn drop(&mut self) {
        // SAFETY: the pointer came from pcre2_compile and is freed once.
        unsafe { pcre2_code_free_8(self.ptr.as_ptr()) }
    }
}

/// A match failure other than "no match".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchError(pub i32);

impl std::fmt::Display for MatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PCRE2 match error {}: {}", self.0, error_message(self.0))
    }
}

impl Code {
    /// Compile `pattern` with UTF and Unicode properties, then JIT-compile
    /// it where the platform allows.
    pub fn compile(pattern: &str, options: u32) -> Result<Code, String> {
        let mut error_code = 0;
        let mut error_offset = 0;
        // SAFETY: the context is created, used and freed here; the pattern
        // pointer and length describe a valid buffer.
        let ptr = unsafe {
            let context = pcre2_compile_context_create_8(ptr::null_mut());
            assert!(
                !context.is_null(),
                "out of memory creating a PCRE2 compile context"
            );
            pcre2_set_max_varlookbehind_8(context, MAX_LOOKBEHIND);
            let ptr = pcre2_compile_8(
                pattern.as_ptr(),
                pattern.len(),
                // `regex` lets groups share a name.
                options | PCRE2_UTF | PCRE2_UCP | PCRE2_DUPNAMES,
                &mut error_code,
                &mut error_offset,
                context,
            );
            pcre2_compile_context_free_8(context);
            ptr
        };
        let Some(ptr) = NonNull::new(ptr) else {
            return Err(format!(
                "{} at offset {error_offset}",
                error_message(error_code)
            ));
        };
        // A pattern the JIT cannot handle still runs in the interpreter.
        // SAFETY: ptr is a freshly compiled pattern.
        unsafe { pcre2_jit_compile_8(ptr.as_ptr(), PCRE2_JIT_COMPLETE) };
        let mut code = Code {
            ptr,
            capture_count: 0,
            names: Vec::new(),
        };
        code.capture_count = code.info_u32(PCRE2_INFO_CAPTURECOUNT) as usize;
        code.names = code.read_names();
        Ok(code)
    }

    fn info_u32(&self, what: u32) -> u32 {
        let mut value: u32 = 0;
        // SAFETY: these info items write a uint32_t.
        unsafe { pcre2_pattern_info_8(self.ptr.as_ptr(), what, (&mut value as *mut u32).cast()) };
        value
    }

    /// The name of each group, by number (group 0 included, unnamed).
    fn read_names(&self) -> Vec<Option<String>> {
        let mut names = vec![None; self.capture_count + 1];
        let count = self.info_u32(PCRE2_INFO_NAMECOUNT) as usize;
        if count == 0 {
            return names;
        }
        let entry_size = self.info_u32(PCRE2_INFO_NAMEENTRYSIZE) as usize;
        let mut table: *const u8 = ptr::null();
        // SAFETY: PCRE2_INFO_NAMETABLE writes a PCRE2_SPTR.
        unsafe {
            pcre2_pattern_info_8(
                self.ptr.as_ptr(),
                PCRE2_INFO_NAMETABLE,
                (&mut table as *mut *const u8).cast(),
            )
        };
        // SAFETY: the table holds `count` entries of `entry_size` bytes:
        // a big-endian group number, then the zero-terminated name.
        let table = unsafe { std::slice::from_raw_parts(table, count * entry_size) };
        for entry in table.chunks_exact(entry_size) {
            let group = (usize::from(entry[0]) << 8) | usize::from(entry[1]);
            let name = &entry[2..];
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            if let (Some(slot), Ok(name)) =
                (names.get_mut(group), std::str::from_utf8(&name[..end]))
            {
                *slot = Some(name.to_string());
            }
        }
        names
    }

    /// The name of each group, by number.
    pub fn names(&self) -> &[Option<String>] {
        &self.names
    }

    /// Search `subject` from byte offset `start` and hand the group offsets
    /// of the first match (start and end pairs, `usize::MAX` for a group
    /// that did not take part) to `read`.
    ///
    /// `start` must be a character boundary of `subject`; a start that is
    /// not one finds no match.
    pub fn search<T>(
        &self,
        subject: &str,
        start: usize,
        read: impl FnOnce(&[usize]) -> T,
    ) -> Result<Option<T>, MatchError> {
        if start > subject.len() || !subject.is_char_boundary(start) {
            return Ok(None);
        }
        THREAD.with(|state| {
            let mut state = state.borrow_mut();
            let pairs = self.capture_count + 1;
            state.reserve(pairs);
            let mut rc = state.run(self, subject, start, PCRE2_NO_UTF_CHECK);
            if rc == PCRE2_ERROR_JIT_STACKLIMIT {
                // Too deep for the JIT stack: the interpreter uses the heap.
                rc = state.run(self, subject, start, PCRE2_NO_UTF_CHECK | PCRE2_NO_JIT);
            }
            if rc == PCRE2_ERROR_NOMATCH {
                return Ok(None);
            }
            if rc < 0 {
                return Err(MatchError(rc));
            }
            // SAFETY: the match data holds at least `pairs` offset pairs.
            let ovector = unsafe {
                std::slice::from_raw_parts(pcre2_get_ovector_pointer_8(state.data), pairs * 2)
            };
            Ok(Some(read(ovector)))
        })
    }
}

/// Per-thread matching state: a match context with raised limits and its
/// own JIT stack, and a match buffer large enough for any pattern so far.
struct ThreadState {
    context: *mut pcre2_match_context_8,
    stack: *mut pcre2_jit_stack_8,
    data: *mut pcre2_match_data_8,
    capacity: usize,
}

impl ThreadState {
    fn new() -> ThreadState {
        // SAFETY: plain allocations; a null general context means malloc.
        unsafe {
            let context = pcre2_match_context_create_8(ptr::null_mut());
            assert!(
                !context.is_null(),
                "out of memory creating a PCRE2 match context"
            );
            pcre2_set_match_limit_8(context, u32::MAX);
            pcre2_set_depth_limit_8(context, u32::MAX);
            pcre2_set_heap_limit_8(context, HEAP_LIMIT_KIB);
            let stack = pcre2_jit_stack_create_8(64 * 1024, MAX_JIT_STACK, ptr::null_mut());
            if !stack.is_null() {
                // A null callback means the data pointer is the stack.
                pcre2_jit_stack_assign_8(context, None, stack.cast::<c_void>());
            }
            ThreadState {
                context,
                stack,
                data: ptr::null_mut(),
                capacity: 0,
            }
        }
    }

    fn reserve(&mut self, pairs: usize) {
        if pairs <= self.capacity {
            return;
        }
        let capacity = pairs.max(32);
        // SAFETY: frees the old buffer (null is allowed) and makes a new one.
        unsafe {
            pcre2_match_data_free_8(self.data);
            self.data = pcre2_match_data_create_8(capacity as u32, ptr::null_mut());
        }
        assert!(
            !self.data.is_null(),
            "out of memory creating PCRE2 match data"
        );
        self.capacity = capacity;
    }

    fn run(&mut self, code: &Code, subject: &str, start: usize, options: u32) -> i32 {
        // SAFETY: all pointers are live; the subject is valid UTF-8 and
        // `start` is a character boundary, which PCRE2_NO_UTF_CHECK needs.
        unsafe {
            pcre2_match_8(
                code.ptr.as_ptr(),
                subject.as_ptr(),
                subject.len(),
                start,
                options,
                self.data,
                self.context,
            )
        }
    }
}

impl Drop for ThreadState {
    fn drop(&mut self) {
        // SAFETY: each pointer was created in `new`/`reserve` and is freed
        // once; the free functions accept null.
        unsafe {
            pcre2_match_data_free_8(self.data);
            pcre2_match_context_free_8(self.context);
            pcre2_jit_stack_free_8(self.stack);
        }
    }
}

thread_local! {
    static THREAD: RefCell<ThreadState> = RefCell::new(ThreadState::new());
}

fn error_message(code: i32) -> String {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer and its length match.
    let len = unsafe { pcre2_get_error_message_8(code, buffer.as_mut_ptr(), buffer.len()) };
    if len < 0 {
        return format!("unknown error {code}");
    }
    String::from_utf8_lossy(&buffer[..len as usize]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(code: &Code, text: &str, start: usize) -> Option<(usize, usize)> {
        code.search(text, start, |o| (o[0], o[1])).unwrap()
    }

    #[test]
    fn compiles_and_matches() {
        let code = Code::compile(r"b+", 0).unwrap();
        assert_eq!(find(&code, "abbbc", 0), Some((1, 4)));
        assert_eq!(find(&code, "abbbc", 4), None);
    }

    #[test]
    fn reports_compile_errors() {
        assert!(Code::compile("(", 0).is_err());
    }

    #[test]
    fn named_groups() {
        let code = Code::compile(r"(?P<a>x)(y)(?<b>z)", 0).unwrap();
        assert_eq!(code.names().len(), 4);
        assert_eq!(code.names()[1].as_deref(), Some("a"));
        assert_eq!(code.names()[2], None);
        assert_eq!(code.names()[3].as_deref(), Some("b"));
    }

    #[test]
    fn groups_may_share_a_name() {
        let code = Code::compile(r"(?P<a>x)|(?P<a>y)", 0).unwrap();
        assert!(code.search("y", 0, |_| ()).unwrap().is_some());
    }

    #[test]
    fn unset_groups() {
        let code = Code::compile(r"(a)|(b)", 0).unwrap();
        let groups = code.search("b", 0, |o| o.to_vec()).unwrap().unwrap();
        assert_eq!(groups[2], usize::MAX);
        assert_eq!((groups[4], groups[5]), (0, 1));
    }

    #[test]
    fn start_inside_a_character_finds_nothing() {
        let code = Code::compile(r".", 0).unwrap();
        assert_eq!(find(&code, "ñ", 1), None);
    }

    #[test]
    fn long_variable_lookbehind() {
        let code = Code::compile(r"(?<!-\}\s{0,65533})x", 0).unwrap();
        let far = format!("-}}{}x", " ".repeat(60_000));
        assert_eq!(find(&code, &far, 0), None);
        assert_eq!(
            find(&code, &format!("{}x", " ".repeat(70_000)), 0).map(|s| s.0),
            Some(70_000)
        );
    }

    #[test]
    fn no_step_limit() {
        // Over ten million backtracking steps: PCRE2's default limit fails
        // this; Python's regex does not.
        let code = Code::compile(r"(?:a|aa)+$", 0).unwrap();
        let text = format!("{}b", "a".repeat(30));
        assert_eq!(find(&code, &text, 0), None);
    }
}
