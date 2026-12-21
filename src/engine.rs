//! The linter engine, ported from djLint's `lint.py` and the span helpers in
//! `helpers.py`.

use std::cell::OnceCell;
use std::collections::HashSet;

use crate::config::Config;
use crate::patterns::{Rule, RuleKind};
use crate::re::Span;
use crate::rules;
use crate::text::{Lines, Position, char_len, py_strip, take_chars};
use crate::tokenizer::{TagToken, tokenize_tags};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LintError {
    pub code: String,
    pub line: Position,
    pub end: Option<Position>,
    pub match_text: String,
    pub message: String,
}

/// One document being linted, with the spans every rule shares computed at
/// most once.
pub struct Doc<'a> {
    pub html: &'a str,
    #[allow(dead_code)] // part of the porting API (docs/PORTING.md)
    pub filepath: &'a str,
    pub config: &'a Config,
    pub lines: Lines<'a>,
    tags: OnceCell<Vec<TagToken>>,
    attribute_spans: OnceCell<Vec<(usize, usize)>>,
    template_blocks: OnceCell<Vec<(usize, usize)>>,
    ignored_blocks: OnceCell<Vec<(usize, usize)>>,
    ignored_linter_blocks: OnceCell<Vec<(usize, usize)>>,
    ignored_rules: OnceCell<Vec<IgnoredRule>>,
    markup_tags: OnceCell<Vec<TagToken>>,
    django_template: OnceCell<crate::helpers::DjangoTemplate>,
    branched_blocks: OnceCell<crate::helpers::Blocks>,
    unformatted_blocks: OnceCell<Vec<(usize, usize)>>,
    ignored_reach: OnceCell<(Vec<usize>, Vec<usize>)>,
}

struct IgnoredRule {
    start: usize,
    end: usize,
    names: HashSet<String>,
    all: bool,
}

