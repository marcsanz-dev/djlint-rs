//! A run over files or stdin: lint them, format them, and report. Ported
//! from the body of `main` in djLint's `_cli.py`.

use std::any::Any;
use std::borrow::Cow;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rayon::prelude::*;

use crate::config::{Config, Options, UsageError};
use crate::difflib::unified_diff;
use crate::discover;
use crate::engine::{self, profile};
use crate::format;
use crate::interrupt::write_file;
use crate::output::{self, FileResult, Unreadable};
use crate::python::{self, PyValue};
use crate::term::{Color, Printer, Stream, eprint_line, style};
use crate::text::{normalize_newlines, py_splitlines};

/// Python's `OSError.strerror` for a file that could not be read or
/// written, as the C runtime words it.
fn os_error_reason(error: &std::io::Error) -> String {
    match (error.kind(), error.raw_os_error()) {
        (std::io::ErrorKind::NotFound, _) => "No such file or directory".into(),
        (std::io::ErrorKind::PermissionDenied, _) => "Permission denied".into(),
        // Windows: a directory, or a file another program holds locked.
        (_, Some(5 | 32 | 33)) if cfg!(windows) => "Permission denied".into(),
        (std::io::ErrorKind::IsADirectory, _) => "Is a directory".into(),
        _ => {
            let text = error.to_string();
            text.split(" (os error").next().unwrap_or(&text).to_string()
        }
    }
}

/// `Path(name).as_posix()`.
fn as_posix(name: &str) -> String {
    let name = if cfg!(windows) {
        Cow::Owned(name.replace('\\', "/"))
    } else {
        Cow::Borrowed(name)
    };
    let parts: Vec<&str> = name
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let root = if name.starts_with('/') { "/" } else { "" };
    match (root, parts.is_empty()) {
        ("", true) => ".".to_string(),
        _ => format!("{root}{}", parts.join("/")),
    }
}

/// What formatting a document gives (`reformat_string`).
struct Reformatted {
    text: String,
    /// Whether any line changes. A document may also change in its line
    /// endings alone, which djLint writes but does not count.
    changed: bool,
    /// The diff of the lines, as `difflib` writes it, when it is shown.
    diff: Vec<String>,
}

fn reformat_string(config: &Config, source: &str, show_diff: bool) -> Reformatted {
    let text = format::format(config, source);
    let mut changed = false;
    let mut diff = Vec::new();
    // Most templates come out unchanged.
    if text != source {
        let (old, new) = (py_splitlines(source), py_splitlines(&text));
        changed = old != new;
        if changed && show_diff {
            diff = unified_diff(&old, &new);
        }
    }
    Reformatted {
        text,
        changed,
        diff,
    }
}

/// `process`: format a file, unless only checking it, then lint it as it
/// ends up; or say why it could not be read or written.
///
/// It is read in full before anything is written to it, so a failed read
/// leaves it as it was.
fn process_file(config: &Config, path: &Path) -> Result<FileResult, String> {
    let config = config.for_file(path).map_err(|e| e.message)?;
    let phase = profile::start();
    let bytes = std::fs::read(path).map_err(|e| os_error_reason(&e))?;
    profile::stop("(read)", phase);
    let mut text = String::from_utf8(bytes).map_err(|e| {
        let message = python::utf8_error_message(e.as_bytes(), &e.utf8_error());
        format!("not valid UTF-8: {message}")
    })?;
    let filename = path.to_string_lossy().into_owned();
    let mut result = FileResult {
        filename,
        errors: Vec::new(),
        changed: false,
        diff: Vec::new(),
    };

    if config.reformat || config.check {
        let phase = profile::start();
        let show_diff = !(config.quiet || config.github_output || config.sarif);
        let reformatted = reformat_string(&config, &text, show_diff);
        profile::stop("(format)", phase);
        (result.changed, result.diff) = (reformatted.changed, reformatted.diff);
        if !config.check && reformatted.text != text {
            write_file(path, &reformatted.text).map_err(|e| os_error_reason(&e))?;
            text = reformatted.text;
        }
    }

    if config.lint {
        let filepath = as_posix(&result.filename);
        let phase = profile::start();
        result.errors = engine::lint(&normalize_newlines(text), &filepath, &config);
        profile::stop("(lint)", phase);
    }
    Ok(result)
}

/// The name `--stdin-filename` gives to stdin.
fn stdin_name(config: &Config) -> Option<&str> {
    config.stdin_filename.as_deref().filter(|n| !n.is_empty())
}

