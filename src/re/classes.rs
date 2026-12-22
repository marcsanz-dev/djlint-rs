//! `\w`, `\s`, `\b`, `\Z` and the case of letters as Python's `regex` module
//! reads them.
//!
//! `\Z` is the end of the text in Python; PCRE2 spells that `\z`, and lets
//! `\Z` also match before a final newline.
//!
//! The two engines disagree on what a word character is. `regex` follows
//! Unicode's recommendation (UTS #18): letters, every combining mark,
//! decimal digits, connector punctuation and the two zero-width joiners.
//! PCRE2 counts other numbers (`²`) and leaves out spacing and enclosing
//! marks and the joiners, which cuts words of many Indic scripts short. Its
//! Unicode is also older, and lacks the letters added since. So the
//! shorthands are written out in the pattern handed to PCRE2.
//!
//! `\s` is written out as well, as PCRE2 counts the Mongolian vowel separator
//! (U+180E) as a space.
//!
//! They also disagree on the case of the Turkish letters: to a
//! case-insensitive `regex` an `i` is an `İ` too, and an `I` an `ı`. Letters
//! and classes are given the one PCRE2 leaves out.

use std::sync::LazyLock;

use super::Re;
use super::word::NEWER;

/// The members of Python's `\w`, to go inside brackets.
static WORD: LazyLock<String> = LazyLock::new(|| {
    format!(r"\p{{Alphabetic}}\p{{M}}\p{{Nd}}\p{{Pc}}\x{{200c}}\x{{200d}}{NEWER}")
});
/// The members of Python's `\s`, to go inside brackets.
const SPACE: &str = concat!(
    r"\t-\r\x20\x{85}\x{a0}\x{1680}\x{2000}-\x{200a}",
    r"\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}"
);

/// Whether `c` is a word character to Python's `regex`.
pub fn is_word(c: char) -> bool {
    static OTHERS: LazyLock<Re> = LazyLock::new(|| Re::new(r"\w", 0).expect("a valid pattern"));
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    OTHERS.is_match(c.encode_utf8(&mut [0; 4]))
}

/// One element of a pattern, as far as word boundaries care.
#[derive(Clone, Copy, PartialEq)]
enum Neighbour {
    /// A literal ASCII letter, digit or underscore.
    WordLiteral,
    Other,
}

/// `pattern` with the word shorthands written out, the Turkish letters added
/// to its classes if it is `caseless`, and `\Z` as PCRE2 has it.
pub fn expand(pattern: &str, verbose: bool, mut caseless: bool) -> String {
    let word = WORD.as_str();
    let mut out = String::with_capacity(pattern.len());
    // whether case was ignored outside each group that is open
    let mut groups = Vec::new();
    let mut before = Neighbour::Other;
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        let length = match c {
            '\\' => escape_length(rest),
            '[' => class_length(rest),
            '(' => group_length(rest),
            '#' if verbose => rest.find('\n').map_or(rest.len(), |i| i + 1),
            _ => c.len_utf8(),
        };
        let (item, tail) = rest.split_at(length);
        let next_is_word = starts_with_word_literal(tail);
        if c == '(' {
            // `(?i)` is no group: it holds from here to the end of the one
            // around it
            if !item.ends_with(')') || item.starts_with("(?(") {
                groups.push(caseless);
            }
            caseless = ignores_case(item).unwrap_or(caseless);
        } else if item == ")" {
            caseless = groups.pop().unwrap_or(caseless);
        }
        match item {
            r"\w" => out.push_str(&format!("[{word}]")),
            r"\s" => out.push_str(&format!("[{SPACE}]")),
            r"\S" => out.push_str(&format!("[^{SPACE}]")),
            r"\m" => out.push_str(&format!("(?<![{word}])(?=[{word}])")),
            r"\M" => out.push_str(&format!("(?<=[{word}])(?![{word}])")),
            r"\Z" => out.push_str(r"\z"),
            r"\W" => out.push_str(&format!("[^{word}]")),
            r"\b" => out.push_str(&boundary(before, next_is_word)),
            r"\B" => out.push_str(&format!("(?!{})", boundary(before, next_is_word))),
            _ if c == '[' => out.push_str(&expand_class(item, caseless)),
            "i" if caseless => out.push_str(r"[i\x{130}]"),
            "I" if caseless => out.push_str(r"[I\x{131}]"),
            _ => out.push_str(item),
        }
        before = if c.is_ascii_alphanumeric() || c == '_' {
            Neighbour::WordLiteral
        } else {
            Neighbour::Other
        };
        rest = tail;
    }
    out
}

