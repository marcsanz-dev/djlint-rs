//! Parity tests against the Python packages.
//!
//! `generated_suites` replays every `beautify` call of the jsbeautifier
//! and cssbeautifier test suites, recorded with the Python output by
//! `tools/beautify_cases.py` into `data/beautify_cases.json`.
//!
//! `batch` is the entry point of `tools/compare_beautify.py`: it beautifies
//! the cases of a JSON file (`{"sources": [...], "options": [...], "cases":
//! [[language, source index, options index], ...]}`) and writes the results
//! to another, so that the script can compare them with the Python packages
//! on real code. It is ignored unless asked for:
//!
//! ```text
//! BEAUTIFY_BATCH_IN=in.json BEAUTIFY_BATCH_OUT=out.json \
//!     cargo test --release beautify::tests::batch -- --ignored --exact
//! ```

use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use super::{CssOptions, JsOptions, OptionMap, beautify_css, beautify_js};

/// Beautifies one source with options given as a JSON map, as the Python
/// package would: the output, or the message of the exception it raises.
fn run_case(language: &str, input: &str, options: &OptionMap) -> Result<String, String> {
    match language {
        "js" => JsOptions::from_map(options)
            .map(|o| beautify_js(input, &o))
            .map_err(|e| e.to_string()),
        "css" => CssOptions::from_map(options)
            .map(|o| beautify_css(input, &o))
            .map_err(|e| e.to_string()),
        other => Err(format!("unknown language {other}")),
    }
}

/// The first line where two texts differ, for failure reports.
fn first_difference(expected: &str, actual: &str) -> String {
    let (e, a): (Vec<&str>, Vec<&str>) =
        (expected.split('\n').collect(), actual.split('\n').collect());
    for i in 0..e.len().max(a.len()) {
        if e.get(i) != a.get(i) {
            return format!(
                "line {}: expected {:?}, got {:?}",
                i + 1,
                e.get(i).unwrap_or(&"<none>"),
                a.get(i).unwrap_or(&"<none>")
            );
        }
    }
    "texts differ only in line endings".to_string()
}

#[test]
fn generated_suites() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/beautify_cases.json");
    let data: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read the cases"))
            .expect("parse the cases");
    let option_sets: Vec<OptionMap> = data["options"]
        .as_array()
        .expect("option sets")
        .iter()
        .map(|o| o.as_object().expect("an option map").clone())
        .collect();
    let cases = data["cases"].as_array().expect("cases");

    let mut passed = [0usize; 2];
    let mut total = [0usize; 2];
    let mut failures = Vec::new();
    for case in cases {
        let language = case["language"].as_str().expect("language");
        // A `None` source reads as empty in both packages.
        let input = case["input"].as_str().unwrap_or_default();
        let options = &option_sets[case["options"].as_u64().expect("options index") as usize];
        let slot = usize::from(language == "css");
        total[slot] += 1;
        let expected = match (case.get("output"), case.get("error")) {
            (Some(Value::String(out)), _) => Ok(out.clone()),
            (_, Some(Value::String(err))) => Err(err.clone()),
            _ => panic!("a case without an outcome"),
        };
        let actual = run_case(language, input, options);
        let same = match (&expected, &actual) {
            (Ok(e), Ok(a)) => e == a,
            (Err(_), Err(_)) => true,
            _ => false,
        };
        if same {
            passed[slot] += 1;
        } else if failures.len() < 25 {
            let detail = match (&expected, &actual) {
                (Ok(e), Ok(a)) => first_difference(e, a),
                _ => format!("expected {expected:?}, got {actual:?}"),
            };
            failures.push(format!(
                "[{language}] input {input:?}\n  options {}\n  {detail}",
                Value::Object(options.clone())
            ));
        }
    }
    eprintln!(
        "jsbeautifier suite: {}/{} passed; cssbeautifier suite: {}/{} passed",
        passed[0], total[0], passed[1], total[1]
    );
    assert!(
        failures.is_empty(),
        "{} cases failed; the first ones:\n{}",
        total[0] + total[1] - passed[0] - passed[1],
        failures.join("\n\n")
    );
}

