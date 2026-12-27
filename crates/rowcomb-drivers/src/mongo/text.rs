//! Values of MongoDB as text, and back.
//!
//! The form is MongoDB's own Extended JSON. Plain JSON doesn't know a date or two kinds of whole numbers, so such values are written as a
//! small document with a `$` in its name. Every value comes back exactly as it was. One that has no form of its own is kept as its bytes, as
//! `{"$bson": "…"}`, which is ours.
//!
//! People write something shorter, the language of `mongosh`. The same reader understands both.
use super::bson::{self, Bson, Doc, at, decimal};
use crate::{Result, redis::clock, redis::unclock};
use Bson::*;
use base64::{Engine as _, prelude::BASE64_STANDARD};

/// A document that begins with one of these stands for a value. A real document that begins so is kept as its bytes.
const MARKS: [&str; 19] = [
    "$oid",
    "$date",
    "$numberInt",
    "$numberLong",
    "$numberDouble",
    "$numberDecimal",
    "$binary",
    "$uuid",
    "$regularExpression",
    "$timestamp",
    "$code",
    "$scope",
    "$symbol",
    "$dbPointer",
    "$undefined",
    "$minKey",
    "$maxKey",
    "$bson",
    "$type",
];

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(t: &str) -> Option<Vec<u8>> {
    let good = t.len().is_multiple_of(2) && t.bytes().all(|b| b.is_ascii_hexdigit());
    good.then(|| (0..t.len()).step_by(2).filter_map(|i| u8::from_str_radix(&t[i..i + 2], 16).ok()).collect())
}
fn id(t: &str) -> Option<Bson> {
    unhex(t)?.try_into().ok().map(Id)
}
fn uuid(t: &str) -> Option<Bson> {
    let good = t.len() == 36 && [8, 13, 18, 23].iter().all(|i| t.as_bytes()[*i] == b'-');
    unhex(&t.replace('-', "")).filter(|b| good && b.len() == 16).map(|b| Binary(4, b))
}

/// `2026-12-22T06:30:00Z`, for the years that have four digits.
fn iso(ms: i64) -> Option<String> {
    let t = clock(ms);
    (t.len() == 23 && !t.starts_with('-')).then(|| t.replace(' ', "T").trim_end_matches(".000").to_string() + "Z")
}
/// Reads a time. Without a zone it is UTC. `loose` also takes a day alone.
fn moment(t: &str, loose: bool) -> Option<i64> {
    let (day, rest) = if t.len() == 10 && loose { (t, "T00:00:00Z") } else { (t.get(..10)?, t.get(10..)?) };
    let rest = rest.strip_prefix('T').or(rest.strip_prefix(' ').filter(|_| loose))?;
    let (time, zone) = match rest.find(['Z', '+', '-']) {
        Some(i) => rest.split_at(i),
        None if loose => (rest, "Z"),
        None => return None,
    };
    let numbers = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    let away = if zone == "Z" {
        0
    } else {
        let z = zone[1..].replace(':', "");
        let (h, m) = (z.get(..2)?, z.get(2..).filter(|m| !m.is_empty()).unwrap_or("00"));
        if !numbers(h) || !numbers(m) || m.len() != 2 {
            return None;
        }
        (h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?) * if zone.starts_with('-') { -60_000 } else { 60_000 }
    };
    let (time, part) = time.split_once('.').unwrap_or((time, "0"));
    let time = if time.len() == 5 { format!("{time}:00") } else { time.to_string() };
    if part.is_empty() || !numbers(part) || day.contains(['+', ' ']) {
        return None;
    }
    let full = format!("{day} {time}.{}", &format!("{part:0<3}")[..3]);
    let ms = unclock(&full)?;
    // A day that doesn't exist would come back as another one.
    (clock(ms) == full).then_some(ms - away)
}