impl<'a> Doc<'a> {
    pub fn new(html: &'a str, filepath: &'a str, config: &'a Config) -> Doc<'a> {
        Doc {
            html,
            filepath,
            config,
            lines: Lines::new(html),
            tags: OnceCell::new(),
            attribute_spans: OnceCell::new(),
            template_blocks: OnceCell::new(),
            ignored_blocks: OnceCell::new(),
            ignored_linter_blocks: OnceCell::new(),
            ignored_rules: OnceCell::new(),
            markup_tags: OnceCell::new(),
            django_template: OnceCell::new(),
            branched_blocks: OnceCell::new(),
            unformatted_blocks: OnceCell::new(),
            ignored_reach: OnceCell::new(),
        }
    }

    /// `tokenize_markup`: the tags of the document, with raw text bodies
    /// (script, style, textarea) skipped.
    pub fn markup_tags(&self) -> &[TagToken] {
        self.markup_tags
            .get_or_init(|| tokenize_tags(&crate::helpers::mask_raw_text_bodies(self.html, false)))
    }

    /// `read_django_template`.
    pub fn django_template(&self) -> &crate::helpers::DjangoTemplate {
        self.django_template
            .get_or_init(|| crate::helpers::read_django_template(self.html))
    }

    /// `branched_blocks`.
    pub fn branched_blocks(&self) -> &crate::helpers::Blocks {
        self.branched_blocks
            .get_or_init(|| crate::helpers::branched_blocks(self.html))
    }

    /// `child_of_unformatted_block`: strictly inside a djlint:off block.
    pub fn child_of_unformatted_block(&self, m: Span) -> bool {
        let spans = self.unformatted_blocks.get_or_init(|| {
            if !self
                .config
                .unformatted_blocks_coarse_pattern()
                .is_match(self.html)
            {
                return Vec::new();
            }
            self.config
                .unformatted_blocks_pattern()
                .find_iter(self.html)
                .map(|s| (s.start, s.end))
                .collect()
        });
        spans.iter().any(|&(s, e)| s < m.start && m.end <= e)
    }

    /// `_ignored_block_reach`: where the blocks the formatter leaves alone
    /// start, and how far those up to each reach.
    fn ignored_block_reach(&self) -> &(Vec<usize>, Vec<usize>) {
        self.ignored_reach.get_or_init(|| {
            let (html, _) = crate::helpers::disarm_unclosed_raw_text(self.html, true);
            let mut spans: Vec<(usize, usize)> = self
                .config
                .ignored_blocks_pattern()
                .find_iter(&html)
                .chain(
                    self.config
                        .ignored_inline_blocks_ix_pattern()
                        .find_iter(&html),
                )
                .map(|s| (s.start, s.end))
                .collect();
            spans.sort();
            let mut starts = Vec::new();
            let mut reach = Vec::new();
            let mut furthest = 0usize;
            let mut any = false;
            for (start, end) in spans {
                furthest = if any { furthest.max(end) } else { end };
                any = true;
                starts.push(start);
                reach.push(furthest);
            }
            (starts, reach)
        })
    }

    /// `child_of_ignored_block`: inside such a block, past its start.
    pub fn child_of_ignored_block(&self, m: Span) -> bool {
        let (starts, reach) = self.ignored_block_reach();
        // bisect_left(starts, m.start)
        let index = starts.partition_point(|&s| s < m.start);
        index > 0 && reach[index - 1] >= m.end
    }

    /// `inside_ignored_block`: inside such a block, or the block itself.
    pub fn inside_ignored_block(&self, m: Span) -> bool {
        let (starts, reach) = self.ignored_block_reach();
        // bisect_right(starts, m.start)
        let index = starts.partition_point(|&s| s <= m.start);
        index > 0 && reach[index - 1] >= m.end
    }

    /// `breaks_an_ignored_block`: whether a line break written at
    /// `position` would land inside such a block.
    pub fn breaks_an_ignored_block(&self, position: usize) -> bool {
        let (starts, reach) = self.ignored_block_reach();
        // bisect_left(starts, position)
        let index = starts.partition_point(|&s| s < position);
        index > 0 && reach[index - 1] > position
    }

    /// `get_line`: the position of a byte offset.
    pub fn pos(&self, offset: usize) -> Position {
        self.lines.position(offset)
    }

    /// The tags of the raw document (`tokenize_tags(html)`).
    pub fn tags(&self) -> &[TagToken] {
        self.tags.get_or_init(|| tokenize_tags(self.html))
    }

    /// `inside_html_attribute`.
    pub fn inside_html_attribute(&self, m: Span) -> bool {
        let spans = self.attribute_spans.get_or_init(|| {
            self.tags()
                .iter()
                .filter(|t| t.name_end < t.attributes_end)
                .map(|t| (t.name_end, t.attributes_end))
                .collect()
        });
        inside_non_overlapping_span(spans, m.start, m.end)
    }

    /// `ends_inside_html_attribute`.
    #[allow(dead_code)] // part of the porting API (docs/PORTING.md)
    pub fn ends_inside_html_attribute(&self, m: Span) -> bool {
        self.inside_html_attribute(Span {
            start: m.end.saturating_sub(1),
            end: m.end,
        })
    }

    /// `inside_template_block`.
    pub fn inside_template_block(&self, m: Span) -> bool {
        let spans = self.template_blocks.get_or_init(|| {
            self.config
                .template_blocks_pattern()
                .find_iter(self.html)
                .map(|s| (s.start, s.end))
                .collect()
        });
        inside_non_overlapping_span(spans, m.start, m.end)
    }

    /// `inside_ignored_linter_block`: inside `{% raw %}` or `{% verbatim %}`.
    pub fn inside_ignored_linter_block(&self, m: Span) -> bool {
        let spans = self.ignored_linter_blocks.get_or_init(|| {
            self.config
                .ignored_linter_blocks_pattern()
                .find_iter(self.html)
                .map(|s| (s.start, s.end))
                .collect()
        });
        inside_non_overlapping_span(spans, m.start, m.end)
    }

    /// `lint_ignored_block_spans`: sorted and merged.
    pub fn lint_ignored_block_spans(&self) -> &[(usize, usize)] {
        self.ignored_blocks.get_or_init(|| {
            let unclosed = unclosed_comments(self.html);
            let renamed;
            let html: &str = if unclosed.is_empty() {
                self.html
            } else {
                renamed = rename(self.html, &unclosed);
                &renamed
            };
            let mut raw: Vec<(usize, usize)> = self
                .config
                .lint_ignored_blocks_pattern()
                .find_iter(html)
                .chain(
                    self.config
                        .lint_ignored_inline_blocks_ix_pattern()
                        .find_iter(html),
                )
                .map(|s| (s.start, s.end))
                .collect();
            raw.sort();
            let mut merged: Vec<(usize, usize)> = Vec::new();
            for (start, end) in raw {
                if let Some(last) = merged.last_mut()
                    && start <= last.1
                {
                    if end > last.1 {
                        last.1 = end;
                    }
                    continue;
                }
                merged.push((start, end));
            }
            merged
        })
    }

    /// `overlaps_ignored_block`.
    pub fn overlaps_ignored_block(&self, m: Span) -> bool {
        let spans = self.lint_ignored_block_spans();
        if spans.is_empty() {
            return false;
        }
        // bisect_right(spans, (start, inf)) - 1
        let idx = spans.partition_point(|&(s, _)| s <= m.start);
        if idx > 0 {
            let (s, e) = spans[idx - 1];
            if s <= m.start && m.start < e {
                return true;
            }
        }
        // bisect_left(spans, (end,)) - 1
        let idx = spans.partition_point(|&(s, _)| s < m.end);
        idx > 0 && m.end <= spans[idx - 1].1
    }

    /// `inside_ignored_rule`.
    pub fn inside_ignored_rule(&self, m: Span, rule: &str) -> bool {
        let spans = self.ignored_rules.get_or_init(|| {
            let mut out = Vec::new();
            for pattern in self.config.ignored_rule_patterns() {
                for (whole, group) in pattern.captures_iter(self.html, 1) {
                    let names_raw = group
                        .map(|g| py_strip(&self.html[g.start..g.end]))
                        .unwrap_or("");
                    let names = names_raw
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .filter(|x| !x.is_empty())
                        .map(str::to_string)
                        .collect();
                    out.push(IgnoredRule {
                        start: whole.start,
                        end: whole.end,
                        names,
                        all: names_raw.is_empty(),
                    });
                }
            }
            out
        });
        spans.iter().any(|r| {
            (r.start < m.end && m.start < r.end && r.names.contains(rule))
                || (r.all && r.start < m.end && m.end <= r.end)
        })
    }

    /// The filters a module rule typically applies before reporting.
    pub fn is_ignored(&self, m: Span, rule: &str) -> bool {
        self.overlaps_ignored_block(m)
            || self.inside_ignored_rule(m, rule)
            || self.inside_ignored_linter_block(m)
    }

    /// The text of a match as djLint reports it: stripped, 20 characters.
    pub fn match_text(&self, m: Span) -> String {
        take_chars(py_strip(&self.html[m.start..m.end]), 20).to_string()
    }

    /// A finding for a span, with the rule's code and message.
    pub fn error(&self, rule: &Rule, m: Span, match_text: String) -> LintError {
        LintError {
            code: rule.name.clone(),
            line: self.pos(m.start),
            end: Some(self.pos(m.end)),
            match_text,
            message: rule.message.clone(),
        }
    }
}

/// `_inside_non_overlapping_span`.
pub fn inside_non_overlapping_span(spans: &[(usize, usize)], start: usize, end: usize) -> bool {
    let idx = spans.partition_point(|&(s, _)| s <= start);
    if idx == 0 {
        return false;
    }
    let (s, e) = spans[idx - 1];
    s <= start && end <= e
}

/// Where the first "-" is of each "<!--" that no "-->" closes.
pub fn unclosed_comments(html: &str) -> Vec<usize> {
    let mut unclosed = Vec::new();
    let last_comment_end: isize = html.rfind("-->").map(|x| x as isize).unwrap_or(-1);
    // Python steps back 3 characters; 3 bytes back, then to the start of
    // the character, finds the same `<!--` (it is all ASCII).
    let mut from = (last_comment_end - 3).max(0) as usize;
    while !html.is_char_boundary(from) {
        from -= 1;
    }
    let mut comment = html[from..].find("<!--").map(|x| x + from);
    while let Some(c) = comment {
        if last_comment_end < (c + 4) as isize {
            unclosed.push(c + 2);
        }
        comment = html[c + 1..].find("<!--").map(|x| x + c + 1);
    }
    unclosed
}

/// Change the characters at the positions to an "x", or to one for each byte
/// of a longer character: the "s" of a tag name can be a "\u{17f}", which
/// matches it whatever the case.
pub fn rename(html: &str, positions: &[usize]) -> String {
    let mut bytes = html.as_bytes().to_vec();
    for &p in positions {
        bytes[p..html.ceil_char_boundary(p + 1)].fill(b'x');
    }
    String::from_utf8(bytes).expect("whole characters were replaced")
}

fn is_reported(doc: &Doc, m: Span, rule: &Rule) -> bool {
    if rule.skip_in_attributes && doc.inside_html_attribute(m) {
        return false;
    }
    let text = &doc.html[m.start..m.end];
    let html_inside_template_tag =
        !(text.starts_with("{%") || text.starts_with("{{")) && doc.inside_template_block(m);
    !doc.overlaps_ignored_block(m)
        && !html_inside_template_tag
        && !doc.inside_ignored_rule(m, &rule.name)
        && !doc.inside_ignored_linter_block(m)
}

/// Lint one document.
pub fn lint(html: &str, filepath: &str, config: &Config) -> Vec<LintError> {
    let doc = Doc::new(html, filepath, config);
    let ignored = config.per_file_ignored_codes(filepath);

    let trace = std::env::var_os("DJLINT_RS_TRACE").is_some();
    let mut errors: Vec<LintError> = Vec::new();
    for rule in &config.linter_rules {
        if ignored.contains(rule.name.as_str()) {
            continue;
        }
        if trace {
            eprintln!("rule {}", rule.name);
        }
        let started = profile::start();
        match &rule.kind {
            RuleKind::Module(module) => {
                for mut e in rules::run(module, rule, &doc) {
                    if e.end.is_none() {
                        e.end = Some(end_of_match(&doc, &e));
                    }
                    errors.push(e);
                }
            }
            RuleKind::Patterns(patterns) => {
                for pattern in patterns {
                    for m in pattern.find_iter(html) {
                        if is_reported(&doc, m, rule) {
                            errors.push(doc.error(rule, m, doc.match_text(m)));
                        }
                    }
                }
            }
        }
        profile::stop(&rule.name, started);
    }

    let mut seen: HashSet<(String, Position, String, String)> = HashSet::new();
    let mut unique = Vec::new();
    for e in errors {
        let key = (
            e.code.clone(),
            e.line,
            e.match_text.clone(),
            e.message.clone(),
        );
        if seen.insert(key) {
            unique.push(without_trailing_space(&doc, e));
        }
    }
    unique
}

/// `_end_of_match`: where a finding that names no end ends.
fn end_of_match(doc: &Doc, e: &LintError) -> Position {
    match doc.lines.offset(e.line) {
        None => e.line,
        Some(start) => {
            let end = crate::text::advance_chars(doc.html, start, char_len(&e.match_text));
            doc.pos(end)
        }
    }
}

/// `_without_trailing_space`: end a finding at its last visible character.
fn without_trailing_space(doc: &Doc, e: LintError) -> LintError {
    let Some(end_pos) = e.end else { return e };
    let (Some(start), Some(end)) = (doc.lines.offset(e.line), doc.lines.offset(end_pos)) else {
        return e;
    };
    if end <= start {
        return e;
    }
    let trimmed = doc.html[start..end].trim_end_matches(|c: char| crate::text::py_isspace(c));
    if trimmed.is_empty() {
        return e;
    }
    LintError {
        end: Some(doc.pos(start + trimmed.len())),
        ..e
    }
}

/// Time spent per rule over the whole run, printed to stderr at exit when
/// DJLINT_RS_PROFILE is set: a tool to find slow rules.
pub mod profile {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    use std::time::{Duration, Instant};

    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("DJLINT_RS_PROFILE").is_some());
    static TOTALS: LazyLock<Mutex<HashMap<String, Duration>>> = LazyLock::new(Default::default);

    pub fn start() -> Option<Instant> {
        ENABLED.then(Instant::now)
    }

    pub fn stop(rule: &str, started: Option<Instant>) {
        if let Some(started) = started {
            let mut totals = TOTALS.lock().unwrap();
            *totals.entry(rule.to_string()).or_default() += started.elapsed();
        }
    }

    pub fn report() {
        if !*ENABLED {
            return;
        }
        let totals = TOTALS.lock().unwrap();
        let mut rows: Vec<_> = totals.iter().collect();
        rows.sort_by(|a, b| b.1.cmp(a.1));
        for (rule, time) in rows {
            eprintln!("{rule:6} {:10.2} ms", time.as_secs_f64() * 1000.0);
        }
    }
}
