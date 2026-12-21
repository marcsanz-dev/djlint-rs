//! The attributes of one tag: normalising, sorting and laying them out.
//! Port of `djlint/formatter/attributes.py`.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use serde_json::Value;

use crate::beautify::{JsOptions, OptionMap, beautify_js};
use crate::config::Config;
use crate::engine::Doc;
use crate::format::class_attributes::{
    class_attribute_newline, decode_class_attribute_newlines, restore_verbatim_attribute_newlines,
    split_css_list, split_outside_template_tags, verbatim_attribute_newline,
};
use crate::patterns::{const_set, python_re};
use crate::pyjson;
use crate::python::PyValue;
use crate::re::{Caps, Re, Span, flags};
use crate::text::{char_at, char_len, py_isspace, py_rstrip, py_splitlines, py_strip};
use crate::tokenizer::TagToken;

const TEMPLATE_TAG_MARKERS: [&str; 3] = ["{%", "{{", "{#"];
const TEMPLATE_TAG_CLOSERS: [&str; 3] = ["%}", "}}", "#}"];

/// Jinja's "-" strips the whitespace on that side of a tag, which glues what
/// lies beyond it onto a bare value beside it: the value runs on past where
/// quotes would end it.
const TRIMS_AFTER: [&str; 3] = ["-}}", "-%}", "-#}"];

fn module_re(name: &str) -> &'static Re {
    python_re("formatter/attributes", name)
}

fn starts_with_any(text: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| text.starts_with(prefix))
}

fn ends_with_any(text: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|suffix| text.ends_with(suffix))
}

/// `text[at:at + 1].isspace()`.
fn is_space_at(text: &str, at: usize) -> bool {
    char_at(text, at).is_some_and(py_isspace)
}

/// Whether a template tag beside a bare value strips the space ending it.
fn glued_to_bare_value(attribute_group: &str, value: &str, value_end: usize) -> bool {
    module_re("_TRIMS_BEFORE_PATTERN")
        .match_span_at(attribute_group, value_end)
        .is_some()
        || (ends_with_any(value, &TRIMS_AFTER) && is_space_at(attribute_group, value_end))
}

/// Write a style, srcset or sizes value one part per line, as spreading
/// does.
///
/// Each part is stripped and the empty ones dropped, so `a: 1;` loses its
/// trailing ";" and `a 1x,   b 2x` its padding.
fn laid_out_list_value(lowered_name: &str, value: &str, join_space: &str) -> String {
    let joined = |parts: Vec<&str>, separator: &str| {
        parts
            .into_iter()
            .map(py_strip)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(&format!("{separator}{join_space}"))
    };
    match lowered_name {
        // A url can hold commas of its own, so a candidate ends at the comma
        // after its descriptor.
        "srcset" | "data-srcset" => {
            let by_width = joined(split_outside_template_tags(value, "w,"), "w,");
            joined(split_outside_template_tags(&by_width, "x,"), "x,")
        }
        "style" => joined(split_css_list(value, b';'), ";"),
        "sizes" => joined(split_css_list(value, b','), ","),
        _ => value.to_string(),
    }
}

/// Length of the attribute group as it will be written out.
///
/// Spreading a tag rewrites its style and srcset values, which arrive on the
/// next run flattened with a space at each line break. A tag only short
/// enough in that form would be spread now and joined then, so it is
/// measured in whichever form is shorter: a tag too long in both is spread
/// either way, and one short in either is left as written.
fn rendered_length(config: &Config, attribute_group: &str) -> i64 {
    let length = char_len(attribute_group) as i64;
    if length < config.max_attribute_length {
        return length;
    }

    let mut saved = 0;
    module_re("_LAID_OUT_VALUE_PATTERN").captures_each(attribute_group, |m| {
        let name = m.text(attribute_group, 1).unwrap_or("");
        let quoted = m.text(attribute_group, 2).unwrap_or("\"\"");
        let value = &quoted[1..quoted.len() - 1];
        let laid_out = laid_out_list_value(&name.to_lowercase(), value, " ");
        saved += char_len(value) as i64 - char_len(&laid_out) as i64;
        true
    });
    length - saved.max(0)
}