/// `\b`, reduced to the side that is not already known to be a word.
fn boundary(before: Neighbour, next_is_word: bool) -> String {
    let word = WORD.as_str();
    match (before == Neighbour::WordLiteral, next_is_word) {
        (true, _) => format!("(?![{word}])"),
        (false, true) => format!("(?<![{word}])"),
        (false, false) => {
            format!("(?:(?<=[{word}])(?![{word}])|(?<![{word}])(?=[{word}]))")
        }
    }
}

/// Whether what follows must begin with a literal word character: one that
/// no quantifier makes optional.
fn starts_with_word_literal(tail: &str) -> bool {
    let mut chars = tail.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && !matches!(chars.next(), Some('?' | '*' | '{'))
}

/// The length of the escape at the start of `s`, its digits or braces
/// included, so that none of them passes for a literal.
fn escape_length(s: &str) -> usize {
    let bytes = s.as_bytes();
    let Some(kind) = s[1..].chars().next() else {
        return 1;
    };
    let run = |from: usize, most: usize| {
        bytes[from..]
            .iter()
            .take(most)
            .take_while(|b| b.is_ascii_hexdigit())
            .count()
    };
    match kind {
        'x' | 'p' | 'P' | 'g' | 'k' | 'N' if matches!(bytes.get(2), Some(b'{' | b'<')) => {
            let close = if bytes[2] == b'{' { '}' } else { '>' };
            s.find(close).map_or(s.len(), |i| i + 1)
        }
        'x' => 2 + run(2, 2),
        '0'..='9' => 1 + bytes[1..].iter().take_while(|b| b.is_ascii_digit()).count(),
        _ => 1 + kind.len_utf8(),
    }
}

/// The length of what opens the group at the start of `s`: `(`, `(?i:`,
/// `(?P<name>`, or all of a construct without a body, like `(?i)`.
fn group_length(s: &str) -> usize {
    // a verb: `(*SKIP)`
    if s.starts_with("(*") {
        return s.find(')').map_or(s.len(), |i| i + 1);
    }
    let Some(inside) = s.strip_prefix("(?") else {
        return 1;
    };
    let name = |s: &str| {
        s.find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(s.len())
    };
    let (skipped, close) = match inside.as_bytes() {
        [b'P', b'<', ..] => (2, ">"),
        [b'P', b'=' | b'>', ..] => (2, ")"),
        [b'<' | b'\'', ..] => (1, if inside.starts_with('<') { ">" } else { "'" }),
        [b'(' | b'&', ..] => (1, ")"),
        _ => {
            let flags = inside
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .unwrap_or(inside.len());
            return match inside.as_bytes().get(flags) {
                Some(b':' | b')') => 2 + flags + 1,
                _ => 1,
            };
        }
    };
    let end = skipped + name(&inside[skipped..]);
    // not a name: a lookbehind, or a condition that is an assertion
    if end == skipped || !inside[end..].starts_with(close) {
        return 1;
    }
    2 + end + 1
}

/// Whether the flags of `(?i:` or `(?-i)` turn case off or on, if they do.
fn ignores_case(group: &str) -> Option<bool> {
    let flags = group.strip_prefix("(?")?.strip_suffix([':', ')'])?;
    if !flags.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let (on, off) = flags.split_once('-').unwrap_or((flags, ""));
    if off.contains('i') {
        Some(false)
    } else {
        on.contains('i').then_some(true)
    }
}

/// The length of the character class at the start of `s`.
fn class_length(s: &str) -> usize {
    let mut i = 1;
    if s[i..].starts_with('^') {
        i += 1;
    }
    if s[i..].starts_with(']') {
        i += 1;
    }
    while let Some(c) = s[i..].chars().next() {
        match c {
            ']' => return i + 1,
            '\\' => i += escape_length(&s[i..]),
            _ => i += c.len_utf8(),
        }
    }
    s.len()
}

