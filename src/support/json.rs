//! JSON as the PHP twin writes and reads it.
//!
//! Writing is PHP's `json_encode` with `JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE |
//! JSON_PRESERVE_ZERO_FRACTION`: members in insertion order, `/` and non-ASCII as is, U+2028 and
//! U+2029 escaped, control characters as `\u00xx`, and doubles in PHP's shortest round-trip form
//! (`1.0`, `100.0`, `1.5e+300`). Reading is `json_decode($body, true, 64, JSON_BIGINT_AS_STRING)`:
//! an object or array at the top, at most 63 levels deep, integers outside `i64` kept as strings.

use std::fmt::Write as _;

use serde_json::Value;

/// The deepest nesting PHP's `json_decode(…, 64)` accepts.
const MAX_NESTING: usize = 63;

/// Encodes `value` as PHP's `json_encode` does (see the module docs).
pub(crate) fn encode(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                let _ = write!(out, "{integer}");
            } else if let Some(integer) = number.as_u64() {
                let _ = write!(out, "{integer}");
            } else {
                out.push_str(&double(number.as_f64().unwrap_or(0.0)));
            }
        }
        Value::String(text) => string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (index, (name, item)) in members.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                string(name, out);
                out.push(':');
                write(item, out);
            }
            out.push('}');
        }
    }
}

fn string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// Encodes `value` as Symfony's `JsonResponse` does (PHP's `json_encode` with `JSON_HEX_TAG |
/// JSON_HEX_APOS | JSON_HEX_AMP | JSON_HEX_QUOT`): `/` escaped, non-ASCII as `\uXXXX`, and
/// `<`, `>`, `'`, `&`, `"` as their hex escapes.
pub(crate) fn encode_response(value: &Value) -> String {
    let mut out = String::new();
    write_response(value, &mut out);
    out
}

fn write_response(value: &Value, out: &mut String) {
    match value {
        Value::String(text) => response_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_response(item, out);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (index, (name, item)) in members.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                response_string(name, out);
                out.push(':');
                write_response(item, out);
            }
            out.push('}');
        }
        other => write(other, out),
    }
}

