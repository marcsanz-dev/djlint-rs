//! djlint-rs: a fast, drop-in port of djLint, the HTML template linter and
//! formatter.
//!
//! The findings, the formatted templates, the command line, the settings and
//! the report follow djLint 1.54.11 to the byte.
//!
//! - `run` lints and formats files, and `server` serves editors.
//! - `engine` runs the rules: patterns exported from djLint (`patterns`) and
//!   the ones ported by hand (`rules`).
//! - `format` is the formatter, one module per stage.
//! - `re` gives PCRE2 the semantics of Python's `regex`; the `py*` modules
//!   and `difflib` reproduce the parts of Python's library that djLint's
//!   output depends on.

/// mimalloc scales across threads far better than the system allocator,
/// which matters with every file linted on its own thread.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod beautify;
mod cli;
mod config;
mod difflib;
mod discover;
mod engine;
mod format;
mod gitignore;
mod helpers;
mod html_unescape;
mod interrupt;
mod output;
mod patterns;
mod pcre;
mod pyformat;
mod pyjson;
mod python;
mod re;
mod rules;
mod run;
mod server;
mod term;
mod text;
mod tokenizer;
mod yaml;

use std::path::PathBuf;
use std::process::ExitCode;

use crate::cli::{Command, Exit, Values};
use crate::config::Options;
use crate::term::{eprint_line, print_line};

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
        skip_python_rules: false,
    }
}

/// Enough for documents nested as deep as Python reads them.
const STACK_SIZE: usize = 64 << 20;

fn main() -> ExitCode {
    // it fails only if the pool has started already
    let _ = rayon::ThreadPoolBuilder::new()
        .stack_size(STACK_SIZE)
        .build_global();
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(run_command)
        .expect("the system can start a thread")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn run_command() -> ExitCode {
    let prog = program_name();
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    let command = Command::new(&prog);
    #[cfg(feature = "debug-stages")]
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
            config::Config::new("dummy/source.html", &options(&values))
                .unwrap_or_else(|e| panic!("bad configuration: {e}"))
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
            interrupt::exit_on_ctrl_c(None);
            return ExitCode::from(server::serve());
        }
        Err(Exit::Usage { message, usage }) => {
            return usage_error(&command, &prog, &message, usage);
        }
    };
    interrupt::exit_on_ctrl_c(Some("Aborted!"));
    let options = options(&values);
    let src = values.many("src");
    run::run(&src, &options)
        .unwrap_or_else(|error| usage_error(&command, &prog, &error.to_string(), true))
}