fn expand_class(class: &str, caseless: bool) -> String {
    let mut out = String::with_capacity(class.len());
    let mut i = 0;
    while let Some(c) = class[i..].chars().next() {
        let length = if c == '\\' {
            escape_length(&class[i..])
        } else {
            c.len_utf8()
        };
        match &class[i..i + length] {
            r"\w" => out.push_str(&WORD),
            r"\s" => out.push_str(SPACE),
            r"\S" => out.push_str(r"\S\x{180e}"),
            item => out.push_str(item),
        }
        i += length;
    }
    if caseless {
        let turkish: String = [('i', r"\x{130}"), ('I', r"\x{131}")]
            .into_iter()
            .filter(|&(letter, _)| holds_letter(class, letter))
            .map(|(_, turkish)| turkish)
            .collect();
        if !turkish.is_empty() {
            let first = if out.starts_with("[^") { 2 } else { 1 };
            // a "]" or "-" that comes first is a member, and stays one
            let is_literal_first = out[first..].starts_with([']', '-']);
            let escape = if is_literal_first { "\\" } else { "" };
            out.insert_str(first, &(turkish + escape));
        }
    }
    out
}

/// Whether a class names an ASCII letter, by itself or in a range.
fn holds_letter(class: &str, letter: char) -> bool {
    let mut members = Vec::new();
    // without its "]", the class does not compile anyway
    let mut rest = class[1..].strip_suffix(']').unwrap_or_default();
    while let Some(c) = rest.chars().next() {
        let length = if c == '\\' {
            escape_length(rest)
        } else {
            c.len_utf8()
        };
        // an escape neither is the letter nor bounds a range of letters
        members.push((c != '\\').then_some(c));
        rest = &rest[length..];
    }
    members.contains(&Some(letter))
        || members.windows(3).any(|range| {
            matches!(range, &[Some(first), Some('-'), Some(last)] if (first..=last).contains(&letter))
        })
}

#[cfg(test)]
mod tests {
    use crate::re::Re;

    fn spans(pattern: &str, text: &str) -> Vec<(usize, usize)> {
        let re = Re::new(pattern, 0).unwrap();
        re.find_iter(text).map(|m| (m.start, m.end)).collect()
    }

    #[test]
    fn word_characters_are_pythons() {
        // regex.match(r"\w", c) for each
        for c in "aé_5\u{9be}\u{9cd}\u{20dd}\u{903}\u{200c}\u{200d}ⅷⓐ\u{203f}".chars() {
            assert_eq!(spans(r"\w", &c.to_string()).len(), 1, "{c:?}");
            assert_eq!(spans(r"[-\w]", &c.to_string()).len(), 1, "{c:?}");
            assert_eq!(spans(r"\W", &c.to_string()).len(), 0, "{c:?}");
        }
        for c in "²½①- \u{ad}".chars() {
            assert_eq!(spans(r"\w", &c.to_string()).len(), 0, "{c:?}");
            assert_eq!(spans(r"\W", &c.to_string()).len(), 1, "{c:?}");
        }
    }

    #[test]
    fn every_word_character_is_pythons() {
        // if this fails, see tools/gen_word_table.py
        let words = ('\0'..=char::MAX).filter(|&c| super::is_word(c)).count();
        assert_eq!(words, crate::re::word::COUNT);
    }

    #[test]
    fn boundaries_are_pythons() {
        assert_eq!(spans(r"\b", "a\u{9be}b"), [(0, 0), (5, 5)]);
        assert_eq!(spans(r"\b", "a²b"), [(0, 0), (1, 1), (3, 3), (4, 4)]);
        assert_eq!(spans(r"\B", "a²b c"), []);
        assert_eq!(spans(r"\B", "ab"), [(1, 1)]);
        // next to literals, where only one side is checked
        assert_eq!(spans(r"ab\b", "ab abc ab\u{200d} ab²"), [(0, 2), (13, 15)]);
        assert_eq!(spans(r"\bab", "ab cab ²ab"), [(0, 2), (9, 11)]);
        // an optional literal decides nothing
        assert_eq!(spans(r"\ba?-", "x- a- -"), [(1, 2), (3, 5)]);
    }

