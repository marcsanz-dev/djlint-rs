//! `/* beautify ... */` directives in block comments
//! (`jsbeautifier/core/directives.py`). Both beautifiers build them with
//! the block comment delimiters `/\*` and `\*/`.

use super::chars::{is_space, is_word};
use super::inputscanner::InputScanner;
use super::pattern::{Pat, lit_at};

/// The directives of a comment, in the order Python's dict keeps them: a
/// repeated name keeps its first position and takes the last value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirectiveMap(Vec<(String, String)>);

impl DirectiveMap {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn insert(&mut self, name: String, value: String) {
        match self.0.iter_mut().find(|(key, _)| *key == name) {
            Some(entry) => entry.1 = value,
            None => self.0.push((name, value)),
        }
    }
}

/// The end of a run of `\w` characters at `pos` (`\w+`).
fn word_run(text: &[char], pos: usize) -> Option<usize> {
    let len = text[pos.min(text.len())..]
        .iter()
        .take_while(|&&c| is_word(c))
        .count();
    (len > 0).then_some(pos + len)
}

/// ` (\w+)[:](\w+)`, returning the spans of the two groups.
fn directive_at(text: &[char], pos: usize) -> Option<((usize, usize), (usize, usize))> {
    if text.get(pos) != Some(&' ') {
        return None;
    }
    let name_end = word_run(text, pos + 1)?;
    if text.get(name_end) != Some(&':') {
        return None;
    }
    let value_end = word_run(text, name_end + 1)?;
    Some(((pos + 1, name_end), (name_end + 1, value_end)))
}

/// `/\* beautify( \w+[:]\w+)+ \*/`, anchored at the start.
fn is_directives_block(text: &[char]) -> bool {
    let Some(mut pos) = lit_at(text, 0, "/* beautify") else {
        return false;
    };
    let mut groups = 0;
    while let Some((_, (_, end))) = directive_at(text, pos) {
        pos = end;
        groups += 1;
    }
    groups > 0 && lit_at(text, pos, " */").is_some()
}

/// `/\*\sbeautify\signore:end\s\*/`
fn ignore_end(text: &[char], pos: usize) -> Option<usize> {
    let space = |i: usize| text.get(i).copied().filter(|&c| is_space(c)).map(|_| i + 1);
    let p = lit_at(text, pos, "/*")?;
    let p = space(p)?;
    let p = lit_at(text, p, "beautify")?;
    let p = space(p)?;
    let p = lit_at(text, p, "ignore:end")?;
    let p = space(p)?;
    lit_at(text, p, "*/")
}

/// The directives of a block comment, if it is a directives comment.
pub fn get_directives(text: &str) -> Option<DirectiveMap> {
    let chars: Vec<char> = text.chars().collect();
    if !is_directives_block(&chars) {
        return None;
    }
    let mut directives = DirectiveMap::default();
    let mut pos = 0;
    while let Some(start) = (pos..chars.len()).find(|&p| directive_at(&chars, p).is_some()) {
        let ((ns, ne), (vs, ve)) = directive_at(&chars, start).expect("found above");
        directives.insert(
            chars[ns..ne].iter().collect(),
            chars[vs..ve].iter().collect(),
        );
        pos = ve;
    }
    Some(directives)
}

/// Reads everything up to and including `/* beautify ignore:end */`.
pub fn read_ignored(input: &mut InputScanner) -> String {
    input.read_until_after(&Pat::Func(ignore_end))
}
