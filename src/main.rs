//! djlint-rs: a fast, drop-in port of djLint's linter.
//!
//! The command line, the settings and the report follow djLint 1.54.9 to
//! the byte; the formatter (`--reformat`, `--check`) and the language
//! server (`--lsp`) are not ported yet.

/// mimalloc scales across threads far better than the system allocator,
/// which matters with every file linted on its own thread.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[allow(dead_code)] // used by the formatter, which is not wired in yet
mod beautify;
mod cli;
mod config;
mod discover;
mod engine;
mod format;
mod helpers;
mod html_unescape;
mod output;
mod patterns;
mod pcre;
mod pyformat;
mod pyjson;
mod python;
mod re;
mod rules;
mod term;
mod text;
mod tokenizer;
mod yaml;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rayon::prelude::*;

use crate::cli::{Command, Exit, Values};
use crate::config::{Config, Options, UsageError};
use crate::engine::LintError;
use crate::output::{FileResult, Unreadable};
use crate::patterns::{DATA_SET, RuleKind};
use crate::term::{Color, Printer, Stream, eprint_line, print_line, style};

/// The name the program was started by, as click shows it in messages.
fn program_name() -> String {
    std::env::args_os()
        .next()
        .map(PathBuf::from)
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "djlint-rs".to_string())
}

/// click's `UsageError.show`: the usage line and the hint, unless the
/// parser raised it, then the message; exit code 2.
fn usage_error(command: &Command, prog: &str, message: &str, usage: bool) -> ExitCode {
    let text = if usage {
        format!(
            "{}\nTry '{prog} --help' for help.\n\nError: {message}",
            command.usage()
        )
    } else {
        format!("Error: {message}")
    };
    eprint_line(&text);
    ExitCode::from(2)
}

/// The keyword arguments djLint's `main` hands to `Config`.
fn options(values: &Values) -> Options {
    let reformat = values.flag("reformat");
    let check = values.flag("check");
    let src = values.many("src");
    Options {
        extension: values.text_or_empty("extension"),
        ignore: values.text_or_empty("ignore"),
        indent: values.int("indent"),
        quiet: values.flag("quiet"),
        profile: values.text("profile"),
        require_pragma: values.flag("require_pragma"),
        lint: values.flag("lint") || !(reformat || check),
        reformat,
        check,
        stdin_filename: values.text("stdin_filename"),
        use_gitignore: values.flag("use_gitignore"),
        allow_empty_input: values.flag("allow_empty_input"),
        warn: values.flag("warn"),
        preserve_leading_space: values.flag("preserve_leading_space"),
        preserve_blank_lines: values.flag("preserve_blank_lines"),
        preserve_class_newlines: values.flag("preserve_class_newlines"),
        format_css: values.flag("format_css"),
        format_js: values.flag("format_js"),
        configuration: values.path("configuration"),
        prefer_configuration: values.flag("prefer_configuration"),
        rules: values.path("rules"),
        statistics: values.flag("statistics"),
        include: values.text_or_empty("include"),
        ignore_case: values.flag("ignore_case"),
        ignore_blocks: values.text_or_empty("ignore_blocks"),
        blank_line_after_tag: values.text_or_empty("blank_line_after_tag"),
        blank_line_before_tag: values.text_or_empty("blank_line_before_tag"),
        line_break_after_multiline_tag: values.flag("line_break_after_multiline_tag"),
        custom_blocks: values.text_or_empty("custom_blocks"),
        custom_html: values.text_or_empty("custom_html"),
        exclude: values.text_or_empty("exclude"),
        extend_exclude: values.text_or_empty("extend_exclude"),
        linter_output_format: values.text_or_empty("linter_output_format"),
        max_line_length: values.int("max_line_length"),
        max_attribute_length: values.int("max_attribute_length"),
        format_attribute_template_tags: values.flag("format_attribute_template_tags"),
        single_attribute_per_line: values.flag("single_attribute_per_line"),
        format_attribute_js_json: values.flag("format_attribute_js_json"),
        format_attribute_js_json_pattern: values.text_or_empty("format_attribute_js_json_pattern"),
        format_attribute_js_json_min_props: values.int("format_attribute_js_json_min_props"),
        per_file_ignores: values.pairs("per_file_ignores"),
        indent_css: values.int("indent_css"),
        indent_js: values.int("indent_js"),
        close_void_tags: values.flag("close_void_tags"),
        no_line_after_yaml: values.flag("no_line_after_yaml"),
        no_indent_inner_html: values.flag("no_indent_inner_html"),
        sort_attributes: values.flag("sort_attributes"),
        sort_load_tags: values.flag("sort_load_tags"),
        name_endblocks: values.flag("name_endblocks"),
        no_function_formatting: values.flag("no_function_formatting"),
        no_set_formatting: values.flag("no_set_formatting"),
        no_entity_formatting: values.flag("no_entity_formatting"),
        keep_br_inline: values.flag("keep_br_inline"),
        quote_style: values.text("quote_style"),
        max_blank_lines: values.int("max_blank_lines"),
        // On by default inside GitHub Actions.
        github_output: values
            .tristate("github_output")
            .unwrap_or_else(|| std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| !v.is_empty())),
        sarif: values.flag("sarif"),
        stdin: Some(src.iter().any(|s| s == "-")),
    }
}

