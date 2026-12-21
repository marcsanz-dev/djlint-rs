//! Ctrl+C: exit with 130, what a shell reports for a command stopped that way,
//! as djLint does. Dying of the signal is not the same to whoever waits for
//! the process, and 1 would read as findings.

use std::path::Path;
use std::sync::{PoisonError, RwLock};

use crate::term::eprint_line;

const INTERRUPTED: i32 = 130;

/// Held to read while a file is written, and to write by an exit.
static WRITING: RwLock<()> = RwLock::new(());

/// Exit with 130 on Ctrl+C, after printing the message if there is one.
///
/// A process started with the signal ignored, as `nohup` and a shell's
/// background jobs do, keeps ignoring it, like Python.
pub fn exit_on_ctrl_c(message: Option<&'static str>) {
    let _ = ctrlc::try_set_handler(move || {
        let _finished = WRITING.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(message) = message {
            eprint_line(message);
        }
        std::process::exit(INTERRUPTED);
    });
}

/// `fs::write` that Ctrl+C does not cut short, which would leave half a file.
pub fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    let _writing = WRITING.read().unwrap_or_else(PoisonError::into_inner);
    std::fs::write(path, text)
}
