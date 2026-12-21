//! The spacing and the quotes of the template tags, settled before line
//! lengths are measured.

use super::re;
use crate::config::Config;
use crate::engine::Doc;
use crate::patterns::python_str;
use crate::re::{Caps, Re};
use crate::text::py_strip;

/// Rewrite each match of `pattern` in the document. `None` when nothing
/// changes, so that what is known of the document stays good.
fn rewrite(doc: &Doc, pattern: &Re, replace: impl Fn(&Caps) -> String) -> Option<String> {
    let html = pattern.sub(doc.html, replace);
    (html != doc.html).then_some(html)
}

/// Respace the template tags and rewrite their quoted arguments, as the
/// profile's template language allows.
pub fn normalize_tags(html: &str, config: &Config) -> String {
    let passes: &[(&str, Rewrite)] = match config.profile.as_str() {
        "golang" => &[],
        "handlebars" => &[(
            "_HANDLEBARS_BLOCK_END_PATTERN",
            fix_handlebars_template_tags,
        )],
        _ => &[
            ("_TAG_SPACING_PATTERN", fix_tag_spacing),
            ("_INTERPOLATION_SPACING_PATTERN", fix_tag_spacing),
            ("_QUOTED_ARGUMENT_TAG_PATTERN", fix_tag_quotes),
        ],
    };
    let mut html = html.to_string();
    let mut passes = passes.iter().peekable();
    while passes.peek().is_some() {
        let doc = Doc::new(&html, "", config);
        let changed = passes
            .by_ref()
            .find_map(|(pattern, fix)| rewrite(&doc, re(pattern), |caps| fix(&doc, caps)));
        if let Some(changed) = changed {
            html = changed;
        }
    }
    html
}

type Rewrite = fn(&Doc, &Caps) -> String;

fn group<'t>(doc: &Doc<'t>, caps: &Caps, index: usize) -> &'t str {
    caps.text(doc.html, index).unwrap_or("")
}

/// Respace a template tag.
///
/// The contents of `{% verbatim %}` and `{% raw %}` render literally, so
/// only the tag edges are normalized there. Runs of whitespace outside a
/// string literal collapse to one (T032).
fn fix_tag_spacing(doc: &Doc, caps: &Caps) -> String {
    let m = caps.whole();
    if doc.inside_ignored_block(m) {
        return group(doc, caps, 0).to_string();
    }
    let written = group(doc, caps, 2);
    let mut content = written.to_string();
    if !doc.inside_ignored_linter_block(m) {
        let collapsed = re("_EXTRA_TAG_WHITESPACE_PATTERN").sub(written, |caps| {
            caps.text(written, 1)
                .filter(|kept| !kept.is_empty())
                .unwrap_or(" ")
                .to_string()
        });
        content = py_strip(&collapsed).to_string();
    }
    // The indentation of a line the tag closes on, after a preserved line
    // break, is held whole like that of any other such line.
    let mut closing_gap = " ";
    if content.ends_with(python_str("formatter/indent", "VERBATIM_ATTRIBUTE_NEWLINE"))
        && let (Some(content), Some(close)) = (caps.get(2), caps.get(3))
    {
        closing_gap = &doc.html[content.end..close.start];
    }
    format!(
        "{} {content}{closing_gap}{}",
        group(doc, caps, 1),
        group(doc, caps, 3)
    )
}

/// Rewrite a tag's quoted arguments to the configured quote.
///
/// This is what T002 asks for, so the rule stays fixable by running the
/// formatter, and a condition is covered too, so one file does not spell the
/// same string both ways. A string is left alone when it holds the quote it
/// would be rewritten to, and so is a tag written inside an html attribute,
/// where the attribute's own quotes decide. A quote escaped inside the
/// string loses its backslash, the delimiter it hid from having gone.
///
/// The contents of `{% verbatim %}` and `{% raw %}` are shown as they are
/// written, so a tag quoted inside one is text on the page rather than a tag
/// to normalize.
fn fix_tag_quotes(doc: &Doc, caps: &Caps) -> String {
    let m = caps.whole();
    let tag = group(doc, caps, 0);
    if doc.inside_ignored_block(m)
        || doc.inside_ignored_linter_block(m)
        || doc.inside_html_attribute(m)
    {
        return tag.to_string();
    }
    let wanted = if doc.config.quote_style == "single" {
        '\''
    } else {
        '"'
    };
    re("_TAG_STRING_PATTERN").sub(tag, |caps| {
        let string = caps.text(tag, 0).unwrap_or("");
        let body = &string[1..string.len() - 1];
        if string.starts_with(wanted) || body.contains(wanted) {
            return string.to_string();
        }
        let quote = &string[..1];
        let unescaped = body.replace(&format!("\\{quote}"), quote);
        format!("{wanted}{unescaped}{wanted}")
    })
}

/// Put a space before the closing of an `{{#each ...}}` or `{{#if ...}}`.
fn fix_handlebars_template_tags(doc: &Doc, caps: &Caps) -> String {
    if doc.inside_ignored_block(caps.whole()) {
        return group(doc, caps, 0).to_string();
    }
    format!("{} {}", group(doc, caps, 1), group(doc, caps, 2))
}
