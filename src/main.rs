//! djlint-rs: a fast, drop-in port of djLint's linter.

/// mimalloc scales across threads far better than the system allocator,
/// which matters with every file linted on its own thread.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[allow(dead_code)] // used by the formatter, which is not wired in yet
mod beautify;
mod config;
mod discover;
mod engine;
mod helpers;
mod output;
mod patterns;
mod pcre;
mod re;
mod rules;
mod text;
mod tokenizer;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use rayon::prelude::*;

use crate::config::{CliOptions, Config};
use crate::engine::LintError;
use crate::patterns::{DATA_SET, RuleKind};

#[derive(Parser, Debug)]
#[command(
    name = "djlint-rs",
    version,
    about = "A fast, drop-in port of djLint's HTML template linter."
)]
struct Cli {
    /// Files or folders to lint.
    #[arg(required_unless_present = "list_unported")]
    src: Vec<PathBuf>,

    /// Lint the files (the default, kept for compatibility with djLint).
    #[arg(long)]
    lint: bool,
    /// Not supported yet: djlint-rs only lints.
    #[arg(long, hide = true)]
    reformat: bool,
    /// Not supported yet: djlint-rs only lints.
    #[arg(long, hide = true)]
    check: bool,

    /// Extension of the files to look for in folders.
    #[arg(short = 'e', long, value_name = "EXT")]
    extension: Option<String>,
    /// Regexes of the paths to skip, comma-separated, in place of the default list.
    #[arg(long, value_name = "PATHS")]
    exclude: Option<String>,
    /// Regexes of the paths to skip on top of the exclude list.
    #[arg(long, value_name = "PATHS")]
    extend_exclude: Option<String>,
    /// Also skip the paths that the .gitignore in the project root lists.
    #[arg(long)]
    use_gitignore: bool,
    /// Exit with 0 instead of 2 when the given paths match no files.
    #[arg(long)]
    allow_empty_input: bool,

    /// Template language: html, django, jinja, nunjucks, handlebars, liquid,
    /// golang, angular, tera, askama, mako or all.
    #[arg(long, value_name = "NAME")]
    profile: Option<String>,
    /// Global config file: a pyproject.toml, djlint.toml or .djlintrc.
    #[arg(long, value_name = "FILE")]
    configuration: Option<PathBuf>,

    /// Linter codes to skip, comma-separated, for example H014,H017.
    #[arg(short = 'i', long, value_name = "CODES")]
    ignore: Option<String>,
    /// Linter codes to turn on, comma-separated, for example H017.
    #[arg(long, value_name = "CODES")]
    include: Option<String>,
    /// Skip linter codes in the files whose path matches a regex.
    #[arg(long, num_args = 2, value_names = ["PATTERN", "CODES"], action = clap::ArgAction::Append)]
    per_file_ignores: Vec<String>,

    /// Do not print the summary.
    #[arg(long)]
    quiet: bool,
    /// Exit with 0 instead of 1 when there are lint errors.
    #[arg(long)]
    warn: bool,
    /// After linting, print how many times each code was found.
    #[arg(long)]
    statistics: bool,
    /// Layout of each lint message, from {filename}, {line}, {end}, {code},
    /// {message} and {match}.
    #[arg(long, value_name = "FORMAT")]
    linter_output_format: Option<String>,

    /// Keep at most this many blank lines in a row.
    #[arg(long, value_name = "N")]
    max_blank_lines: Option<i64>,
    /// Keep blank lines where possible.
    #[arg(long)]
    preserve_blank_lines: bool,
    /// Do not fix the case of known HTML tags (turns off H009 and H010).
    #[arg(long)]
    ignore_case: bool,
    /// Close void tags with a slash (turns off H018).
    #[arg(long)]
    close_void_tags: bool,
    /// Quotes for strings inside template tags.
    #[arg(long, value_parser = ["double", "single"])]
    quote_style: Option<String>,
    /// Names of the custom template blocks, comma-separated.
    #[arg(long, value_name = "TAGS")]
    custom_blocks: Option<String>,
    /// Names of the custom HTML tags, comma-separated.
    #[arg(long, value_name = "TAGS")]
    custom_html: Option<String>,

    /// List the djLint rules this build does not implement yet.
    #[arg(long)]
    list_unported: bool,