/// The value as text that is read back as exactly this value.
pub fn json(v: &Bson) -> String {
    let mut out = String::new();
    put(v, &mut out);
    out
}
pub fn quoted(t: &str) -> String {
    serde_json::Value::from(t).to_string()
}
fn put(v: &Bson, out: &mut String) {
    let named = |out: &mut String, name: &str, t: &str| *out += &format!("{{\"{name}\":{}}}", quoted(t));
    match v {
        Double(n) if n.is_finite() => *out += &format!("{n:?}"),
        Double(n) if n.is_infinite() => named(out, "$numberDouble", if *n > 0.0 { "Infinity" } else { "-Infinity" }),
        Double(n) if n.to_bits() == f64::NAN.to_bits() => named(out, "$numberDouble", "NaN"),
        Text(t) => *out += &quoted(t),
        Doc(d) if d.first().is_none_or(|f| !MARKS.contains(&f.0.as_str())) => {
            out.push('{');
            for (i, (n, v)) in d.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                *out += &quoted(n);
                out.push(':');
                put(v, out);
            }
            out.push('}');
        }
        List(all) => {
            out.push('[');
            for (i, v) in all.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                put(v, out);
            }
            out.push(']');
        }
        Binary(4, b) if b.len() == 16 => {
            let h = hex(b);
            named(out, "$uuid", &format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]));
        }
        Binary(kind, b) => *out += &format!("{{\"$binary\":{{\"base64\":\"{}\",\"subType\":\"{kind:02x}\"}}}}", BASE64_STANDARD.encode(b)),
        Undefined => *out += "{\"$undefined\":true}",
        Id(b) => named(out, "$oid", &hex(b)),
        Bool(b) => *out += if *b { "true" } else { "false" },
        Date(ms) => match iso(*ms) {
            Some(t) => named(out, "$date", &t),
            None => *out += &format!("{{\"$date\":{{\"$numberLong\":\"{ms}\"}}}}"),
        },
        Null => *out += "null",
        Regex(p, o) => *out += &format!("{{\"$regularExpression\":{{\"pattern\":{},\"options\":{}}}}}", quoted(p), quoted(o)),
        Pointer(t, i) => *out += &format!("{{\"$dbPointer\":{{\"$ref\":{},\"$id\":{{\"$oid\":\"{}\"}}}}}}", quoted(t), hex(i)),
        Code(t) => named(out, "$code", t),
        Symbol(t) => named(out, "$symbol", t),
        Scoped(t, d) => {
            *out += &format!("{{\"$code\":{},\"$scope\":", quoted(t));
            put(&Doc(d.clone()), out);
            out.push('}');
        }
        Int(n) => *out += &n.to_string(),
        // A whole number that fits into the small kind has to say that it is of the large one.
        Long(n) if i32::try_from(*n).is_err() => *out += &n.to_string(),
        Long(n) => named(out, "$numberLong", &n.to_string()),
        Stamp(t, i) => *out += &format!("{{\"$timestamp\":{{\"t\":{t},\"i\":{i}}}}}"),
        Decimal(b) if decimal::read(&decimal::text(b)) == Some(*b) => named(out, "$numberDecimal", &decimal::text(b)),
        Min => *out += "{\"$minKey\":1}",
        Max => *out += "{\"$maxKey\":1}",
        Double(_) | Doc(_) | Decimal(_) | Raw(..) => {
            let mut bytes = vec![];
            bson::write(&vec![(String::new(), v.clone())], &mut bytes);
            named(out, "$bson", &BASE64_STANDARD.encode(bytes));
        }
    }
}

/// The same as [`json`] for a value that is still bytes, without building it first. Every document of a checkpoint goes through here.
fn straight(kind: u8, v: &[u8], deep: usize, out: &mut String) -> bson::Read<()> {
    use std::fmt::Write as _;
    let fixed = |n: usize| v.get(..n).ok_or(bson::Odd);
    let long = || Ok::<_, bson::Odd>(i64::from_le_bytes(fixed(8)?.try_into().map_err(|_| bson::Odd)?));
    match kind {
        0x02 => {
            let t = v.get(4..v.len() - 1).and_then(|t| std::str::from_utf8(t).ok()).ok_or(bson::Odd)?;
            if t.bytes().any(|b| b < 0x20 || b == b'"' || b == b'\\') {
                *out += &quoted(t);
            } else {
                out.push('"');
                *out += t;
                out.push('"');
            }
        }
        0x03 | 0x04 => {
            let start = out.len();
            if deep > bson::DEEPEST || inside(kind, v, deep, out).is_err() {
                out.truncate(start);
                put(&Raw(kind, v.to_vec()), out);
            }
        }
        0x07 => {
            *out += "{\"$oid\":\"";
            for b in fixed(12)? {
                let _ = write!(out, "{b:02x}");
            }
            *out += "\"}";
        }
        0x10 => *out += &i32::from_le_bytes(fixed(4)?.try_into().map_err(|_| bson::Odd)?).to_string(),
        0x12 if i32::try_from(long()?).is_err() => *out += &long()?.to_string(),
        _ => put(&bson::read_value(kind, v, deep)?, out),
    }
    Ok(())
}
fn inside(kind: u8, v: &[u8], deep: usize, out: &mut String) -> bson::Read<()> {
    let all = bson::parts(v)?;
    // What stands for a value, or is no real list, is kept as its bytes.
    if kind == 3 && all.first().is_some_and(|f| MARKS.iter().any(|m| m.as_bytes() == f.name)) {
        return Err(bson::Odd);
    }
    out.push(if kind == 3 { '{' } else { '[' });
    for (i, p) in all.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if kind == 3 {
            *out += &quoted(std::str::from_utf8(p.name).map_err(|_| bson::Odd)?);
            out.push(':');
        } else if p.name != i.to_string().as_bytes() {
            return Err(bson::Odd);
        }
        straight(p.kind, p.value, deep + 1, out)?;
    }
    out.push(if kind == 3 { '}' } else { ']' });
    Ok(())
}
/// A document that is still bytes: its id as a cell, and everything else as exact text. `None` if its id can't be told.
pub fn parted(whole: &[u8]) -> Option<(String, String)> {
    let all = bson::parts(whole).ok()?;
    let id = cell(&all.iter().find(|p| p.name == b"_id")?.read().ok()?);
    let mut rest = vec![];
    let from = bson::begin(&mut rest);
    all.iter().filter(|p| p.name != b"_id").for_each(|p| rest.extend_from_slice(p.all));
    bson::end(from, &mut rest);
    let mut out = String::with_capacity(whole.len() * 2);
    straight(3, &rest, 0, &mut out).ok()?;
    Some((id, out))
}

