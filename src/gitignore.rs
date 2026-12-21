//! `.gitignore` as djLint reads it: with the `gitignore` patterns of
//! Python's `pathspec`, each translated to a regular expression.
//!
//! They differ from git's in places, such as a file in an ignored folder,
//! which a later `!` pattern brings back here.

use crate::python::str_repr;
use crate::re::Re;
use crate::text::py_rstrip;

/// The patterns of a `.gitignore`.
pub struct Gitignore {
    patterns: Vec<Pattern>,
}

struct Pattern {
    regex: Re,
    /// Whether a match ignores the file, or `!` brings it back.
    ignores: bool,
}

impl Gitignore {
    /// `PathSpec.from_lines("gitignore", lines)`, or why a line is invalid.
    pub fn parse(text: &str) -> Result<Gitignore, String> {
        let mut patterns = Vec::new();
        for line in text.split_inclusive('\n') {
            let invalid = || format!("Invalid git pattern: {}", str_repr(line));
            let Some((regex, ignores)) = translate(line).ok_or_else(invalid)? else {
                continue;
            };
            let regex = Re::new(&regex, 0).map_err(|_| invalid())?;
            patterns.push(Pattern { regex, ignores });
        }
        Ok(Gitignore { patterns })
    }

    /// `match_file`: whether the last pattern that matches ignores the path,
    /// which is relative to the folder of the `.gitignore`, with `/`.
    pub fn is_ignored(&self, path: &str) -> bool {
        self.patterns
            .iter()
            .rev()
            .find(|pattern| pattern.regex.is_match(path))
            .is_some_and(|pattern| pattern.ignores)
    }
}

/// `GitIgnoreBasicPattern.pattern_to_regex`: the expression of a line, and
/// whether it ignores what it matches. `Some(None)` for a line without a
/// pattern, and `None` for an invalid one.
fn translate(line: &str) -> Option<Option<(String, bool)>> {
    // a space escaped at the end stays
    let pattern = if line.ends_with("\\ ") {
        line
    } else {
        py_rstrip(line)
    };
    if pattern.is_empty() || pattern.starts_with('#') {
        return Some(None);
    }
    let (pattern, ignores) = match pattern.strip_prefix('!') {
        Some(rest) => (rest, false),
        None => (pattern, true),
    };
    let mut segments: Vec<&str> = pattern.split('/').collect();
    // `/` alone stands for everything, not only for what is in a folder
    let only_folders = pattern.ends_with('/') && pattern != "/" || pattern.is_empty();

    if segments[0].is_empty() {
        // from the root
        segments.remove(0);
    } else if (segments.len() == 1 || segments.len() == 2 && segments[1].is_empty())
        && segments[0] != "**"
    {
        // a name alone, in any folder
        segments.insert(0, "**");
    }
    if segments.last()?.is_empty() {
        *segments.last_mut()? = "**";
    }
    segments.dedup_by(|a, b| *a == "**" && *b == "**");

    let regex = match segments[..] {
        ["**"] if only_folders => "/".to_string(),
        ["**"] | ["**", "*"] => ".".to_string(),
        ["**", "*", "**"] => "/".to_string(),
        _ => translate_segments(&segments)?,
    };
    Some(Some((regex, ignores)))
}

fn translate_segments(segments: &[&str]) -> Option<String> {
    let mut out = String::new();
    let mut needs_slash = false;
    let end = segments.len() - 1;
    for (i, &segment) in segments.iter().enumerate() {
        if segment == "**" {
            if i == 0 {
                out.push_str("^(?:.+/)?");
            } else if i < end {
                out.push_str("(?:/.+)?");
                needs_slash = true;
            } else {
                out.push('/');
            }
            continue;
        }
        if i == 0 {
            out.push('^');
        }
        if needs_slash {
            out.push('/');
        }
        if segment == "*" {
            out.push_str("[^/]+");
        } else {
            translate_glob(segment, &mut out)?;
        }
        if i == end {
            out.push_str(if segment == "*" { "/?$" } else { "(?:/|$)" });
        }
        needs_slash = true;
    }
    Some(out)
}

