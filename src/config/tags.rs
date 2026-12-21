//! The tag patterns a djLint Config builds at run time.
//!
//! Which template tags open, close and break blocks depends on the profile
//! and on the `custom_blocks`, `custom_html` and `ignore_blocks` settings,
//! so `Config.__init__` joins its patterns from the module-level pieces of
//! settings.py (`_INDENT_TEMPLATE_TAGS`, `_BREAK_HTML_TAGS`, ...) and a few
//! inline literals. Both are exported from djLint (`settings_str` and
//! `config_literal`); this module joins them in the same order.

use crate::config::split_option_list;
use crate::patterns::{config_literal as lit, const_set, settings_dict, settings_str};

/// `_build_block_alternation`: `tag\b` and `endtag\b` for each tag, sorted.
fn block_alternation(tags: &[String]) -> String {
    let mut parts: Vec<String> = tags
        .iter()
        .flat_map(|tag| [format!("{tag}\\b"), format!("end{tag}\\b")])
        .collect();
    parts.sort();
    parts.join("|")
}

/// `build_custom_blocks`.
pub fn build_custom_blocks(custom_blocks: &str) -> Option<String> {
    let tags = split_option_list(custom_blocks);
    (!tags.is_empty()).then(|| format!("|{}", block_alternation(&tags)))
}

/// `build_ignore_blocks`.
pub fn build_ignore_blocks(ignore_blocks: &str) -> Option<String> {
    let tags = split_option_list(ignore_blocks);
    (!tags.is_empty()).then(|| block_alternation(&tags))
}

/// `build_custom_html`.
pub fn build_custom_html(custom_html: &str) -> Option<String> {
    let tags = split_option_list(custom_html);
    (!tags.is_empty()).then(|| format!("|{}", tags.join("|")))
}

/// `_PROFILE_ONLY_BLOCKS.get(profile, "")`: block tags only one template
/// language has.
pub fn profile_only_blocks(profile: &str) -> &'static str {
    settings_dict("_PROFILE_ONLY_BLOCKS")
        .get(profile)
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

/// `"|".join(names)` of a set, in sorted order. Python joins it in the
/// set's own order, which changes from one process to the next; the
/// patterns match the same either way.
fn join_sorted(names: impl Iterator<Item = String>) -> String {
    let mut names: Vec<String> = names.collect();
    names.sort();
    names.join("|")
}

/// The pattern strings of a Config, with the names `Config` gives them.
#[derive(Clone, Debug)]
pub struct TagPatterns {
    #[cfg(test)]
    pub custom_blocks: String,
    pub custom_html: String,
    #[cfg(test)]
    pub ignore_blocks: Option<String>,
    pub indent_html_tags: String,
    pub always_self_closing_html_tags: String,
    pub template_indent: String,
    pub template_unindent: String,
    pub start_template_tags: String,
    pub single_line_template_tags: String,
    pub break_template_tags: String,
    pub break_html_tags: String,
    pub tag_indent: String,
    pub tag_unindent: String,
    pub tag_unindent_line: String,
    pub optional_single_line_template_tags: String,
    /// `optional_single_line_template_pattern`'s pattern, when the profile
    /// replaces the module-level one; its flags are `RE_FLAGS_IX` unless
    /// it is `(?!)`, which has none.
    pub optional_single_line_template_pattern: Option<(String, u32)>,
}

/// The settings the tag patterns depend on.
pub struct TagSettings<'a> {
    pub profile: &'a str,
    /// `custom_blocks` as given, before `build_custom_blocks`.
    pub custom_blocks: &'a str,
    /// `custom_html` as given, before `build_custom_html`.
    pub custom_html: &'a str,
    /// `ignore_blocks` as given, before `build_ignore_blocks`.
    pub ignore_blocks: &'a str,
    pub no_indent_inner_html: bool,
}