/// The options djLint hands over, with `indent_size` as `--indent-js` sets it.
#[test]
fn reads_options_the_python_way() {
    let map = |v: Value| v.as_object().unwrap().clone();
    let js = JsOptions::from_map(&map(
        json!({"indent-size": "2", "brace_style": "expand,preserve-inline"}),
    ))
    .unwrap();
    assert_eq!(js.base.indent_size, 2);
    assert_eq!(js.brace_style, "expand");
    assert!(js.brace_preserve_inline);

    let js =
        JsOptions::from_map(&map(json!({"indent_size": 2, "js": {"indent_size": 3}}))).unwrap();
    assert_eq!(js.base.indent_size, 3);

    let js = JsOptions::from_map(&map(json!({"indent_char": "\t", "indent_size": 1}))).unwrap();
    assert!(js.base.indent_with_tabs);
    assert_eq!(js.base.indent_size, 4);

    assert!(JsOptions::from_map(&map(json!({"brace_style": "sideways"}))).is_err());
    assert!(JsOptions::from_map(&map(json!({"operator_position": "a,b"}))).is_err());
    assert!(JsOptions::from_map(&map(json!({"templating": "smarty"}))).is_err());
    assert!(JsOptions::from_map(&map(json!({"indent_size": [1]}))).is_err());
    assert_eq!(
        JsOptions::from_map(&map(json!({"indent_size": "x"})))
            .unwrap()
            .base
            .indent_size,
        0
    );

    let css = CssOptions::from_map(&map(
        json!({"brace_style": "end-expand", "css": {"indent_size": 2}}),
    ))
    .unwrap();
    assert_eq!(css.brace_style, "collapse");
    assert_eq!(css.base.indent_size, 2);
}

#[test]
fn beautifies_the_fragments_djlint_feeds() {
    let js = JsOptions::default();
    assert_eq!(beautify_js("", &js), "");
    assert_eq!(beautify_js("   \n\t ", &js), "");
    assert_eq!(beautify_js("var a=1;", &js), "var a = 1;");
    assert_eq!(
        beautify_js("<!--\nvar a=1;\n-->", &js),
        "<!--\nvar a = 1;\n-->"
    );
    assert_eq!(beautify_js("{\"a\":[1,2]}", &js), "{\n    \"a\": [1, 2]\n}");

    let css = CssOptions::default();
    assert_eq!(beautify_css("", &css), "");
    assert_eq!(beautify_css("a{color:red}", &css), "a {\n    color: red\n}");
}

/// Inputs where Python cannot produce a result (see the module docs of
/// `beautify`), and nesting deep enough to expose quadratic work.
#[test]
fn survives_what_python_cannot() {
    let js = JsOptions::default();
    // Python raises RecursionError from about 500 levels.
    let nested = format!("x = {}a{};", "`${".repeat(100_000), "}`".repeat(100_000));
    assert!(
        beautify_js(&nested, &js) == nested,
        "deep template literals"
    );

    let map = json!({"unescape_strings": true});
    let unescape = JsOptions::from_map(map.as_object().unwrap()).unwrap();
    assert_eq!(
        beautify_js(r#"a = "\uD800\x41";"#, &unescape),
        r#"a = "\ud800A";"#
    );

    let start = Instant::now();
    let calls = format!("{}{}", "f(".repeat(200_000), ")".repeat(200_000));
    assert!(beautify_js(&calls, &js) == calls, "deep calls");
    assert!(start.elapsed().as_secs() < 5, "deep nesting is quadratic");
}

#[test]
#[ignore = "the entry point of tools/compare_beautify.py"]
fn batch() {
    let input = std::env::var("BEAUTIFY_BATCH_IN").expect("BEAUTIFY_BATCH_IN");
    let output = std::env::var("BEAUTIFY_BATCH_OUT").expect("BEAUTIFY_BATCH_OUT");
    let batch: Value =
        serde_json::from_str(&std::fs::read_to_string(input).expect("read the batch"))
            .expect("parse the batch");
    let sources = batch["sources"].as_array().expect("sources");
    let option_sets = batch["options"].as_array().expect("options");
    let results: Vec<Value> = batch["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|case| {
            let language = case[0].as_str().unwrap_or_default();
            let source = sources[case[1].as_u64().expect("source") as usize]
                .as_str()
                .unwrap_or_default();
            let options = option_sets[case[2].as_u64().expect("options") as usize]
                .as_object()
                .cloned()
                .unwrap_or_default();
            let start = Instant::now();
            let result = run_case(language, source, &options);
            let seconds = start.elapsed().as_secs_f64();
            match result {
                Ok(out) => json!({"output": out, "seconds": seconds}),
                Err(err) => json!({"error": err, "seconds": seconds}),
            }
        })
        .collect();
    std::fs::write(output, serde_json::to_string(&results).expect("serialize"))
        .expect("write the results");
}