/// A value for a cell. Text, ids and times stand there as they are, and in quotes only if they could be mistaken for something else.
pub fn cell(v: &Bson) -> String {
    match v {
        Text(t) if uncell(t).is_ok_and(|u| u == *v) => t.clone(),
        Id(b) => hex(b),
        Date(ms) => iso(*ms).unwrap_or_else(|| json(v)),
        v => json(v),
    }
}
/// What a cell means.
pub fn uncell(t: &str) -> Result<Bson> {
    if t.trim() != t || t.is_empty() {
        return Ok(Text(t.to_string()));
    }
    if t.len() == 24 && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Ok(id(t).unwrap());
    }
    if let Some(ms) = moment(t, false) {
        return Ok(Date(ms));
    }
    let number = t.strip_prefix('-').unwrap_or(t);
    let number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) && (!number.starts_with('0') || number == "0");
    match read(t) {
        Ok(v) => Ok(v),
        // It begins like a document, a list or text in quotes, or it is a number, and then somebody meant that.
        Err(why) if number || t.starts_with(['{', '[', '"']) => Err(why),
        Err(_) => Ok(Text(t.to_string())),
    }
}
/// What somebody has typed into a cell. It stays of the kind that it had, if it fits.
pub fn typed(t: &str, old: Option<&Bson>) -> Result<Bson> {
    if let Some(Text(_)) = old {
        // Text stays text, whatever it looks like. In quotes it stood there if it could be mistaken for something else.
        return Ok(uncell(t).ok().filter(|v| t.starts_with('"') && v.str().is_some()).unwrap_or_else(|| Text(t.to_string())));
    }
    let new = uncell(t)?;
    Ok(match (old, &new) {
        (Some(Date(_)), Text(_)) => moment(t, true).map_or(new, Date),
        (Some(Double(_)), Int(n)) => Double(f64::from(*n)),
        (Some(Long(_)), Int(n)) => Long(i64::from(*n)),
        (Some(Decimal(_)), Int(_) | Long(_) | Double(_)) => decimal::read(t).map_or(new, Decimal),
        _ => new,
    })
}

/// Reads Extended JSON, and nothing else.
pub fn read(t: &str) -> Result<Bson> {
    let mut r = Reader { all: t, at: 0, shell: false };
    let v = r.value(0)?;
    r.end()?;
    Ok(v)
}

/// A filter as `mongosh` has it in `find`. The outer brackets can be left out: `kind: "Apple"`.
pub fn filter(t: &str) -> Result<super::bson::Doc> {
    let t = t.trim();
    let whole = if t.starts_with('{') { t.to_string() } else { format!("{{{t}\n}}") };
    let mut r = Reader { all: &whole, at: 0, shell: true };
    let v = r.value(0)?;
    r.end()?;
    match v {
        Bson::Doc(d) => Ok(d),
        _ => Err("A filter looks like this: {kind: \"Apple\", kilos: {$gt: 5}}".into()),
    }
}

/// `db.trees.find({kind: "Apple"}).limit(5)`, taken apart.
#[derive(Debug, PartialEq)]
pub struct Call {
    /// The collection, or `None` for the database itself.
    pub of: Option<String>,
    pub steps: Vec<(String, Vec<Bson>)>,
}
pub fn call(t: &str) -> Result<Call> {
    let t = t.trim().trim_end_matches(';').trim_end();
    let words: Vec<&str> = t.split_whitespace().collect();
    match words[..] {
        [] => return Err("There is no question".into()),
        ["show", "dbs" | "databases"] => return Ok(Call { of: None, steps: vec![("show dbs".into(), vec![])] }),
        ["show", "collections" | "tables"] => return Ok(Call { of: None, steps: vec![("getCollectionNames".into(), vec![])] }),
        ["use", ..] => return Err("Another database is another address. Add it with: rowcomb connect <name> <address>".into()),
        _ => {}
    }
    let mut r = Reader { all: t, at: 0, shell: true };
    r.space()?;
    if r.word() != "db" {
        return Err("A question begins with db, for example: db.trees.find({kind: \"Apple\"}).limit(5)".into());
    }
    let (mut path, mut of, mut steps) = (vec![], None, vec![]);
    loop {
        r.space()?;
        if r.rest().is_empty() {
            break;
        }
        if r.eat('[') {
            r.space()?;
            let Text(name) = r.value(0)? else { return Err(r.lost()) };
            r.space()?;
            if !r.eat(']') || !steps.is_empty() {
                return Err(r.lost());
            }
            path.push(name);
            continue;
        }
        if !r.eat('.') {
            return Err(r.lost());
        }
        r.space()?;
        let name = r.word().to_string();
        if name.is_empty() {
            return Err(r.lost());
        }
        r.space()?;
        if !r.eat('(') {
            if !steps.is_empty() {
                return Err(r.lost());
            }
            path.push(name);
            continue;
        }
        let given = r.many(')', 0)?;
        match (name.as_str(), &given[..]) {
            ("getSiblingDB" | "getMongo", _) if steps.is_empty() => {
                return Err("Another database is another address. Add it with: rowcomb connect <name> <address>".into());
            }
            ("getCollection" | "collection", [Text(n)]) if steps.is_empty() && path.is_empty() => path.push(n.clone()),
            _ => {
                if steps.is_empty() && !path.is_empty() {
                    of = Some(path.join("."));
                }
                steps.push((name, given));
            }
        }
    }
    if steps.is_empty() {
        let name = if path.is_empty() { "trees".to_string() } else { path.join(".") };
        return Err(format!("It doesn't say what to do, for example: db.{name}.find()"));
    }
    Ok(Call { of, steps })
}

