//! Files with rows in them: CSV and JSON, read and written as a stream, so that a large one never has to fit into memory. In CSV, nothing
//! between two commas is NULL, and `""` is an empty text. So a table that goes out and comes back is the same.
use crate::Result;
use serde::de::{Deserializer as _, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::{
    collections::HashMap,
    io::{BufRead, Read, Write},
};

/// A row, with NULL as `None`.
pub type Row = Vec<Option<String>>;
/// One value can't be larger. A quote that is never closed would swallow the whole file.
const MOST: usize = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Csv { between: u8 },
    Json,
}
impl Form {
    /// What a file holds, seen from its beginning.
    pub fn of(start: &[u8]) -> Form {
        let start = start.strip_prefix(b"\xef\xbb\xbf").unwrap_or(start);
        let first = start.iter().find(|b| !b.is_ascii_whitespace());
        if matches!(first, Some(b'[' | b'{')) {
            return Form::Json;
        }
        // Whatever stands most often in the first line, outside of quotes, and equally often in the next ones.
        let mut quoted = false;
        let (mut lines, mut counts) = (vec![], [0usize; 4]);
        const BETWEEN: [u8; 4] = *b",;\t|";
        for b in start {
            match b {
                b'"' => quoted = !quoted,
                b'\n' if !quoted => {
                    lines.push(std::mem::take(&mut counts));
                    if lines.len() == 20 {
                        break;
                    }
                }
                b if !quoted => BETWEEN.iter().position(|x| x == b).into_iter().for_each(|i| counts[i] += 1),
                _ => {}
            }
        }
        if lines.is_empty() {
            lines.push(counts);
        }
        let same = |i: usize| lines.iter().filter(|l| l[i] == lines[0][i]).count();
        let best = (0..4).filter(|i| lines[0][*i] > 0).max_by_key(|i| (same(*i), lines[0][*i]));
        Form::Csv { between: best.map_or(b',', |i| BETWEEN[i]) }
    }
}

/// Reads CSV row by row.
pub struct Csv<R> {
    from: R,
    between: u8,
    /// How many lines were read, for messages.
    pub line: u64,
}
impl<R: BufRead> Csv<R> {
    pub fn new(mut from: R, between: u8) -> Result<Csv<R>> {
        let start = from.fill_buf().map_err(|e| e.to_string())?;
        if start.starts_with(b"\xef\xbb\xbf") {
            from.consume(3);
        }
        Ok(Csv { from, between, line: 0 })
    }
    /// The next row. Lines with nothing in them are left out, because many programs end a file with one.
    pub fn row(&mut self) -> Result<Option<Row>> {
        loop {
            let mut line = vec![];
            if self.from.read_until(b'\n', &mut line).map_err(|e| e.to_string())? == 0 {
                return Ok(None);
            }
            self.line += 1;
            if line.iter().all(|b| *b == b'\n' || *b == b'\r') {
                continue;
            }
            let begin = self.line;
            // A line that ends inside of quotes goes on in the next one.
            let quotes = |part: &[u8]| part.iter().filter(|b| **b == b'"').count() % 2 == 1;
            let mut inside = quotes(&line);
            while inside {
                let seen = line.len();
                if seen > MOST || self.from.read_until(b'\n', &mut line).map_err(|e| e.to_string())? == 0 {
                    return Err(format!("In line {begin} begins a quote that never ends"));
                }
                inside ^= quotes(&line[seen..]);
                self.line += 1;
            }
            let mut end = line.len();
            if line.ends_with(b"\n") {
                end -= 1;
            }
            if line[..end].ends_with(b"\r") {
                end -= 1;
            }
            return self.split(&line[..end], begin).map(Some);
        }
    }
    fn split(&self, line: &[u8], at: u64) -> Result<Row> {
        let text = |b: Vec<u8>| String::from_utf8(b).map_err(|_| format!("Line {at} isn't written in UTF-8"));
        let (mut row, mut i) = (vec![], 0);
        loop {
            if line.get(i) == Some(&b'"') {
                let mut v = vec![];
                i += 1;
                loop {
                    match (line.get(i), line.get(i + 1)) {
                        (Some(b'"'), Some(b'"')) => {
                            v.push(b'"');
                            i += 2;
                        }
                        (Some(b'"'), _) => break,
                        (Some(b), _) => {
                            v.push(*b);
                            i += 1;
                        }
                        (None, _) => return Err(format!("In line {at} begins a quote that never ends")),
                    }
                }
                i += 1;
                if line.get(i).is_some_and(|b| *b != self.between) {
                    return Err(format!("In line {at}, something stands behind a value in quotes"));
                }
                row.push(Some(text(v)?));
            } else {
                let end = line[i..].iter().position(|b| *b == self.between).map_or(line.len(), |n| i + n);
                row.push(if end == i { None } else { Some(text(line[i..end].to_vec())?) });
                i = end;
            }
            if i >= line.len() {
                return Ok(row);
            }
            i += 1;
            if i == line.len() {
                row.push(None);
                return Ok(row);
            }
        }
    }
}

