//! The unpackers jsbeautifier runs on every source before beautifying it
//! (`jsbeautifier/unpackers/`): url-encoded bookmarklets, the
//! JavascriptObfuscator.com and MyObfuscate.com obfuscators, and Dean
//! Edwards' p.a.c.k.e.r. The eval-based unpacker is disabled in the
//! Python package (it would run the code) and is not ported.
//!
//! Every detector looks at the source as it was given, then each detected
//! unpacker runs in turn, in the Python package's order. A failure of an
//! unpacker leaves the source as it was. Where the Python package fails
//! with an unexpected exception instead (a corrupt payload), the source is
//! also left as it was.

use std::sync::LazyLock;

use crate::beautify::core::chars::digit_value;
use crate::re::{Re, flags};

/// The unpacked source, or the source itself if nothing applies.
pub fn run(source: &str) -> String {
    let url_encoded = urlencode::detect(source);
    let obfuscated = javascriptobfuscator::detect(source);
    let my_obfuscated = myobfuscate::detect(source);
    let packed = packer::detect(source);

    let mut out = source.to_string();
    if url_encoded {
        out = urlencode::unpack(&out);
    }
    if obfuscated {
        out = javascriptobfuscator::unpack(&out);
    }
    if my_obfuscated {
        match myobfuscate::unpack(&out) {
            Some(unpacked) => out = unpacked,
            None => return source.to_string(),
        }
    }
    if let Some(context) = packed {
        match packer::unpack(&out, &context) {
            Some(unpacked) => out = unpacked,
            None => return source.to_string(),
        }
    }
    out
}

fn regex(pattern: &str, py_flags: u32) -> Re {
    Re::new(pattern, py_flags).expect("an unpacker pattern compiles")
}

/// The text after the first `n` code points of `s` (`s[n:]`).
fn skip_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

/// Python's `urllib.parse.unquote`: `%XX` escapes decoded as UTF-8 bytes
/// (invalid sequences become U+FFFD), within each run of ASCII text.
fn unquote(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        let ascii_len = rest.find(|c: char| !c.is_ascii()).unwrap_or(rest.len());
        let (ascii, tail) = rest.split_at(ascii_len);
        out.push_str(&unquote_ascii(ascii));
        let other_len = tail.find(|c: char| c.is_ascii()).unwrap_or(tail.len());
        out.push_str(&tail[..other_len]);
        rest = &tail[other_len..];
    }
    out
}

