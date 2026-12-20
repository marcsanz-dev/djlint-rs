//! The output being built, line by line (`jsbeautifier/core/output.py`).
//!
//! Character counts are code point counts (Python's `len`) and are signed:
//! a line set to indent level -1 starts at minus one indent, as in Python,
//! and the wrapping arithmetic depends on it.

use super::chars::{py_len, repeat};
use super::options::Options;

#[derive(Clone)]
pub struct OutputLine {
    character_count: i64,
    indent_count: i64,
    alignment_count: i64,
    wrap_point_index: usize,
    wrap_point_character_count: i64,
    wrap_point_indent_count: i64,
    wrap_point_alignment_count: i64,
    items: Vec<String>,
}

impl OutputLine {
    fn new() -> OutputLine {
        OutputLine {
            character_count: 0,
            indent_count: -1,
            alignment_count: 0,
            wrap_point_index: 0,
            wrap_point_character_count: 0,
            wrap_point_indent_count: -1,
            wrap_point_alignment_count: 0,
            items: Vec::new(),
        }
    }

    fn clone_empty(&self, cache: &IndentStringCache) -> OutputLine {
        let mut line = OutputLine::new();
        line.set_indent(cache, self.indent_count, self.alignment_count);
        line
    }

    /// The item at `index`; negative counts from the end, as in Python.
    pub fn item(&self, index: isize) -> &str {
        let i = if index < 0 {
            self.items.len() as isize + index
        } else {
            index
        };
        &self.items[i as usize]
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn set_indent(&mut self, cache: &IndentStringCache, indent: i64, alignment: i64) {
        if self.is_empty() {
            self.indent_count = indent;
            self.alignment_count = alignment;
            self.character_count = cache.get_indent_size(indent, alignment);
        }
    }

    pub fn last(&self) -> Option<&str> {
        self.items.last().map(String::as_str)
    }

    pub fn push(&mut self, item: String) {
        match item.rfind('\n') {
            Some(index) => self.character_count = py_len(&item[index..]) as i64,
            None => self.character_count += py_len(&item) as i64,
        }
        self.items.push(item);
    }

    pub fn pop(&mut self) -> Option<String> {
        let item = self.items.pop()?;
        self.character_count -= py_len(&item) as i64;
        Some(item)
    }

    fn remove_indent(&mut self, indent_size: i64) {
        if self.indent_count > 0 {
            self.indent_count -= 1;
            self.character_count -= indent_size;
        }
    }

    fn remove_wrap_indent(&mut self) {
        if self.wrap_point_indent_count > 0 {
            self.wrap_point_indent_count -= 1;
        }
    }

    pub fn trim(&mut self) {
        while self.last() == Some(" ") {
            self.items.pop();
            self.character_count -= 1;
        }
    }

    fn to_string(&self, cache: &mut IndentStringCache, indent_empty_lines: bool) -> String {
        if self.is_empty() {
            if indent_empty_lines {
                cache.get_indent_string(self.indent_count, 0)
            } else {
                String::new()
            }
        } else {
            let mut result = cache.get_indent_string(self.indent_count, self.alignment_count);
            for item in &self.items {
                result.push_str(item);
            }
            result
        }
    }
}

/// The indent strings for each column, built as they are needed.
pub struct IndentStringCache {
    cache: Vec<String>,
    indent_size: i64,
    indent_string: String,
    base_string: String,
    base_string_length: i64,
}

impl IndentStringCache {
    fn new(options: &Options, base_string: &str) -> IndentStringCache {
        let indent_string = if options.indent_with_tabs {
            options.indent_char.clone()
        } else {
            repeat(&options.indent_char, options.indent_size)
        };
        // An empty base string continues the support of auto-detection of
        // the base indent.
        let base_string = if options.indent_level > 0 {
            repeat(&indent_string, options.indent_level)
        } else {
            base_string.to_string()
        };
        IndentStringCache {
            cache: vec![String::new()],
            indent_size: options.indent_size,
            base_string_length: py_len(&base_string) as i64,
            indent_string,
            base_string,
        }
    }

    pub fn get_indent_size(&self, indent: i64, column: i64) -> i64 {
        let mut result = self.base_string_length;
        if indent < 0 {
            result = 0;
        }
        result + indent * self.indent_size + column
    }

