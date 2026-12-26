//! SQLite's values as text, without losing anything.
//!
//! In SQLite, every single value has a type of its own, whatever its column says. `5`, `5.0`, `'5'` and `x'35'` are four different values. A
//! value is written as people expect it, if reading that text gives the same value back. All others say what they are: `\t5` is the text 5
//! in a column of numbers, `\x35` are bytes, `\i5` a whole number and `\r5.0` another number in a column of text.
use crate::lines;
use rusqlite::types::{Value, ValueRef};

/// What a column does with a value that is put into it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Affinity {
    Text,
    Integer,
    Real,
    Numeric,
    None,
}
impl Affinity {
    /// SQLite's own rules, in its own order.
    pub fn of(kind: &str) -> Affinity {
        let has = |all: &[&str]| all.iter().any(|w| kind.to_lowercase().contains(w));
        match () {
            _ if has(&["int"]) => Affinity::Integer,
            _ if has(&["char", "clob", "text"]) => Affinity::Text,
            _ if has(&["blob"]) || kind.is_empty() || kind.eq_ignore_ascii_case("any") => Affinity::None,
            _ if has(&["real", "floa", "doub"]) => Affinity::Real,
            _ => Affinity::Numeric,
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn from_hex(text: &str) -> Option<Vec<u8>> {
    let all = text.as_bytes();
    if !all.len().is_multiple_of(2) {
        return None;
    }
    all.chunks(2).map(|p| std::str::from_utf8(p).ok().and_then(|p| u8::from_str_radix(p, 16).ok())).collect()
}

pub fn encode(v: ValueRef<'_>, a: Affinity) -> Option<Vec<u8>> {
    let plain_or = |plain: String, value: Value, mark: &str| {
        let same = decode(plain.as_bytes(), a) == value;
        if same { plain } else { format!("{mark}{plain}") }.into_bytes()
    };
    Some(match v {
        ValueRef::Null => return None,
        ValueRef::Integer(i) => plain_or(i.to_string(), Value::Integer(i), "\\i"),
        ValueRef::Real(r) => plain_or(format!("{r:?}"), Value::Real(r), "\\r"),
        ValueRef::Blob(b) => format!("\\x{}", hex(b)).into_bytes(),
        ValueRef::Text(t) => match std::str::from_utf8(t) {
            Ok(s) => plain_or(s.to_string(), Value::Text(s.to_string()), "\\t"),
            // Text that isn't valid. Nothing forbids it.
            Err(_) => format!("\\u{}", hex(t)).into_bytes(),
        },
    })
}

/// The same as `encode`, at the end of a line. Almost every value is what its column says, and those take a shorter way.
pub fn write(line: &mut Vec<u8>, v: ValueRef<'_>, a: Affinity) {
    use std::io::Write as _;
    match v {
        ValueRef::Null => line.extend_from_slice(b"\\N"),
        ValueRef::Integer(i) if a != Affinity::Text => drop(write!(line, "{i}")),
        ValueRef::Real(r) if a != Affinity::Text && r.is_finite() => drop(write!(line, "{r:?}")),
        ValueRef::Text(t) if a == Affinity::Text && t.first() != Some(&b'\\') && std::str::from_utf8(t).is_ok() => lines::push(line, t),
        v => lines::push(line, &encode(v, a).unwrap_or_default()),
    }
}

/// The value that a text stands for. Text that isn't valid comes back as bytes, and has to be written as text.
pub fn decode(text: &[u8], a: Affinity) -> Value {
    let s = String::from_utf8_lossy(text);
    if let Some(marked) = s.strip_prefix('\\').filter(|m| m.is_char_boundary(1) && !m.is_empty()) {
        let (mark, rest) = marked.split_at(1);
        let value = match mark {
            "i" => rest.parse().ok().map(Value::Integer),
            "r" => rest.parse().ok().map(Value::Real),
            "t" => Some(Value::Text(rest.into())),
            "x" | "u" => from_hex(rest).map(Value::Blob),
            _ => None,
        };
        if let Some(v) = value {
            return v;
        }
    }
    if a != Affinity::Text {
        if let Some(i) = s.parse::<i64>().ok().filter(|i| i.to_string() == s) {
            return Value::Integer(i);
        }
        if let Some(r) = s.parse::<f64>().ok().filter(|r| r.is_finite() && format!("{r:?}") == s) {
            return Value::Real(r);
        }
    }
    Value::Text(s.into_owned())
}
/// Whether this stands for text that isn't valid.
pub fn is_broken_text(text: &[u8]) -> bool {
    text.starts_with(b"\\u") && matches!(decode(text, Affinity::Text), Value::Blob(_))
}

/// A value of an answer, for people. Nobody has to read it back.
pub fn show(v: ValueRef<'_>) -> Option<String> {
    Some(match v {
        ValueRef::Null => return None,
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(r) => format!("{r:?}"),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Blob(b) => format!("\\x{}", hex(b)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_comes_back_as_what_it_was() {
        let texts =
            ["", "5", "-0", "05", "5.0", "1e3", " 5", "abc", "\\", "\\x35", "\\t5", "\\i5", "\\", "\\é", "inf", "NaN", "NULL", "Äpfel\n🍎"];
        let mut all: Vec<Value> = texts.iter().map(|t| Value::Text(t.to_string())).collect();
        all.extend([0, 5, -5, i64::MIN, i64::MAX].map(Value::Integer));
        all.extend([0.0, 5.0, -0.1, 1e19, 1e-300, f64::MAX, f64::INFINITY, f64::NEG_INFINITY].map(Value::Real));
        all.extend([vec![], vec![0x35], vec![0, 255]].map(Value::Blob));
        for a in [Affinity::Text, Affinity::Integer, Affinity::Real, Affinity::Numeric, Affinity::None] {
            let mut seen = std::collections::HashSet::new();
            for v in &all {
                let text = encode(ValueRef::from(v), a).unwrap();
                assert_eq!(&decode(&text, a), v, "{a:?} {}", String::from_utf8_lossy(&text));
                let mut line = vec![];
                write(&mut line, ValueRef::from(v), a);
                assert_eq!(line, lines::join([Some(text.as_slice())]), "the shorter way leads to the same");
                seen.insert(text);
            }
            assert_eq!(seen.len(), all.len() - 1, "two values look the same, and only one text was given twice");
        }
        assert_eq!(encode(ValueRef::Integer(5), Affinity::Integer).unwrap(), b"5");
        assert_eq!(encode(ValueRef::Text(b"05"), Affinity::Text).unwrap(), b"05");
        assert_eq!(encode(ValueRef::Text(b"5"), Affinity::None).unwrap(), b"\\t5");
        let broken = encode(ValueRef::Text(&[0xff]), Affinity::Text).unwrap();
        assert!(is_broken_text(&broken) && !is_broken_text(b"\\under"));
    }
}