struct Reader<'a> {
    all: &'a str,
    at: usize,
    /// Whether the language of `mongosh` is read as well.
    shell: bool,
}
impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.all[self.at..]
    }
    fn lost(&self) -> String {
        let here: String = self.rest().chars().take(30).collect();
        if here.is_empty() { "It ends too early".into() } else { format!("This can't be read from here on: {here}") }
    }
    fn eat(&mut self, c: char) -> bool {
        let there = self.rest().starts_with(c);
        if there {
            self.at += c.len_utf8();
        }
        there
    }
    fn space(&mut self) -> Result<()> {
        loop {
            let rest = self.rest();
            self.at += rest.len() - rest.trim_start().len();
            let rest = self.rest();
            if self.shell && rest.starts_with("//") {
                self.at += rest.find('\n').unwrap_or(rest.len());
            } else if self.shell && rest.starts_with("/*") {
                self.at += rest.find("*/").ok_or("A comment doesn't end")? + 2;
            } else {
                return Ok(());
            }
        }
    }
    fn end(&mut self) -> Result<()> {
        self.space()?;
        if self.rest().is_empty() { Ok(()) } else { Err(self.lost()) }
    }
    /// A name without quotes.
    fn word(&mut self) -> &'a str {
        let rest = self.rest();
        let n = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(rest.len());
        self.at += n;
        &rest[..n]
    }
    /// Values with commas between them, up to a closing sign.
    fn many(&mut self, last: char, deep: usize) -> Result<Vec<Bson>> {
        let mut all = vec![];
        loop {
            self.space()?;
            if self.eat(last) && (all.is_empty() || self.shell) {
                return Ok(all);
            }
            all.push(self.value(deep + 1)?);
            self.space()?;
            if self.eat(last) {
                return Ok(all);
            }
            if !self.eat(',') {
                return Err(self.lost());
            }
        }
    }
    fn value(&mut self, deep: usize) -> Result<Bson> {
        if deep > 220 {
            return Err("It is too deep".into());
        }
        self.space()?;
        let start = self.at;
        match self.rest().chars().next() {
            Some('{') => {
                self.at += 1;
                self.object(deep)
            }
            Some('[') => {
                self.at += 1;
                self.many(']', deep).map(List)
            }
            Some('"') => self.string('"').map(Text),
            Some(q @ ('\'' | '`')) if self.shell => self.string(q).map(Text),
            Some('/') if self.shell => self.regex(),
            Some(c) if c == '-' || c.is_ascii_digit() || (self.shell && (c == '+' || c == '.')) => self.number(),
            Some(_) => {
                let word = self.word();
                match word {
                    "true" => return Ok(Bool(true)),
                    "false" => return Ok(Bool(false)),
                    "null" => return Ok(Null),
                    "undefined" if self.shell => return Ok(Undefined),
                    "NaN" if self.shell => return Ok(Double(f64::NAN)),
                    "Infinity" if self.shell => return Ok(Double(f64::INFINITY)),
                    "new" if self.shell => {
                        self.space()?;
                        let word = self.word();
                        return self.made(word, deep);
                    }
                    "" => {}
                    w if self.shell => return self.made(w, deep),
                    _ => {}
                }
                self.at = start;
                Err(self.lost())
            }
            None => Err(self.lost()),
        }
    }
    fn object(&mut self, deep: usize) -> Result<Bson> {
        let mut d: Doc = vec![];
        loop {
            self.space()?;
            if self.eat('}') && (d.is_empty() || self.shell) {
                break;
            }
            let name = match self.rest().chars().next() {
                Some('"') => self.string('"')?,
                Some('\'') if self.shell => self.string('\'')?,
                _ if self.shell => self.word().to_string(),
                _ => return Err(self.lost()),
            };
            self.space()?;
            if name.contains('\0') {
                return Err("The name of a field can't hold a zero".into());
            }
            if !self.eat(':') {
                return Err(self.lost());
            }
            let v = self.value(deep + 1)?;
            d.push((name, v));
            self.space()?;
            if self.eat('}') {
                break;
            }
            if !self.eat(',') {
                return Err(self.lost());
            }
        }
        match d.first() {
            Some((n, _)) if MARKS.contains(&n.as_str()) && n != "$type" && n != "$scope" => marked(&d).ok_or_else(|| {
                let t: String = json(&Doc(vec![("value".into(), d[0].1.clone())])).chars().take(60).collect();
                format!("{n} isn't right here: {t}")
            }),
            // `{$type: "string"}` is a condition in a question. As data it is kept as its bytes, see above.
            _ => Ok(Doc(d)),
        }
    }
    fn string(&mut self, quote: char) -> Result<String> {
        self.eat(quote);
        let mut out = String::new();
        let mut from = self.rest().char_indices();
        let four = |from: &mut std::str::CharIndices, n: usize| -> Option<u32> {
            let t: String = from.by_ref().take(n).map(|c| c.1).collect();
            (t.len() == n).then(|| u32::from_str_radix(&t, 16).ok()).flatten()
        };
        while let Some((i, c)) = from.next() {
            if c == quote {
                self.at += i + c.len_utf8();
                return Ok(out);
            }
            if c == '`' && quote == '`' || c == '$' && quote == '`' && self.rest()[i..].starts_with("${") {
                return Err("Only plain text can be read here, without anything filled in".into());
            }
            if c != '\\' {
                if c < ' ' && quote != '`' {
                    return Err("Text in quotes can't go on in the next line".into());
                }
                out.push(c);
                continue;
            }
            let e = from.next().map(|c| c.1);
            out.push(match e {
                Some(c @ ('"' | '\\' | '/')) => c,
                Some('b') => '\u{8}',
                Some('f') => '\u{c}',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('u') => {
                    let bad = "A sign behind \\u can't be read";
                    let mut n = four(&mut from, 4).ok_or(bad)?;
                    if (0xd800..0xdc00).contains(&n) {
                        let next = (from.next().map(|c| c.1), from.next().map(|c| c.1));
                        let low =
                            four(&mut from, 4).filter(|l| next == (Some('\\'), Some('u')) && (0xdc00..0xe000).contains(l)).ok_or(bad)?;
                        n = 0x10000 + ((n - 0xd800) << 10) + (low - 0xdc00);
                    }
                    char::from_u32(n).ok_or(bad)?
                }
                Some('x') if self.shell => four(&mut from, 2).and_then(char::from_u32).ok_or("A sign behind \\x can't be read")?,
                Some('0') if self.shell => '\0',
                Some(c) if self.shell && !c.is_ascii_digit() => c,
                _ => return Err("A backslash in this text can't be read".into()),
            });
        }
        Err("A text in quotes doesn't end".into())
    }
    fn number(&mut self) -> Result<Bson> {
        let rest = self.rest();
        if self.shell && rest.starts_with("-Infinity") {
            self.at += 9;
            return Ok(Double(f64::NEG_INFINITY));
        }
        let mut n = 0;
        for (i, c) in rest.char_indices() {
            let after_e = rest[..i].ends_with(['e', 'E']);
            if !(c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || (c == '-' || c == '+') && (i == 0 || after_e)) {
                break;
            }
            n = i + 1;
        }
        let t = &rest[..n];
        // JSON allows less than most programs.
        let bare = t.trim_start_matches('-');
        let whole = bare.split(['.', 'e', 'E']).next().unwrap_or("");
        let strict = !whole.is_empty()
            && (whole == "0" || !whole.starts_with('0'))
            && !bare.contains(".e")
            && !bare.contains(".E")
            && !bare.ends_with('.')
            && !t.starts_with("--");
        if !strict && !self.shell || rest[n..].starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            return Err(self.lost());
        }
        let v = if t.contains(['.', 'e', 'E']) {
            t.parse::<f64>().ok().filter(|n| n.is_finite()).map(Double)
        } else {
            t.parse::<i32>().map(Int).or_else(|_| t.parse::<i64>().map(Long)).ok()
        };
        let v = v.ok_or_else(|| format!("The number {t} can't be read. A very long one is written as {{\"$numberDecimal\": \"{t}\"}}"))?;
        self.at += n;
        Ok(v)
    }
    fn regex(&mut self) -> Result<Bson> {
        self.at += 1;
        let (mut out, mut class, mut escaped) = (String::new(), false, false);
        for (i, c) in self.rest().char_indices() {
            match c {
                '\n' => break,
                '/' if !class && !escaped => {
                    self.at += i + 1;
                    let mut options: Vec<char> = self.word().chars().filter(|c| "imsxu".contains(*c)).collect();
                    options.sort_unstable();
                    return Ok(Regex(out, options.into_iter().collect()));
                }
                // The slash only needs its backslash between two slashes.
                '/' if escaped => {
                    out.pop();
                }
                '[' if !escaped => class = true,
                ']' if !escaped => class = false,
                _ => {}
            }
            out.push(c);
            escaped = c == '\\' && !escaped;
        }
        Err("A regular expression doesn't end".into())
    }
    /// `ObjectId("…")` and its relatives.
    fn made(&mut self, word: &str, deep: usize) -> Result<Bson> {
        self.space()?;
        if !self.eat('(') {
            // `Long.fromString("5")`
            if self.eat('.') {
                let how = self.word();
                if ["fromString", "fromNumber", "fromBits", "createFromHexString", "fromInt"].contains(&how) && how != "fromBits" {
                    return self.made(word, deep);
                }
            }
            return Err(format!("Only plain values can be read here, and {word} is none"));
        }
        let given = self.many(')', deep)?;
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        let whole = |v: &Bson| match v {
            Text(t) => t.parse().ok(),
            v => v.number(),
        };
        let v = match (word, &given[..]) {
            ("ObjectId" | "ObjectID", [Text(t)]) => id(t),
            ("ObjectId" | "ObjectID", []) => Some(Id(new_id())),
            ("ISODate" | "Date", []) => Some(Date(now())),
            ("ISODate" | "Date", [Text(t)]) => moment(t, true).map(Date),
            ("ISODate" | "Date", [n]) => n.number().map(Date),
            ("NumberInt" | "Int32", [v]) => whole(v).and_then(|n| n.try_into().ok()).map(Int),
            ("NumberLong" | "Long", [v]) => whole(v).map(Long),
            ("Double" | "Number", [Double(n)]) => Some(Double(*n)),
            ("Double" | "Number", [v]) => whole(v).map(|n| Double(n as f64)),
            ("NumberDecimal" | "Decimal128", [Text(t)]) => decimal::read(t).map(Decimal),
            ("NumberDecimal" | "Decimal128", [Double(n)]) => decimal::read(&format!("{n:?}")).map(Decimal),
            ("NumberDecimal" | "Decimal128", [v]) => v.number().and_then(|n| decimal::read(&n.to_string())).map(Decimal),
            ("UUID", [Text(t)]) => uuid(t),
            ("BinData", [k, Text(t)]) => {
                k.number().and_then(|k| u8::try_from(k).ok()).zip(BASE64_STANDARD.decode(t).ok()).map(|(k, b)| Binary(k, b))
            }
            ("Timestamp", [t, i]) => {
                t.number().and_then(|t| t.try_into().ok()).zip(i.number().and_then(|i| i.try_into().ok())).map(|(t, i)| Stamp(t, i))
            }
            ("Timestamp", [Doc(d)]) => stamp(d),
            ("RegExp", [Text(p)]) => Some(Regex(p.clone(), String::new())),
            ("RegExp", [Text(p), Text(o)]) => Some(Regex(p.clone(), o.clone())),
            ("Code", [Text(t)]) => Some(Code(t.clone())),
            ("MinKey", []) => Some(Min),
            ("MaxKey", []) => Some(Max),
            ("Date" | "ISODate" | "ObjectId" | "ObjectID" | "UUID" | "Timestamp" | "NumberInt" | "NumberLong" | "NumberDecimal", _) => None,
            _ => return Err(format!("Only plain values can be read here, and {word} is none")),
        };
        v.ok_or_else(|| format!("What stands in {word}(…) can't be read"))
    }
}