    pub fn get_indent_string(&mut self, indent_level: i64, column: i64) -> String {
        let mut result = self.base_string.clone();
        let mut indent_level = indent_level;
        if indent_level < 0 {
            indent_level = 0;
            result.clear();
        }
        let column = column + indent_level * self.indent_size;
        // Python indexes from the end for a negative column (only reachable
        // with a negative indent_size); anything out of range is empty here
        // where Python would fail.
        if column >= 0 {
            self.ensure_cache(column as usize);
            result.push_str(&self.cache[column as usize]);
        } else if let Some(s) = self.cache.len().checked_sub(column.unsigned_abs() as usize) {
            result.push_str(&self.cache[s]);
        }
        result
    }

    fn ensure_cache(&mut self, column: usize) {
        while column >= self.cache.len() {
            self.add_column();
        }
    }

    fn add_column(&mut self) {
        let mut column = self.cache.len() as i64;
        let mut result = String::new();
        if self.indent_size != 0 && column >= self.indent_size {
            let indent = column.div_euclid(self.indent_size);
            // Python's floor division, also for a negative indent_size.
            let indent = if self.indent_size < 0 && column % self.indent_size != 0 {
                (column as f64 / self.indent_size as f64).floor() as i64
            } else {
                indent
            };
            column -= indent * self.indent_size;
            result = repeat(&self.indent_string, indent);
        }
        if column != 0 {
            result.push_str(&repeat(" ", column));
        }
        self.cache.push(result);
    }
}

pub struct Output {
    indent_cache: IndentStringCache,
    pub raw: bool,
    end_with_newline: bool,
    indent_size: i64,
    wrap_line_length: i64,
    indent_empty_lines: bool,
    lines: Vec<OutputLine>,
    next_line: OutputLine,
    pub space_before_token: bool,
    pub non_breaking_space: bool,
    pub previous_token_wrapped: bool,
}

impl Output {
    pub fn new(options: &Options, base_indent_string: &str) -> Output {
        let mut output = Output {
            indent_cache: IndentStringCache::new(options, base_indent_string),
            raw: false,
            end_with_newline: options.end_with_newline,
            indent_size: options.indent_size,
            wrap_line_length: options.wrap_line_length,
            indent_empty_lines: options.indent_empty_lines,
            lines: Vec::new(),
            next_line: OutputLine::new(),
            space_before_token: false,
            non_breaking_space: false,
            previous_token_wrapped: false,
        };
        output.add_outputline();
        output
    }

    fn add_outputline(&mut self) {
        let line = self.next_line.clone_empty(&self.indent_cache);
        self.lines.push(line);
    }

    /// The line being written (always the last one).
    pub fn current_line(&self) -> &OutputLine {
        self.lines.last().expect("there is always a line")
    }

    pub fn current_line_mut(&mut self) -> &mut OutputLine {
        self.lines.last_mut().expect("there is always a line")
    }

    /// The line before the current one, if any.
    pub fn previous_line(&self) -> Option<&OutputLine> {
        let n = self.lines.len();
        (n > 1).then(|| &self.lines[n - 2])
    }

    pub fn previous_line_mut(&mut self) -> Option<&mut OutputLine> {
        let n = self.lines.len();
        (n > 1).then(|| &mut self.lines[n - 2])
    }

    pub fn get_line_number(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.current_line().is_empty()
    }

    pub fn add_new_line(&mut self, force_newline: bool) -> bool {
        // Never newline at the start of file; otherwise, newline only if we
        // didn't just add one or we're forced.
        if self.is_empty() || (!force_newline && self.just_added_newline()) {
            return false;
        }
        // With raw output, print no additional newlines, but still report
        // one as added.
        if !self.raw {
            self.add_outputline();
        }
        true
    }