/// Reads JSON object by object: a list of them, or one after the other.
pub struct Json<R> {
    from: R,
    pub object: u64,
    /// Whether a list has begun and not ended yet.
    list: bool,
}
/// One object, with each value as it stands in the file, so that no number is rounded.
pub type Fields = Vec<(String, Box<RawValue>)>;
impl<R: BufRead> Json<R> {
    pub fn new(from: R) -> Json<R> {
        Json { from, object: 0, list: false }
    }
    /// The bytes of the next object. It only looks for its end, and serde checks what is in it.
    fn cut(&mut self) -> Result<Option<Vec<u8>>> {
        let (mut out, mut deep, mut quoted, mut escaped) = (vec![], 0u32, false, false);
        loop {
            let some = self.from.fill_buf().map_err(|e| e.to_string())?;
            if some.is_empty() {
                return match deep {
                    0 if self.list => Err(format!("The list breaks off behind object {}, so this file isn't whole", self.object)),
                    0 => Ok(None),
                    _ => Err(format!("Object {} never ends", self.object + 1)),
                };
            }
            let mut used = 0;
            for b in some {
                used += 1;
                if deep == 0 {
                    match b {
                        b'{' => {
                            deep = 1;
                            out.push(*b);
                        }
                        b'[' | b']' => self.list = *b == b'[',
                        b',' => {}
                        b if b.is_ascii_whitespace() || [0xef, 0xbb, 0xbf].contains(b) => {}
                        _ => return Err("This isn't a list of JSON objects, nor one in each line".into()),
                    }
                    continue;
                }
                out.push(*b);
                match b {
                    _ if escaped => escaped = false,
                    b'\\' if quoted => escaped = true,
                    b'"' => quoted = !quoted,
                    b'{' | b'[' if !quoted => deep += 1,
                    b'}' | b']' if !quoted => deep -= 1,
                    _ => {}
                }
                if deep == 0 {
                    break;
                }
            }
            self.from.consume(used);
            if deep == 0 && !out.is_empty() {
                return Ok(Some(out));
            }
            if out.len() > MOST {
                return Err(format!("Object {} is too large", self.object + 1));
            }
        }
    }
    pub fn fields(&mut self) -> Result<Option<Fields>> {
        struct InOrder;
        impl<'de> Visitor<'de> for InOrder {
            type Value = Fields;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> std::result::Result<Fields, A::Error> {
                let (mut out, mut places): (Fields, HashMap<String, usize>) = (vec![], HashMap::new());
                while let Some((k, v)) = all.next_entry::<String, Box<RawValue>>()? {
                    // The last one counts, as everywhere.
                    match places.get(&k) {
                        Some(i) => out[*i].1 = v,
                        None => {
                            places.insert(k.clone(), out.len());
                            out.push((k, v));
                        }
                    }
                }
                Ok(out)
            }
        }
        let Some(bytes) = self.cut()? else { return Ok(None) };
        self.object += 1;
        let mut d = serde_json::Deserializer::from_slice(&bytes);
        d.deserialize_map(InOrder).map(Some).map_err(|e| format!("Object {} can't be read: {e}", self.object))
    }
}
/// A JSON value as a database takes it: a text without its quotes, and everything else as it stands.
pub fn plain(v: &RawValue) -> Result<Option<String>> {
    let t = v.get().trim();
    if t == "null" {
        Ok(None)
    } else if t.starts_with('"') {
        // Half of a letter, such as `\ud83c` alone, is no text.
        serde_json::from_str(t).map(Some).map_err(|e| format!("The text {} can't be read: {e}", t.chars().take(40).collect::<String>()))
    } else {
        Ok(Some(t.to_string()))
    }
}

/// Writes a row as CSV. An empty text has quotes, so that it isn't NULL.
pub fn write_csv(to: &mut dyn Write, row: &[Option<String>]) -> std::io::Result<()> {
    for (i, v) in row.iter().enumerate() {
        if i > 0 {
            to.write_all(b",")?;
        }
        match v {
            None => {}
            Some(v) if v.is_empty() || v.contains([',', '"', '\r', '\n']) => write!(to, "\"{}\"", v.replace('"', "\"\""))?,
            Some(v) => to.write_all(v.as_bytes())?,
        }
    }
    // A single NULL would be a line with nothing in it, which nobody reads as a row.
    to.write_all(if row.len() == 1 && row[0].is_none() { b",\r\n" } else { b"\r\n" })
}

