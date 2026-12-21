//! Terminal output the way click's `echo` and `style` write it.
//!
//! djLint prints everything through click, so djlint-rs follows its rules:
//! text is styled with ANSI codes (`style`), and the codes are stripped
//! again when the stream is not a terminal or `NO_COLOR` is set (`echo`).
//! On Windows, Python's text streams end each line with `\r\n`, so this
//! module does too, which keeps the output byte for byte the same.

use std::collections::HashSet;
use std::io::{BufWriter, IsTerminal, Write};
use std::sync::{LazyLock, Mutex};

/// The colors djLint uses.
#[derive(Clone, Copy)]
pub enum Color {
    Red,
    Green,
    Yellow,
    Blue,
}

impl Color {
    fn code(self) -> u8 {
        match self {
            Color::Red => 31,
            Color::Green => 32,
            Color::Yellow => 33,
            Color::Blue => 34,
        }
    }
}

/// `click.style(text, fg=..., bold=..., dim=...)`.
pub fn style(text: &str, fg: Option<Color>, bold: bool, dim: bool) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    if let Some(fg) = fg {
        out.push_str(&format!("\x1b[{}m", fg.code()));
    }
    if bold {
        out.push_str("\x1b[1m");
    }
    if dim {
        out.push_str("\x1b[2m");
    }
    out.push_str(text);
    out.push_str("\x1b[0m");
    out
}

/// `click.style(text, fg=color)`.
pub fn fg(text: &str, color: Color) -> String {
    style(text, Some(color), false, false)
}

/// Remove ANSI escape sequences, as click does for a stream that is no
/// terminal (`\033\[[;?0-9]*[a-zA-Z]`).
pub fn strip_ansi(text: &str) -> String {
    if !text.contains('\x1b') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
            let mut j = i + 2;
            while j < bytes.len() && matches!(bytes[j], b';' | b'?' | b'0'..=b'9') {
                j += 1;
            }
            if j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                i = j + 1;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("only ASCII sequences were removed")
}

/// Whether `NO_COLOR` turns color off. djLint reads it once it is running,
/// so it does not apply to the errors click reports about the command line,
/// which have no color anyway.
fn no_color() -> bool {
    std::env::var_os("NO_COLOR").is_some()
}

/// The two streams djLint writes to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    pub fn is_terminal(self) -> bool {
        match self {
            Stream::Stdout => std::io::stdout().is_terminal(),
            Stream::Stderr => std::io::stderr().is_terminal(),
        }
    }

    /// Whether styled text keeps its colors on this stream.
    pub fn color(self) -> bool {
        !no_color() && self.is_terminal()
    }
}

/// A line as Python writes it to a text stream: with `\r\n` on Windows.
fn with_newline(text: &str, newline: bool) -> String {
    let mut text = text.to_string();
    if newline {
        text.push('\n');
    }
    if cfg!(windows) {
        text.replace('\n', "\r\n")
    } else {
        text
    }
}

/// Buffered output to both streams, as `click.echo` writes it.
pub struct Printer {
    stdout: BufWriter<std::io::Stdout>,
    color_out: bool,
    color_err: bool,
}

impl Default for Printer {
    fn default() -> Self {
        Printer::new()
    }
}

impl Printer {
    pub fn new() -> Printer {
        Printer {
            stdout: BufWriter::with_capacity(1 << 16, std::io::stdout()),
            color_out: Stream::Stdout.color(),
            color_err: Stream::Stderr.color(),
        }
    }

    /// `click.echo(text, err=err)`. A consumer that closed the pipe is not
    /// an error worth reporting: the output is simply dropped.
    pub fn echo(&mut self, text: &str, err: bool) {
        self.write(text, err, true);
    }

    /// `click.echo(text, err=err, nl=False)`.
    pub fn echo_raw(&mut self, text: &str, err: bool) {
        self.write(text, err, false);
    }

    /// `click.echo(bytes, nl=False)`: to stdout exactly as they are.
    pub fn echo_bytes(&mut self, bytes: &[u8]) {
        let _ = self.stdout.write_all(bytes);
    }

    fn write(&mut self, text: &str, err: bool, newline: bool) {
        let color = if err { self.color_err } else { self.color_out };
        let text = if color {
            text.to_string()
        } else {
            strip_ansi(text)
        };
        let line = with_newline(&text, newline);
        if err {
            // stdout first, so that the two streams interleave as written
            let _ = self.stdout.flush();
            let _ = std::io::stderr().write_all(line.as_bytes());
        } else {
            let _ = self.stdout.write_all(line.as_bytes());
        }
    }

    pub fn flush(&mut self) {
        let _ = self.stdout.flush();
    }
}

impl Drop for Printer {
    fn drop(&mut self) {
        self.flush();
    }
}

/// `click.echo(text, err=True)` without a printer at hand.
pub fn eprint_line(text: &str) {
    let text = if Stream::Stderr.color() {
        text.to_string()
    } else {
        strip_ansi(text)
    };
    let _ = std::io::stderr().write_all(with_newline(&text, true).as_bytes());
}

/// `click.echo(text)` to stdout without a printer at hand.
pub fn print_line(text: &str) {
    let text = if Stream::Stdout.color() {
        text.to_string()
    } else {
        strip_ansi(text)
    };
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(with_newline(&text, true).as_bytes());
    let _ = stdout.flush();
}

/// djLint's `_warn_once`: a yellow `Warning:` line on stderr, printed once
/// per run however many times it comes up.
pub fn warn_once(message: &str) {
    static SEEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    let first = SEEN
        .lock()
        .map(|mut seen| seen.insert(message.to_string()))
        .unwrap_or(true);
    if first {
        eprint_line(&fg(&format!("Warning: {message}"), Color::Yellow));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_like_click() {
        assert_eq!(
            style("x", Some(Color::Green), true, false),
            "\x1b[32m\x1b[1mx\x1b[0m"
        );
        assert_eq!(strip_ansi(&style("x", Some(Color::Blue), true, true)), "x");
        assert_eq!(strip_ansi("a\x1b[b"), "a");
        assert_eq!(strip_ansi("a\x1b["), "a\x1b[");
    }
}
