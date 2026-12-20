//! H044: Header row mixes th and td cells. Port of `djlint/rules/H044.py`.

use std::collections::HashMap;

use crate::engine::{Doc, LintError};
use crate::helpers::{branch_context, mutually_exclusive};
use crate::patterns::{Rule, module_set};
use crate::re::Span;
use crate::text::py_strip;
use crate::tokenizer::TagToken;

pub const PORTED: bool = true;

/// `_odd_cells`: the cells of a header row written unlike the rest of
/// that row.
fn odd_cells<'d>(doc: &'d Doc) -> Vec<&'d TagToken> {
    let html = doc.html;
    let cell_tags = module_set("H044", "_CELL_TAGS");
    let blocks = doc.branched_blocks();
    let mut contexts: HashMap<usize, HashMap<usize, usize>> = HashMap::new();
    let mut context = |token: &TagToken| -> HashMap<usize, usize> {
        contexts
            .entry(token.start)
            .or_insert_with(|| branch_context(blocks, token.start))
            .clone()
    };

    let mut odd = Vec::new();
    let mut depth = 0usize;
    let mut row_cell = String::new();
    let mut row_token: Option<&TagToken> = None;
    let mut open_cell: Option<&TagToken> = None;

    for token in doc.markup_tags() {
        let name = token.name(html).to_lowercase();

        if name == "thead" {
            depth = if token.closing {
                depth.saturating_sub(1)
            } else {
                depth + 1
            };
            row_cell.clear();
            row_token = None;
            continue;
        }

        if depth == 0 {
            continue;
        }

        if name == "tr" {
            row_cell.clear();
            row_token = None;
            continue;
        }

        if !cell_tags.contains(&name) {
            continue;
        }

        if token.closing {
            if let Some(cell) = open_cell {
                if cell.name(html).to_lowercase() == "td"
                    && row_cell.is_empty()
                    && py_strip(&html[cell.end..token.start.max(cell.end)]).is_empty()
                {
                    open_cell = None;
                    continue;
                }
                let cell_name = cell.name(html).to_lowercase();
                if row_cell.is_empty() {
                    row_cell = cell_name;
                    row_token = Some(cell);
                } else if cell_name != row_cell
                    && !row_token
                        .is_some_and(|row| mutually_exclusive(&context(row), &context(cell)))
                {
                    odd.push(cell);
                }
                open_cell = None;
            }
            continue;
        }

        open_cell = Some(token);
    }
    odd
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    odd_cells(doc)
        .into_iter()
        .map(|token| Span {
            start: token.start,
            end: token.end,
        })
        .filter(|&span| !doc.is_ignored(span, &rule.name))
        .map(|span| doc.error(rule, span, doc.match_text(span)))
        .collect()
}