/// A new id, as every program makes one: the time, and then something that nobody else has.
pub fn new_id() -> [u8; 12] {
    let mut b = [0; 12];
    let _ = aws_lc_rs::rand::fill(&mut b);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    b[..4].copy_from_slice(&now.to_be_bytes());
    b
}

fn stamp(d: &Doc) -> Option<Bson> {
    let n = |k: &str| at(d, k).and_then(Bson::number).and_then(|n| u32::try_from(n).ok());
    (d.len() == 2).then_some(Stamp(n("t")?, n("i")?))
}
/// The value that a document with a mark stands for.
fn marked(d: &Doc) -> Option<Bson> {
    let (name, v) = &d[0];
    let alone = d.len() == 1;
    let t = v.str();
    match name.as_str() {
        "$oid" if alone => id(t?),
        "$date" if alone => match v {
            Text(t) => moment(t, true).map(Date),
            v => v.number().map(Date),
        },
        "$numberInt" if alone => t?.parse().ok().map(Int),
        "$numberLong" if alone => t?.parse().ok().map(Long),
        "$numberDouble" if alone => match t? {
            "NaN" => Some(Double(f64::NAN)),
            "Infinity" => Some(Double(f64::INFINITY)),
            "-Infinity" => Some(Double(f64::NEG_INFINITY)),
            t => t.parse().ok().filter(|n: &f64| n.is_finite()).map(Double),
        },
        "$numberDecimal" if alone => decimal::read(t?).map(Decimal),
        "$uuid" if alone => uuid(t?),
        "$binary" => {
            let (b, kind) = match v {
                Doc(i) if alone && i.len() == 2 => (at(i, "base64")?.str()?, at(i, "subType")?.str()?),
                Text(b) if d.len() == 2 => (b.as_str(), at(d, "$type")?.str()?),
                _ => return None,
            };
            Some(Binary(u8::from_str_radix(kind, 16).ok()?, BASE64_STANDARD.decode(b).ok()?))
        }
        "$regularExpression" if alone => {
            let i = v.doc().filter(|i| i.len() == 2)?;
            Some(Regex(at(i, "pattern")?.str()?.into(), at(i, "options")?.str()?.into()))
        }
        "$timestamp" if alone => stamp(v.doc()?),
        "$code" if alone => Some(Code(t?.into())),
        "$code" if d.len() == 2 => Some(Scoped(t?.into(), at(d, "$scope")?.doc()?.clone())),
        "$symbol" if alone => Some(Symbol(t?.into())),
        "$dbPointer" if alone => {
            let i = v.doc()?;
            let Id(b) = at(i, "$id")? else { return None };
            Some(Pointer(at(i, "$ref")?.str()?.into(), *b))
        }
        "$undefined" if alone && *v == Bool(true) => Some(Undefined),
        "$minKey" if alone && *v == Int(1) => Some(Min),
        "$maxKey" if alone && *v == Int(1) => Some(Max),
        "$bson" if alone => match bson::read(&BASE64_STANDARD.decode(t?).ok()?).ok()? {
            Doc(mut inner) if inner.len() == 1 => inner.pop().map(|i| i.1),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, most: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % most
        }
        fn any(&mut self) -> u64 {
            self.roll(1 << 31) << 40 ^ self.roll(1 << 31) << 20 ^ self.roll(1 << 31)
        }
        fn text(&mut self) -> String {
            const ODD: [&str; 26] = [
                "",
                "Apple",
                "5",
                "-5",
                "5.0",
                "007",
                "null",
                "true",
                "{",
                "[draft]",
                "{}",
                "\"",
                "\\",
                "a\nb\t\0",
                "Äpfel 🍎",
                " 5",
                "$oid",
                "$date",
                "2026-12-22T00:00:00Z",
                "2026-12-22T00:00:00.000Z",
                "2026-12-22",
                "65a1b2c3d4e5f60718293a4b",
                "1e5",
                "99999999999999999999",
                "_id",
                "a.b",
            ];
            ODD[self.roll(26) as usize].to_string()
        }
        fn value(&mut self, deep: u64) -> Bson {
            let bytes = |d: &mut Dice, n: u64| (0..n).map(|_| d.roll(256) as u8).collect::<Vec<_>>();
            let id = |d: &mut Dice| <[u8; 12]>::try_from(bytes(d, 12)).unwrap();
            match self.roll(if deep > 3 { 21 } else { 25 }) {
                0 => Double(f64::from_bits(self.any())),
                1 => Double([0.0, -0.0, 1.0, 1e300, 8.6, f64::NAN, f64::INFINITY, f64::NEG_INFINITY][self.roll(8) as usize]),
                2..=4 => Text(self.text()),
                5 => {
                    let n = self.roll(20);
                    Binary([0, 2, 3, 4, 5, 128][self.roll(6) as usize], bytes(self, n))
                }
                6 => Binary(4, bytes(self, 16)),
                7 => Undefined,
                8 => Id(id(self)),
                9 => Bool(self.roll(2) == 0),
                10 => Date(self.any() as i64),
                11 => Date(1_798_000_000_000 + self.roll(9999) as i64 * [1, 1000][self.roll(2) as usize]),
                12 => Null,
                13 => Regex("a/\\/[/]\"".into(), "i".into()),
                14 => Pointer(self.text().replace('\0', ""), id(self)),
                15 => Code(self.text()),
                16 => Scoped(self.text(), vec![(self.text().replace('\0', ""), Int(1))]),
                17 => Int(self.any() as i32),
                18 => Long([5, -5, 1 << 31, i64::MIN, i64::MAX, -(1 << 31) - 1][self.roll(6) as usize]),
                19 => Decimal(<[u8; 16]>::try_from(bytes(self, 16)).unwrap()),
                20 => [Min, Max, Symbol("x".into()), Stamp(5, 6)][self.roll(4) as usize].clone(),
                21 | 22 => List((0..self.roll(4)).map(|_| self.value(deep + 1)).collect()),
                _ => Doc((0..self.roll(4)).map(|_| (self.text().replace('\0', ""), self.value(deep + 1))).collect()),
            }
        }
    }
    fn bytes(v: &Bson) -> Vec<u8> {
        let mut out = vec![];
        bson::write(&vec![("v".into(), v.clone())], &mut out);
        out
    }

    #[test]
    fn every_value_comes_back_from_its_text_and_from_its_cell() {
        let mut d = Dice(1);
        for _ in 0..100_000 {
            let v = d.value(0);
            for (how, t, back) in [("text", json(&v), read(&json(&v))), ("cell", cell(&v), uncell(&cell(&v)))] {
                let back = back.unwrap_or_else(|e| panic!("{how} of {v:?}: {t}: {e}"));
                assert_eq!(bytes(&back), bytes(&v), "{how} of {v:?}: {t}");
            }
            // Other programs have to be able to read it as well.
            assert!(serde_json::from_str::<serde_json::Value>(&json(&v)).is_ok() || !matches!(v, Doc(_)), "{}", json(&v));
        }
    }

    #[test]
    fn the_short_way_from_bytes_to_text_says_the_same_as_the_long_one() {
        let mut d = Dice(3);
        for n in 0..100_000 {
            let mut whole = vec![];
            bson::write(&vec![("v".into(), d.value(0)), ("w".into(), d.value(1))], &mut whole);
            // Every other one is damaged somewhere.
            if n % 2 == 1 {
                let at = 4 + d.roll(whole.len() as u64 - 5) as usize;
                whole[at] = d.roll(256) as u8;
            }
            let Ok(v) = bson::read(&whole) else { continue };
            let mut out = String::new();
            straight(3, &whole, 0, &mut out).unwrap();
            assert_eq!(out, json(&v), "{whole:?}");
        }
    }

    #[test]
    fn cells_are_easy_to_read() {
        for (v, t) in [
            (Bson::text("Apple"), "Apple"),
            (Bson::text("5"), "\"5\""),
            (Bson::text("007"), "007"),
            (Bson::text("2026-12-22"), "2026-12-22"),
            (Bson::text("2026-12-22T00:00:00.000Z"), "\"2026-12-22T00:00:00.000Z\""),
            (Int(5), "5"),
            (Double(5.0), "5.0"),
            (Date(1_797_897_600_000), "2026-12-22T00:00:00Z"),
            (Date(1_797_897_600_001), "2026-12-22T00:00:00.001Z"),
            (Id([0x65, 0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6, 7, 0x18, 0x29, 0x3a, 0x4b]), "65a1b2c3d4e5f60718293a4b"),
            (Doc(vec![("b".into(), Int(1)), ("a".into(), List(vec![Null, Bool(true)]))]), r#"{"b":1,"a":[null,true]}"#),
        ] {
            assert_eq!(cell(&v), t);
        }
        // A number keeps its kind, and what looks like a document has to be one.
        assert_eq!(typed("6", Some(&Double(5.5))).unwrap(), Double(6.0));
        assert_eq!(typed("6", Some(&Long(5))).unwrap(), Long(6));
        assert_eq!(typed("6.10", Some(&Decimal(decimal::read("5").unwrap()))).unwrap(), Decimal(decimal::read("6.10").unwrap()));
        assert_eq!(typed("six", Some(&Int(5))).unwrap(), Bson::text("six"));
        // A day alone is enough where a time was, and text that looks like a number stays text.
        assert_eq!(typed("2026-12-22", Some(&Date(0))).unwrap(), Date(1_797_897_600_000));
        for (t, v) in [("12346", "12346"), ("\"12346\"", "12346"), ("true", "true"), ("[draft]", "[draft]"), ("\"open", "\"open")] {
            assert_eq!(typed(t, Some(&Bson::text("12345"))).unwrap(), Bson::text(v), "{t}");
        }
        assert!(
            typed("{\"a\": 1", None).is_err()
                && typed("99999999999999999999", None).is_err()
                && typed("{\"$date\": \"soon\"}", None).is_err()
        );
    }

    #[test]
    fn the_language_of_mongosh_is_read() {
        let c = call(
            "db.trees // all of them\n .find({kind: 'Apple', $or: [{\"row\": {$gt: 5,}}, {n: /^a\\/b/i}], day: ISODate('2026-12-22'), _id: ObjectId(\"65a1b2c3d4e5f60718293a4b\"),}).sort({day: -1}).limit(5);",
        )
        .unwrap();
        assert_eq!(c.of.as_deref(), Some("trees"));
        assert_eq!(c.steps.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["find", "sort", "limit"]);
        assert_eq!(
            json(&c.steps[0].1[0]),
            r#"{"kind":"Apple","$or":[{"row":{"$gt":5}},{"n":{"$regularExpression":{"pattern":"^a/b","options":"i"}}}],"day":{"$date":"2026-12-22T00:00:00Z"},"_id":{"$oid":"65a1b2c3d4e5f60718293a4b"}}"#
        );
        for (t, of) in [
            ("db.getCollection('a b').countDocuments()", Some("a b")),
            ("db['a.b'].findOne()", Some("a.b")),
            ("db.log.of.trees.find()", Some("log.of.trees")),
            ("db.getCollectionNames()", None),
            ("show collections", None),
        ] {
            assert_eq!(call(t).unwrap().of.as_deref(), of, "{t}");
        }
        let one = |t: &str| call(&format!("db.x.f({t})")).map(|c| c.steps[0].1[0].clone());
        for (t, v) in [
            ("NumberLong(5)", Long(5)),
            ("NumberLong('5')", Long(5)),
            ("Long.fromString('5')", Long(5)),
            ("new Date(0)", Date(0)),
            ("ISODate('2026-12-22T01:30:00+01:30')", Date(1_797_897_600_000)),
            ("{$date: '2026-12-22'}", Date(1_797_897_600_000)),
            ("'it\\'s'", Bson::text("it's")),
            ("-5", Int(-5)),
            (".5", Double(0.5)),
            ("5000000000", Long(5_000_000_000)),
            ("-Infinity", Double(f64::NEG_INFINITY)),
            ("{$type: 'string'}", Doc(vec![("$type".into(), Bson::text("string"))])),
            ("{$regex: '^A', $options: 'i'}", Doc(vec![("$regex".into(), Bson::text("^A")), ("$options".into(), Bson::text("i"))])),
        ] {
            assert_eq!(one(t).unwrap_or_else(|e| panic!("{t}: {e}")), v, "{t}");
        }
        for bad in [
            "",
            "trees",
            "db",
            "db.trees",
            "db.trees.find(",
            "db.trees.find({a: 1)",
            "db.trees.find(() => 1)",
            "db.trees.find(function() {})",
            "db.trees.find({a: x})",
            "db.trees.find({a: process.exit()})",
            "db.trees.find() + 1",
            "db.trees.find(); db.trees.drop()",
            "db.getSiblingDB('x').y.find()",
            "use x",
            "db.trees.find({a: 'x})",
            "db.trees.find({a: `${1}`})",
            "db.trees.find({a: ISODate('2026-02-30')})",
            "db.trees.find().toArray()[0]",
            "db.trees.find(1 2)",
            "db.trees.find({a: 1} /* x",
            "1",
            "{}",
        ] {
            assert!(call(bad).is_err(), "{bad}: {:?}", call(bad));
        }
        assert!(
            read("{a: 1}").is_err()
                && read("{\"a\": 1,}").is_err()
                && read("'a'").is_err()
                && read("[1, 2").is_err()
                && read("01").is_err()
        );
        assert!(read(&"[".repeat(100_000)).is_err());
    }
}
