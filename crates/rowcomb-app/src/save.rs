//! Writes a table or an answer to a file, row by row. What is saved here can be brought in again, and is the same then.
use crate::{App, Result, VERSION, data::Who, files::write_csv};
use rowcomb_drivers::{Driver, Table, Window, mongo};
use rowcomb_reach::address::Kind;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
};

/// An answer is held as a whole, so it has an end.
const MOST_OF_AN_ANSWER: usize = 100_000;

/// SQLite's values say of which type they are where that isn't clear. Other programs don't know these marks, so they go, unless what follows
/// would then be read as one.
fn unmarked(v: &str) -> &str {
    ["\\i", "\\r", "\\t"].iter().find_map(|m| v.strip_prefix(m)).filter(|rest| !rest.starts_with('\\')).unwrap_or(v)
}
fn is_number(v: &str) -> bool {
    let d = v.strip_prefix('-').unwrap_or(v);
    let (n, e) = d.split_once(['e', 'E']).map_or((d, "0"), |(n, e)| (n, e.trim_start_matches(['+', '-'])));
    let (whole, part) = n.split_once('.').unwrap_or((n, "0"));
    let only = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    only(whole) && only(part) && only(e) && (whole == "0" || !whole.starts_with('0'))
}
/// A value as JSON. What the database keeps as a number is one, with every digit it has.
fn as_json(of: Kind, kind: &str, v: &str) -> String {
    if let Some(own) = (of == Kind::Mongo).then(|| mongo::as_json(v)).flatten() {
        return own;
    }
    let low = kind.to_ascii_lowercase();
    let inside = low.trim_start_matches("nullable(").trim_start_matches("lowcardinality(");
    let has = |all: &[&str]| all.iter().any(|w| inside.starts_with(w));
    let text = |t: &str| Value::from(t).to_string();
    if of == Kind::Sqlite {
        // It says with each value what it is, whatever its column wants.
        return match v.get(..2) {
            Some("\\i" | "\\r") if is_number(&v[2..]) => v[2..].into(),
            Some("\\i" | "\\r" | "\\t") => text(unmarked(v)),
            _ if is_number(v) && !has(&["text", "varchar", "char", "clob"]) => v.into(),
            _ => text(v),
        };
    }
    let numeric = has(&[
        "int",
        "uint",
        "bigint",
        "smallint",
        "tinyint",
        "mediumint",
        "serial",
        "numeric",
        "decimal",
        "real",
        "double",
        "float",
        "number",
        "hugeint",
        "uhugeint",
        "ubigint",
        "usmallint",
        "utinyint",
    ]) && !has(&["interval"])
        && !inside.contains("[]");
    if numeric && is_number(v) {
        return v.into();
    }
    if has(&["bool"]) && ["t", "f", "true", "false"].contains(&v) {
        return if v.starts_with('t') { "true" } else { "false" }.into();
    }
    // As it stands, so that its numbers keep their digits. Only what can't be confused with a text.
    if has(&["json"]) && v.starts_with(['{', '[']) && serde_json::from_str::<&serde_json::value::RawValue>(v).is_ok() {
        return v.into();
    }
    text(v)
}

struct Out<'a> {
    to: &'a mut dyn Write,
    json: bool,
    rows: u64,
}
impl Out<'_> {
    fn head(&mut self, columns: &[String]) -> std::io::Result<()> {
        if self.json { self.to.write_all(b"[") } else { write_csv(self.to, &columns.iter().map(|c| Some(c.clone())).collect::<Vec<_>>()) }
    }
    fn row(&mut self, of: Kind, columns: &[String], kinds: &[String], row: &[Option<String>]) -> std::io::Result<()> {
        self.rows += 1;
        if !self.json {
            let plain = |v: &Option<String>| v.as_ref().map(|v| if of == Kind::Sqlite { unmarked(v).to_string() } else { v.clone() });
            return write_csv(self.to, &row.iter().map(plain).collect::<Vec<_>>());
        }
        self.to.write_all(if self.rows > 1 { b",\n  {" } else { b"\n  {" })?;
        let mut first = true;
        for (i, v) in row.iter().enumerate() {
            // A field that a document doesn't have isn't the same as one that is null.
            if v.is_none() && of == Kind::Mongo {
                continue;
            }
            let v = v.as_ref().map_or("null".into(), |v| as_json(of, &kinds[i], v));
            write!(self.to, "{}{}: {v}", if first { "" } else { ", " }, Value::from(columns[i].as_str()))?;
            first = false;
        }
        self.to.write_all(b"}")
    }
    fn end(&mut self) -> std::io::Result<()> {
        if self.json {
            self.to.write_all(b"\n]\n")?
        }
        self.to.flush()
    }
}