    /// Print the version of djLint whose findings this build reproduces.
    #[arg(long, hide = true)]
    djlint_version: bool,
}

fn lint_file(path: &PathBuf, config: &Config) -> Result<Vec<LintError>, String> {
    let phase = engine::profile::start();
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    engine::profile::stop("(read)", phase);
    let text = String::from_utf8(bytes).map_err(|_| "it is not valid UTF-8".to_string())?;
    let text = text::normalize_newlines(text);
    let filepath = path.to_string_lossy().replace('\\', "/");
    let phase = engine::profile::start();
    let errors = engine::lint(&text, &filepath, config);
    engine::profile::stop("(lint)", phase);
    Ok(errors)
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    if cli.djlint_version {
        println!("{}", DATA_SET.djlint_version);
        return ExitCode::SUCCESS;
    }
    if cli.list_unported {
        for rule in &DATA_SET.rules {
            if let RuleKind::Module(module) = &rule.kind
                && !rules::is_ported(module)
            {
                println!("{} {}", rule.name, rule.message);
            }
        }
        return ExitCode::SUCCESS;
    }
    if cli.reformat || cli.check {
        eprintln!("djlint-rs only lints for now: --reformat and --check are not supported.");
        return ExitCode::from(2);
    }

    let options = CliOptions {
        profile: cli.profile,
        ignore: cli.ignore,
        include: cli.include,
        extension: cli.extension,
        exclude: cli.exclude,
        extend_exclude: cli.extend_exclude,
        linter_output_format: cli.linter_output_format,
        per_file_ignores: cli
            .per_file_ignores
            .chunks(2)
            .map(|c| (c[0].clone(), c[1].clone()))
            .collect(),
        configuration: cli.configuration,
        use_gitignore: cli.use_gitignore,
        preserve_blank_lines: cli.preserve_blank_lines,
        max_blank_lines: cli.max_blank_lines,
        quote_style: cli.quote_style,
        ignore_case: cli.ignore_case,
        close_void_tags: cli.close_void_tags,
        quiet: cli.quiet,
        warn: cli.warn,
        statistics: cli.statistics,
        custom_blocks: cli.custom_blocks,
        custom_html: cli.custom_html,
    };

    let phase = engine::profile::start();
    let config = match Config::load(&cli.src[0], &options) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e:#}");
            return ExitCode::from(2);
        }
    };

    if !config.custom_blocks.is_empty() || !config.custom_html.is_empty() {
        eprintln!(
            "Warning: custom_blocks and custom_html are not supported yet; \
             findings may differ from djLint's."
        );
    }

    engine::profile::stop("(config)", phase);
    let phase = engine::profile::start();
    let src = discover::get_src(&cli.src, &config);
    engine::profile::stop("(discover)", phase);
    if src.paths.is_empty() {
        let mut message = "No files to check! 😢".to_string();
        if src.excluded {
            message.push_str(" Everything that matched was skipped by the configuration.");
        }
        eprintln!("{message}");
        return if src.excluded || cli.allow_empty_input {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        };
    }

    if !config.quiet {
        println!();
    }
    let _report = ProfileReport;

    let outcomes: Vec<(PathBuf, Result<Vec<LintError>, String>)> = src
        .paths
        .par_iter()
        .map(|p| (p.clone(), lint_file(p, &config)))
        .collect();

    let mut results: BTreeMap<String, Vec<LintError>> = BTreeMap::new();
    let mut unreadable = Vec::new();
    for (path, outcome) in outcomes {
        let name = discover::relative_path(&path, &config.project_root);
        match outcome {
            Ok(errors) => {
                results.insert(name, errors);
            }
            Err(reason) => unreadable.push((name, reason)),
        }
    }

    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let phase = engine::profile::start();
    let found = output::print_output(&config, &results, results.len(), &mut out).unwrap_or(0);
    engine::profile::stop("(output)", phase);
    drop(out);
    for (name, reason) in &unreadable {
        eprintln!("Error: {name}: {reason}");
    }

    if !unreadable.is_empty() {
        ExitCode::from(2)
    } else if found > 0 && !config.warn {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Prints the per-rule profile when main returns.
struct ProfileReport;

impl Drop for ProfileReport {
    fn drop(&mut self) {
        engine::profile::report();
    }
}
