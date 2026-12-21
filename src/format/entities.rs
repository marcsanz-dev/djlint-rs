//! Write named and numeric character references as characters.
//! Port of `djlint/formatter/entities.py`.

use crate::config::Config;
use crate::engine::Doc;
use crate::html_unescape::unescape;

/// `format_entities`: replace an entity reference with the character it
/// names.
///
/// The entities left alone are those that have to survive: `&lt;`, `&amp;`
/// and the rest carry syntax, and an invisible one such as `&zwnj;` cannot
/// be reviewed as a literal. That is the set `H023` allows, and the pattern
/// is shared with it. An entity naming nothing, such as the misspelled
/// `&mdsah;`, stays as written for the rule to go on reporting.
///
/// One written inside a template tag is part of the tag rather than html
/// text, so `{% trans "a &mdash; b" %}` keeps its translation key.
pub fn format_entities(html: &str, config: &Config) -> String {
    let Some(entity_pattern) = config.entity_pattern() else {
        return html.to_string();
    };
    if config.no_entity_formatting {
        return html.to_string();
    }
    let doc = Doc::new(html, "", config);
    entity_pattern.sub(html, |caps| {
        let m = caps.whole();
        let entity = &html[m.start..m.end];
        if doc.inside_ignored_block(m) || doc.inside_template_block(m) {
            return entity.to_string();
        }
        unescape(entity)
    })
}

#[cfg(test)]
mod tests {
    use super::format_entities;
    use crate::format::test_config::config;

    #[test]
    fn only_entities_of_the_text_that_name_something_change() {
        assert_eq!(
            format_entities(
                "a &mdash; &lt; &mdsah; <pre>&mdash;</pre> {% trans '&mdash;' %} &#8212;",
                &config(|_| {})
            ),
            "a — &lt; &mdsah; <pre>&mdash;</pre> {% trans '&mdash;' %} —"
        );
    }
}