    #[test]
    fn classes_hold_the_turkish_letters() {
        // regex.findall(pattern, "iI\u0130\u0131-]", regex.I)
        for (pattern, found) in [
            ("[a-z]", "iI\u{130}"),
            ("[A-Z]", "iI\u{131}"),
            ("[a-zA-Z]", "iI\u{130}\u{131}"),
            ("[xi]", "iI\u{130}"),
            ("[^i]", "\u{131}-]"),
            ("[a-h]", ""),
            ("[a-z-]", "iI\u{130}-"),
            ("[-a-z]", "iI\u{130}-"),
            ("[]a-z]", "iI\u{130}]"),
            ("[^-i]", "\u{131}]"),
        ] {
            let text = "iI\u{130}\u{131}-]";
            let re = Re::new(pattern, crate::re::flags::I).unwrap();
            let all: String = re.find_iter(text).map(|m| &text[m.start..m.end]).collect();
            assert_eq!(all, found, "{pattern}");
        }
        assert_eq!(spans("[a-z]", "\u{130}"), []);
    }

    #[test]
    fn letters_match_the_turkish_ones() {
        // regex.findall(pattern, "iI\u0130\u0131")
        for (pattern, found) in [
            ("(?i)i", "iI\u{130}"),
            ("(?i)I", "iI\u{131}"),
            ("i", "i"),
            ("(?i:i)", "iI\u{130}"),
            ("(?i)(?-i:i)", "i"),
            ("(?i)(?-i:x|(?:i))|x", "i"),
            ("(?i)(?-i:x)|i", "iI\u{130}"),
            ("(?i)(?P<i>i)(?P=i)?(?(i)|x)", "iI\u{130}"),
            ("(?i)(?<!i)(?<i>i)", "i"),
            ("(?i)[ix]", "iI\u{130}"),
            ("(?i)(?-i:[ix])", "i"),
            ("(?i)I(*SKIP)(*FAIL)|.", "\u{130}"),
        ] {
            let text = "iI\u{130}\u{131}";
            let re = Re::new(pattern, 0).unwrap();
            let all: String = re.find_iter(text).map(|m| &text[m.start..m.end]).collect();
            assert_eq!(all, found, "{pattern}");
        }
    }

    #[test]
    fn whitespace_is_pythons() {
        // regex.match(r"\s", c) for each
        for c in "\t\n\u{b}\u{c}\r \u{85}\u{a0}\u{1680}\u{2000}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}"
            .chars()
        {
            assert_eq!(spans(r"\s", &c.to_string()).len(), 1, "{c:?}");
            assert_eq!(spans(r"[x\s]", &c.to_string()).len(), 1, "{c:?}");
            assert_eq!(spans(r"[x\S]|\S", &c.to_string()).len(), 0, "{c:?}");
        }
        for c in "x\u{180e}\u{1c}\u{1f}\u{200b}\u{feff}".chars() {
            assert_eq!(spans(r"\s|[\s]", &c.to_string()).len(), 0, "{c:?}");
            assert_eq!(spans(r"\S", &c.to_string()).len(), 1, "{c:?}");
            assert_eq!(spans(r"[\S]", &c.to_string()).len(), 1, "{c:?}");
            assert_eq!(spans(r"[^\s]", &c.to_string()).len(), 1, "{c:?}");
        }
    }

    #[test]
    fn starts_and_ends_of_words() {
        assert_eq!(spans(r"\m", "ab c"), [(0, 0), (3, 3)]);
        assert_eq!(spans(r"\M", "ab c"), [(2, 2), (4, 4)]);
    }

    #[test]
    fn end_of_text_is_the_very_end() {
        assert_eq!(spans(r"x*\Z", "x\n"), [(2, 2)]);
    }

    #[test]
    fn escapes_and_comments_are_left_alone() {
        assert_eq!(
            super::expand(r"\\w[\]x]\x41", false, false),
            r"\\w[\]x]\x41"
        );
        assert_eq!(
            super::expand("a # it's [\\w\n b", true, false),
            "a # it's [\\w\n b"
        );
    }
}
