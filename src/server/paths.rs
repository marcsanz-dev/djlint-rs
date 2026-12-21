//! `file:` URIs and the folders of the workspace.

use std::path::{Path, PathBuf};

/// The path of a `file:` URI, and `None` for anything else.
pub fn path_of_uri(uri: &str) -> Option<PathBuf> {
    let uri: String = uri
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let (host, rest) = match rest.strip_prefix("//") {
        Some(rest) => rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len())),
        None => ("", rest),
    };
    if host.contains(['[', ']']) {
        return None;
    }
    let path = unquote(&rest[..rest.find(['?', '#']).unwrap_or(rest.len())]);
    if !matches!(host, "" | "localhost") {
        return Some(PathBuf::from(format!("//{}{path}", unquote(host))));
    }
    if cfg!(windows)
        && let [b'/', drive, b':', ..] = path.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        return Some(native(Path::new(&path[1..])));
    }
    Some(native(Path::new(&path)))
}

/// The path as Python's `Path` writes it: with `\` on Windows, and without
/// the parts that say nothing.
pub fn native(path: &Path) -> PathBuf {
    path.components()
        .filter(|part| *part != std::path::Component::CurDir)
        .collect()
}

/// `urllib.parse.unquote`: `%20` and the like, read as UTF-8.
fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let hex = |i: usize| bytes.get(i).and_then(|&b| (b as char).to_digit(16));
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(high), Some(low)) = (hex(i + 1), hex(i + 2))
        {
            out.push((high * 16 + low) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `Path.is_relative_to`, which on Windows ignores case.
pub fn is_inside(path: &Path, folder: &Path) -> bool {
    if cfg!(windows) {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        return lower(path).starts_with(lower(folder));
    }
    path.starts_with(folder)
}

/// `Path.expanduser`, for the current user's folder.
pub fn expand_user(value: &str) -> PathBuf {
    match (value.strip_prefix('~'), std::env::home_dir()) {
        (Some(""), Some(home)) => home,
        (Some(rest), Some(home)) if rest.starts_with(std::path::is_separator) => {
            home.join(rest.trim_start_matches(std::path::is_separator))
        }
        _ => PathBuf::from(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_file_uris() {
        let path = |uri| path_of_uri(uri).map(|p| p.to_string_lossy().replace('\\', "/"));
        let is = |uri, expected: &str| assert_eq!(path(uri).as_deref(), Some(expected));
        is("file:///x/a%20b.html", "/x/a b.html");
        is("file://localhost/x/a.html", "/x/a.html");
        is("file://wsl%24/x/a.html", "//wsl$/x/a.html");
        is("FILE:///x/%C3%A9%zz?q#f", "/x/é%zz");
        for uri in ["untitled:a", "file://[bad", "a.html", ""] {
            assert_eq!(path(uri), None, "{uri}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn reads_an_encoded_drive_letter() {
        assert_eq!(
            path_of_uri("file:///c%3A/x/a.html"),
            Some(PathBuf::from("c:/x/a.html"))
        );
        assert!(is_inside(Path::new("c:/Work/a"), Path::new("C:\\work")));
    }
}
