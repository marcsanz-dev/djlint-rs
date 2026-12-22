//! The base protocol: messages with a `Content-Length` header, and JSON.

use std::fs::File;
use std::io::{BufRead, Read, Write};

use crate::python::{PyDict, PyValue, float_repr, json_string, parse_int};

pub const PARSE_ERROR: i64 = -32700;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_REQUEST: i64 = -32600;
pub const SERVER_NOT_INITIALIZED: i64 = -32002;
pub const REQUEST_FAILED: i64 = -32803;
pub const REQUEST_CANCELLED: i64 = -32800;

/// Above this, a length is a mistake rather than a message to wait for.
const MAX_LENGTH: i64 = 1 << 30;

/// Build a JSON object.
pub fn object<const N: usize>(entries: [(&str, PyValue); N]) -> PyValue {
    PyValue::Dict(PyDict(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    ))
}

pub fn text(value: impl Into<String>) -> PyValue {
    PyValue::Str(value.into())
}

/// The body of the next message, `None` once the client is gone, and an
/// empty one for a header that cannot be read.
pub fn read_message(reader: &mut impl BufRead) -> Option<Vec<u8>> {
    let mut length = None;
    loop {
        let mut line = Vec::new();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_ascii();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.trim_ascii();
        if name.trim_ascii().eq_ignore_ascii_case("content-length") {
            // one too long for a number is still a length, out of range
            let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
            length = parse_int(value).or(digits.then_some(i64::MAX)).or(length);
        }
    }
    let length = match length {
        Some(length @ 0..=MAX_LENGTH) => length as u64,
        _ => return Some(Vec::new()),
    };
    let mut body = Vec::new();
    reader.take(length).read_to_end(&mut body).ok()?;
    (body.len() as u64 == length).then_some(body)
}

/// The output of the process, without the buffer of `std::io::stdout()`. That
/// one sends what comes before the last newline on its own, so a client that
/// ends the server at the wrong moment would read a header and no body.
pub fn output() -> std::io::Result<File> {
    #[cfg(unix)]
    let output = std::os::fd::AsFd::as_fd(&std::io::stdout()).try_clone_to_owned();
    #[cfg(windows)]
    let output = std::os::windows::io::AsHandle::as_handle(&std::io::stdout()).try_clone_to_owned();
    output.map(File::from)
}

/// Write a message in one piece, with `"jsonrpc": "2.0"` added.
pub fn write_message(writer: &mut impl Write, message: PyValue) -> std::io::Result<()> {
    let PyValue::Dict(mut message) = message else {
        unreachable!("a message is an object");
    };
    message.insert("jsonrpc".to_string(), text("2.0"));
    let mut body = String::new();
    dump(&PyValue::Dict(message), &mut body);
    let message = format!("Content-Length: {}\r\n\r\n{body}", body.len());
    writer.write_all(message.as_bytes())?;
    writer.flush()
}

/// `json.dumps(value, separators=(",", ":"))`.
fn dump(value: &PyValue, out: &mut String) {
    match value {
        PyValue::None => out.push_str("null"),
        PyValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        PyValue::Int(n) => out.push_str(&n.to_string()),
        PyValue::Float(n) => out.push_str(&float_repr(*n)),
        PyValue::Str(s) | PyValue::Datetime(s) => out.push_str(&json_string(s)),
        PyValue::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                dump(item, out);
            }
            out.push(']');
        }
        PyValue::Dict(entries) => {
            out.push('{');
            for (i, (key, value)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&json_string(key));
                out.push(':');
                dump(value, out);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &[u8]) -> Option<Vec<u8>> {
        read_message(&mut &input[..])
    }

    #[test]
    fn reads_a_body_by_its_length() {
        let body = Some(b"{}".to_vec());
        assert_eq!(read(b"Content-Length: 2\r\n\r\n{}rest"), body);
        assert_eq!(read(b"X: 1\r\ncontent-length:2\r\n\r\n{}"), body);
        assert_eq!(read(b"Content-Length: 3\r\n\r\n{}"), None);
        assert_eq!(read(b""), None);
    }

    #[test]
    fn a_length_it_cannot_read_is_an_empty_body() {
        for length in ["x", "-1", "1099511627776", "99999999999999999999999"] {
            let input = format!("Content-Length: {length}\r\n\r\n");
            assert_eq!(read(input.as_bytes()), Some(Vec::new()), "{length}");
        }
    }

    #[test]
    fn writes_a_message_in_one_piece() {
        struct Pieces(usize);
        impl Write for Pieces {
            fn write(&mut self, piece: &[u8]) -> std::io::Result<usize> {
                self.0 += 1;
                Ok(piece.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Pieces(0);
        write_message(&mut out, object([("id", PyValue::Int(1))])).unwrap();
        assert_eq!(out.0, 1);
    }

    #[test]
    fn writes_ascii_json() {
        let mut out = Vec::new();
        let message = object([("id", PyValue::Int(1)), ("result", text("é\n"))]);
        write_message(&mut out, message).unwrap();
        let body = r#"{"id":1,"result":"\u00e9\n","jsonrpc":"2.0"}"#;
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("Content-Length: {}\r\n\r\n{body}", body.len())
        );
    }
}
