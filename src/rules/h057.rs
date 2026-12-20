//! H057: Video with no captions track. Port of `djlint/rules/H057.py`.
//!
//! A `<track>` whose `kind` is `captions` or `subtitles`, or that has no
//! `kind`, satisfies the rule. A `muted` video, and one whose opening tag or
//! body holds template syntax, is left alone. The element is judged when
//! its `</video>` closes it.

use crate::engine::{Doc, LintError};
use crate::helpers::mask_raw_text_bodies;
use crate::patterns::{Rule, module_re, module_set};
use crate::re::Span;
use crate::tokenizer::TagToken;

pub const PORTED: bool = true;

/// `_attributes`: each attribute of the area, name lowered, with its raw
/// value (None when written with no value at all).
fn attributes(area: &str) -> Vec<(String, Option<&str>)> {
    let re = module_re("H057", "_ATTRIBUTE_PATTERN");
    let name = re.group_index("name").expect("H057 name group");
    let double = re.group_index("double").expect("H057 double group");
    let single = re.group_index("single").expect("H057 single group");
    let bare = re.group_index("bare").expect("H057 bare group");
    re.captures_all(area)
        .into_iter()
        .map(|c| {
            let value = c
                .text(area, double)
                .or_else(|| c.text(area, single))
                .or_else(|| c.text(area, bare));
            (c.text(area, name).unwrap_or("").to_lowercase(), value)
        })
        .collect()
}

/// Python's `str.casefold` for the comparisons the rule makes.
fn casefold(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss")
}

/// `_is_muted`: whether the opening tag carries the muted attribute.
fn is_muted(area: &str) -> bool {
    if !casefold(area).contains("muted") {
        return false;
    }
    attributes(area).iter().any(|(name, _)| name == "muted")
}

/// `_is_caption_track`: whether the track counts as the captions or
/// subtitles of a video.
fn is_caption_track(area: &str) -> bool {
    for (name, value) in attributes(area) {
        if name != "kind" {
            continue;
        }
        let Some(value) = value else { return false };
        let kind = crate::text::py_strip(value);
        return module_re("H057", "_TEMPLATE_OPENING_PATTERN").is_match(kind)
            || module_set("H057", "_CAPTION_KINDS").contains(&casefold(kind));
    }
    true
}

/// `_comment_spans`: the html comments of the document.
fn comment_spans(html: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut position = 0;
    while let Some(start) = html
        .get(position..)
        .and_then(|s| s.find("<!--"))
        .map(|i| i + position)
    {
        match html[start + 4..].find("-->") {
            None => {
                spans.push((start, html.len()));
                break;
            }
            Some(i) => {
                let end = start + 4 + i;
                spans.push((start, end + 3));
                position = end + 3;
            }
        }
    }
    spans
}

/// `_template_positions`: where a template tag opens, skipping the ones a
/// comment quotes.
fn template_positions(html: &str) -> Vec<usize> {
    let comments = comment_spans(html);
    let mut index = 0;
    let mut positions = Vec::new();
    for m in module_re("H057", "_TEMPLATE_OPENING_PATTERN").find_iter(html) {
        let start = m.start;
        while index < comments.len() && comments[index].1 <= start {
            index += 1;
        }
        if index < comments.len() && comments[index].0 <= start {
            continue;
        }
        positions.push(start);
    }
    positions
}

/// `_holds_template`: whether a template tag opens in the half open span.
fn holds_template(positions: &[usize], start: usize, end: usize) -> bool {
    let index = positions.partition_point(|&p| p < start);
    index < positions.len() && positions[index] < end
}

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> {
    let html = doc.html;
    let mut found: Vec<(usize, LintError)> = Vec::new();
    let masked = mask_raw_text_bodies(html, false);
    let positions = template_positions(&masked);
    let template_opening = module_re("H057", "_TEMPLATE_OPENING_PATTERN");
    let mut caption_tracks = 0usize;
    let mut open_videos: Vec<(&TagToken, usize)> = Vec::new();

    for token in doc.markup_tags() {
        if token.declaration {
            continue;
        }
        let name = casefold(token.name(html));

        if name == "track" {
            if !token.closing
                && !doc.overlaps_ignored_block(Span {
                    start: token.start,
                    end: token.end,
                })
            {
                let area = &html[token.name_end..token.attributes_end];
                caption_tracks += usize::from(is_caption_track(area));
            }
            continue;
        }

        if name != "video" {
            continue;
        }

        if !token.closing {
            open_videos.push((token, caption_tracks));
            continue;
        }

        let Some((opening, captions_before)) = open_videos.pop() else {
            continue;
        };
        let opening_span = Span {
            start: opening.start,
            end: opening.end,
        };
        if caption_tracks > captions_before
            || is_muted(&html[opening.name_end..opening.attributes_end])
            || template_opening
                .find_at(&html[..opening.end], opening.start)
                .is_some()
            || holds_template(&positions, opening.end, token.start)
            || doc.is_ignored(opening_span, &rule.name)
        {
            continue;
        }

        let whole = Span {
            start: opening.start,
            end: token.end,
        };
        found.push((
            opening.start,
            LintError {
                code: rule.name.clone(),
                line: doc.pos(opening.start),
                end: Some(doc.pos(token.end)),
                match_text: doc.match_text(whole),
                message: rule.message.clone(),
            },
        ));
    }

    // a video nested in another closes first, so the findings are put back
    // into the order the videos are written in
    found.sort_by_key(|(start, _)| *start);
    found.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_tracks() {
        assert!(is_caption_track(r#" src="a.vtt""#));
        assert!(is_caption_track(r#" kind="Captions""#));
        assert!(is_caption_track(r#" kind="{{ k }}""#));
        assert!(!is_caption_track(r#" kind"#));
        assert!(!is_caption_track(r#" kind="""#));
        assert!(!is_caption_track(r#" kind="captionsxyz""#));
    }

    #[test]
    fn muted_is_an_attribute() {
        assert!(is_muted(" controls muted"));
        assert!(!is_muted(" class=muted"));
    }
}