impl TagPatterns {
    /// The second half of `Config.__init__`, from `self.custom_blocks` on.
    pub fn build(s: &TagSettings) -> TagPatterns {
        let profile = s.profile;
        let given_blocks = [s.custom_blocks, profile_only_blocks(profile)]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(lit("self.custom_blocks", 0));
        let custom_blocks = build_custom_blocks(&given_blocks).unwrap_or_default();
        let custom_html = build_custom_html(s.custom_html).unwrap_or_default()
            + lit("django_cotton_components", 0);
        let ignore_blocks = build_ignore_blocks(s.ignore_blocks);
        let ignore_blocks_guard = match &ignore_blocks {
            Some(blocks) => format!(
                "{}{blocks}{}",
                lit("ignore_blocks_guard", 0),
                lit("ignore_blocks_guard", 1)
            ),
            None => lit("ignore_blocks_guard", 2).to_string(),
        };

        let guard = ignore_blocks_guard.as_str();
        let html_tags = const_set("HTML_TAG_NAMES")
            .iter()
            .filter(|t| !(s.no_indent_inner_html && *t == lit("indenting_html_tags", 0)))
            .cloned();
        let indent_html_tags = join_sorted(html_tags) + &custom_html;
        let always_self_closing_html_tags =
            join_sorted(const_set("HTML_VOID_ELEMENTS").iter().cloned());

        let not_self_closed = lit("not_self_closed", 0);
        let custom_block_openers =
            custom_blocks.replace(lit("custom_block_openers", 0), not_self_closed);
        let is_golang = profile == lit("is_golang", 0);
        let golang = |piece: &str, otherwise: &'static str| -> String {
            if is_golang {
                settings_str(piece).to_string()
            } else {
                otherwise.to_string()
            }
        };

        let template_indent = [
            lit("self.template_indent", 0),
            guard,
            settings_str("_INDENT_TEMPLATE_TAGS"),
            &custom_block_openers,
            lit("self.template_indent", 1),
            lit("self.template_indent", 2),
            &golang("_GOLANG_BLOCK_OPEN", lit("self.template_indent", 3)),
        ]
        .concat();

        let trans_is_a_custom_block = custom_blocks.contains(lit("trans_is_a_custom_block", 0))
            || custom_blocks.contains(lit("trans_is_a_custom_block", 1));
        let end_tag_guard = if trans_is_a_custom_block {
            lit("end_tag_guard", 0)
        } else {
            lit("end_tag_guard", 1)
        };
        let template_unindent = [
            lit("self.template_unindent", 0),
            end_tag_guard,
            guard,
            lit("self.template_unindent", 1),
            &golang("_GOLANG_BLOCK_CLOSE", lit("self.template_unindent", 2)),
            lit("self.template_unindent", 3),
        ]
        .concat();

        let start_template_tags = [
            guard,
            settings_str("_START_TEMPLATE_TAGS"),
            &custom_block_openers,
            lit("self.start_template_tags", 0),
            &golang("_GOLANG_BLOCK_OPEN", lit("self.start_template_tags", 1)),
        ]
        .concat();
        let single_line_template_tags = [
            guard,
            settings_str("_INDENT_TEMPLATE_TAGS"),
            &custom_block_openers,
            lit("self.single_line_template_tags", 0),
        ]
        .concat();
        let liquid = profile == lit("self.break_template_tags", 0);
        let break_template_tags = [
            guard,
            settings_str("_BREAK_TEMPLATE_TAGS"),
            custom_blocks.as_str(),
            if liquid {
                lit("self.break_template_tags", 1)
            } else {
                lit("self.break_template_tags", 2)
            },
            lit("self.break_template_tags", 3),
        ]
        .concat();
        let break_html_tags = [
            settings_str("_BREAK_HTML_TAGS"),
            &always_self_closing_html_tags,
            &custom_html,
            lit("self.break_html_tags", 0),
        ]
        .concat();
        let tag_indent = [
            template_indent.as_str(),
            lit("self.tag_indent", 0),
            &indent_html_tags,
            lit("self.tag_indent", 1),
            settings_str("_TEMPLATE_NAMED_OPENING_TAG"),
            lit("self.tag_indent", 2),
        ]
        .concat();
        let template_tag_name = settings_str("TEMPLATE_TAG_NAME");
        let tag_unindent = [
            lit("self.tag_unindent", 0),
            &template_unindent,
            lit("self.tag_unindent", 1),
            &indent_html_tags,
            lit("self.tag_unindent", 2),
            template_tag_name,
            lit("self.tag_unindent", 3),
            &indent_html_tags,
            lit("self.tag_unindent", 4),
            template_tag_name,
            lit("self.tag_unindent", 5),
        ]
        .concat();
        let mut tag_unindent_line = if profile == lit("self.tag_unindent_line", 0) {
            settings_str("_LIQUID_TAG_UNINDENT_LINE")
        } else {
            settings_str("_TAG_UNINDENT_LINE")
        }
        .to_string();
        if is_golang {
            tag_unindent_line.push_str(settings_str("_GOLANG_BRANCH"));
        }

