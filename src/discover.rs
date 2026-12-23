//! Which files to lint, as djLint's `src.py` picks them.

use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::gitignore::{bracket_length, push_class, push_literal};
use crate::re::{Re, flags};

pub struct SrcFiles {
    pub paths: Vec<PathBuf>,
    /// Candidates were found but the configuration skipped every one.
    pub excluded: bool,
}

fn posix(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Lexically normalize an absolute path (`os.path.normpath(abspath)`).
pub fn normalize(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `_exclude_match`: the exclude patterns, against the path relative to
/// the project root, and to the folder searched.
fn exclude_match(config: &Config, filepath: &Path, root: &Path) -> bool {
    let mut roots = vec![config.project_root.as_path()];
    if config.project_root != root {
        roots.push(root);
    }
    for relative_root in roots {
        let Ok(rel) = filepath.strip_prefix(relative_root) else {
            continue;
        };
        let rel_path = posix(rel);
        if config.exclude_pattern().is_match(&rel_path) {
            return true;
        }
        if relative_root == config.project_root
            && config.exclude_pattern().is_match(&format!("/{rel_path}"))
        {
            return true;
        }
    }
    false
}

/// The file names that pathlib's glob `*.{extension}` finds. The extension
/// can hold wildcards of its own, such as `htm*`.
struct ExtensionPattern(Option<Re>);

impl ExtensionPattern {
    fn new(extension: &str) -> ExtensionPattern {
        let mut pattern = String::from(r"^.*\.");
        let mut rest = extension;
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            match c {
                '*' => pattern.push_str(".*"),
                '?' => pattern.push('.'),
                '[' if let Some(length) = bracket_length(rest, &['!']) => {
                    let (class, after) = rest.split_at(length);
                    push_class(class, &['!'], &mut pattern);
                    rest = after;
                }
                _ => push_literal(c, &mut pattern),
            }
        }
        pattern.push_str(r"\z");
        // Windows does not tell case apart in names
        let case = if cfg!(windows) { flags::I } else { 0 };
        ExtensionPattern(Re::new(&pattern, flags::S | case).ok())
    }

    fn matches(&self, path: &Path) -> bool {
        let name = path.file_name().and_then(|name| name.to_str());
        let (Some(pattern), Some(name)) = (&self.0, name) else {
            return false;
        };
        pattern.is_match(name)
    }
}

/// `_gitignore_match`: paths outside the project never match, as a pattern
/// would otherwise match a folder above it.
fn gitignore_match(config: &Config, path: &Path) -> bool {
    let Some(gitignore) = config.gitignore() else {
        return false;
    };
    let Ok(rel) = path.strip_prefix(&config.project_root) else {
        return false;
    };
    gitignore.is_ignored(&posix(rel))
}

/// `is_excluded`: whether the configuration leaves a file out by its path
/// alone, by the name it was given and by its resolved path (for a symlink
/// in an excluded folder, and for a root behind a symlink).
pub fn is_excluded(config: &Config, filepath: &Path) -> bool {
    is_excluded_from(config, filepath, &config.project_root)
}

/// `is_excluded(config, filepath, root)`: whether a run on the folder
/// `root` would leave the file out.
pub fn is_excluded_from(config: &Config, filepath: &Path, root: &Path) -> bool {
    [normalize(filepath), crate::config::resolve(filepath)]
        .iter()
        .any(|path| {
            exclude_match(config, path, root)
                || (config.use_gitignore && gitignore_match(config, path))
        })
}

/// `has_pragma`: whether a line opts the file in under `require_pragma`.
pub fn has_pragma(config: &Config, first_line: &str) -> bool {
    let first_line = crate::text::split_byte_order_mark(first_line).1;
    config
        .pragma_patterns()
        .iter()
        .any(|pattern| pattern.match_start(first_line).is_some())
}

/// `_has_required_pragma`: whether the file opens with the pragma, when one
/// is required. A file that cannot be opened is kept, so that reading it
/// reports the problem.
fn has_required_pragma(config: &Config, path: &Path) -> bool {
    if !config.require_pragma {
        return true;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return true;
    };
    // readline() with universal newlines: up to the first \n, \r\n or \r.
    let mut bytes = Vec::new();
    let mut reader = std::io::BufReader::new(file);
    if std::io::BufRead::read_until(&mut reader, b'\n', &mut bytes).is_err() {
        return true;
    }
    let text = String::from_utf8_lossy(&bytes);
    let line = match text.find('\r') {
        Some(i) => &text[..=i],
        None => &text,
    };
    has_pragma(config, line)
}

/// `_included`: the filters that need the file on disk.
fn included(config: &Config, path: &Path) -> bool {
    has_required_pragma(config, path) && !(config.use_gitignore && gitignore_match(config, path))
}

/// `get_src`: the files to check, in the order found, each once.
pub fn get_src(src: &[PathBuf], config: &Config) -> SrcFiles {
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut excluded = false;
    let extension = config.extension.as_str();
    let extension = ExtensionPattern::new(extension.strip_prefix('.').unwrap_or(extension));

    for item in src {
        let normalized = crate::config::resolve(item);
        // Each candidate with whether it is known to be a regular file
        // (walkdir says so without another stat; a symlink is checked).
        let (candidates, exclude_root): (Vec<(PathBuf, bool)>, PathBuf) = if normalized.is_file() {
            // By the name it was given too, as for an editor or stdin.
            if is_excluded(config, item) {
                excluded = true;
                continue;
            }
            (
                vec![(normalized.clone(), true)],
                config.project_root.clone(),
            )
        } else {
            let found = walkdir::WalkDir::new(&normalized)
                .follow_links(false)
                .sort_by_file_name()
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| extension.matches(e.path()))
                .map(|e| {
                    let is_file = e.file_type().is_file();
                    (e.into_path(), is_file)
                })
                .collect();
            (found, normalized.clone())
        };

        for (candidate, known_file) in candidates {
            if seen.contains(&candidate) {
                continue;
            }
            if exclude_match(config, &candidate, &exclude_root) {
                excluded = true;
            } else if known_file || candidate.is_file() {
                if included(config, &candidate) {
                    seen.insert(candidate.clone());
                    paths.push(candidate);
                } else {
                    excluded = true;
                }
            }
        }
    }
    SrcFiles { paths, excluded }
}

/// `canonicalize` on Windows returns `\\?\C:\...`; djLint shows `C:\...`.
pub fn strip_verbatim(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\")
        && !rest.starts_with("UNC\\")
    {
        return PathBuf::from(rest);
    }
    path
}
