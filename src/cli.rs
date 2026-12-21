//! djLint's command line, parsed the way click parses it.
//!
//! djLint declares its options with click; djlint-rs reads the same
//! declarations (exported from djLint into `data/djlint_patterns.json`) and
//! follows click 8.5's parser: long and short options, `--opt=value`,
//! `-xVALUE`, `--` ending the options, options that take two values, the
//! order click processes parameters in (eager ones first, then in the order
//! given), its type checks and error messages, and its help layout. On
//! Windows the arguments are expanded as click expands them there (`~`,
//! environment variables and globs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::python::str_repr;

/// What a parameter takes, as click declares it.
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Flag,
    Text,
    Integer,
    Choice(Vec<String>),
    Path {
        exists: bool,
        file_okay: bool,
        dir_okay: bool,
        resolve_path: bool,
        allow_dash: bool,
    },
    /// Two strings (`--per-file-ignores PATTERN CODES`).
    Tuple,
}

#[derive(Clone, Debug)]
struct Param {
    name: String,
    argument: bool,
    opts: Vec<String>,
    secondary_opts: Vec<String>,
    nargs: i64,
    multiple: bool,
    eager: bool,
    metavar: Option<String>,
    kind: Kind,
    help_record: Option<(String, String)>,
}

impl Param {
    fn from_json(v: &Value) -> Param {
        let strings = |key: &str| -> Vec<String> {
            v[key]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let path = &v["path"];
        let flag = |key: &str| path[key].as_bool().unwrap_or(false);
        let kind = match v["type"].as_str().unwrap_or("text") {
            "flag" => Kind::Flag,
            "integer" => Kind::Integer,
            "choice" => Kind::Choice(strings("choices")),
            "path" => Kind::Path {
                exists: flag("exists"),
                file_okay: flag("file_okay"),
                dir_okay: flag("dir_okay"),
                resolve_path: flag("resolve_path"),
                allow_dash: flag("allow_dash"),
            },
            "tuple" => Kind::Tuple,
            _ => Kind::Text,
        };
        let help_record = v["help_record"].as_array().map(|r| {
            (
                r[0].as_str().unwrap_or("").to_string(),
                r[1].as_str().unwrap_or("").to_string(),
            )
        });
        Param {
            name: v["name"].as_str().unwrap_or("").to_string(),
            argument: v["kind"] == "argument",
            opts: strings("opts"),
            secondary_opts: strings("secondary_opts"),
            nargs: v["nargs"].as_i64().unwrap_or(1),
            multiple: v["multiple"].as_bool().unwrap_or(false),
            eager: v["eager"].as_bool().unwrap_or(false),
            metavar: v["metavar"].as_str().map(str::to_string),
            kind,
            help_record,
        }
    }

    fn takes_value(&self) -> bool {
        self.kind != Kind::Flag
    }

    /// click's `get_error_hint`: `'--indent'`, `'-e' / '--extension'`, or
    /// the metavar of an argument.
    fn error_hint(&self) -> String {
        if self.argument {
            return format!("'{}'", self.metavar.as_deref().unwrap_or(&self.name));
        }
        self.opts
            .iter()
            .map(|o| format!("'{o}'"))
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

/// djlint-rs's own options, which djLint does not have: hidden from the
/// help and from click's suggestions.
const HIDDEN_FLAGS: [&str; 2] = ["--list-unported", "--djlint-version"];

/// A value of a parameter once click has converted it.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Bool(Option<bool>),
    Text(Option<String>),
    Int(Option<i64>),
    Path(Option<PathBuf>),
    Pairs(Vec<(String, String)>),
    Many(Vec<String>),
}

/// The converted parameters of a run.
#[derive(Debug, Default)]
pub struct Values {
    map: HashMap<String, Val>,
}

impl Values {
    pub fn flag(&self, name: &str) -> bool {
        matches!(self.map.get(name), Some(Val::Bool(Some(true))))
    }

    /// A flag with a `--no-` form and no default: `None` when not given.
    pub fn tristate(&self, name: &str) -> Option<bool> {
        match self.map.get(name) {
            Some(Val::Bool(b)) => *b,
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<String> {
        match self.map.get(name) {
            Some(Val::Text(t)) => t.clone(),
            _ => None,
        }
    }

    pub fn text_or_empty(&self, name: &str) -> String {
        self.text(name).unwrap_or_default()
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        match self.map.get(name) {
            Some(Val::Int(i)) => *i,
            _ => None,
        }
    }

    pub fn path(&self, name: &str) -> Option<PathBuf> {
        match self.map.get(name) {
            Some(Val::Path(p)) => p.clone(),
            _ => None,
        }
    }

    pub fn pairs(&self, name: &str) -> Vec<(String, String)> {
        match self.map.get(name) {
            Some(Val::Pairs(p)) => p.clone(),
            _ => Vec::new(),
        }
    }

    pub fn many(&self, name: &str) -> Vec<String> {
        match self.map.get(name) {
            Some(Val::Many(v)) => v.clone(),
            _ => Vec::new(),
        }
    }
}

/// How a parse ends when it does not lead to a run.
#[derive(Debug, PartialEq)]
pub enum Exit {
    /// `--help`: the help text, for stdout.
    Help(String),
    /// `--version`.
    Version(String),
    /// `--lsp`.
    Lsp,
    /// A usage error: the message, and whether click shows the usage line
    /// before it (it does unless the parser itself raised it).
    Usage { message: String, usage: bool },
}

/// The raw values the parser collected, before conversion.
#[derive(Clone, Debug)]
enum Raw {
    Flag(bool),
    One(String),
    Pairs(Vec<(String, String)>),
    Many(Vec<String>),
}

/// The command line djLint declares.
pub struct Command {
    params: Vec<Param>,
    prog: String,
}

impl Command {
    pub fn new(prog: &str) -> Command {
        let table = crate::patterns::cli_table();
        let params = table["params"]
            .as_array()
            .expect("the exported command line has parameters")
            .iter()
            .map(Param::from_json)
            .collect();
        Command {
            params,
            prog: prog.to_string(),
        }
    }

    fn find_long(&self, opt: &str) -> Option<(&Param, bool)> {
        self.params.iter().find_map(|p| {
            if p.argument {
                return None;
            }
            if p.opts.iter().any(|o| o == opt && o.starts_with("--")) {
                Some((p, true))
            } else if p.secondary_opts.iter().any(|o| o == opt) {
                Some((p, false))
            } else {
                None
            }
        })
    }

    fn find_short(&self, opt: &str) -> Option<&Param> {
        self.params.iter().find(|p| {
            !p.argument
                && p.opts
                    .iter()
                    .any(|o| o == opt && o.len() == 2 && !o.starts_with("--"))
        })
    }

    /// The long options, in the order click's parser holds them.
    fn long_opts(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for p in self.params.iter().filter(|p| !p.argument) {
            out.extend(
                p.opts
                    .iter()
                    .filter(|o| o.starts_with("--"))
                    .map(String::as_str),
            );
            out.extend(p.secondary_opts.iter().map(String::as_str));
        }
        out
    }

    fn usage_error(&self, message: String) -> Exit {
        Exit::Usage {
            message,
            usage: true,
        }
    }

    /// `NoSuchOption`, with click's suggestions for a long option.
    fn no_such_option(&self, opt: &str, suggest: bool) -> Exit {
        let mut message = format!("No such option {}.", str_repr(opt));
        if suggest {
            let mut close = crate::difflib::get_close_matches(opt, self.long_opts(), 3, 0.6);
            close.sort();
            let listed = close
                .iter()
                .map(|p| str_repr(p))
                .collect::<Vec<_>>()
                .join(", ");
            match close.len() {
                0 => {}
                1 => message.push_str(&format!(" Did you mean {listed}?")),
                _ => message.push_str(&format!(" (Did you mean one of: {listed}?)")),
            }
        }
        self.usage_error(message)
    }

    /// click's `BadOptionUsage`, which the parser raises without the usage.
    fn bad_option_usage(message: String) -> Exit {
        Exit::Usage {
            message,
            usage: false,
        }
    }

    /// Parse the arguments (without the program name), process them in
    /// click's order, and give the converted values.
    pub fn parse(&self, args: Vec<String>) -> Result<Values, Exit> {
        let mut opts: HashMap<String, Raw> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        let mut largs: Vec<String> = Vec::new();
        let mut rargs: std::collections::VecDeque<String> = args.into();

        while let Some(arg) = rargs.pop_front() {
            if arg == "--" {
                break;
            }
            if arg.starts_with('-') && arg.chars().count() > 1 {
                // main handles them before parsing
                if HIDDEN_FLAGS.contains(&arg.as_str()) {
                    continue;
                }
                self.process_opts(&arg, &mut rargs, &mut opts, &mut order)?;
            } else {
                largs.push(arg);
            }
        }
        largs.extend(rargs);
        if let Some(src) = self.params.iter().find(|p| p.argument) {
            order.push(src.name.clone());
            opts.insert(src.name.clone(), Raw::Many(largs));
        }

        // iter_params_for_processing: eager first, then in the order given,
        // then the rest in declaration order.
        let mut params: Vec<&Param> = self.params.iter().collect();
        params.sort_by_key(|p| {
            let index = order
                .iter()
                .position(|n| *n == p.name)
                .unwrap_or(usize::MAX);
            (!p.eager, index)
        });

        let mut values = Values {
            map: HashMap::new(),
        };
        for param in params {
            let raw = opts.get(&param.name);
            let value = self.convert(param, raw)?;
            if param.eager && value == Val::Bool(Some(true)) {
                match param.name.as_str() {
                    "version" => {
                        return Err(Exit::Version(format!(
                            "{}, version {}",
                            self.prog,
                            env!("CARGO_PKG_VERSION")
                        )));
                    }
                    "lsp" => return Err(Exit::Lsp),
                    _ => return Err(Exit::Help(self.help())),
                }
            }
            values.map.insert(param.name.clone(), value);
        }
        Ok(values)
    }

    /// `_process_opts`: a long option, or else a run of short ones.
    fn process_opts(
        &self,
        arg: &str,
        rargs: &mut std::collections::VecDeque<String>,
        opts: &mut HashMap<String, Raw>,
        order: &mut Vec<String>,
    ) -> Result<(), Exit> {
        let (long_opt, explicit) = match arg.split_once('=') {
            Some((o, v)) => (o, Some(v.to_string())),
            None => (arg, None),
        };
        match self.find_long(long_opt) {
            Some((param, primary)) => {
                let value = if param.takes_value() {
                    if let Some(v) = explicit {
                        rargs.push_front(v);
                    }
                    Some(Self::value_from_state(long_opt, param, rargs)?)
                } else if explicit.is_some() {
                    return Err(Self::bad_option_usage(format!(
                        "Option {} does not take a value.",
                        str_repr(long_opt)
                    )));
                } else {
                    None
                };
                Self::store(param, value, primary, opts, order);
                Ok(())
            }
            None => {
                let prefix: String = arg.chars().take(2).collect();
                if prefix == "--" {
                    return Err(self.no_such_option(long_opt, true));
                }
                self.match_short_opt(arg, rargs, opts, order)
            }
        }
    }

    /// `_match_short_opt`: `-ie` is `-i e`; `-qx` is `-q -x`.
    fn match_short_opt(
        &self,
        arg: &str,
        rargs: &mut std::collections::VecDeque<String>,
        opts: &mut HashMap<String, Raw>,
        order: &mut Vec<String>,
    ) -> Result<(), Exit> {
        let chars: Vec<char> = arg.chars().collect();
        let prefix = chars[0];
        let mut i = 1;
        for &ch in &chars[1..] {
            let opt = format!("{prefix}{ch}");
            i += 1;
            let Some(param) = self.find_short(&opt) else {
                return Err(self.no_such_option(&opt, false));
            };
            if param.takes_value() {
                if i < chars.len() {
                    rargs.push_front(chars[i..].iter().collect());
                }
                let value = Self::value_from_state(&opt, param, rargs)?;
                Self::store(param, Some(value), true, opts, order);
                break;
            }
            Self::store(param, None, true, opts, order);
        }
        Ok(())
    }

    /// `_get_value_from_state`: the value(s) an option takes.
    fn value_from_state(
        name: &str,
        param: &Param,
        rargs: &mut std::collections::VecDeque<String>,
    ) -> Result<Raw, Exit> {
        let nargs = param.nargs.max(1) as usize;
        if rargs.len() < nargs {
            return Err(Self::bad_option_usage(if nargs == 1 {
                format!("Option {} requires an argument.", str_repr(name))
            } else {
                format!("Option {} requires {nargs} arguments.", str_repr(name))
            }));
        }
        if nargs == 1 {
            Ok(Raw::One(rargs.pop_front().unwrap_or_default()))
        } else {
            let first = rargs.pop_front().unwrap_or_default();
            let second = rargs.pop_front().unwrap_or_default();
            Ok(Raw::Pairs(vec![(first, second)]))
        }
    }

    fn store(
        param: &Param,
        value: Option<Raw>,
        primary: bool,
        opts: &mut HashMap<String, Raw>,
        order: &mut Vec<String>,
    ) {
        order.push(param.name.clone());
        let value = value.unwrap_or(Raw::Flag(primary));
        match (param.multiple, value, opts.get_mut(&param.name)) {
            (true, Raw::Pairs(new), Some(Raw::Pairs(existing))) => existing.extend(new),
            (_, value, _) => {
                opts.insert(param.name.clone(), value);
            }
        }
    }

    /// `process_value`: convert a raw value to the parameter's type, with
    /// click's errors.
    fn convert(&self, param: &Param, raw: Option<&Raw>) -> Result<Val, Exit> {
        let invalid = |message: String| {
            self.usage_error(format!(
                "Invalid value for {}: {message}",
                param.error_hint()
            ))
        };
        Ok(match (&param.kind, raw) {
            (Kind::Flag, Some(Raw::Flag(b))) => Val::Bool(Some(*b)),
            // --github-output has no default, so it can tell "not given".
            (Kind::Flag, _) if !param.secondary_opts.is_empty() => Val::Bool(None),
            (Kind::Flag, _) => Val::Bool(Some(false)),
            (Kind::Text, Some(Raw::One(s))) => Val::Text(Some(s.clone())),
            (Kind::Text, _) => Val::Text(None),
            (Kind::Integer, Some(Raw::One(s))) => match crate::python::parse_int(s) {
                Some(n) => Val::Int(Some(n)),
                None => {
                    return Err(invalid(format!("{} is not a valid integer.", str_repr(s))));
                }
            },
            (Kind::Integer, _) => Val::Int(None),
            (Kind::Choice(choices), Some(Raw::One(s))) => {
                if choices.contains(s) {
                    Val::Text(Some(s.clone()))
                } else {
                    let listed = choices
                        .iter()
                        .map(|c| str_repr(c))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let verb = if choices.len() == 1 {
                        "is not"
                    } else {
                        "is not one of"
                    };
                    return Err(invalid(format!("{} {verb} {listed}.", str_repr(s))));
                }
            }
            (Kind::Choice(_), _) => Val::Text(None),
            (Kind::Tuple, Some(Raw::Pairs(p))) => Val::Pairs(p.clone()),
            (Kind::Tuple, _) => Val::Pairs(Vec::new()),
            (kind @ Kind::Path { .. }, raw) => {
                if param.argument {
                    let items = match raw {
                        Some(Raw::Many(items)) => items.clone(),
                        _ => Vec::new(),
                    };
                    for item in &items {
                        check_path(kind, item).map_err(invalid)?;
                    }
                    if items.is_empty() {
                        return Err(
                            self.usage_error(format!("Missing argument {}.", param.error_hint()))
                        );
                    }
                    Val::Many(items)
                } else {
                    match raw {
                        Some(Raw::One(s)) => Val::Path(Some(check_path(kind, s).map_err(invalid)?)),
                        _ => Val::Path(None),
                    }
                }
            }
        })
    }

    /// The usage line, as click writes it.
    pub fn usage(&self) -> String {
        let pieces = crate::patterns::cli_table()["usage_pieces"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let formatter = HelpFormatter::new();
        let usage_prefix = format!("Usage: {} ", self.prog);
        let text_width = formatter.width;
        if text_width >= usage_prefix.chars().count() + 20 {
            let indent = " ".repeat(usage_prefix.chars().count());
            wrap_text(&pieces, text_width, &usage_prefix, &indent, false)
        } else {
            let indent = " ".repeat("Usage: ".len() + 4);
            format!(
                "{usage_prefix}\n{}",
                wrap_text(&pieces, text_width, &indent, &indent, false)
            )
        }
    }

    /// The text `--help` prints: djLint's sectioned layout.
    pub fn help(&self) -> String {
        let table = crate::patterns::cli_table();
        let formatter = HelpFormatter::new();
        let mut out = self.usage();
        out.push('\n');
        if let Some(help) = table["help"].as_str() {
            out.push('\n');
            out.push_str(&wrap_text(help, formatter.width - 2, "  ", "  ", true));
            out.push('\n');
        }
        let records: HashMap<&str, &(String, String)> = self
            .params
            .iter()
            .filter_map(|p| p.help_record.as_ref().map(|r| (p.name.as_str(), r)))
            .collect();
        let names_of = |v: &Value| -> Vec<String> {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let other_first = names_of(&table["help_other"]);
        let mut sections: Vec<(String, Vec<String>)> = table["help_sections"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|s| (s[0].as_str().unwrap_or("").to_string(), names_of(&s[1])))
                    .collect()
            })
            .unwrap_or_default();
        let listed: Vec<String> = sections
            .iter()
            .flat_map(|(_, n)| n.iter().cloned())
            .chain(other_first.iter().cloned())
            .collect();
        // Listed last, with any option the sections leave out. click names
        // the help option `_click_default_help` until it adds it as `help`.
        let mut other = other_first.clone();
        for p in &self.params {
            if p.help_record.is_some() && !listed.contains(&p.name) {
                let name = if p.name == "_click_default_help" {
                    "help".to_string()
                } else {
                    p.name.clone()
                };
                if !other.contains(&name) {
                    other.push(name);
                }
            }
        }
        sections.push(("Other".to_string(), other));
        let width = table["help_option_width"].as_u64().unwrap_or(30) as usize;
        for (title, names) in sections {
            let rows: Vec<(String, &str)> = names
                .iter()
                .filter_map(|name| {
                    let key = if name == "help" && !records.contains_key("help") {
                        "_click_default_help"
                    } else {
                        name.as_str()
                    };
                    records.get(key)
                })
                .map(|(option, text)| (format!("{option:<width$}"), text.as_str()))
                .collect();
            if rows.is_empty() {
                continue;
            }
            out.push('\n');
            out.push_str(&format!("{title}:\n"));
            out.push_str(&formatter.definition_list(&rows, width, 2));
        }
        out.trim_end_matches('\n').to_string()
    }
}

/// click's `Path` type: the checks on a path option or argument.
fn check_path(kind: &Kind, value: &str) -> Result<PathBuf, String> {
    let Kind::Path {
        exists,
        file_okay,
        dir_okay,
        resolve_path,
        allow_dash,
    } = kind
    else {
        return Ok(PathBuf::from(value));
    };
    if *file_okay && *allow_dash && value == "-" {
        return Ok(PathBuf::from(value));
    }
    let name = match (file_okay, dir_okay) {
        (true, false) => "File",
        (false, true) => "Directory",
        _ => "Path",
    };
    let path = if *resolve_path {
        crate::config::resolve(Path::new(value))
    } else {
        PathBuf::from(value)
    };
    let shown = str_repr(value);
    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(_) if !exists => return Ok(path),
        Err(_) => return Err(format!("{name} {shown} does not exist.")),
    };
    if !file_okay && meta.is_file() {
        return Err(format!("{name} {shown} is a file."));
    }
    if !dir_okay && meta.is_dir() {
        return Err(format!("{name} {shown} is a directory."));
    }
    Ok(path)
}

/// `shutil.get_terminal_size().columns`: `COLUMNS`, else the width of the
/// terminal on stdout, else 80.
pub fn terminal_columns() -> usize {
    if let Some(columns) = std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.trim().parse::<i64>().ok())
        .filter(|&c| c > 0)
    {
        return columns as usize;
    }
    terminal_size::terminal_size_of(std::io::stdout())
        .map(|(w, _)| usize::from(w.0))
        .filter(|&w| w > 0)
        .unwrap_or(80)
}

/// click's `HelpFormatter`, as much of it as djLint's help uses.
struct HelpFormatter {
    width: usize,
}

impl HelpFormatter {
    fn new() -> HelpFormatter {
        HelpFormatter {
            width: terminal_columns().min(80).saturating_sub(2).max(50),
        }
    }

    /// `write_dl` inside a section (indented by 2).
    fn definition_list(
        &self,
        rows: &[(String, &str)],
        col_max: usize,
        col_spacing: usize,
    ) -> String {
        let indent = 2;
        let widest = rows
            .iter()
            .map(|(f, _)| f.chars().count())
            .max()
            .unwrap_or(0);
        let first_col = widest.min(col_max) + col_spacing;
        let mut out = String::new();
        for (first, second) in rows {
            out.push_str(&" ".repeat(indent));
            out.push_str(first);
            if second.is_empty() {
                out.push('\n');
                continue;
            }
            let len = first.chars().count();
            if len <= first_col - col_spacing {
                out.push_str(&" ".repeat(first_col - len));
            } else {
                out.push('\n');
                out.push_str(&" ".repeat(first_col + indent));
            }
            let text_width = (self.width as i64 - first_col as i64 - 2).max(10) as usize;
            let wrapped = wrap_text(second, text_width, "", "", true);
            let mut lines = wrapped.lines();
            match lines.next() {
                Some(line) => {
                    out.push_str(line);
                    out.push('\n');
                    for line in lines {
                        out.push_str(&" ".repeat(first_col + indent));
                        out.push_str(line);
                        out.push('\n');
                    }
                }
                None => out.push('\n'),
            }
        }
        out
    }
}

/// click's `wrap_text`.
fn wrap_text(
    text: &str,
    width: usize,
    initial_indent: &str,
    subsequent_indent: &str,
    preserve_paragraphs: bool,
) -> String {
    let wrapper = TextWrapper {
        width,
        initial_indent: initial_indent.to_string(),
        subsequent_indent: subsequent_indent.to_string(),
    };
    if !preserve_paragraphs {
        return wrapper.fill(text);
    }
    // Paragraphs are separated by blank lines; each keeps the indent of
    // its first line.
    let mut paragraphs: Vec<(usize, String)> = Vec::new();
    let mut buf: Vec<&str> = Vec::new();
    let mut indent: Option<usize> = None;
    let flush = |buf: &mut Vec<&str>, indent: Option<usize>, out: &mut Vec<(usize, String)>| {
        if !buf.is_empty() {
            out.push((indent.unwrap_or(0), buf.join(" ")));
            buf.clear();
        }
    };
    for line in text.lines() {
        if line.is_empty() {
            flush(&mut buf, indent, &mut paragraphs);
            indent = None;
        } else {
            let mut line = line;
            if indent.is_none() {
                let stripped = line.trim_start();
                indent = Some(line.chars().count() - stripped.chars().count());
                line = stripped;
            }
            buf.push(line);
        }
    }
    flush(&mut buf, indent, &mut paragraphs);
    paragraphs
        .into_iter()
        .map(|(extra, text)| {
            let pad = " ".repeat(extra);
            TextWrapper {
                width,
                initial_indent: format!("{initial_indent}{pad}"),
                subsequent_indent: format!("{subsequent_indent}{pad}"),
            }
            .fill(&text)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Python's `textwrap.TextWrapper`, with click's handling of long words.
struct TextWrapper {
    width: usize,
    initial_indent: String,
    subsequent_indent: String,
}

impl TextWrapper {
    fn fill(&self, text: &str) -> String {
        self.wrap(text).join("\n")
    }

    /// `_split`: textwrap's chunks, hyphenated words split after the hyphen.
    fn chunks(text: &str) -> Vec<String> {
        static WORDSEP: std::sync::LazyLock<crate::re::Re> = std::sync::LazyLock::new(|| {
            let spec = &crate::patterns::cli_table()["wordsep_re"];
            crate::re::Re::new(
                spec["pattern"].as_str().unwrap_or(""),
                spec["flags"].as_u64().unwrap_or(0) as u32,
            )
            .expect("textwrap's word separator compiles")
        });
        let mut out = Vec::new();
        let mut last = 0;
        for m in WORDSEP.find_iter(text) {
            if m.start > last {
                out.push(text[last..m.start].to_string());
            }
            if m.end > m.start {
                out.push(text[m.start..m.end].to_string());
            }
            last = m.end;
        }
        if last < text.len() {
            out.push(text[last..].to_string());
        }
        out
    }

    fn wrap(&self, text: &str) -> Vec<String> {
        let len = |s: &str| s.chars().count();
        let is_blank = |s: &str| s.trim().is_empty();
        let mut chunks = Self::chunks(&text.replace('\t', "        "));
        chunks.reverse();
        let mut lines: Vec<String> = Vec::new();
        while !chunks.is_empty() {
            let mut cur_line: Vec<String> = Vec::new();
            let mut cur_len = 0;
            let indent = if lines.is_empty() {
                &self.initial_indent
            } else {
                &self.subsequent_indent
            };
            let width = self.width.saturating_sub(len(indent));
            if chunks.last().is_some_and(|c| is_blank(c)) && !lines.is_empty() {
                chunks.pop();
            }
            while let Some(chunk) = chunks.last() {
                let n = len(chunk);
                if cur_len + n <= width {
                    cur_len += n;
                    cur_line.push(chunks.pop().unwrap_or_default());
                } else {
                    break;
                }
            }
            if let Some(last) = chunks.last_mut()
                && len(last) > width
            {
                let space_left = width.saturating_sub(cur_len).max(1);
                let cut: String = last.chars().take(space_left).collect();
                *last = last.chars().skip(space_left).collect();
                cur_line.push(cut);
            }
            if cur_line.last().is_some_and(|c| is_blank(c)) {
                cur_line.pop();
            }
            if !cur_line.is_empty() {
                lines.push(format!("{indent}{}", cur_line.concat()));
            }
        }
        lines
    }
}

/// click's `_expand_args`, which it runs on Windows only: each argument
/// gets `~` and environment variables expanded, and is replaced by the
/// paths it matches as a glob, if any.
pub fn expand_args(args: Vec<String>) -> Vec<String> {
    if !cfg!(windows) {
        return args;
    }
    let mut out = Vec::new();
    for arg in args {
        let arg = expandvars(&expanduser(&arg));
        let matches = glob::glob(&arg);
        if matches.is_empty() {
            out.push(arg);
        } else {
            out.extend(matches);
        }
    }
    out
}

/// `ntpath.expanduser`.
fn expanduser(path: &str) -> String {
    if !path.starts_with('~') {
        return path.to_string();
    }
    let i = path
        .char_indices()
        .skip(1)
        .find(|(_, c)| *c == '/' || *c == '\\')
        .map_or(path.len(), |(i, _)| i);
    let home = match std::env::var("USERPROFILE") {
        Ok(h) => h,
        Err(_) => match (std::env::var("HOMEDRIVE"), std::env::var("HOMEPATH")) {
            (Ok(drive), Ok(home)) => format!("{drive}{home}"),
            (Err(_), Ok(home)) => home,
            _ => return path.to_string(),
        },
    };
    let home = if i != 1 {
        let target = &path[1..i];
        let home_path = Path::new(&home);
        if home_path.file_name().and_then(|n| n.to_str()) != Some(target) {
            match home_path.parent() {
                Some(parent) => parent.join(target).to_string_lossy().into_owned(),
                None => home.clone(),
            }
        } else {
            home.clone()
        }
    } else {
        home
    };
    format!("{home}{}", &path[i..])
}

/// `ntpath.expandvars`: `$var`, `${var}` and `%var%`, but not inside
/// single quotes; an unknown variable stays as written.
fn expandvars(path: &str) -> String {
    if !path.contains('$') && !path.contains('%') {
        return path.to_string();
    }
    let lookup = |name: &str| std::env::var(name).ok().filter(|_| !name.is_empty());
    let is_varchar = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut path: Vec<char> = path.chars().collect();
    let mut res = String::new();
    let mut index = 0;
    while index < path.len() {
        let c = path[index];
        match c {
            '\'' => {
                path = path[index + 1..].to_vec();
                match path.iter().position(|&x| x == '\'') {
                    Some(i) => {
                        res.push('\'');
                        res.extend(&path[..=i]);
                        index = i;
                    }
                    None => {
                        res.push('\'');
                        res.extend(&path);
                        index = path.len().saturating_sub(1);
                    }
                }
            }
            '%' => {
                if path.get(index + 1) == Some(&'%') {
                    res.push('%');
                    index += 1;
                } else {
                    path = path[index + 1..].to_vec();
                    match path.iter().position(|&x| x == '%') {
                        None => {
                            res.push('%');
                            res.extend(&path);
                            index = path.len().saturating_sub(1);
                        }
                        Some(i) => {
                            let var: String = path[..i].iter().collect();
                            match lookup(&var) {
                                Some(value) => res.push_str(&value),
                                None => res.push_str(&format!("%{var}%")),
                            }
                            index = i;
                        }
                    }
                }
            }
            '$' => {
                if path.get(index + 1) == Some(&'$') {
                    res.push('$');
                    index += 1;
                } else if path.get(index + 1) == Some(&'{') {
                    path = path[index + 2..].to_vec();
                    match path.iter().position(|&x| x == '}') {
                        None => {
                            res.push_str("${");
                            res.extend(&path);
                            index = path.len().saturating_sub(1);
                        }
                        Some(i) => {
                            let var: String = path[..i].iter().collect();
                            match lookup(&var) {
                                Some(value) => res.push_str(&value),
                                None => res.push_str(&format!("${{{var}}}")),
                            }
                            index = i;
                        }
                    }
                } else {
                    let mut var = String::new();
                    index += 1;
                    while let Some(&c) = path.get(index).filter(|c| is_varchar(**c)) {
                        var.push(c);
                        index += 1;
                    }
                    match lookup(&var) {
                        Some(value) => res.push_str(&value),
                        None => res.push_str(&format!("${var}")),
                    }
                    if index < path.len() {
                        index -= 1;
                    }
                }
            }
            c => res.push(c),
        }
        index += 1;
    }
    res
}

/// Python's `glob.glob(pattern, recursive=True)` and `fnmatch`, as click
/// uses them on Windows.
mod glob {
    use std::path::Path;

    fn has_magic(s: &str) -> bool {
        s.contains(['*', '?', '['])
    }

    fn is_sep(c: char) -> bool {
        c == '/' || c == '\\'
    }

    /// `os.path.split`: the head keeps its drive and root.
    fn split(path: &str) -> (String, String) {
        let (drive, rest) = split_drive(path);
        let i = rest.rfind(is_sep).map_or(0, |i| i + 1);
        let (head, tail) = rest.split_at(i);
        let trimmed = head.trim_end_matches(is_sep);
        let head = if trimmed.is_empty() { head } else { trimmed };
        (format!("{drive}{head}"), tail.to_string())
    }

    fn split_drive(path: &str) -> (&str, &str) {
        let bytes = path.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            path.split_at(2)
        } else {
            ("", path)
        }
    }

    fn join(dir: &str, name: &str) -> String {
        if dir.is_empty() {
            name.to_string()
        } else if dir.ends_with(is_sep) || (dir.len() == 2 && dir.ends_with(':')) {
            format!("{dir}{name}")
        } else {
            format!("{dir}\\{name}")
        }
    }

    /// The names in a folder, in the order Windows lists them.
    fn listdir(dir: &str, dironly: bool) -> Vec<String> {
        let path = if dir.is_empty() { "." } else { dir };
        let Ok(entries) = std::fs::read_dir(path) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|e| !dironly || e.file_type().is_ok_and(|t| t.is_dir()) || e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_by_key(|n| n.to_uppercase());
        names
    }

    /// `fnmatch.fnmatch` on Windows: case-insensitive, `/` and `\` alike.
    pub fn fnmatch(name: &str, pattern: &str) -> bool {
        let norm = |s: &str| -> Vec<char> { s.to_lowercase().replace('/', "\\").chars().collect() };
        matches(&norm(name), &norm(pattern))
    }

    fn matches(name: &[char], pattern: &[char]) -> bool {
        let Some(&p) = pattern.first() else {
            return name.is_empty();
        };
        match p {
            '*' => (0..=name.len()).any(|i| matches(&name[i..], &pattern[1..])),
            '?' => !name.is_empty() && matches(&name[1..], &pattern[1..]),
            '[' => match class_end(pattern) {
                None => name.first() == Some(&'[') && matches(&name[1..], &pattern[1..]),
                Some(end) => {
                    let Some(&c) = name.first() else { return false };
                    in_class(c, &pattern[1..end]) && matches(&name[1..], &pattern[end + 1..])
                }
            },
            p => name.first() == Some(&p) && matches(&name[1..], &pattern[1..]),
        }
    }

    /// The index of the `]` closing a class that starts at 0.
    fn class_end(pattern: &[char]) -> Option<usize> {
        let mut j = 1;
        if pattern.get(j) == Some(&'!') {
            j += 1;
        }
        if pattern.get(j) == Some(&']') {
            j += 1;
        }
        while j < pattern.len() && pattern[j] != ']' {
            j += 1;
        }
        (j < pattern.len()).then_some(j)
    }

    fn in_class(c: char, body: &[char]) -> bool {
        let (negated, body) = match body.first() {
            Some('!') => (true, &body[1..]),
            _ => (false, body),
        };
        let mut found = false;
        let mut i = 0;
        while i < body.len() {
            if i + 2 < body.len() && body[i + 1] == '-' {
                if body[i] <= c && c <= body[i + 2] {
                    found = true;
                }
                i += 3;
            } else {
                if body[i] == c {
                    found = true;
                }
                i += 1;
            }
        }
        found != negated
    }

    fn lexists(path: &str) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    fn isdir(path: &str) -> bool {
        Path::new(if path.is_empty() { "." } else { path }).is_dir()
    }

    fn hidden(name: &str) -> bool {
        name.starts_with('.')
    }

    fn glob1(dir: &str, pattern: &str, dironly: bool) -> Vec<String> {
        listdir(dir, dironly)
            .into_iter()
            .filter(|n| hidden(pattern) || !hidden(n))
            .filter(|n| fnmatch(n, pattern))
            .collect()
    }

    fn glob0(dir: &str, basename: &str) -> Vec<String> {
        if basename.is_empty() {
            if isdir(dir) {
                return vec![String::new()];
            }
        } else if lexists(&join(dir, basename)) {
            return vec![basename.to_string()];
        }
        Vec::new()
    }

    fn rlistdir(dir: &str, dironly: bool) -> Vec<String> {
        let mut out = Vec::new();
        for name in listdir(dir, dironly) {
            if hidden(&name) {
                continue;
            }
            let path = join(dir, &name);
            out.push(name.clone());
            for sub in rlistdir(&path, dironly) {
                out.push(join(&name, &sub));
            }
        }
        out
    }

    fn glob2(dir: &str, dironly: bool) -> Vec<String> {
        let mut out = Vec::new();
        if dir.is_empty() || isdir(dir) {
            out.push(String::new());
        }
        out.extend(rlistdir(dir, dironly));
        out
    }

    fn iglob(pathname: &str, dironly: bool) -> Vec<String> {
        let (dirname, basename) = split(pathname);
        if !has_magic(pathname) {
            let found = if basename.is_empty() {
                isdir(&dirname)
            } else {
                lexists(pathname)
            };
            return if found {
                vec![pathname.to_string()]
            } else {
                Vec::new()
            };
        }
        if dirname.is_empty() {
            return if basename == "**" {
                glob2("", dironly)
            } else {
                glob1("", &basename, dironly)
            };
        }
        let dirs = if dirname != pathname && has_magic(&dirname) {
            iglob(&dirname, true)
        } else {
            vec![dirname]
        };
        let mut out = Vec::new();
        for dir in dirs {
            let names = if !has_magic(&basename) {
                glob0(&dir, &basename)
            } else if basename == "**" {
                glob2(&dir, dironly)
            } else {
                glob1(&dir, &basename, dironly)
            };
            for name in names {
                out.push(join(&dir, &name));
            }
        }
        out
    }

    /// `glob.glob(pathname, recursive=True)`.
    pub fn glob(pathname: &str) -> Vec<String> {
        if pathname.is_empty() {
            return Vec::new();
        }
        let mut found = iglob(pathname, false);
        // A pattern starting with `**` yields the folder itself as "" first.
        if pathname.starts_with("**") && found.first().is_some_and(String::is_empty) {
            found.remove(0);
        }
        found
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn fnmatch_like_python_on_windows() {
            assert!(fnmatch("Index.HTML", "*.html"));
            assert!(fnmatch("a1.txt", "a[0-9].txt"));
            assert!(!fnmatch("ab.txt", "a[!b].txt"));
            assert!(fnmatch("[x", "[x"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Values, Exit> {
        Command::new("djlint").parse(args.iter().map(|s| s.to_string()).collect())
    }

    fn usage_message(result: Result<Values, Exit>) -> (String, bool) {
        match result {
            Err(Exit::Usage { message, usage }) => (message, usage),
            other => panic!("expected a usage error, got {other:?}"),
        }
    }

    #[test]
    fn parses_like_click() {
        let v = parse(&[
            "-",
            "--profile=django",
            "-ie",
            "--per-file-ignores",
            "a",
            "H001",
        ])
        .unwrap();
        assert_eq!(v.text("profile").as_deref(), Some("django"));
        assert_eq!(v.text("ignore").as_deref(), Some("e"));
        assert_eq!(v.pairs("per_file_ignores"), [("a".into(), "H001".into())]);
        assert_eq!(v.many("src"), ["-"]);
        assert_eq!(v.tristate("github_output"), None);
        let v = parse(&["-", "--no-github-output"]).unwrap();
        assert_eq!(v.tristate("github_output"), Some(false));
    }

    #[test]
    fn errors_like_click() {
        assert_eq!(
            usage_message(parse(&["-", "--profil", "x"])),
            (
                "No such option '--profil'. Did you mean '--profile'?".into(),
                true
            )
        );
        assert_eq!(
            usage_message(parse(&["-", "--profile"])),
            ("Option '--profile' requires an argument.".into(), false)
        );
        assert_eq!(
            usage_message(parse(&["-", "--lint=1"])),
            ("Option '--lint' does not take a value.".into(), false)
        );
        assert_eq!(
            usage_message(parse(&["-", "--indent", "x"])),
            (
                "Invalid value for '--indent': 'x' is not a valid integer.".into(),
                true
            )
        );
        assert_eq!(
            usage_message(parse(&[])),
            ("Missing argument 'SRC ...'.".into(), true)
        );
        assert_eq!(
            usage_message(parse(&["-", "--quote-style", "x"])),
            (
                "Invalid value for '--quote-style': 'x' is not one of 'double', 'single'.".into(),
                true
            )
        );
    }

    #[test]
    fn eager_options_win() {
        assert!(matches!(
            parse(&["--indent", "x", "--help"]),
            Err(Exit::Help(_))
        ));
        assert!(matches!(
            parse(&["--version", "--help"]),
            Err(Exit::Version(_))
        ));
    }

    #[test]
    fn wraps_like_textwrap() {
        let wrapped = wrap_text(
            "Regexes of the paths to skip, comma-separated, in place of the default list.",
            44,
            "",
            "",
            true,
        );
        assert_eq!(
            wrapped,
            "Regexes of the paths to skip, comma-\nseparated, in place of the default list."
        );
    }

    #[test]
    fn expands_variables_like_ntpath() {
        // SAFETY: tests that set this variable run on one thread here.
        unsafe { std::env::set_var("DJLINT_RS_TEST_VAR", "v") };
        assert_eq!(expandvars("a$DJLINT_RS_TEST_VAR/b"), "av/b");
        assert_eq!(expandvars("%DJLINT_RS_TEST_VAR%x"), "vx");
        assert_eq!(expandvars("${DJLINT_RS_TEST_VAR}"), "v");
        assert_eq!(expandvars("'$DJLINT_RS_TEST_VAR'"), "'$DJLINT_RS_TEST_VAR'");
        assert_eq!(expandvars("$NOPE_NOT_SET_X"), "$NOPE_NOT_SET_X");
        assert_eq!(expandvars("100%"), "100%");
    }
}