/// Python's `OSError.strerror` for a file that could not be read, as the C
/// runtime words it.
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

/// `lint_file`: read a file as djLint does (utf-8, universal newlines) and
/// lint it, or say why it could not be read.
fn lint_file(path: &Path, config: &Config) -> Result<Vec<LintError>, String> {
    let config = config.for_file(path);
    let phase = engine::profile::start();
    let bytes = std::fs::read(path).map_err(|e| os_error_reason(&e))?;
    engine::profile::stop("(read)", phase);
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => {
            let message = python::utf8_error_message(e.as_bytes(), &e.utf8_error());
            return Err(format!("not valid UTF-8: {message}"));
        }
    };
    let text = text::normalize_newlines(text);
    let filepath = path.to_string_lossy().replace('\\', "/");
    let phase = engine::profile::start();
    let errors = engine::lint(&text, &filepath, &config);
    engine::profile::stop("(lint)", phase);
    Ok(errors)
}

/// The paths of the `files` setting, as Python iterates the value.
fn files_setting(value: &python::PyValue) -> Vec<String> {
    match value {
        python::PyValue::List(items) => items.iter().map(python::PyValue::py_str).collect(),
        python::PyValue::Str(s) => s.chars().map(String::from).collect(),
        python::PyValue::Dict(d) => d.keys().map(str::to_string).collect(),
        other => vec![other.py_str()],
    }
}

/// click's progress bar, which djLint shows on stderr while it works: on a
/// terminal a bar, elsewhere its label once.
struct Progress {
    label: String,
    total: usize,
    shown: bool,
    terminal: bool,
}

impl Progress {
    fn start(total: usize, hidden: bool) -> Progress {
        let progress = Progress {
            label: format!("Linting {total}/{total} files"),
            total,
            shown: !hidden,
            terminal: Stream::Stderr.is_terminal(),
        };
        if progress.shown {
            if progress.terminal {
                progress.render(0);
            } else {
                eprint_line(&style(&progress.label, Some(Color::Blue), true, false));
            }
        }
        progress
    }

    /// `\r` and the bar, as click draws it (36 characters wide).
    fn render(&self, done: usize) {
        let width = 36;
        let filled = (done * width).checked_div(self.total).unwrap_or(width);
        let line = format!(
            "\r{} {}",
            style(
                &format!("Linting {done}/{} files", self.total),
                Some(Color::Blue),
                true,
                false
            ),
            style(
                &format!("[{}{}]", "#".repeat(filled), "-".repeat(width - filled)),
                Some(Color::Blue),
                false,
                false
            )
        );
        let mut out = Printer::new();
        out.echo_raw(&line, true);
    }

    fn finish(self) {
        if self.shown && self.terminal {
            self.render(self.total);
            eprint_line("");
        }
    }
}

fn main() -> ExitCode {
    let prog = program_name();
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    // djlint-rs's own options, which need no files.
    if args.iter().any(|a| a == "--djlint-version") {
        print_line(&DATA_SET.djlint_version);
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--list-unported") {
        for rule in &DATA_SET.rules {
            if let RuleKind::Module(module) = &rule.kind
                && !rules::is_ported(module)
            {
                print_line(&format!("{} {}", rule.name, rule.message));
            }
        }
        return ExitCode::SUCCESS;
    }

    let command = Command::new(&prog);
    if let [option, stage] = args.as_slice()
        && option == "--debug-format-stage"
    {
        format::debug::replay(stage, |flags| {
            // a path that exists, as the parser wants
            let mut args = vec![".".to_string()];
            args.extend_from_slice(flags);
            let values = command
                .parse(args)
                .unwrap_or_else(|_| panic!("bad flags: {flags:?}"));
            Config::new("dummy/source.html", &options(&values))
                .unwrap_or_else(|e| panic!("bad configuration: {}", e.message))
        });
        return ExitCode::SUCCESS;
    }
    let values = match command.parse(cli::expand_args(args)) {
        Ok(values) => values,
        Err(Exit::Help(text) | Exit::Version(text)) => {
            print_line(&text);
            return ExitCode::SUCCESS;
        }
        Err(Exit::Lsp) => {
            eprint_line("Error: djlint-rs does not have the language server (--lsp) yet.");
            return ExitCode::from(2);
        }
        Err(Exit::Usage { message, usage }) => {
            return usage_error(&command, &prog, &message, usage);
        }
    };
    let options = options(&values);
    let src = values.many("src");
    run(&command, &prog, &src, &options)
}