/// Opens a file, and says what is in it.
pub fn open(path: &std::path::Path) -> Result<(Form, std::io::BufReader<std::fs::File>)> {
    let failed = |e: std::io::Error| format!("{} can't be read: {e}", path.display());
    let mut start = vec![];
    std::fs::File::open(path).map_err(failed)?.take(64 << 10).read_to_end(&mut start).map_err(failed)?;
    if start.starts_with(&[0xff, 0xfe]) || start.starts_with(&[0xfe, 0xff]) || start.contains(&0) {
        return Err(format!("{} isn't written in UTF-8. Save it as \"CSV UTF-8\" first", path.display()));
    }
    Ok((Form::of(&start), std::io::BufReader::with_capacity(256 << 10, std::fs::File::open(path).map_err(failed)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(t: &str) -> Result<Vec<Row>> {
        let Form::Csv { between } = Form::of(t.as_bytes()) else { panic!("{t} isn't seen as CSV") };
        let mut c = Csv::new(t.as_bytes(), between)?;
        let mut all = vec![];
        while let Some(r) = c.row()? {
            all.push(r);
        }
        Ok(all)
    }
    fn s(t: &str) -> Option<String> {
        Some(t.into())
    }

    #[test]
    fn what_is_broken_off_is_no_whole() {
        let read = |t: &str| {
            let mut j = Json::new(t.as_bytes());
            let mut n = 0;
            loop {
                match j.fields() {
                    Ok(Some(f)) => f.iter().try_for_each(|f| plain(&f.1).map(drop)).map(|()| n += 1)?,
                    Ok(None) => return Ok(n),
                    Err(e) => return Err(e),
                }
            }
        };
        assert_eq!(read("[{\"a\": 1}, {\"a\": 2}]"), Ok(2));
        assert_eq!(read("{\"a\": 1}\n{\"a\": 2}\n"), Ok(2));
        assert!(read("[{\"a\": 1},").unwrap_err().contains("breaks off"));
        assert!(read("[{\"a\": 1}, {\"a\"").unwrap_err().contains("never ends"));
        assert!(read("[{\"a\": \"cut \\ud83c\"}]").unwrap_err().contains("can't be read"));
        assert_eq!(read("[{\"a\": \"whole \\ud83c\\udf4e\"}]"), Ok(1));
    }

    #[test]
    fn csv_is_read_with_all_its_ways() {
        assert_eq!(csv("a,b\r\n1,\"x, \"\"y\"\"\"\r\n").unwrap(), [[s("a"), s("b")], [s("1"), s("x, \"y\"")]]);
        assert_eq!(
            csv("a;b;c\n1;\"\";\n\n;2,5;x").unwrap(),
            [vec![s("a"), s("b"), s("c")], vec![s("1"), s(""), None], vec![None, s("2,5"), s("x")]]
        );
        assert_eq!(csv("\u{feff}a\tb\n\"two\nlines\"\t'\n").unwrap(), [[s("a"), s("b")], [s("two\nlines"), s("'")]]);
        assert_eq!(csv("one\n1\n\"\"\n").unwrap(), [[s("one")], [s("1")], [s("")]]);
        assert!(csv("a,b\n1,\"never").unwrap_err().contains("line 2"));
        assert!(csv("a,b\n1,\"x\"y\n").unwrap_err().contains("line 2"));
        assert_eq!(csv("").unwrap(), Vec::<Row>::new());
        assert_eq!(csv("a,\"b;b;b\"\n1,2\n").unwrap()[0].len(), 2, "what stands in quotes doesn't count");
    }

    #[test]
    fn what_is_written_is_read_again() {
        let rows: Vec<Row> =
            vec![vec![None, s(""), s("a,b"), s("\"q\""), s("x\r\ny"), s(" "), s("ü🍎"), s("\\N"), s("NULL")], vec![None; 9]];
        let mut out = vec![];
        rows.iter().for_each(|r| write_csv(&mut out, r).unwrap());
        write_csv(&mut out, &[None]).unwrap();
        let read = csv(std::str::from_utf8(&out).unwrap()).unwrap();
        assert_eq!(read[..2], rows[..]);
    }

    #[test]
    fn json_is_read_object_by_object() {
        for t in [
            "[{\"a\": 1.10, \"b\": \"x}\\\"\"}, {\"b\": null, \"a\": 12345678901234567890}]",
            "{\"a\": 1.10, \"b\": \"x}\\\"\"}\n{\"b\": null, \"a\": 12345678901234567890}\n",
        ] {
            assert_eq!(Form::of(t.as_bytes()), Form::Json);
            // One byte at a time, as a slow file would come.
            let mut j = Json::new(std::io::BufReader::with_capacity(1, t.as_bytes()));
            let mut all = vec![];
            while let Some(o) = j.fields().unwrap() {
                all.push(o.iter().map(|(k, v)| (k.clone(), plain(v).unwrap())).collect::<Vec<_>>());
            }
            assert_eq!(
                all,
                [[("a".to_string(), s("1.10")), ("b".into(), s("x}\""))], [("b".into(), None), ("a".into(), s("12345678901234567890"))]],
                "{t}"
            );
        }
        let bad = |t: &str| Json::new(t.as_bytes()).fields().unwrap_err();
        assert!(
            bad("[1, 2]").contains("list of JSON objects")
                && bad("[{\"a\": }]").contains("Object 1")
                && bad("[{\"a\": 1").contains("never ends")
        );
    }
}
