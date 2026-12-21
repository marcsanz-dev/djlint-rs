//! Python's `difflib`, as far as djLint uses it: the unified diffs of
//! `--check` and `--reformat`, and the names suggested for a misspelt one.

use std::collections::HashMap;
use std::hash::Hash;

/// A block both sequences share: where it starts in each, and its length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Match {
    a: usize,
    b: usize,
    size: usize,
}

/// `difflib.SequenceMatcher(None, a, b)`: no junk, and in a `b` of 200
/// items or more the popular ones left out of the search (`autojunk`).
struct SequenceMatcher {
    /// Both sequences as numbers: that of each distinct item of `b`, and
    /// `ABSENT` for one only `a` has.
    a: Vec<usize>,
    b: Vec<usize>,
    /// Where each item is in `b`, in order; nowhere for a popular one.
    b2j: Vec<Vec<usize>>,
}

const ABSENT: usize = usize::MAX;

impl SequenceMatcher {
    fn new<T: Copy + Eq + Hash>(a: &[T], b: &[T]) -> SequenceMatcher {
        let mut numbers: HashMap<T, usize> = HashMap::new();
        let mut b2j: Vec<Vec<usize>> = Vec::new();
        let b: Vec<usize> = b
            .iter()
            .enumerate()
            .map(|(j, &item)| {
                let number = *numbers.entry(item).or_insert(b2j.len());
                if number == b2j.len() {
                    b2j.push(Vec::new());
                }
                b2j[number].push(j);
                number
            })
            .collect();
        if b.len() >= 200 {
            let most = b.len() / 100 + 1;
            for positions in b2j.iter_mut().filter(|positions| positions.len() > most) {
                positions.clear();
            }
        }
        let a = a
            .iter()
            .map(|item| numbers.get(item).copied().unwrap_or(ABSENT))
            .collect();
        SequenceMatcher { a, b, b2j }
    }

    /// `find_longest_match`: the longest common block of `a[alo..ahi]` and
    /// `b[blo..bhi]`, earliest in `a`, then earliest in `b`.
    ///
    /// A common start or end must not be stripped first: it can break up a
    /// longer block, and the diff would not be Python's.
    fn find_longest_match(&self, alo: usize, ahi: usize, blo: usize, bhi: usize) -> Match {
        let mut best = Match {
            a: alo,
            b: blo,
            size: 0,
        };
        // the length of the longest block that ends at the item of `a`
        // before this one and at each position in `b`, which only grow
        let mut lengths: Vec<(usize, usize)> = Vec::new();
        for i in alo..ahi {
            let positions = self.b2j.get(self.a[i]).map_or(&[][..], Vec::as_slice);
            let from = positions.partition_point(|&j| j < blo);
            let mut new_lengths = Vec::new();
            let mut previous = lengths.iter().peekable();
            for &j in positions[from..].iter().take_while(|&&j| j < bhi) {
                while previous.next_if(|&&(end, _)| end + 1 < j).is_some() {}
                let size = match previous.peek() {
                    Some(&&(end, size)) if end + 1 == j => size + 1,
                    _ => 1,
                };
                new_lengths.push((j, size));
                if size > best.size {
                    best = Match {
                        a: i + 1 - size,
                        b: j + 1 - size,
                        size,
                    };
                }
            }
            lengths = new_lengths;
        }
        // Popular items take part only here.
        while best.a > alo && best.b > blo && self.a[best.a - 1] == self.b[best.b - 1] {
            best.a -= 1;
            best.b -= 1;
            best.size += 1;
        }
        while best.a + best.size < ahi
            && best.b + best.size < bhi
            && self.a[best.a + best.size] == self.b[best.b + best.size]
        {
            best.size += 1;
        }
        best
    }