    pub fn get_code(&mut self, eol: &str) -> String {
        self.trim(true);

        // Handle the edge case where the last token has text that ends with
        // newline(s).
        if let Some(mut last_item) = self.current_line_mut().pop()
            && !last_item.is_empty()
        {
            if last_item.ends_with('\n') {
                let trimmed = last_item.trim_end_matches('\n').len();
                last_item.truncate(trimmed);
            }
            self.current_line_mut().push(last_item);
        }

        if self.end_with_newline {
            self.add_outputline();
        }

        let mut sweet_code = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                sweet_code.push('\n');
            }
            sweet_code.push_str(&line.to_string(&mut self.indent_cache, self.indent_empty_lines));
        }
        if eol != "\n" {
            sweet_code = sweet_code.replace('\n', eol);
        }
        sweet_code
    }

    pub fn set_wrap_point(&mut self) {
        if self.wrap_line_length != 0 {
            let indent = self.next_line.indent_count;
            let alignment = self.next_line.alignment_count;
            let line = self.lines.last_mut().expect("there is always a line");
            line.wrap_point_index = line.items.len();
            line.wrap_point_character_count = line.character_count;
            line.wrap_point_indent_count = indent;
            line.wrap_point_alignment_count = alignment;
        }
    }

    /// Moves what follows the wrap point of the current line to a new line
    /// if the line is too long (`OutputLine._allow_wrap`).
    fn allow_wrap(&mut self) -> bool {
        let line = self.current_line();
        let should_wrap = line.wrap_point_index != 0
            && line.character_count > self.wrap_line_length
            && line.wrap_point_character_count > self.next_line.character_count;
        if !should_wrap {
            return false;
        }
        let before = self.lines.len();
        self.add_new_line(false);
        if self.lines.len() == before {
            return true;
        }
        let n = self.lines.len();
        let (head, tail) = self.lines.split_at_mut(n - 1);
        let line = &mut head[n - 2];
        let next = &mut tail[0];
        next.set_indent(
            &self.indent_cache,
            line.wrap_point_indent_count,
            line.wrap_point_alignment_count,
        );
        next.items = line.items.split_off(line.wrap_point_index);
        next.character_count += line.character_count - line.wrap_point_character_count;
        line.character_count = line.wrap_point_character_count;
        if next.items.first().map(String::as_str) == Some(" ") {
            next.items.remove(0);
            next.character_count -= 1;
        }
        true
    }

    pub fn set_indent(&mut self, indent: i64, alignment: i64) -> bool {
        // The next line stores the alignment values.
        self.next_line
            .set_indent(&self.indent_cache, indent, alignment);

        // Never indent the first output line of the file.
        if self.lines.len() > 1 {
            let line = self.lines.last_mut().expect("there is always a line");
            line.set_indent(&self.indent_cache, indent, alignment);
            return true;
        }
        let line = self.lines.last_mut().expect("there is always a line");
        line.set_indent(&self.indent_cache, 0, 0);
        false
    }

    /// Sets the indent of the current line directly (`current_line.set_indent`).
    pub fn set_current_line_indent(&mut self, indent: i64, alignment: i64) {
        let line = self.lines.last_mut().expect("there is always a line");
        line.set_indent(&self.indent_cache, indent, alignment);
    }

    pub fn add_raw_token(&mut self, newlines: usize, whitespace_before: &str, text: &str) {
        for _ in 0..newlines {
            self.add_outputline();
        }
        self.set_current_line_indent(-1, 0);
        let line = self.current_line_mut();
        line.push(whitespace_before.to_string());
        line.push(text.to_string());
        self.space_before_token = false;
        self.non_breaking_space = false;
        self.previous_token_wrapped = false;
    }

    pub fn add_token(&mut self, printable_token: &str) {
        self.add_space_before_token();
        self.current_line_mut().push(printable_token.to_string());
        self.space_before_token = false;
        self.non_breaking_space = false;
        self.previous_token_wrapped = self.allow_wrap();
    }

    fn add_space_before_token(&mut self) {
        if self.space_before_token && !self.just_added_newline() {
            if !self.non_breaking_space {
                self.set_wrap_point();
            }
            self.current_line_mut().push(" ".to_string());
        }
        self.space_before_token = false;
    }

    pub fn remove_indent(&mut self, index: usize) {
        let indent_size = self.indent_size;
        for line in self.lines.iter_mut().skip(index) {
            line.remove_indent(indent_size);
        }
        self.current_line_mut().remove_wrap_indent();
    }

    pub fn trim(&mut self, eat_newlines: bool) {
        self.current_line_mut().trim();
        while eat_newlines && self.lines.len() > 1 && self.current_line().is_empty() {
            self.lines.pop();
            self.current_line_mut().trim();
        }
    }

    pub fn just_added_newline(&self) -> bool {
        self.current_line().is_empty()
    }

    pub fn just_added_blankline(&self) -> bool {
        self.is_empty()
            || (self.current_line().is_empty()
                && self.previous_line().is_some_and(OutputLine::is_empty))
    }

    pub fn ensure_empty_line_above(&mut self, starts_with: &str, ends_with: &str) {
        let mut index = self.lines.len() as isize - 2;
        while index >= 0 {
            let line = &self.lines[index as usize];
            if line.is_empty() {
                break;
            } else if !line.item(0).starts_with(starts_with) && line.item(-1) != ends_with {
                self.lines.insert(index as usize + 1, OutputLine::new());
                break;
            }
            index -= 1;
        }
    }
}
