//! What the line walk asks about the html tags of a line, and the spreading
//! of their attributes: the inner functions of `indent_html`.

use std::collections::HashSet;

use super::IndentPatterns;
use crate::config::Config;
use crate::engine::Doc;
use crate::format::attributes::format_attributes;
use crate::patterns::{const_set, python_set};
use crate::text::py_lstrip;
use crate::tokenizer::tokenize_tags;

/// The html tags as the configuration knows them.
pub struct HtmlTags<'a> {
    config: &'a Config,
    patterns: &'a IndentPatterns,
    names: &'static HashSet<String>,
    void_elements: &'static HashSet<String>,
    raw_text_elements: &'static HashSet<String>,
}

impl<'a> HtmlTags<'a> {
    pub fn new(config: &'a Config, patterns: &'a IndentPatterns) -> HtmlTags<'a> {
        HtmlTags {
            config,
            patterns,
            names: const_set("HTML_TAG_NAMES"),
            void_elements: const_set("HTML_VOID_ELEMENTS"),
            raw_text_elements: const_set("HTML_RAW_TEXT_ELEMENTS"),
        }
    }

    fn is_html_tag(&self, name: &str) -> bool {
        self.names.contains(name.to_lowercase().as_str())
            || self
                .patterns
                .custom_html
                .as_ref()
                .is_some_and(|pattern| pattern.match_start(name).is_some())
    }

    /// Spread the attributes of the tags on a line about to be written.
    pub fn format_html_attributes(&self, value: &str) -> String {
        if !value.contains('<') {
            return value.to_string();
        }
        let doc = Doc::new(value, "", self.config);
        let mut output = String::with_capacity(value.len());
        // Where the last line of the output starts.
        let mut line_start = 0;
        let mut previous_end = 0;
        for token in doc.tags() {
            if token.closing || token.declaration || !self.is_html_tag(token.name(value)) {
                continue;
            }
            let gap = &value[previous_end..token.start];
            if let Some(newline) = gap.rfind('\n') {
                line_start = output.len() + newline + 1;
            }
            output.push_str(gap);
            let replacement = format_attributes(&doc, token, &output[line_start..]);
            if replacement != value[token.start..token.end] {
                // What it was spread to brings the whitespace before it.
                let leading = gap.len() - gap.trim_end_matches([' ', '\t']).len();
                output.truncate(output.len() - leading);
            }
            if let Some(newline) = replacement.rfind('\n') {
                line_start = output.len() + newline + 1;
            }
            output.push_str(&replacement);
            previous_end = token.end;
        }
        output.push_str(&value[previous_end..]);
        output
    }

    /// Spread the attributes of a raw text element opening at `start`.
    ///
    /// Its body is left as written, but its opening tag is markup like any
    /// other. Left alone, a long one stayed on one line while its body was
    /// written on lines of its own, and was spread once the body was joined
    /// to it, so formatting the script a second time changed it.
    pub fn format_raw_text_opening(&self, line: &str, start: usize) -> String {
        let tokens = tokenize_tags(line);
        match tokens.iter().find(|token| token.start >= start) {
            Some(token)
                if token.start == start
                    && !token.closing
                    && python_set("formatter/indent", "_RAW_TEXT_OPENINGS_SPREAD")
                        .contains(token.name(line).to_lowercase().as_str()) =>
            {
                self.format_html_attributes(&line[..token.end]) + &line[token.end..]
            }
            _ => line.to_string(),
        }
    }

    /// Whether the line starts with an html tag it does not close.
    pub fn starts_unclosed_html_tag(&self, item: &str) -> bool {
        let item = py_lstrip(item);
        if !item.starts_with('<') {
            return false;
        }
        let tokens = tokenize_tags(item);
        let Some((opening, rest)) = tokens.split_first() else {
            return false;
        };
        let tag = opening.name(item).to_lowercase();
        if opening.start != 0
            || opening.closing
            || opening.declaration
            || opening.self_closing
            || self.void_elements.contains(&tag)
        {
            return false;
        }
        let mut depth = 1i64;
        for token in rest {
            if token.name(item).to_lowercase() != tag {
                continue;
            }
            if token.closing {
                depth -= 1;
            } else if !token.self_closing {
                depth += 1;
            }
        }
        depth > 0
    }

    /// Count tags left open, and closes of tags opened before this.
    ///
    /// A raw text element holds text, so a "<" inside it opens no tag and
    /// only its own end tag leaves the element.
    pub fn scan_html_tags(&self, text: &str) -> (usize, usize) {
        let mut opened = 0;
        let mut unclosed_closes = 0;
        if !text.contains('<') {
            return (opened, unclosed_closes);
        }
        let mut raw_text_element: Option<String> = None;
        for token in tokenize_tags(text) {
            let name = token.name(text).to_lowercase();
            if let Some(element) = &raw_text_element {
                if !(token.closing && name == *element) {
                    continue;
                }
                raw_text_element = None;
            } else if !token.closing
                && !token.self_closing
                && self.raw_text_elements.contains(&name)
            {
                raw_text_element = Some(name.clone());
            }
            if token.self_closing || self.void_elements.contains(&name) || !self.is_html_tag(&name)
            {
                continue;
            }
            if !token.closing {
                opened += 1;
            } else if opened > 0 {
                opened -= 1;
            } else {
                unclosed_closes += 1;
            }
        }
        (opened, unclosed_closes)
    }
}