/// `process_stdin`: lint stdin, formatted first with --reformat or --check.
/// Gives the formatted text too, which goes to stdout.
fn process_stdin(config: &Config, stdin_text: String) -> (FileResult, Option<String>) {
    let mut result = FileResult {
        filename: stdin_name(config).unwrap_or("-").to_string(),
        errors: Vec::new(),
        changed: false,
        diff: Vec::new(),
    };

    let mut html = stdin_text;
    let formatted = (config.reformat || config.check).then(|| {
        let reformatted = reformat_string(config, &html, false);
        result.changed = reformatted.changed;
        html.clone_from(&reformatted.text);
        reformatted.text
    });

    if config.lint {
        // As reading a file does, or a rule on blank lines misses `\r\n`.
        let html = html.replace("\r\n", "\n");
        result.errors = engine::lint(&html, &as_posix(&result.filename), config);
    }
    (result, formatted)
}

/// The paths of the `files` setting, as Python iterates the value.
fn files_setting(value: &PyValue) -> Vec<String> {
    match value {
        PyValue::List(items) => items.iter().map(PyValue::py_str).collect(),
        PyValue::Str(s) => s.chars().map(String::from).collect(),
        PyValue::Dict(d) => d.keys().map(str::to_string).collect(),
        other => vec![other.py_str()],
    }
}

/// What the run does, as the progress bar says it.
fn progress_message(config: &Config) -> String {
    let mut message = match (config.check, config.reformat) {
        (true, _) => "Checking".to_string(),
        (false, true) => "Reformatting".to_string(),
        (false, false) => String::new(),
    };
    if config.lint {
        if !message.is_empty() {
            message.push_str(" and ");
        }
        message.push_str("Linting");
    }
    message
}

/// click's progress bar, which djLint shows on stderr while it works: on a
/// terminal a bar, elsewhere its label once.
struct Progress {
    message: String,
    total: usize,
    shown: bool,
    terminal: bool,
}

impl Progress {
    fn start(message: String, total: usize, hidden: bool) -> Progress {
        let progress = Progress {
            message,
            total,
            shown: !hidden,
            terminal: Stream::Stderr.is_terminal(),
        };
        if progress.shown {
            if progress.terminal {
                progress.render(0);
            } else {
                eprint_line(&progress.label(total));
            }
        }
        progress
    }

    fn label(&self, done: usize) -> String {
        let label = format!("{} {done}/{} files", self.message, self.total);
        style(&label, Some(Color::Blue), true, false)
    }

    /// `\r` and the bar, as click draws it (36 characters wide).
    fn render(&self, done: usize) {
        let width = 36;
        let filled = (done * width).checked_div(self.total).unwrap_or(width);
        let bar = format!("[{}{}]", "#".repeat(filled), "-".repeat(width - filled));
        let bar = style(&bar, Some(Color::Blue), false, false);
        Printer::new().echo_raw(&format!("\r{} {bar}", self.label(done)), true);
    }

    fn finish(self) {
        if self.shown && self.terminal {
            self.render(self.total);
            eprint_line("");
        }
    }
}

/// The files of a run once done, and those that could not be processed.
type Outcome = (Vec<FileResult>, Vec<Unreadable>);

/// How a run ends before its report: with an exit code, or with an
/// exception djLint does not catch either.
enum Stop {
    Exit(ExitCode),
    Usage(UsageError),
    Crash(String),
}

/// Run `f`, and give the exception it stops with, if any. A panic of
/// djlint-rs's own goes on.
fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|payload: Box<dyn Any + Send>| match payload
        .downcast::<format::Exception>(
    ) {
        Ok(exception) => exception.0,
        Err(payload) => resume_unwind(payload),
    })
}

/// Lint or format what stdin holds. With --reformat or --check, stdout
/// carries it back formatted, for the editor that piped it in to save.
fn run_stdin(config: &Config, out: &mut Printer) -> Result<Outcome, Stop> {
    let mut bytes = Vec::new();
    let _ = std::io::stdin().lock().read_to_end(&mut bytes);
    let stdin_text = String::from_utf8(bytes).map_err(|e| {
        let message = python::utf8_error_message(e.as_bytes(), &e.utf8_error());
        Stop::Usage(UsageError::new(format!(
            "Input on stdin is not valid UTF-8: {message}"
        )))
    })?;
    let excluded = config
        .stdin_filename
        .as_deref()
        .is_some_and(|name| discover::is_excluded(config, Path::new(name)));
    let first_line = stdin_text.split('\n').next().unwrap_or("");
    if excluded || (config.require_pragma && !discover::has_pragma(config, first_line)) {
        // Input skipped on purpose goes back exactly as it came.
        output::print_no_files_to_check(true, out);
        if config.reformat || config.check {
            out.echo_bytes(stdin_text.as_bytes());
        }
        return Err(Stop::Exit(ExitCode::SUCCESS));
    }
    let config = match stdin_name(config) {
        Some(name) => config.for_file(Path::new(name)).map_err(Stop::Usage)?,
        None => Cow::Borrowed(config),
    };
    let (result, formatted) = catch(|| process_stdin(&config, stdin_text)).map_err(Stop::Crash)?;
    if let Some(formatted) = formatted {
        out.echo_bytes(formatted.as_bytes());
    }
    Ok((vec![result], Vec::new()))
}