        let mut optional_single_line_template_tags =
            settings_str("_OPTIONAL_SINGLE_LINE_TEMPLATE_TAGS").to_string();
        let mut optional_single_line_template_pattern = None;
        if profile == "mako" {
            // The block tags under this profile stand for Mako's control
            // lines, which a block put on one line would join.
            optional_single_line_template_tags =
                lit("self.optional_single_line_template_tags", 0).to_string();
            optional_single_line_template_pattern = Some((
                lit("self.optional_single_line_template_pattern", 0).to_string(),
                0,
            ));
        }
        let profile_blocks = profile_only_blocks(profile);
        if !profile_blocks.is_empty() {
            optional_single_line_template_tags
                .push_str(lit("self.optional_single_line_template_tags#2", 0));
            optional_single_line_template_tags.push_str(
                &split_option_list(profile_blocks)
                    .join(lit("self.optional_single_line_template_tags#2", 1)),
            );
            optional_single_line_template_pattern = Some((
                format!(
                    "{}{optional_single_line_template_tags}{}",
                    lit("self.optional_single_line_template_pattern#2", 0),
                    lit("self.optional_single_line_template_pattern#2", 1)
                ),
                crate::re::flags::I | crate::re::flags::X,
            ));
        }

        TagPatterns {
            #[cfg(test)]
            custom_blocks,
            custom_html,
            #[cfg(test)]
            ignore_blocks,
            indent_html_tags,
            always_self_closing_html_tags,
            template_indent,
            template_unindent,
            start_template_tags,
            single_line_template_tags,
            break_template_tags,
            break_html_tags,
            tag_indent,
            tag_unindent,
            tag_unindent_line,
            optional_single_line_template_tags,
            optional_single_line_template_pattern,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const SAMPLES: &str = include_str!("../../data/djlint_config_samples.json");

    /// Every string Config builds is the one djLint builds, for every
    /// profile and the sample custom_blocks, custom_html and ignore_blocks
    /// settings (data/djlint_config_samples.json).
    #[test]
    fn patterns_match_djlint() {
        let samples: Vec<Value> = serde_json::from_str(SAMPLES).unwrap();
        assert!(samples.len() > 12);
        for sample in samples {
            let settings = &sample["settings"];
            let text = |key: &str| settings.get(key).and_then(Value::as_str).unwrap_or("");
            let profile = sample["profile"].as_str().unwrap();
            let built = TagPatterns::build(&TagSettings {
                profile,
                custom_blocks: text("custom_blocks"),
                custom_html: text("custom_html"),
                ignore_blocks: text("ignore_blocks"),
                no_indent_inner_html: settings
                    .get("no_indent_inner_html")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
            let context = format!("profile {profile}, settings {settings}");
            let expect = |key: &str, got: &str| {
                assert_eq!(sample[key].as_str().unwrap(), got, "{key} for {context}");
            };
            expect("custom_blocks", &built.custom_blocks);
            expect("custom_html", &built.custom_html);
            assert_eq!(
                sample["ignore_blocks"].as_str(),
                built.ignore_blocks.as_deref(),
                "ignore_blocks for {context}"
            );
            expect("indent_html_tags", &built.indent_html_tags);
            expect(
                "always_self_closing_html_tags",
                &built.always_self_closing_html_tags,
            );
            expect("template_indent", &built.template_indent);
            expect("template_unindent", &built.template_unindent);
            expect("start_template_tags", &built.start_template_tags);
            expect(
                "single_line_template_tags",
                &built.single_line_template_tags,
            );
            expect("break_template_tags", &built.break_template_tags);
            expect("break_html_tags", &built.break_html_tags);
            expect("tag_indent", &built.tag_indent);
            expect("tag_unindent", &built.tag_unindent);
            expect("tag_unindent_line", &built.tag_unindent_line);
            expect(
                "optional_single_line_template_tags",
                &built.optional_single_line_template_tags,
            );
            let pattern = &sample["optional_single_line_template_pattern"];
            let (expected_pattern, expected_flags) = (
                pattern["pattern"].as_str().unwrap(),
                pattern["flags"].as_u64().unwrap() as u32,
            );
            match &built.optional_single_line_template_pattern {
                Some((p, f)) => {
                    assert_eq!(expected_pattern, p, "{context}");
                    assert_eq!(expected_flags & 0x5a, *f, "{context}");
                }
                None => assert_eq!(
                    expected_pattern,
                    crate::patterns::settings_re("_OPTIONAL_SINGLE_LINE_TEMPLATE_PATTERN")
                        .pattern()
                ),
            }
        }
    }
}