    /// `get_matching_blocks`: every common block in order, adjacent ones
    /// joined, and an empty one at the end of both sequences.
    fn matching_blocks(&self) -> Vec<Match> {
        let (la, lb) = (self.a.len(), self.b.len());
        let mut queue = vec![(0, la, 0, lb)];
        let mut found = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let block = self.find_longest_match(alo, ahi, blo, bhi);
            if block.size == 0 {
                continue;
            }
            found.push(block);
            let (a_end, b_end) = (block.a + block.size, block.b + block.size);
            if alo < block.a && blo < block.b {
                queue.push((alo, block.a, blo, block.b));
            }
            if a_end < ahi && b_end < bhi {
                queue.push((a_end, ahi, b_end, bhi));
            }
        }
        found.sort_unstable();
        let mut blocks: Vec<Match> = Vec::with_capacity(found.len() + 1);
        for block in found {
            match blocks.last_mut() {
                Some(last) if last.a + last.size == block.a && last.b + last.size == block.b => {
                    last.size += block.size;
                }
                _ => blocks.push(block),
            }
        }
        blocks.push(Match {
            a: la,
            b: lb,
            size: 0,
        });
        blocks
    }

    /// `get_opcodes`: how to turn `a` into `b`, step by step.
    fn opcodes(&self) -> Vec<Opcode> {
        let mut codes = Vec::new();
        let (mut i, mut j) = (0, 0);
        for block in self.matching_blocks() {
            if i < block.a || j < block.b {
                codes.push(Opcode {
                    equal: false,
                    a: (i, block.a),
                    b: (j, block.b),
                });
            }
            (i, j) = (block.a + block.size, block.b + block.size);
            if block.size > 0 {
                codes.push(Opcode {
                    equal: true,
                    a: (block.a, i),
                    b: (block.b, j),
                });
            }
        }
        codes
    }

    /// `get_grouped_opcodes`: the changes in groups, each with up to `n`
    /// items around it that did not change.
    fn grouped_opcodes(&self, n: usize) -> Vec<Vec<Opcode>> {
        let mut codes = self.opcodes();
        if let Some(first) = codes.first_mut().filter(|code| code.equal) {
            *first = first.last_items(n);
        }
        if let Some(last) = codes.last_mut().filter(|code| code.equal) {
            *last = last.first_items(n);
        }
        let mut groups = Vec::new();
        let mut group = Vec::new();
        for mut code in codes {
            if code.equal && code.a.1 - code.a.0 > 2 * n {
                group.push(code.first_items(n));
                groups.push(std::mem::take(&mut group));
                code = code.last_items(n);
            }
            group.push(code);
        }
        if group.iter().any(|code| !code.equal) {
            groups.push(group);
        }
        groups
    }

    fn ratio(&self) -> f64 {
        let matches = self.matching_blocks().iter().map(|block| block.size).sum();
        ratio_of(matches, self.a.len() + self.b.len())
    }
}

/// A stretch of `a` and the one of `b` that takes its place. Python's
/// 'replace', 'delete' and 'insert' are told apart by which one is empty.
#[derive(Clone, Copy, Debug)]
struct Opcode {
    equal: bool,
    a: (usize, usize),
    b: (usize, usize),
}

impl Opcode {
    fn first_items(self, n: usize) -> Opcode {
        Opcode {
            a: (self.a.0, self.a.1.min(self.a.0 + n)),
            b: (self.b.0, self.b.1.min(self.b.0 + n)),
            ..self
        }
    }

    fn last_items(self, n: usize) -> Opcode {
        Opcode {
            a: (self.a.0.max(self.a.1.saturating_sub(n)), self.a.1),
            b: (self.b.0.max(self.b.1.saturating_sub(n)), self.b.1),
            ..self
        }
    }
}

/// `_format_range_unified`: a range in the "ed" format.
fn format_range_unified((start, stop): (usize, usize)) -> String {
    match stop - start {
        1 => (start + 1).to_string(),
        // an empty range begins at the line just before it
        0 => format!("{start},0"),
        length => format!("{},{length}", start + 1),
    }
}

/// `list(difflib.unified_diff(a, b))[2:]`: without the "---" and "+++"
/// lines, which djLint does not show. A "@@" line ends in a newline.
pub fn unified_diff(a: &[&str], b: &[&str]) -> Vec<String> {
    let mut diff = Vec::new();
    for group in SequenceMatcher::new(a, b).grouped_opcodes(3) {
        let (first, last) = (group[0], group[group.len() - 1]);
        diff.push(format!(
            "@@ -{} +{} @@\n",
            format_range_unified((first.a.0, last.a.1)),
            format_range_unified((first.b.0, last.b.1))
        ));
        for code in group {
            let (old, new) = (&a[code.a.0..code.a.1], &b[code.b.0..code.b.1]);
            if code.equal {
                diff.extend(old.iter().map(|line| format!(" {line}")));
            } else {
                diff.extend(old.iter().map(|line| format!("-{line}")));
                diff.extend(new.iter().map(|line| format!("+{line}")));
            }
        }
    }
    diff
}

