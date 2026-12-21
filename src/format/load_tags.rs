//! Sort the names a `{% load %}` tag loads.
//! Port of `djlint/formatter/load_tags.py`.

use crate::config::Config;
use crate::engine::Doc;
use crate::patterns::python_re;
use crate::text::py_isspace;

/// `_sorted_names`: the names in order, each once, or as written for a
/// broken tag.
///
/// `{% load a b from lib %}` loads tags out of one library, so only the
/// names before `from` move. A tag with `from` anywhere else is not one
/// django reads that way, and it is left as written.
fn sorted_names<'a>(names: &[&'a str]) -> Vec<&'a str> {
    let loaded = if !names.contains(&"from") {
        names.len()
    } else if names.len() > 2 && names[names.len() - 2] == "from" {
        names.len() - 2
    } else {
        return names.to_vec();
    };
    let mut sorted = names[..loaded].to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted.extend_from_slice(&names[loaded..]);
    sorted
}

/// `sort_load_tags`: sort the libraries in `{% load %}` and drop the
/// repeated ones.
///
/// A tag already in order is left as written, so only a tag that changes
/// has its names joined by single spaces. One in a comment, `{% verbatim %}`
/// or the like is text rather than a tag, and is not touched.
pub fn sort_load_tags(html: &str, config: &Config) -> String {
    if !config.sort_load_tags || !html.contains("load") {
        return html.to_string();
    }
    let pattern = python_re("formatter/load_tags", "_LOAD_TAG_PATTERN");
    let doc = Doc::new(html, "", config);
    pattern.sub(html, |caps| {
        let m = caps.whole();
        let span = caps
            .named_span(pattern, "names")
            .expect("the names always take part");
        let names: Vec<&str> = html[span.start..span.end]
            .split(py_isspace)
            .filter(|name| !name.is_empty())
            .collect();
        let ordered = sorted_names(&names);
        if ordered == names || doc.inside_ignored_block(m) || doc.inside_ignored_linter_block(m) {
            return html[m.start..m.end].to_string();
        }
        [
            &html[m.start..span.start],
            &ordered.join(" "),
            &html[span.end..m.end],
        ]
        .concat()
    })
}

#[cfg(test)]
mod tests {
    use super::sorted_names;

    #[test]
    fn names_are_sorted_once_each() {
        assert_eq!(sorted_names(&["b", "a", "b"]), ["a", "b"]);
        assert_eq!(sorted_names(&["B", "é", "a"]), ["B", "a", "é"]);
    }

    #[test]
    fn only_the_names_before_from_move() {
        assert_eq!(
            sorted_names(&["b", "a", "from", "lib"]),
            ["a", "b", "from", "lib"]
        );
        for broken in [&["from", "a"][..], &["b", "from"], &["b", "from", "a", "c"]] {
            assert_eq!(sorted_names(broken), broken);
        }
    }
}