fn response_string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\u0022"),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '<' => out.push_str("\\u003C"),
            '>' => out.push_str("\\u003E"),
            '&' => out.push_str("\\u0026"),
            '\'' => out.push_str("\\u0027"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            plain if plain.is_ascii() && u32::from(plain) >= 0x20 => out.push(plain),
            other => {
                let mut units = [0_u16; 2];
                for unit in other.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

/// A double as PHP writes it with `serialize_precision = -1` and `JSON_PRESERVE_ZERO_FRACTION`.
pub(crate) fn double(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let negative = value.is_sign_negative();
    let magnitude = value.abs();
    // Rust's `{:e}` is the shortest round-trip form: `d.ddddde±x`.
    let scientific = format!("{magnitude:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((scientific.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = if magnitude == 0.0 { "0".to_owned() } else { digits };
    // PHP's `decpt`: the value is 0.d1d2… × 10^decpt.
    let decpt = if magnitude == 0.0 { 1 } else { exponent + 1 };
    let mut text = String::new();
    if negative {
        text.push('-');
    }
    if !(-3..=17).contains(&decpt) {
        let mut chars = digits.chars();
        text.push(chars.next().unwrap_or('0'));
        text.push('.');
        let rest: String = chars.collect();
        text.push_str(if rest.is_empty() { "0" } else { &rest });
        let power = decpt - 1;
        let _ = write!(text, "e{}{}", if power < 0 { '-' } else { '+' }, power.abs());
        return text;
    }
    let length = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    if decpt <= 0 {
        text.push_str("0.");
        for _ in 0..(-decpt) {
            text.push('0');
        }
        text.push_str(&digits);
    } else if decpt >= length {
        text.push_str(&digits);
        for _ in 0..(decpt - length) {
            text.push('0');
        }
        text.push_str(".0");
    } else {
        let split = usize::try_from(decpt).unwrap_or(0);
        text.push_str(&digits[..split]);
        text.push('.');
        text.push_str(&digits[split..]);
    }
    text
}

/// Decodes a request body as PHP's pipeline does: `None` unless it is a JSON object or array.
pub(crate) fn decode(body: &[u8]) -> Option<Value> {
    decode_within(body, MAX_NESTING)
}

/// Decodes a stored payload (PHP's `json_decode(…, true, 512, JSON_BIGINT_AS_STRING)`).
pub(crate) fn decode_stored(body: &[u8]) -> Option<Value> {
    decode_within(body, 511)
}

fn decode_within(body: &[u8], max_nesting: usize) -> Option<Value> {
    let text = std::str::from_utf8(body).ok()?;
    if nesting(text) > max_nesting {
        return None;
    }
    let quoted = quote_big_integers(text);
    let value: Value = serde_json::from_str(&quoted).ok()?;
    matches!(value, Value::Object(_) | Value::Array(_)).then_some(value)
}

/// The deepest `[`/`{` nesting outside strings.
fn nesting(text: &str) -> usize {
    let (mut depth, mut deepest, mut in_string, mut escaped) = (0_usize, 0_usize, false, false);
    for byte in text.bytes() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// Quotes every integer literal outside `i64` (outside strings), as `JSON_BIGINT_AS_STRING`
/// keeps them; everything else stays as written.
fn quote_big_integers(text: &str) -> std::borrow::Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut out: Option<String> = None;
    let mut copied = 0;
    let (mut index, mut in_string, mut escaped) = (0, false, false);
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            index += 1;
            continue;
        }
        if byte == b'"' {
            in_string = true;
            index += 1;
            continue;
        }
        if byte == b'-' || byte.is_ascii_digit() {
            let start = index;
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
            let fractional = index < bytes.len() && matches!(bytes[index], b'.' | b'e' | b'E');
            while index < bytes.len() && matches!(bytes[index], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                index += 1;
            }
            let literal = &text[start..index];
            // Only a well-formed JSON integer (`-?(0|[1-9][0-9]*)`, nothing glued on) is quoted;
            // anything else (`1-2`, `0123`, `--1`) is left for the parser to refuse, as PHP does.
            let digits = literal.strip_prefix('-').unwrap_or(literal);
            let integer = !digits.is_empty()
                && digits.bytes().all(|byte| byte.is_ascii_digit())
                && (digits.len() == 1 || !digits.starts_with('0'));
            if !fractional && integer && literal.parse::<i64>().is_err() {
                let buffer = out.get_or_insert_with(|| String::with_capacity(text.len() + 8));
                buffer.push_str(&text[copied..start]);
                buffer.push('"');
                buffer.push_str(literal);
                buffer.push('"');
                copied = index;
            }
            continue;
        }
        index += 1;
    }
    match out {
        Some(mut buffer) => {
            buffer.push_str(&text[copied..]);
            std::borrow::Cow::Owned(buffer)
        }
        None => std::borrow::Cow::Borrowed(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_numbers_are_refused_not_quoted() {
        for body in [
            "[1-2]",
            "[1+1]",
            "[--12]",
            "[0123]",
            "[012345678901234567890]",
            "[1-99999999999999999999]",
        ] {
            assert!(decode(body.as_bytes()).is_none(), "{body}");
        }
        assert_eq!(
            decode(b"[99999999999999999999,-99999999999999999999,0,-1]"),
            Some(serde_json::json!([
                "99999999999999999999",
                "-99999999999999999999",
                0,
                -1
            ]))
        );
    }

    #[test]
    fn doubles_follow_php() {
        for (value, expected) in [
            (1.0, "1.0"),
            (100.0, "100.0"),
            (0.1, "0.1"),
            (-0.0, "-0.0"),
            (1.5e300, "1.5e+300"),
            (12.5, "12.5"),
            (0.0001, "0.0001"),
            (0.00001, "1.0e-5"),
            (1e16, "10000000000000000.0"),
            (1e17, "1.0e+17"),
            (1e18, "1.0e+18"),
            (123_456.789, "123456.789"),
        ] {
            assert_eq!(double(value), expected, "{value}");
        }
    }

    #[test]
    fn responses_escape_as_symfony_does() {
        let value = serde_json::json!({"title": "Príliš <veľa> & 'x' \"/\"", "n": 1});
        assert_eq!(
            encode_response(&value),
            r#"{"title":"Pr\u00edli\u0161 \u003Cve\u013ea\u003E \u0026 \u0027x\u0027 \u0022\/\u0022","n":1}"#
        );
    }

    #[test]
    fn big_integers_are_quoted_outside_strings() {
        assert_eq!(
            quote_big_integers(r#"{"a":"99999999999999999999","b":99999999999999999999}"#),
            r#"{"a":"99999999999999999999","b":"99999999999999999999"}"#
        );
        assert_eq!(quote_big_integers("[1,-2,3.5e10]"), "[1,-2,3.5e10]");
    }
}