/// Which rows of a table, in which order, and which of its columns.
#[derive(Clone, Debug, Default)]
pub struct Wish {
    pub filter: Option<String>,
    pub find: Option<String>,
    pub sort: Option<(String, bool)>,
    /// These come first, in this order. All others follow.
    pub first: Vec<String>,
    pub hidden: Vec<String>,
}
impl Wish {
    fn order(&self, all: &[String]) -> Vec<String> {
        let first = self.first.iter().filter(|c| all.contains(c));
        first.chain(all.iter().filter(|c| !self.first.contains(c))).filter(|c| !self.hidden.contains(c)).cloned().collect()
    }
}
/// What is saved.
pub enum What<'a> {
    Table(&'a str, Wish),
    Question(&'a str),
}

impl App {
    /// `news` hears how many rows are written.
    pub fn save(&self, name: &str, what: &What, json: bool, to: &mut dyn Write, who: Who, news: &mut dyn FnMut(u64)) -> Result<Value> {
        let d = self.database(name)?;
        self.may_see(&d, who)?;
        let of = d.address.kind;
        let failed = |e: std::io::Error| format!("The file can't be written: {e}");
        let mut db = self.open(&d)?;
        let mut out = Out { to, json, rows: 0 };
        let mut more = false;
        match what {
            What::Question(q) => {
                let r = db.ask(q, MOST_OF_AN_ANSWER)?;
                out.head(&r.columns).map_err(failed)?;
                r.rows.iter().try_for_each(|row| out.row(of, &r.columns, &r.kinds, row)).map_err(failed)?;
                more = r.more;
            }
            What::Table(t, wish) => {
                let t = self.find_table(&db.tables()?, t)?;
                table(&mut *db, of, &t, wish, &mut out, news)?;
            }
        }
        out.end().map_err(failed)?;
        Ok(json!({"version": VERSION, "database": d.name, "rows": out.rows, "more": more}))
    }

    /// The same into a file, which is only there once it is whole.
    pub fn save_file(&self, name: &str, what: &What, path: &Path, over: bool, who: Who, news: &mut dyn FnMut(u64)) -> Result<Value> {
        let json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !json && !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
            return Err("The name of the file says what it holds, so it ends with .csv or .json".into());
        }
        if path.exists() && !over {
            return Err(format!("{} is there already. To write over it, add --over", path.display()));
        }
        let failed = |e: std::io::Error| format!("{} can't be written: {e}", path.display());
        let open =
            path.with_file_name(format!(".{}.rowcomb-{}", path.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
        let done = fs::File::create(&open)
            .map_err(failed)
            .and_then(|f| self.save(name, what, json, &mut BufWriter::with_capacity(256 << 10, f), who, news));
        let done = done.and_then(|v| fs::rename(&open, path).map(|_| v).map_err(failed));
        if done.is_err() {
            let _ = fs::remove_file(&open);
        }
        done
    }
}

fn table(db: &mut dyn Driver, of: Kind, t: &Table, wish: &Wish, out: &mut Out, news: &mut dyn FnMut(u64)) -> Result<()> {
    let failed = |e: std::io::Error| format!("The file can't be written: {e}");
    let w = Window { filter: wish.filter.clone(), find: wish.find.clone(), sort: wish.sort.clone(), ..Window::default() };
    // Documents don't all have the same fields, and CSV names them in its first line. So they are looked at once more.
    let mut fixed: Option<Vec<String>> = None;
    if of == Kind::Mongo && !out.json {
        let mut all: Vec<String> = vec![];
        db.stream(t, &w, &mut |r| {
            let new: Vec<String> = r.columns.iter().filter(|c| !all.contains(c)).cloned().collect();
            all.extend(new);
            Ok(())
        })?;
        fixed = Some(wish.order(&all));
    }
    let mut begun = false;
    db.stream(t, &w, &mut |r| {
        let columns = fixed.clone().unwrap_or_else(|| wish.order(&r.columns));
        if let Some(late) = r.columns.iter().find(|c| !columns.contains(c) && !wish.hidden.contains(c)) {
            return Err(format!("Somebody has written a document with a new field, {late}, while this was saved. Save it again"));
        }
        if r.cut {
            return Err(format!("{} holds values that are too long to be saved whole", t.shown()));
        }
        if !begun {
            out.head(&columns).map_err(failed)?;
            begun = true;
        }
        let at: Vec<Option<usize>> = columns.iter().map(|c| r.columns.iter().position(|x| x == c)).collect();
        let kinds: Vec<String> = at.iter().map(|i| i.map_or(String::new(), |i| r.kinds[i].clone())).collect();
        for row in &r.rows {
            let row: Vec<_> = at.iter().map(|i| i.and_then(|i| row[i].clone())).collect();
            out.row(of, &columns, &kinds, &row).map_err(failed)?;
        }
        news(out.rows);
        Ok(())
    })
}