/// Lowercase a known attribute name, quote a bare value, close up `=`.
///
/// Only the names `H010` knows are lowercased, so a framework binding such
/// as `viewBox` or an angular input keeps the case it carries. The spaces
/// `H012` reports around an attribute's equals sign are dropped.
///
/// A value holding a quote of its own is left as written. It is not valid
/// html to begin with, and a browser reads `a=b'c` as the single value
/// `b'c`, where the match stops at the quote: writing `a="b"'c` would make
/// the rest an attribute of its own.
pub fn normalize_attributes(config: &Config, attribute_group: &str) -> String {
    let quotable = module_re("_UNQUOTED_VALUE_PATTERN").is_match(attribute_group);
    let lowerable = !config.ignore_case && attribute_group.contains(char::is_uppercase);
    let requotable = attribute_group.contains('\'');
    let spaced = module_re("_SPACED_EQUALS_PATTERN").is_match(attribute_group);
    if !(quotable || lowerable || requotable || spaced) {
        return attribute_group.to_string();
    }

    let matches = config.attribute_pattern().captures_all(attribute_group);
    if !is_fully_matched(attribute_group, &matches) {
        return attribute_group.to_string();
    }

    let known_names = const_set("HTML_LOWERCASE_ATTRIBUTE_NAMES");
    let mut output = String::with_capacity(attribute_group.len() + 2);
    let mut previous_end = 0;
    let mut rewrite = |start: usize, end: usize, text: &[&str]| {
        output.push_str(&attribute_group[previous_end..start]);
        output.extend(text.iter().copied());
        previous_end = end;
    };

    for m in &matches {
        let Some(name_span) = m.get(1) else { continue };
        let name = &attribute_group[name_span.start..name_span.end];
        let lowered_name = name.to_lowercase();
        let is_known = known_names.contains(&lowered_name);

        if lowerable && is_known && lowered_name != name {
            rewrite(name_span.start, name_span.end, &[&lowered_name]);
        }

        let Some(value_span) = m.get(2) else { continue };
        let value = &attribute_group[value_span.start..value_span.end];

        if spaced && value_span.start - name_span.end > 1 {
            rewrite(name_span.end, value_span.start, &["="]);
        }

        if quotable
            && !value.contains(['"', '\''])
            && matches!(
                char_at(attribute_group, value_span.end),
                None | Some(' ' | '\t')
            )
            && !glued_to_bare_value(attribute_group, value, value_span.end)
        {
            rewrite(value_span.start, value_span.end, &["\"", value, "\""]);
        } else if requotable
            && value.starts_with('\'')
            && value.ends_with('\'')
            && !value.contains('"')
            && is_known
        {
            let content = value.get(1..value.len() - 1).unwrap_or("");
            rewrite(value_span.start, value_span.end, &["\"", content, "\""]);
        }
    }

    output.push_str(&attribute_group[previous_end..]);
    output
}

/// The attribute group without its quoted values.
fn without_quoted_values(attribute_group: &str) -> String {
    module_re("_QUOTED_VALUE_PATTERN").sub(attribute_group, |_| String::new())
}

/// Whether a template tag stands between the attributes themselves.
///
/// One inside a value, as in `href="{% url x %}"`, belongs to that attribute
/// and moves with it. One written beside them can decide whether the
/// attribute next to it is there at all, so the order has to stand.
fn guards_its_neighbours(attribute_group: &str) -> bool {
    let bare = without_quoted_values(attribute_group);
    TEMPLATE_TAG_MARKERS
        .iter()
        .any(|marker| bare.contains(marker))
}

