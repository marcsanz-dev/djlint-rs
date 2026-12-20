//! Which files to lint, as djLint's `src.py` picks them.

use std::path::{Path, PathBuf};

use crate::config::Config;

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

/// `_exclude_match`.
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
        if config.exclude_pattern.is_match(&rel_path) {
            return true;
        }
        if relative_root == config.project_root
            && config.exclude_pattern.is_match(&format!("/{rel_path}"))
        {
            return true;
        }
    }
    false
}

fn has_extension(path: &Path, extension: &str) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let suffix = format!(".{extension}");
    if cfg!(windows) {
        // pathlib's glob is case-insensitive on Windows
        name.len() > suffix.len() && name.to_lowercase().ends_with(&suffix.to_lowercase())
    } else {
        name.len() > suffix.len() && name.ends_with(&suffix)
    }
}

/// djLint's `load_gitignore`: the .gitignore in the project root, if any.
fn load_gitignore(config: &Config) -> Option<ignore::gitignore::Gitignore> {
    if !config.use_gitignore {
        return None;
    }
    let mut builder = ignore::gitignore::GitignoreBuilder::new(&config.project_root);
    let file = config.project_root.join(".gitignore");
    if file.is_file()
        && let Some(error) = builder.add(&file)
    {
        eprintln!("Could not parse {}: {error}", file.display());
    }
    builder.build().ok()
}

/// `_gitignore_match`: paths outside the project never match.
fn gitignore_match(
    gitignore: Option<&ignore::gitignore::Gitignore>,
    config: &Config,
    path: &Path,
) -> bool {
    let Some(gitignore) = gitignore else {
        return false;
    };
    let Ok(rel) = path.strip_prefix(&config.project_root) else {
        return false;
    };
    if rel.as_os_str().is_empty() {
        return false;
    }
    gitignore
        .matched_path_or_any_parents(rel, false)
        .is_ignore()
}

pub fn get_src(src: &[PathBuf], config: &Config) -> SrcFiles {
    let gitignore = load_gitignore(config);
    let gitignore = gitignore.as_ref();
    let skip = |path: &Path, root: &Path| {
        exclude_match(config, path, root) || gitignore_match(gitignore, config, path)
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut excluded = false;
    let extension = config.extension.trim_start_matches('.').to_string();

    for item in src {
        let normalized = std::fs::canonicalize(item)
            .map(strip_verbatim)
            .unwrap_or_else(|_| normalize(item));
        // Each candidate with whether it is known to be a regular file
        // (walkdir says so without another stat; a symlink is checked).
        let (candidates, exclude_root): (Vec<(PathBuf, bool)>, PathBuf) = if normalized.is_file() {
            if skip(&normalize(item), &config.project_root)
                || skip(&normalized, &config.project_root)
            {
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
                .filter(|e| has_extension(e.path(), &extension))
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
            if skip(&candidate, &exclude_root) {
                excluded = true;
            } else if known_file || candidate.is_file() {
                seen.insert(candidate.clone());
                paths.push(candidate);
            }
        }
    }
    SrcFiles { paths, excluded }
}

/// `canonicalize` on Windows returns `\\?\C:\...`; djLint shows `C:\...`.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\")
        && !rest.starts_with("UNC\\")
    {
        return PathBuf::from(rest);
    }
    path
}

/// `build_relative_path`.
pub fn relative_path(path: &Path, project_root: &Path) -> String {
    if path != project_root
        && let Ok(rel) = path.strip_prefix(project_root)
    {
        return rel.to_string_lossy().into_owned();
    }
    path.to_string_lossy().into_owned()
}
