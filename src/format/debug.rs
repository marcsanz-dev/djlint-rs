//! `--debug-format-stage STAGE`: run one stage of the formatter on calls
//! recorded from djLint (tools/format_stages.py), for
//! tools/compare_stages.py. Only in builds with the `debug-stages` feature.

use std::collections::HashMap;
use std::io::{BufRead, Write};

use rayon::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use super::mako::MaskedMako;
use crate::config::Config;

/// One recorded call of a stage.
#[derive(Deserialize)]
struct Call {
    /// The command-line flags of the configuration.
    flags: Vec<String>,
    /// The positional arguments, other than the configuration.
    args: Vec<Value>,
    kwargs: HashMap<String, Value>,
}

impl Call {
    fn html(&self) -> &str {
        self.args[0].as_str().expect("the html is a string")
    }

    fn argument<T: serde::de::DeserializeOwned>(&self, index: usize) -> T {
        serde_json::from_value(self.args[index].clone()).expect("a recorded argument")
    }
}

fn run(stage: &str, call: &Call, config: &Config) -> Value {
    let html = call.html();
    match stage {
        "mask_mako" => json!(super::mako::mask_mako(
            html,
            call.kwargs["expressions"] == json!(true)
        )),
        "mask_unformatted_blocks" => json!(super::blocks::mask_unformatted_blocks(html)),
        "format_entities" => json!(super::entities::format_entities(html, config)),
        "sort_load_tags" => json!(super::load_tags::sort_load_tags(html, config)),
        "format_attribute_values" => {
            json!(super::attribute_values::format_attribute_values(
                html, config
            ))
        }
        "compress_html" => json!(super::compress::compress_html(html, config)),
        "encode_template_string_newlines" => {
            json!(super::class_attributes::encode_template_string_newlines(
                html
            ))
        }
        "expand_html" => json!(super::expand::expand_html(html, config)),
        "clean_whitespace" => json!(super::condense::clean_whitespace(html, config)),
        "indent_html" => json!(super::indent::indent_html(html, config)),
        "condense_html" => json!(super::condense::condense_html(
            html,
            config,
            call.kwargs["authored_html"]
                .as_str()
                .expect("the authored html is a string")
        )),
        "name_endblocks" => json!(super::endblocks::name_endblocks(html, config)),
        "format_attributes" => {
            let start: usize = call.argument(1);
            let before_tag: String = call.argument(2);
            let start = crate::text::advance_chars(html, 0, start);
            let doc = crate::engine::Doc::new(html, config);
            let token = doc
                .tags()
                .iter()
                .find(|token| token.start == start)
                .expect("a tag starts there");
            json!(super::attributes::format_attributes(
                &doc,
                token,
                &before_tag
            ))
        }
        "format_css" => json!(super::css::format_css(html, config)),
        "format_js" => json!(super::js::format_js(html, config)),
        "restore_class_attribute_newlines" => {
            json!(super::class_attributes::restore_class_attribute_newlines(
                html
            ))
        }
        "restore_verbatim_attribute_newlines" => {
            json!(super::class_attributes::restore_verbatim_attribute_newlines(html))
        }
        "restore_unformatted_blocks" => {
            let masked: Vec<(String, String)> = call.argument(1);
            json!(super::blocks::restore_unformatted_blocks(html, &masked))
        }
        "restore_mako" => {
            let masked: Vec<MaskedMako> = call.argument(1);
            json!(super::mako::restore_mako(html, &masked))
        }
        "unified_diff" => {
            let formatted: String = call.argument(1);
            json!(crate::difflib::unified_diff(
                &crate::text::py_splitlines(html),
                &crate::text::py_splitlines(&formatted)
            ))
        }
        _ => panic!("no formatter stage named {stage}"),
    }
}

/// Read calls as JSON lines on stdin, and answer each with the stage's
/// output as one JSON line. `config_for` builds a configuration from flags.
pub fn replay(stage: &str, config_for: impl Fn(&[String]) -> Config) {
    let calls: Vec<Call> = std::io::stdin()
        .lock()
        .lines()
        .map(|line| serde_json::from_str(&line.expect("utf-8 input")).expect("a recorded call"))
        .collect();
    let mut configs: HashMap<&[String], Config> = HashMap::new();
    for call in &calls {
        configs
            .entry(&call.flags)
            .or_insert_with(|| config_for(&call.flags));
    }
    let answers: Vec<String> = calls
        .par_iter()
        .map(|call| run(stage, call, &configs[call.flags.as_slice()]).to_string())
        .collect();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for answer in answers {
        writeln!(out, "{answer}").expect("stdout is open");
    }
}