/// `_translate_segment_glob`; `None` for a backslash with nothing to escape.
fn translate_glob(glob: &str, out: &mut String) -> Option<()> {
    let mut rest = glob;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' => {
                let escaped = rest.chars().next()?;
                rest = &rest[escaped.len_utf8()..];
                push_literal(escaped, out);
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' if let Some(length) = bracket_length(rest, &['!', '^']) => {
                let (class, after) = rest.split_at(length);
                push_class(class, &['!', '^'], out);
                rest = after;
            }
            _ => push_literal(c, out),
        }
    }
    Some(())
}

/// How far the class of a glob reaches, from after its `[` through its `]`.
/// It takes what is not in it if it starts with one of `negations`.
pub fn bracket_length(rest: &str, negations: &[char]) -> Option<usize> {
    let mut start = usize::from(rest.starts_with(negations));
    // one that comes first is a member
    start += usize::from(rest[start..].starts_with(']'));
    rest[start..].find(']').map(|i| start + i + 1)
}

/// The class of a glob, from after its `[`, as one of a regular expression.
pub fn push_class(class: &str, negations: &[char], out: &mut String) {
    let (open, members) = match class.strip_prefix(negations) {
        Some(members) => ("[^", members),
        // a member in the glob, which would negate the class here
        None if class.starts_with('^') => (r"[\", class),
        None => ("[", class),
    };
    out.push_str(open);
    // PCRE2 reads `[:alpha:]` in a class, which Python does not
    out.push_str(&members.replace('\\', r"\\").replace('[', r"\["));
}

/// A character that stands for itself in a regular expression.
pub fn push_literal(c: char, out: &mut String) {
    if c.is_ascii_punctuation() {
        out.push('\\');
    }
    out.push(c);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paths of `all` that the patterns ignore.
    fn ignored<'a>(patterns: &str, all: &[&'a str]) -> Vec<&'a str> {
        let gitignore = Gitignore::parse(patterns).unwrap();
        all.iter()
            .copied()
            .filter(|path| gitignore.is_ignored(path))
            .collect()
    }

    const PATHS: [&str; 6] = [
        "a.html",
        "b.html",
        "d/a.html",
        "d/e/a.html",
        "x/d/a.html",
        "{a,b}.html",
    ];

    #[test]
    fn matches_as_pathspec_does() {
        // PathSpec.from_lines("gitignore", patterns).match_file(path)
        let in_folders = ["d/a.html", "d/e/a.html", "x/d/a.html"];
        let named_a = ["a.html", "d/a.html", "d/e/a.html", "x/d/a.html"];
        for (patterns, expected) in [
            ("a.html\n", &named_a[..]),
            ("/a.html\n", &["a.html"]),
            ("d/\n", &in_folders),
            ("/d/\n", &["d/a.html", "d/e/a.html"]),
            ("d/*\n", &["d/a.html"]),
            ("**/e/**\n", &["d/e/a.html"]),
            ("*/\n", &in_folders),
            ("/\n", &PATHS),
            ("*\n!/a.html\n", &PATHS[1..]),
            ("d\n!d/a.html\n", &["d/e/a.html", "x/d/a.html"]),
            ("{a,b}.html\n", &["{a,b}.html"]),
            ("[!a].html\n", &["b.html"]),
            ("[ab.html\n", &[]),
            ("# d\n\n  \n", &[]),
            ("\\a.html   \n", &named_a),
        ] {
            assert_eq!(ignored(patterns, &PATHS), expected, "{patterns:?}");
        }
    }

    #[test]
    fn invalid_patterns() {
        for pattern in ["a\\", "!", "[z-a]"] {
            let error = Gitignore::parse(pattern).err();
            let expected = format!("Invalid git pattern: {}", str_repr(pattern));
            assert_eq!(error, Some(expected));
        }
    }
}