/// `_calculate_ratio`.
fn ratio_of(matches: usize, length: usize) -> f64 {
    if length == 0 {
        1.0
    } else {
        2.0 * matches as f64 / length as f64
    }
}

/// `SequenceMatcher.quick_ratio`: an upper bound of the ratio, from the
/// items both have in any order.
fn quick_ratio(a: &[char], b: &[char]) -> f64 {
    let mut available: HashMap<char, isize> = HashMap::new();
    for &c in b {
        *available.entry(c).or_default() += 1;
    }
    let mut matches = 0;
    for &c in a {
        let count = available.entry(c).or_default();
        if *count > 0 {
            matches += 1;
        }
        *count -= 1;
    }
    ratio_of(matches, a.len() + b.len())
}

/// `difflib.get_close_matches(word, possibilities, n, cutoff)`: the
/// possibilities most like `word`, best first.
pub fn get_close_matches<'a>(
    word: &str,
    possibilities: impl IntoIterator<Item = &'a str>,
    n: usize,
    cutoff: f64,
) -> Vec<&'a str> {
    let b: Vec<char> = word.chars().collect();
    let mut scored: Vec<(f64, &str)> = Vec::new();
    for x in possibilities {
        let a: Vec<char> = x.chars().collect();
        if quick_ratio(&a, &b) >= cutoff {
            let ratio = SequenceMatcher::new(&a, &b).ratio();
            if ratio >= cutoff {
                scored.push((ratio, x));
            }
        }
    }
    // heapq.nlargest on (score, word) tuples: ties go to the larger word.
    scored.sort_by(|l, r| {
        r.0.partial_cmp(&l.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| r.1.cmp(l.1))
    });
    scored.into_iter().take(n).map(|(_, x)| x).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(a: &str, b: &str) -> Vec<String> {
        let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
        unified_diff(&a, &b)
    }

    #[test]
    fn diffs_match_python() {
        assert_eq!(
            diff("one\ntwo\nthree\nfour", "zero\none\ntree\nfour"),
            [
                "@@ -1,4 +1,4 @@\n",
                "+zero",
                " one",
                "-two",
                "-three",
                "+tree",
                " four"
            ]
        );
        assert_eq!(diff("", "a"), ["@@ -0,0 +1 @@\n", "+a"]);
        assert_eq!(diff("a", ""), ["@@ -1 +0,0 @@\n", "-a"]);
        assert!(diff("a\nb", "a\nb").is_empty());
    }

    #[test]
    fn far_changes_come_in_groups() {
        assert_eq!(
            diff("x\n1\n2\n3\n4\n5\n6\n7\ny", "1\n2\n3\n4\n5\n6\n7\nz"),
            [
                "@@ -1,4 +1,3 @@\n",
                "-x",
                " 1",
                " 2",
                " 3",
                "@@ -6,4 +5,4 @@\n",
                " 5",
                " 6",
                " 7",
                "-y",
                "+z"
            ]
        );
    }

    /// In 200 lines or more, one that makes up over 1% of them starts no
    /// block, so the longer run of them does not win over the unique line.
    #[test]
    fn popular_lines_start_no_block() {
        let run = |length| vec!["</div>"; length].join("\n");
        let filler = |length: usize| {
            (0..length)
                .map(|i| format!("b{i}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let a = format!("{}\nunique", run(5));
        let long = format!("unique\n{}\n{}", run(5), filler(200));
        assert_eq!(
            diff(&a, &long)[..3],
            ["@@ -1,6 +1,206 @@\n", "-</div>", "-</div>"]
        );
        let short = format!("unique\n{}\n{}", run(5), filler(100));
        assert_eq!(
            diff(&a, &short)[..3],
            ["@@ -1,6 +1,106 @@\n", "+unique", " </div>"]
        );
    }

    #[test]
    fn close_matches_match_difflib() {
        let options = ["--profile", "--sarif", "--ignore", "--indent", "--lint"];
        assert_eq!(
            get_close_matches("--profil", options, 3, 0.6),
            ["--profile"]
        );
        assert_eq!(
            get_close_matches("--prof", options, 3, 0.6),
            ["--profile", "--sarif"]
        );
        assert_eq!(
            get_close_matches("--in", options, 3, 0.6),
            ["--lint", "--indent", "--ignore"]
        );
    }
}
