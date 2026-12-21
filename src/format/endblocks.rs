//! Write a block's name into the tag that closes it.
//! Port of `djlint/formatter/endblocks.py`.

use crate::config::Config;
use crate::engine::Doc;
use crate::patterns::python_re;

/// `name_endblocks`: name the `{% endblock %}` of a block written across
/// lines.
///
/// This is what `T003` asks for, and only where it asks: a block opened and
/// closed on one line says which block it closes by itself. An endblock that
/// already carries a name is left as written, and so is one closing a block
/// that has no name to copy.
pub fn name_endblocks(html: &str, config: &Config) -> String {
    if !config.name_endblocks {
        return html.to_string();
    }
    let pattern = python_re("formatter/endblocks", "_BLOCK_PATTERN");
    let doc = Doc::new(html, "", config);
    let mut open_blocks: Vec<(Option<&str>, usize)> = Vec::new();
    let mut output = String::with_capacity(html.len());
    let mut cursor = 0;

    pattern.captures_each(html, |caps| {
        let m = caps.whole();
        if doc.overlaps_ignored_block(m) || doc.inside_ignored_linter_block(m) {
            return true;
        }
        let name = caps.named(pattern, html, "name");
        if caps.named_span(pattern, "closing").is_none() {
            open_blocks.push((name, m.end));
            return true;
        }
        if let Some((Some(opened), opened_at)) = open_blocks.pop()
            && name.is_none()
            && html[opened_at..m.start].contains('\n')
        {
            let keyword = caps
                .named_span(pattern, "keyword")
                .expect("the keyword always takes part");
            output.push_str(&html[cursor..keyword.end]);
            output.push(' ');
            output.push_str(opened);
            cursor = keyword.end;
        }
        true
    });

    output.push_str(&html[cursor..]);
    output
}

#[cfg(test)]
mod tests {
    use crate::format::test_config::config;

    fn check(html: &str, expected: &str) {
        let config = config(|o| o.name_endblocks = true);
        assert_eq!(super::name_endblocks(html, &config), expected);
    }

    #[test]
    fn the_nearest_open_block_gives_the_name() {
        check(
            "{% block a %}\n{% block %}\n{% endblock %}\n{%- endblock -%}",
            "{% block a %}\n{% block %}\n{% endblock %}\n{%- endblock a -%}",
        );
    }

    #[test]
    fn one_line_blocks_and_named_endblocks_stay() {
        for html in [
            "{% block a %}{% endblock %}",
            "{% block a %}\n{% endblock b %}",
        ] {
            check(html, html);
        }
    }
}