/// Order attributes by name, with `id` first and `class` second.
///
/// Only a group djLint can account for in full is reordered: anything its
/// pattern does not match could be part of a construct that gives the order
/// meaning. Sorting is stable, so a name written twice keeps the occurrence
/// a browser reads first.
pub fn sort_attributes(config: &Config, attribute_group: &str) -> String {
    if !config.sort_attributes || guards_its_neighbours(attribute_group) {
        return attribute_group.to_string();
    }

    let mut matches = config.attribute_pattern().captures_all(attribute_group);
    matches.retain(|m| !is_empty(m.whole()));
    if matches.is_empty() || !is_fully_matched(attribute_group, &matches) {
        return attribute_group.to_string();
    }

    let mut named = Vec::with_capacity(matches.len());
    for m in &matches {
        let Some(name) = m.text(attribute_group, 1) else {
            return attribute_group.to_string();
        };
        let name = name.to_lowercase();
        let priority = match name.as_str() {
            "id" => 0,
            "class" => 1,
            _ => 2,
        };
        let whole = m.whole();
        let text = py_strip(&attribute_group[whole.start..whole.end]);
        named.push((priority, name, text));
    }
    named.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    named
        .iter()
        .map(|&(_, _, text)| text)
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_empty(span: Span) -> bool {
    span.start == span.end
}

/// Check for a ${...} template expression outside quoted values.
fn has_unquoted_template_expression(attribute_group: &str) -> bool {
    attribute_group.contains("${") && without_quoted_values(attribute_group).contains("${")
}

/// Count the number of properties in a js object that is not JSON.
fn count_js_object_properties(config: &Config, value: &str) -> usize {
    let without_strings = config
        .format_attribute_js_json_string_pattern()
        .sub(value, |_| String::new());
    config
        .format_attribute_js_json_property_pattern()
        .find_iter(&without_strings)
        .count()
}

/// Add the attribute's own indentation to every line but the first, which
/// follows the opening quote and so takes none.
fn indent_below_first_line(formatted: &str, base_indent: &str) -> String {
    let Some((first, rest)) = formatted.split_once('\n') else {
        return formatted.to_string();
    };
    let mut out = py_strip(first).to_string();
    for line in rest.split('\n') {
        out.push('\n');
        if !py_strip(line).is_empty() {
            out.push_str(base_indent);
            out.push_str(line);
        }
    }
    out
}

/// Format a JSON value, as `pyjson::loads_dumped` read it, with
/// html-relative indentation.
fn format_json_with_indent(config: &Config, data: &PyValue, base_indent: &str) -> String {
    let spaces = |n: i64| Some(" ".repeat(usize::try_from(n).unwrap_or(0)));
    let indent = match config.js_config.get("indent_size") {
        Some(PyValue::None) => None,
        Some(PyValue::Str(indent)) => Some(indent.clone()),
        Some(PyValue::Bool(b)) => spaces(i64::from(*b)),
        Some(PyValue::Int(n)) => spaces(*n),
        // Python's default, also for what it stops at with a TypeError.
        _ => spaces(4),
    };
    let formatted = pyjson::dumps_dumped(data, indent.as_deref());
    indent_below_first_line(&formatted, base_indent)
}

/// Format javascript code or an object with html-relative indentation.
fn format_js_with_indent(config: &Config, value: &str, base_indent: &str) -> String {
    let mut js_config: OptionMap = config
        .js_config
        .iter()
        .map(|(name, setting)| (name.to_string(), to_json(setting)))
        .collect();
    js_config.insert("indent_level".to_string(), Value::from(0));

    match JsOptions::from_map(&js_config) {
        Ok(options) => indent_below_first_line(&beautify_js(value, &options), base_indent),
        Err(_) => value.to_string(),
    }
}

/// A setting as js-beautify's options hold it.
fn to_json(value: &PyValue) -> Value {
    match value {
        PyValue::None => Value::Null,
        PyValue::Bool(b) => Value::from(*b),
        PyValue::Int(n) => Value::from(*n),
        PyValue::Float(f) => Value::from(*f),
        PyValue::Str(s) | PyValue::Datetime(s) => Value::from(s.as_str()),
        PyValue::List(items) => items.iter().map(to_json).collect(),
        PyValue::Dict(dict) => dict
            .iter()
            .map(|(name, value)| (name.to_string(), to_json(value)))
            .collect(),
    }
}

/// The patterns that break the lines of a value around the template tags of
/// a configuration.
struct TemplateTagBreaks {
    /// A tag with a space before it, matched from the tag on.
    before: Re,
    /// A tag (group 1) with a space after it, and the rest of its line
    /// (group 2).
    after: Re,
}

impl TemplateTagBreaks {
    /// The patterns for `config.break_template_tags`, compiled once for each
    /// value it takes.
    fn of(config: &Config) -> Arc<TemplateTagBreaks> {
        static COMPILED: LazyLock<RwLock<HashMap<String, Arc<TemplateTagBreaks>>>> =
            LazyLock::new(RwLock::default);

        let tags = &config.tags.break_template_tags;
        let compiled = COMPILED
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(tags)
            .cloned();
        compiled.unwrap_or_else(|| {
            let imx = flags::I | flags::M | flags::X;
            let tag = format!(r"((?:{{%|{{{{\#)[ ]*?(?:{tags})[^}}]+?[%|}}]}})");
            let compile = |pattern: &str| {
                Re::new(pattern, imx).expect("the block tag patterns of a Config compile")
            };
            let breaks = Arc::new(TemplateTagBreaks {
                before: compile(&format!(r"[ \t]\K{tag}")),
                after: compile(&format!(r"{tag}(?=[ \t])([^\n]+)$")),
            });
            COMPILED
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(tags.clone())
                .or_insert(breaks)
                .clone()
        })
    }

    /// Break before each template tag that does not start its line.
    ///
    /// djLint's pattern starts with `config.break_before`, a lookbehind for
    /// a line start of unbounded length, which PCRE2 refuses: whether the
    /// space before a tag belongs to its line's indent is checked here.
    fn break_before(&self, attributes: &str) -> String {
        let mut out = String::with_capacity(attributes.len());
        let mut copied = 0;
        let mut position = 0;
        while let Some(tag) = self.before.find_at(attributes, position) {
            let before = attributes[..tag.start - 1].trim_end_matches([' ', '\t']);
            if before.ends_with('\n') {
                position = tag.start;
                continue;
            }
            out.push_str(&attributes[copied..tag.start]);
            out.push('\n');
            copied = tag.start;
            position = tag.end;
        }
        out.push_str(&attributes[copied..]);
        out
    }

    /// Break after a template tag, and split what it guards.
    ///
    /// Attributes a template tag guards are still attributes, so one per
    /// line means one per line inside the block too. The run is only split
    /// where the attribute pattern accounts for all of it, since anything it
    /// missed would be dropped.
    fn break_after(&self, config: &Config, attributes: &str) -> String {
        self.after.sub(attributes, |m| {
            let tag = m.text(attributes, 1).unwrap_or("");
            let body = py_strip(m.text(attributes, 2).unwrap_or(""));
            if config.single_attribute_per_line {
                let found = config.attribute_pattern().captures_all(body);
                let parts: Vec<&str> = found
                    .iter()
                    .map(Caps::whole)
                    .map(|part| py_strip(&body[part.start..part.end]))
                    .filter(|part| !part.is_empty())
                    .collect();
                if parts.len() > 1 && is_fully_matched(body, &found) {
                    return format!("{tag}\n{}", parts.join("\n"));
                }
            }
            format!("{tag}\n{body}")
        })
    }
}

/// Format template tags in attributes.
fn format_template_tags(config: &Config, attributes: &str, spacing: usize) -> String {
    if !attributes.contains("{%") && !attributes.contains("{{#") {
        return indent_template_tags(config, attributes, spacing);
    }
    let breaks = TemplateTagBreaks::of(config);
    let attributes = breaks.break_before(attributes);
    let attributes = breaks.break_after(config, &attributes);
    indent_template_tags(config, &attributes, spacing)
}

/// `add_indentation`: indent template tags below the column the value starts
/// at.
fn indent_template_tags(config: &Config, attributes: &str, spacing: usize) -> String {
    let unindent_pattern = config.template_unindent_ix_pattern();

    // An unindent with nothing open leaves it below zero, which indents as
    // zero does but takes as many openers to come back from.
    let mut indent: i64 = 0;
    let mut out = String::with_capacity(attributes.len());
    for (line_number, raw_line) in py_splitlines(attributes).into_iter().enumerate() {
        let line = py_strip(raw_line);
        let level = if unindent_pattern.match_start(line).is_some() {
            indent -= 1;
            indent
        } else if config
            .tag_unindent_line_ix_pattern()
            .match_start(line)
            .is_some()
        {
            (indent - 1).max(0)
        } else {
            let level = indent;
            if config.template_indent_ix_pattern().is_match(line)
                && !unindent_pattern.is_match(line)
            {
                indent += 1;
            }
            level
        };

        if line_number == 0 {
            out.push_str(line);
        } else if !line.is_empty() {
            out.push('\n');
            for _ in 0..level {
                out.push_str(&config.indent);
            }
            out.extend(std::iter::repeat_n(' ', spacing));
            out.push_str(line);
        }
    }
    out
}

/// Whether the matches account for every non-space byte of the group.
///
/// The tag is rebuilt from the matched groups, so anything the pattern
/// misses would be dropped. A nameless "=value" attribute is malformed the
/// same way, and would be written back out as "None=value"; template
/// conditionals such as "{% if x %}sel{% endif %}" also have no name group
/// but must still be formatted.
fn is_fully_matched(attribute_group: &str, attribute_matches: &[Caps]) -> bool {
    let is_blank = |text: &str| py_strip(text).is_empty();
    let mut covered = 0;
    for m in attribute_matches {
        let whole = m.whole();
        if !is_blank(&attribute_group[covered..whole.start]) {
            return false;
        }
        if m.get(1).is_none() && py_strip(&attribute_group[whole.start..whole.end]).starts_with('=')
        {
            return false;
        }
        covered = whole.end;
    }
    is_blank(&attribute_group[covered..])
}

/// Whether the tag's line is too long and its attributes could fix it.
///
/// Content is left where it is, since breaking it would change what renders,
/// so a line only long because of its text stays long. Two or more
/// attributes can each take a line without changing the page, so where they
/// are what overruns the limit they are spread.
fn spreading_would_shorten_the_line(
    config: &Config,
    html: &str,
    token: &TagToken,
    attribute_group: &str,
) -> bool {
    // Taking the attributes off the line is all spreading can win back, so a
    // line still too long without them is too long because of its text. The
    // line is measured outwards from the tag, and only as far as that takes:
    // a whole file can be one line, which every tag is on.
    let longest = config.max_line_length + char_len(attribute_group) as i64;
    let mut line = char_len(&html[token.start..token.end]) as i64;
    let before = html[..token.start].chars().rev();
    for _ in before.take_while(|&c| c != '\n') {
        line += 1;
        if line > longest {
            return false;
        }
    }
    let mut trailing_space = 0;
    for c in html[token.end..].chars().take_while(|&c| c != '\n') {
        if py_isspace(c) {
            trailing_space += 1;
            continue;
        }
        line += trailing_space + 1;
        trailing_space = 0;
        if line > longest {
            return false;
        }
    }
    if line <= config.max_line_length || line > longest {
        return false;
    }

    // The pattern also matches the empty string at the end, which is no
    // attribute: counting it spread a lone style over lines of its own.
    let mut attributes = 0;
    config
        .attribute_pattern()
        .captures_each(attribute_group, |m| {
            attributes += usize::from(!is_empty(m.whole()));
            attributes < 2
        });
    attributes > 1
}

/// Whether the template blocks among the attributes nest.
fn nests_template_blocks(config: &Config, attribute_group: &str) -> bool {
    let mut template_depth: usize = 0;
    for tag in config
        .template_tags_imx_pattern()
        .find_iter(attribute_group)
    {
        let tag = &attribute_group[tag.start..tag.end];
        let unindent_pattern = config.template_unindent_imx_pattern();
        let indent_pattern = config.template_indent_imx_pattern();
        if unindent_pattern.match_start(tag).is_some() {
            template_depth = template_depth.saturating_sub(1);
        } else if indent_pattern.match_start(tag).is_some() {
            template_depth += 1;
            if template_depth > 1 {
                return true;
            }
        }
    }
    false
}

/// Spread long attributes over multiple lines.
///
/// `before_tag` is what the output line holds before the tag, which differs
/// from the text before it in the document once an earlier tag on the line
/// has been spread.
pub fn format_attributes(doc: &Doc, token: &TagToken, before_tag: &str) -> String {
    let (config, html) = (doc.config, doc.html);
    let as_written = || html[token.start..token.end].to_string();

    let attribute_group = py_strip(&html[token.name_end..token.attributes_end]);
    if has_unquoted_template_expression(attribute_group)
        || (rendered_length(config, attribute_group) < config.max_attribute_length
            && !spreading_would_shorten_the_line(config, html, token, attribute_group)
            && !attribute_group.contains(class_attribute_newline())
            && !attribute_group.contains(verbatim_attribute_newline()))
        || doc.child_of_ignored_block(Span {
            start: token.start,
            end: token.end,
        })
        || (!config.format_attribute_template_tags
            && nests_template_blocks(config, attribute_group))
    {
        return as_written();
    }

    let attribute_matches = config.attribute_pattern().captures_all(attribute_group);
    if !is_fully_matched(attribute_group, &attribute_matches) {
        return as_written();
    }

    let blank = [' ', '\t'];
    let before = &html[..token.start];
    let leading_space = &before[before.trim_end_matches(blank).len()..];
    let name = token.name(html);

    // A tag that doesn't start its line (`<li><a`, `text <a`) still wraps
    // relative to that line: its indent for one attribute per line, or the
    // tag's own column so the attributes line up under the first one.
    let line_indent = &before_tag[..before_tag.len() - before_tag.trim_start_matches(blank).len()];
    let spacing = if config.single_attribute_per_line {
        format!("{line_indent}{}", config.indent)
    } else {
        let mut column = line_indent.to_string();
        column.extend(
            before_tag[line_indent.len()..]
                .chars()
                .map(|c| if c == '\t' { '\t' } else { ' ' }),
        );
        column + &" ".repeat(char_len(name) + "< ".len())
    };

    // A template tag written against an attribute, as in `class="x"{{ s }}`,
    // renders against it, so a break there would put whitespace into what
    // the page gets. The two stay together on their line, and so does one
    // written against the tag name, as in `<div{% if a %}`. Two plain
    // attributes written together are read as two either way and are spread.
    let mut attribute_string = String::new();
    let mut previous_end = None;
    for m in &attribute_matches {
        let text = format_attribute(config, attribute_group, m, &spacing);
        if text.is_empty() {
            continue;
        }
        let whole = m.whole();
        let is_glued = previous_end == Some(whole.start)
            && (starts_with_any(&attribute_group[whole.start..], &TEMPLATE_TAG_MARKERS)
                || ends_with_any(&attribute_group[..whole.start], &TEMPLATE_TAG_CLOSERS));
        if previous_end.is_some() && !is_glued {
            attribute_string.push('\n');
            attribute_string.push_str(&spacing);
        }
        attribute_string.push_str(&text);
        previous_end = Some(whole.end);
    }
    let glued_to_name = starts_with_any(attribute_group, &TEMPLATE_TAG_MARKERS)
        && !is_space_at(html, token.name_end);

    let close = if token.self_closing { "/>" } else { ">" };
    let tag = if config.single_attribute_per_line {
        let first_break = if glued_to_name {
            String::new()
        } else {
            format!("\n{spacing}")
        };
        format!("{leading_space}<{name}{first_break}{attribute_string}\n{line_indent}{close}")
    } else {
        let after_name = if glued_to_name { "" } else { " " };
        let before_close = if token.self_closing { " " } else { "" };
        format!("{leading_space}<{name}{after_name}{attribute_string}{before_close}{close}")
    };

    py_splitlines(&tag)
        .into_iter()
        .map(py_rstrip)
        .collect::<Vec<_>>()
        .join("\n")
}

/// One attribute of a tag that is spread, its value laid out.
fn format_attribute(config: &Config, attribute_group: &str, m: &Caps, spacing: &str) -> String {
    let attrib_name = m.text(attribute_group, 1).unwrap_or("");
    let raw_value = m.text(attribute_group, 2).unwrap_or("");
    let quote = raw_value.chars().next().filter(|c| matches!(c, '\'' | '"'));

    if let (None, Some(value)) = (quote, m.get(2))
        && !attrib_name.is_empty()
        && glued_to_bare_value(attribute_group, raw_value, value.end)
    {
        return format!("{attrib_name}={raw_value}");
    }

    let value = match quote {
        Some(quote) if raw_value.ends_with(quote) => raw_value.trim_matches(quote),
        _ => raw_value,
    };
    let name_length = char_len(attrib_name);

    let mut attrib_value = String::new();
    if !value.is_empty() {
        let lowered_name = attrib_name.to_lowercase();
        // Where the value starts, past the name and the `="`.
        let value_offset = name_length + if attrib_name.is_empty() { 1 } else { 2 };
        let value_indent = format!("{spacing}{}", " ".repeat(value_offset));
        let join_space = if config.format_attribute_template_tags {
            format!("\n{spacing}")
        } else {
            format!("\n{value_indent}")
        };
        attrib_value = laid_out_list_value(&lowered_name, value, &join_space);

        if config.format_attribute_js_json
            && !attrib_name.is_empty()
            && !attrib_value.is_empty()
            && !attrib_value.contains(verbatim_attribute_newline())
            && config
                .format_attribute_js_json_pattern()
                .match_start(attrib_name)
                .is_some()
        {
            attrib_value = format_js_json(config, attrib_value, &value_indent);
        }

        if config.format_attribute_template_tags
            && matches!(lowered_name.as_str(), "class" | "style")
            && !config.ignored_attributes().contains(attrib_name)
        {
            attrib_value = format_template_tags(config, &attrib_value, char_len(&value_indent));
        }

        if config.preserve_class_newlines && lowered_name == "class" {
            attrib_value = decode_class_attribute_newlines(&attrib_value, &join_space);
        }

        attrib_value = restore_verbatim_attribute_newlines(&attrib_value);
    }

    if let Some(quote) = quote {
        return format!("{attrib_name}={quote}{attrib_value}{quote}");
    }
    if !attrib_name.is_empty() && !attrib_value.is_empty() {
        return format!("{attrib_name}=\"{attrib_value}\"");
    }
    let standalone = match m.text(attribute_group, 3) {
        Some(standalone) if config.format_attribute_template_tags => {
            format_template_tags(config, standalone, char_len(spacing) + name_length)
        }
        standalone => standalone.unwrap_or("").to_string(),
    };
    format!("{attrib_name}{attrib_value}{standalone}")
}

/// Lay out the javascript or JSON of an attribute value; an object only with
/// enough properties to be worth a line each.
fn format_js_json(config: &Config, value: String, value_indent: &str) -> String {
    let object_pattern = config.format_attribute_js_json_object_pattern();
    if object_pattern.match_start(&value).is_none() {
        return format_js_with_indent(config, &value, value_indent);
    }
    let data = pyjson::loads_dumped(&value).ok();
    let properties = match &data {
        Some(PyValue::Dict(dict)) => dict.0.len(),
        _ => count_js_object_properties(config, &value),
    };
    if (properties as i64) < config.format_attribute_js_json_min_props {
        return value;
    }
    match &data {
        Some(data) => format_json_with_indent(config, data, value_indent),
        None => format_js_with_indent(config, &value, value_indent),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::Options;

    /// A configuration with some options set, and no settings file.
    pub(crate) fn config(set: impl FnOnce(&mut Options)) -> Config {
        let mut options = Options::default();
        set(&mut options);
        let src = std::env::temp_dir().to_string_lossy().into_owned();
        Config::with_reporter(&src, &options, &mut |_| {}).expect("a valid configuration")
    }

    /// `format_attributes` on the first tag of a document.
    fn format_first(html: &str, set: impl FnOnce(&mut Options)) -> String {
        let config = config(set);
        let doc = Doc::new(html, "", &config);
        let token = &doc.tags()[0];
        format_attributes(&doc, token, &html[..token.start])
    }

    // The expected values are what djLint's functions return.

    #[test]
    fn normalizing() {
        let normalize = |group: &str| normalize_attributes(&config(|_| {}), group);
        assert_eq!(
            normalize("ID=5 viewBox=1  Alt = 'x' title='\"' a=b'c"),
            "id=\"5\" viewBox=\"1\"  alt=\"x\" title='\"' a=b'c"
        );
        // "-}}" and "{{-" strip the space that ends a bare value
        let glued = "a={{ x -}} b=c {{- d }}";
        assert_eq!(normalize(glued), glued);
    }

    #[test]
    fn sorting() {
        let config = config(|o| o.sort_attributes = true);
        assert_eq!(
            sort_attributes(&config, "b class='x' a=\"{% url %}\" ID=1 a"),
            "ID=1 class='x' a=\"{% url %}\" a b"
        );
        let guarded = "b {% if x %}a{% endif %}";
        assert_eq!(sort_attributes(&config, guarded), guarded);
    }

    #[test]
    fn lists_are_spread_over_lines() {
        assert_eq!(
            format_first(
                "  li<img alt=\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaa\" style=\"color: red; background: url(a;b);\" srcset=\"a.png 1x,b.png 2x\"{{ x }} />",
                |_| {}
            ),
            r#"<img alt="aaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
         style="color: red;
                background: url(a;b)"
         srcset="a.png 1x,
                 b.png 2x"{{ x }} />"#
        );
    }

    #[test]
    fn template_tags_take_lines_of_their_own() {
        assert_eq!(
            format_first(
                "\t<a class=\"x {% if a %}y{% else %}z{% endif %} w\" {% if b %}href=\"x\" id=\"y\"{% endif %}>",
                |o| {
                    o.max_attribute_length = Some(5);
                    o.single_attribute_per_line = true;
                    o.format_attribute_template_tags = true;
                }
            ),
            "\t<a\n\t    class=\"x\n            {% if a %}y{% else %}z{% endif %}\n            w\"\n\t    {% if b %}href=\"x\" id=\"y\"{% endif %}\n\t>"
        );
    }

    #[test]
    fn javascript_and_json_values() {
        assert_eq!(
            format_first(
                r#"<a x-data='{"a": 12345678901234567890, "b": "é\ud800"}' @click="a();b()" x-init="{a: 1}">"#,
                |o| {
                    o.max_attribute_length = Some(5);
                    o.format_attribute_js_json = true;
                }
            ),
            r#"<a x-data='{
               "a": 12345678901234567890,
               "b": "\u00e9\ud800"
           }'
   @click="a();
           b()"
   x-init="{a: 1}">"#
        );
    }

    #[test]
    fn a_long_line_is_spread_only_if_that_shortens_it() {
        let html = format!("<a b=\"1\" c=\"2\">{}  ", "x".repeat(20));
        let format = |limit| format_first(&html, |o| o.max_line_length = Some(limit));
        let (joined, spread) = ("<a b=\"1\" c=\"2\">", "<a b=\"1\"\n   c=\"2\">");
        assert_eq!(format(20), joined);
        assert_eq!(format(30), spread);
        assert_eq!(format(34), spread);
        assert_eq!(format(35), joined);
    }
}