fn run(command: &Command, prog: &str, src: &[String], options: &Options) -> ExitCode {
    let phase = engine::profile::start();
    let config = match Config::new(&src[0], options) {
        Ok(config) => config,
        Err(UsageError { message }) => return usage_error(command, prog, &message, true),
    };
    engine::profile::stop("(config)", phase);
    if config.reformat || config.check {
        eprint_line(
            "Error: djlint-rs only lints for now: formatting (--reformat, --check) is not implemented yet.",
        );
        return ExitCode::from(2);
    }
    let _report = ProfileReport;
    let mut out = Printer::new();

    let stdin_mode = src.iter().any(|s| s == "-")
        && (!config.files.as_ref().is_some_and(python::PyValue::truthy)
            || config.stdin_filename.is_some());
    let (results, unreadable, files_count) = if stdin_mode {
        let mut bytes = Vec::new();
        let _ = std::io::stdin().lock().read_to_end(&mut bytes);
        let stdin_text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => {
                let message = python::utf8_error_message(e.as_bytes(), &e.utf8_error());
                return usage_error(
                    command,
                    prog,
                    &format!("Input on stdin is not valid UTF-8: {message}"),
                    true,
                );
            }
        };
        let excluded = config
            .stdin_filename
            .as_deref()
            .is_some_and(|name| discover::is_excluded(&config, Path::new(name)));
        let first_line = stdin_text.split('\n').next().unwrap_or("");
        if excluded || (config.require_pragma && !discover::has_pragma(&config, first_line)) {
            output::print_no_files_to_check(true, &mut out);
            return ExitCode::SUCCESS;
        }
        let filename = config
            .stdin_filename
            .clone()
            .unwrap_or_else(|| "-".to_string());
        let file_config = match &config.stdin_filename {
            Some(name) => config.for_file(Path::new(name)),
            None => std::borrow::Cow::Borrowed(&config),
        };
        // As reading a file does, or a rule on blank lines misses `\r\n`.
        let html = stdin_text.replace("\r\n", "\n");
        let filepath = filename.replace('\\', "/");
        let errors = engine::lint(&html, &filepath, &file_config);
        (vec![FileResult { filename, errors }], Vec::new(), 1)
    } else {
        let file_src: Vec<PathBuf> = match &config.files {
            Some(files) if files.truthy() && src.iter().any(|s| s == "-") => files_setting(files)
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            _ => src.iter().map(PathBuf::from).collect(),
        };
        let phase = engine::profile::start();
        let found = discover::get_src(&file_src, &config);
        engine::profile::stop("(discover)", phase);
        if found.paths.is_empty() {
            output::print_no_files_to_check(found.excluded, &mut out);
            return if found.excluded || config.allow_empty_input {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            };
        }
        if !config.quiet && !config.github_output && !config.sarif {
            out.echo("", false);
        }
        out.flush();
        let progress = Progress::start(
            found.paths.len(),
            config.github_output || config.sarif || config.quiet,
        );
        let outcomes: Vec<(PathBuf, Result<Vec<LintError>, String>)> = found
            .paths
            .par_iter()
            .map(|p| (p.clone(), lint_file(p, &config)))
            .collect();
        progress.finish();
        let mut results = Vec::new();
        let mut unreadable = Vec::new();
        for (path, outcome) in outcomes {
            let filename = path.to_string_lossy().into_owned();
            match outcome {
                Ok(errors) => results.push(FileResult { filename, errors }),
                Err(reason) => unreadable.push(Unreadable {
                    path: filename,
                    reason,
                }),
            }
        }
        let count = results.len();
        (results, unreadable, count)
    };

    let phase = engine::profile::start();
    let found = if config.sarif {
        output::print_sarif_output(&config, &results, &unreadable, &mut out)
    } else if config.github_output {
        output::print_github_output(&config, &results, &unreadable, &mut out)
    } else {
        match output::print_output(&config, &results, files_count, &unreadable, &mut out) {
            Ok(found) => found,
            Err(exception) => {
                out.flush();
                return crash(&exception);
            }
        }
    };
    engine::profile::stop("(output)", phase);
    out.flush();

    // These files went unchecked, which --warn does not make a pass.
    if !unreadable.is_empty() {
        ExitCode::from(2)
    } else if found > 0 && !config.warn {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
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
        engine::profile::report();
    }
}