/// Lint or format the files that `src` names, in parallel.
fn run_files(config: &Config, src: &[PathBuf], out: &mut Printer) -> Result<Outcome, Stop> {
    let phase = profile::start();
    let found = discover::get_src(src, config);
    profile::stop("(discover)", phase);
    if found.paths.is_empty() {
        output::print_no_files_to_check(found.excluded, out);
        return Err(Stop::Exit(if found.excluded || config.allow_empty_input {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        }));
    }
    let hidden = config.quiet || config.github_output || config.sarif;
    if !hidden {
        out.echo("", false);
    }
    out.flush();
    let progress = Progress::start(progress_message(config), found.paths.len(), hidden);
    let outcomes: Vec<Result<Result<FileResult, String>, String>> = found
        .paths
        .par_iter()
        .map(|path| catch(|| process_file(config, path)))
        .collect();
    progress.finish();

    let mut results = Vec::new();
    let mut unreadable = Vec::new();
    for (path, outcome) in found.paths.iter().zip(outcomes) {
        match outcome.map_err(Stop::Crash)? {
            Ok(result) => results.push(result),
            Err(reason) => unreadable.push(Unreadable {
                path: path.to_string_lossy().into_owned(),
                reason,
            }),
        }
    }
    Ok((results, unreadable))
}

/// Run djLint on `src` with the options of the command line, and give the
/// exit code.
pub fn run(src: &[String], options: &Options) -> Result<ExitCode, UsageError> {
    let phase = profile::start();
    let config = Config::new(&src[0], options)?;
    profile::stop("(config)", phase);
    let _report = ProfileReport;
    let mut out = Printer::new();

    let reads_stdin = src.iter().any(|s| s == "-");
    let files = config.files.as_ref().filter(|files| files.truthy());
    let outcome = if reads_stdin && (files.is_none() || config.stdin_filename.is_some()) {
        run_stdin(&config, &mut out)
    } else {
        let src = match files {
            Some(files) if reads_stdin => files_setting(files),
            _ => src.to_vec(),
        };
        let src: Vec<PathBuf> = src.into_iter().map(PathBuf::from).collect();
        run_files(&config, &src, &mut out)
    };
    let (results, unreadable) = match outcome {
        Ok(outcome) => outcome,
        Err(Stop::Exit(code)) => return Ok(code),
        Err(Stop::Usage(error)) => return Err(error),
        Err(Stop::Crash(exception)) => return Ok(crash(&exception)),
    };

    let phase = profile::start();
    let found = if config.sarif {
        output::print_sarif_output(&config, &results, &unreadable, &mut out)
    } else if config.github_output {
        output::print_github_output(&config, &results, &unreadable, &mut out)
    } else {
        match output::print_output(&config, &results, &unreadable, &mut out) {
            Ok(found) => found,
            Err(exception) => {
                out.flush();
                return Ok(crash(&exception));
            }
        }
    };
    profile::stop("(output)", phase);
    out.flush();

    // These files went unchecked, which --warn does not make a pass.
    Ok(if !unreadable.is_empty() {
        ExitCode::from(2)
    } else if found > 0 && !config.warn {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

/// djLint's `_fail_with_usage_code`: an exception that escapes is printed
/// with its traceback (here, its last line: the exception itself) and
/// exits 2, so a crash does not read as "found something".
fn crash(exception: &str) -> ExitCode {
    // traceback.print_exc writes straight to stderr: nothing is stripped
    let mut text = format!("{exception}\n");
    if cfg!(windows) {
        text = text.replace('\n', "\r\n");
    }
    let _ = std::io::Write::write_all(&mut std::io::stderr(), text.as_bytes());
    eprint_line(&style(
        "djLint failed and did not finish checking. This is not a clean run. \
         Please report unexpected failures at https://github.com/djlint/djLint/issues",
        Some(Color::Red),
        true,
        false,
    ));
    ExitCode::from(2)
}

/// Prints the per-rule profile when the run ends.
struct ProfileReport;

impl Drop for ProfileReport {
    fn drop(&mut self) {
        profile::report();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_as_posix() {
        assert_eq!(as_posix("./a//b/./c.html"), "a/b/c.html");
        assert_eq!(as_posix("/a/../b"), "/a/../b");
        assert_eq!(as_posix("-"), "-");
        assert_eq!(as_posix("./"), ".");
    }

    #[test]
    fn exceptions_are_caught() {
        assert_eq!(catch(|| 1), Ok(1));
        let raise = || resume_unwind(Box::new(format::Exception("ValueError: x".into())));
        assert_eq!(catch::<()>(raise), Err("ValueError: x".to_string()));
    }
}