/// Decodes the `%XX` escapes of an ASCII string as UTF-8.
fn unquote_ascii(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
        {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).expect("ASCII");
            decoded.push(u8::from_str_radix(hex, 16).expect("hex digits"));
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Bookmarklet / escaped script unpacker.
mod urlencode {
    /// A script with no space but with `%20`, or more than three `%`.
    pub fn detect(code: &str) -> bool {
        !code.contains(' ') && (code.contains("%20") || code.matches('%').count() > 3)
    }

    /// Python's `unquote_plus`.
    pub fn unpack(code: &str) -> String {
        if detect(code) {
            super::unquote(&code.replace('+', " "))
        } else {
            code.to_string()
        }
    }
}

/// Deobfuscator for scripts messed up with JavascriptObfuscator.com.
mod javascriptobfuscator {
    use super::*;

    static DICTIONARY: LazyLock<Re> =
        LazyLock::new(|| regex(r"var (_0x[a-f\d]+) ?\= ?\[(.*?)\];", 0));

    /// `^var _0x[a-f0-9]+ ?\= ?\[`
    pub fn detect(code: &str) -> bool {
        let Some(rest) = code.strip_prefix("var _0x") else {
            return false;
        };
        let hex = rest
            .bytes()
            .take_while(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9'))
            .count();
        if hex == 0 {
            return false;
        }
        let rest = &rest[hex..];
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        let Some(rest) = rest.strip_prefix('=') else {
            return false;
        };
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        rest.starts_with('[')
    }

    /// Splits `code` at `"` symbols, only where they are not escaped,
    /// keeping each string with its quotes.
    fn smartsplit(code: &str) -> Vec<String> {
        let chars: Vec<char> = code.chars().collect();
        let mut strings = Vec::new();
        let mut pos = 0;
        while pos < chars.len() {
            if chars[pos] == '"' {
                let mut word = String::new();
                pos += 1;
                while pos < chars.len() {
                    if chars[pos] == '"' {
                        break;
                    }
                    if chars[pos] == '\\' {
                        word.push('\\');
                        pos += 1;
                    }
                    if let Some(&c) = chars.get(pos) {
                        word.push(c);
                    }
                    pos += 1;
                }
                strings.push(format!("\"{word}\""));
            }
            pos += 1;
        }
        strings
    }

    pub fn unpack(code: &str) -> String {
        if !detect(code) {
            return code.to_string();
        }
        let Some(caps) = DICTIONARY.captures_at(code, 0) else {
            return code.to_string();
        };
        let variable = caps.text(code, 1).unwrap_or_default();
        let dictionary = smartsplit(caps.text(code, 2).unwrap_or_default());
        let whole = caps.text(code, 0).unwrap_or_default().chars().count();
        let mut code = skip_chars(code, whole).to_string();
        for (key, value) in dictionary.iter().enumerate() {
            code = code.replace(&format!("{variable}[{key}]"), value);
        }
        code
    }
}

/// Deobfuscator for scripts messed up with MyObfuscate.com.
mod myobfuscate {
    use super::*;

    const CAVEAT: &str = "//\n// Unpacker warning: be careful when using myobfuscate.com for your projects:\n// scripts obfuscated by the free online version call back home.\n//\n\n";

    /// The obfuscator's character table, as written in its output (the
    /// `\x` escapes are literal text).
    const SIGNATURE: &str = concat!(
        r#"["\x41\x42\x43\x44\x45\x46\x47\x48\x49\x4A\x4B\x4C\x4D\x4E\x4F"#,
        r"\x50\x51\x52\x53\x54\x55\x56\x57\x58\x59\x5A\x61\x62\x63\x64\x65",
        r"\x66\x67\x68\x69\x6A\x6B\x6C\x6D\x6E\x6F\x70\x71\x72\x73\x74\x75",
        r"\x76\x77\x78\x79\x7A\x30\x31\x32\x33\x34\x35\x36\x37\x38\x39\x2B",
        r#"\x2F\x3D","","\x63\x68\x61\x72\x41\x74","\x69\x6E\x64\x65\x78"#,
        r#"\x4F\x66","\x66\x72\x6F\x6D\x43\x68\x61\x72\x43\x6F\x64\x65","#,
        r#"\x6C\x65\x6E\x67\x74\x68"]"#,
    );

    static EVAL: LazyLock<Re> = LazyLock::new(|| regex(r"eval\(\w+\(\w+\((\w+)\)\)\);", 0));
    static ESCAPE: LazyLock<Re> =
        LazyLock::new(|| regex(r"^var _escape\='<script>(.*)<\/script>'", flags::S));

    pub fn detect(source: &str) -> bool {
        source.contains(SIGNATURE)
    }

    /// The unpacked source, or None where Python fails.
    pub fn unpack(source: &str) -> Option<String> {
        if !detect(source) {
            return Some(source.to_string());
        }
        let payload = super::unquote(&filter(source)?);
        let polished = match ESCAPE.captures_at(&payload, 0) {
            Some(caps) => caps.text(&payload, 1).unwrap_or_default().to_string(),
            None => source.to_string(),
        };
        Some(format!("{CAVEAT}{polished}"))
    }

    /// Extracts and decodes the payload (the original file).
    fn filter(source: &str) -> Option<String> {
        let caps = EVAL.captures_at(source, 0)?;
        let varname = caps.text(source, 1)?;
        let reverse_re = regex(&format!(r"var +{varname} *\= *'(.*)';"), 0);
        let caps = reverse_re.captures_at(source, 0)?;
        let reverse: String = caps.text(source, 1)?.chars().rev().collect();
        let bytes = base64_decode(&reverse)?;
        String::from_utf8(bytes).ok()
    }

    /// Python's lenient `base64.b64decode`: characters outside the
    /// alphabet are skipped; bad padding is an error.
    fn base64_decode(s: &str) -> Option<Vec<u8>> {
        let value = |c: u8| match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        };
        let mut out = Vec::new();
        let mut quad: Vec<u8> = Vec::with_capacity(4);
        let mut padding = 0;
        for c in s.bytes() {
            if c == b'=' {
                if quad.len() >= 2 {
                    padding += 1;
                    if quad.len() + padding == 4 {
                        break;
                    }
                }
                continue;
            }
            let Some(v) = value(c) else { continue };
            if padding > 0 {
                return None;
            }
            quad.push(v);
            if quad.len() == 4 {
                out.push(quad[0] << 2 | quad[1] >> 4);
                out.push(quad[1] << 4 | quad[2] >> 2);
                out.push(quad[2] << 6 | quad[3]);
                quad.clear();
            }
        }
        match (quad.len(), padding) {
            (0, 0) => {}
            (2, 2) => out.push(quad[0] << 2 | quad[1] >> 4),
            (3, 1) => {
                out.push(quad[0] << 2 | quad[1] >> 4);
                out.push(quad[1] << 4 | quad[2] >> 2);
            }
            _ => return None,
        }
        Some(out)
    }
}

/// Unpacker for Dean Edwards' p.a.c.k.e.r.
mod packer {
    use super::*;

    static DETECT: LazyLock<Re> = LazyLock::new(|| {
        regex(
            r"eval[ ]*\([ ]*function[ ]*\([ ]*p[ ]*,[ ]*a[ ]*,[ ]*c[ ]*,[ ]*k[ ]*,[ ]*e[ ]*,[ ]*",
            0,
        )
    });
    static JUICERS: LazyLock<[Re; 2]> = LazyLock::new(|| {
        [
            regex(
                r"}\('(.*)', *(\d+|\[\]), *(\d+), *'(.*)'\.split\('\|'\), *(\d+), *(.*)\)\)",
                flags::S,
            ),
            regex(
                r"}\('(.*)', *(\d+|\[\]), *(\d+), *'(.*)'\.split\('\|'\)",
                flags::S,
            ),
        ]
    });
    static STRINGS: LazyLock<Re> =
        LazyLock::new(|| regex(r#"var *(_\w+)\=\["(.*?)"\];"#, flags::S));

    const ALPHABET_62: &str = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const ALPHABET_95: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";

    /// The code before and after the packed call (the module globals
    /// `beginstr` and `endstr` that `detect` sets).
    pub struct Context {
        begin: String,
        end: String,
    }

    pub fn detect(source: &str) -> Option<Context> {
        let found = DETECT.find_at(source, 0)?;
        let begin = source[..found.start].to_string();
        let source_end = &source[found.start..];
        let end = match source_end.split_once("')))") {
            Some((_, after)) => after.to_string(),
            None => source_end
                .split_once("}))")
                .map(|(_, after)| after.to_string())
                .unwrap_or_default(),
        };
        Some(Context { begin, end })
    }

    /// Python's `int()` of a string of `\d` digits.
    fn decimal(s: &str) -> Option<usize> {
        s.chars().try_fold(0usize, |acc, c| {
            acc.checked_mul(10)?.checked_add(digit_value(c)? as usize)
        })
    }

    /// Python's `int(word, base)` for a word of ASCII letters, digits and
    /// underscores (2 <= base <= 36).
    fn int_base(word: &str, base: u32) -> Option<usize> {
        let lower = word.to_ascii_lowercase();
        let prefix = match base {
            16 => "0x",
            8 => "0o",
            2 => "0b",
            _ => "",
        };
        let (digits, prefixed) = match lower.strip_prefix(prefix) {
            Some(rest) if !prefix.is_empty() => (rest, true),
            _ => (lower.as_str(), false),
        };
        let mut value: usize = 0;
        let mut seen = false;
        let mut last_underscore = false;
        for c in digits.chars() {
            if c == '_' {
                if (!seen && !prefixed) || last_underscore {
                    return None;
                }
                last_underscore = true;
                continue;
            }
            let d = c.to_digit(base)?;
            value = value.checked_mul(base as usize)?.checked_add(d as usize)?;
            seen = true;
            last_underscore = false;
        }
        (seen && !last_underscore).then_some(value)
    }

    /// Converts a word of the packed payload to its symbol table index.
    fn unbase(word: &str, radix: usize) -> Option<usize> {
        if (2..=36).contains(&radix) {
            return int_base(word, radix as u32);
        }
        let alphabet = match radix {
            37..=61 => &ALPHABET_62[..radix],
            62 => ALPHABET_62,
            95 => ALPHABET_95,
            _ => return None,
        };
        let mut ret: usize = 0;
        for (index, cipher) in word.chars().rev().enumerate() {
            let digit = alphabet.find(cipher)?;
            let power = radix.checked_pow(index as u32)?;
            ret = ret.checked_add(power.checked_mul(digit)?)?;
        }
        Some(ret)
    }

    /// The unpacked source, or None where Python fails.
    pub fn unpack(source: &str, context: &Context) -> Option<String> {
        let (payload, symtab, radix, count) = filter_args(source)?;
        if count != symtab.len() {
            return None;
        }
        if !matches!(radix, 2..=62 | 95) {
            return None;
        }

        let payload = payload.replace("\\\\", "\\").replace("\\'", "'");
        // `re.sub(r"\b\w+\b", lookup, payload, flags=re.ASCII)`
        let mut unpacked = String::with_capacity(payload.len());
        let mut rest = payload.as_str();
        while !rest.is_empty() {
            let word_len = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if word_len > 0 {
                let word = &rest[..word_len];
                let symbol = symtab.get(unbase(word, radix)?)?;
                unpacked.push_str(if symbol.is_empty() { word } else { symbol });
                rest = &rest[word_len..];
            } else {
                let other = rest
                    .char_indices()
                    .find(|&(_, c)| c.is_ascii_alphanumeric() || c == '_')
                    .map_or(rest.len(), |(i, _)| i);
                unpacked.push_str(&rest[..other]);
                rest = &rest[other..];
            }
        }
        Some(replace_strings(&unpacked, context))
    }

    /// The four arguments of the packed call: payload, symbol table,
    /// radix and symbol count.
    fn filter_args(source: &str) -> Option<(String, Vec<String>, usize, usize)> {
        for juicer in JUICERS.iter() {
            if let Some(caps) = juicer.captures_at(source, 0) {
                let group = |i: usize| caps.text(source, i).unwrap_or_default();
                let radix = if group(2) == "[]" {
                    62
                } else {
                    decimal(group(2))?
                };
                let count = decimal(group(3))?;
                let symtab = group(4).split('|').map(str::to_string).collect();
                return Some((group(1).to_string(), symtab, radix, count));
            }
        }
        None
    }

    /// Strips the string lookup table (list) and replaces its values in
    /// the source.
    fn replace_strings(source: &str, context: &Context) -> String {
        let Some(caps) = STRINGS.captures_at(source, 0) else {
            return format!("{}{}{}", context.begin, source, context.end);
        };
        let varname = caps.text(source, 1).unwrap_or_default();
        let strings = caps.text(source, 2).unwrap_or_default();
        let startpoint = caps.text(source, 0).unwrap_or_default().chars().count();
        let mut out = source.to_string();
        for (index, value) in strings.split("\",\"").enumerate() {
            out = out.replace(&format!("{varname}[{index}]"), &format!("\"{value}\""));
        }
        skip_chars(&out, startpoint).to_string()
    }
}
