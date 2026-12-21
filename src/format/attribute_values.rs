//! Rewrites of attribute values that change nothing the page renders.
//! Port of `djlint/formatter/attribute_values.py`.

use crate::config::Config;
use crate::engine::Doc;
use crate::patterns::python_re;
use crate::re::Span;

/// Whether a match is not a tag of the page.
///
/// The spans checked are the ones linting uses, which cover a verbatim
/// block's contents but not its opening tag: a `<script>` is a real tag
/// whose attributes can be rewritten, while the same text inside a `<pre>`
/// is content. So is a tag written inside a template tag, as in
/// `{% set s = '<form method="POST">' %}`.
fn is_left_alone(doc: &Doc, m: Span) -> bool {
    doc.overlaps_ignored_block(m) || doc.inside_template_block(m)
}

/// `format_attribute_values`: drop a redundant type, and lowercase a form
/// method.
///
/// Both are what the page already does: html5 assumes the type these
/// elements carry, and `method` is an enumerated attribute whose value is
/// matched without regard to case.
pub fn format_attribute_values(html: &str, config: &Config) -> String {
    let default_type = python_re("formatter/attribute_values", "_DEFAULT_TYPE_PATTERN");
    let form_method = python_re("formatter/attribute_values", "_FORM_METHOD_PATTERN");

    // A match runs from the tag's start, so a second default type in the
    // same tag, dropped once the first has gone, is found on the next scan.
    let mut html = html.to_string();
    loop {
        let doc = Doc::new(&html, "", config);
        let mut dropped = false;
        let output = default_type.sub(&html, |caps| {
            let m = caps.whole();
            if is_left_alone(&doc, m) {
                return html[m.start..m.end].to_string();
            }
            dropped = true;
            caps.text(&html, 1).unwrap_or("").to_string()
        });
        html = output;
        if !dropped {
            break;
        }
    }

    let doc = Doc::new(&html, "", config);
    form_method.sub(&html, |caps| {
        let m = caps.whole();
        if is_left_alone(&doc, m) {
            return html[m.start..m.end].to_string();
        }
        let group = |i| caps.text(&html, i).unwrap_or("");
        format!("{}{}{}", group(1), group(3).to_lowercase(), group(4))
    })
}
