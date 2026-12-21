//! `_indent_patterns`: the patterns indenting builds out of the
//! configuration, compiled once for each.

use crate::config::Config;
use crate::patterns::const_str;
use crate::re::{Re, flags};

const IX: u32 = flags::I | flags::X;
const IMX: u32 = flags::I | flags::M | flags::X;

/// `_IndentPatterns`.
pub struct IndentPatterns {
    pub ignored_inline_start: Re,
    pub single_line_tag: Re,
    pub tag_unindent: Re,
    pub inline_slt_no_attrs_end: Re,
    pub inline_slt_no_attrs: Re,
    pub inline_slt_attrs: Re,
    pub tag_unindent_line: Re,
    pub tag_indent: Re,
    pub custom_html: Option<Re>,
    pub template_start: Re,
    pub prefixed_template_tag_indent: Re,
}

fn build(pattern: &str, py_flags: u32) -> Re {
    Re::new(pattern, py_flags).unwrap_or_else(|error| {
        panic!("the custom tags of the configuration make no regular expression: {error}")
    })
}

impl IndentPatterns {
    pub fn new(config: &Config) -> IndentPatterns {
        let template_tag_name = const_str("TEMPLATE_TAG_NAME");
        let ignored_inline_blocks = config.ignored_inline_blocks();
        let slt_html = &config.tags.indent_html_tags;
        let always_self_closing_html = &config.tags.always_self_closing_html_tags;
        let slt_template = &config.tags.single_line_template_tags;
        let start_template_tags = &config.tags.start_template_tags;
        let tag_indent = &config.tags.tag_indent;
        let tag_unindent_line = &config.tags.tag_unindent_line;
        let custom_html = &config.tags.custom_html;
        let golang_slt = if config.profile == "golang" {
            concat!(
                r"(?:\{\{-?[ ]*?(?:if|range|with|block|define)\b(?:(?!\}\}).)*?\}\})",
                r"(?:.*?)(?:\{\{-?[ ]*?end[ ]*?-?\}\})"
            )
        } else {
            r"(?!x)x"
        };
        // Groups 1 to 4 are the names of the html and template tags that the
        // line opens and must close.
        let single_line_tag = format!(
            r##"^(?:[^<\s].*?)? # start of a line, optionally with some text
                    (?:
                        <({slt_html})(?:(?:>|\b[^>]+?>)(?:.*?)(?:</(?:\1)>)|\b(?:[^>"']|"[^"]*"|'[^']*')*?\/>) # <span stuff-or-not>stuff</span> or <img stuff /> >>> match 1
                        |(?:<(?:{always_self_closing_html})\b(?:[^>"']|"[^"]*"|'[^']*')*?/?>) # <img stuff />
                        |(?:<(?:{template_tag_name})(?:>|(?:[^>"']|"[^"]*"|'[^']*')*?>)(?:.*?)</(?:{template_tag_name})>) # <{{{{ tag }}}}>stuff</{{{{ tag }}}}>
                        |(?:{{%[-+]?[ ]*?({slt_template})\b(?:(?!%}}).)*?%}})(?:.*?)(?:{{%[-+]?[ ]*?end(?:\2)\b(?:(?!%}}).)*?%}}) # >>> match 2
                        |{golang_slt}
                        |{ignored_inline_blocks}
                    )[ \t]*?
                    (?:
                    .* # anything, holding any number of tags
                    (?: # followed by another slt, the last of the line
                        <({slt_html})(?:(?:>|\b[^>]+?>)(?:.*?)(?:</(?:\3)>)|\b(?:[^>"']|"[^"]*"|'[^']*')*?\/>) # <span stuff-or-not>stuff</span> or <img stuff /> >>> match 3
                       |(?:<(?:{always_self_closing_html})\b(?:[^>"']|"[^"]*"|'[^']*')*?/?>) # <img stuff />
                       |(?:{{%[-+]?[ ]*?({slt_template})\b(?:(?!%}}).)*?%}})(?:.*?)(?:{{%[-+]?[ ]*?end(?:\4)\b(?:(?!%}}).)*?%}}) # >>> match 4
                       |{golang_slt}
                       |{ignored_inline_blocks}
                    )[ \t]*?
                    )? # optional of course. Repeated, it would match no more lines,
                    # but try every way to split one that fails.
                    [^<]*?$ # with no other tags following until end of line
                "##
        );
        IndentPatterns {
            ignored_inline_start: build(&format!(r"^\s*?(?:{ignored_inline_blocks})"), IMX),
            single_line_tag: build(&single_line_tag, IMX),
            tag_unindent: build(&config.tags.tag_unindent, IMX),
            inline_slt_no_attrs_end: build(&format!(r"(<({slt_html})>)(.*?)(</(\2)>[^<]*?$)"), IMX),
            inline_slt_no_attrs: build(&format!(r"(^<({slt_html})>)(.*?)(</(\2)>)"), IMX),
            inline_slt_attrs: build(&format!(r"(^<({slt_html})\b[^>]+?>)(.*?)(</(\2)>)"), IMX),
            tag_unindent_line: build(&format!("^{tag_unindent_line}"), IMX),
            tag_indent: build(&format!("^(?:{tag_indent})"), IMX),
            custom_html: (!custom_html.is_empty())
                .then(|| build(&format!("^(?:{custom_html})$"), IX)),
            template_start: build(
                &format!(r"(?:\{{\{{\#|\{{%[-+]?)[ ]*?{start_template_tags}"),
                IMX,
            ),
            prefixed_template_tag_indent: build(
                &format!(r"^[^\S\n]*[\(\[](?:(?:\{{\{{\#|\{{%[-+]?)[ ]*?{start_template_tags})"),
                IMX,
            ),
        }
    }
}
