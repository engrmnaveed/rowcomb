//! Writes a table or an answer to a file, row by row. What is saved here can be brought in again, and is the same then.
use crate::{
    App, Result, VERSION,
    data::{MOST_ROWS, Who},
    files::write_csv,
};
use rowcomb_drivers::{Driver, Table, Window};
use rowcomb_reach::address::Kind;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
};

/// So many rows are asked for at once. Where only places can be counted, more, because each window begins at the first row again.
const WINDOW: usize = 5_000;
const BY_PLACE: usize = 50_000;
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
fn as_json(db: &dyn Driver, of: Kind, kind: &str, v: &str) -> String {
    if let Some(own) = db.as_json(v) {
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
    fn row(&mut self, db: &dyn Driver, of: Kind, columns: &[String], kinds: &[String], row: &[Option<String>]) -> std::io::Result<()> {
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
            let v = v.as_ref().map_or("null".into(), |v| as_json(db, of, &kinds[i], v));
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

/// What is saved.
pub enum What<'a> {
    Table(&'a str, Option<&'a str>),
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
                r.rows.iter().try_for_each(|row| out.row(&*db, of, &r.columns, &r.kinds, row)).map_err(failed)?;
                more = r.more;
            }
            What::Table(t, filter) => {
                let t = self.find_table(&db.tables()?, t)?;
                let window = Window { filter: filter.map(String::from), ..Window::default() };
                // All of it as it was at one moment, where the database can do that.
                let still = db.hold_still().is_ok();
                let done = table(&mut *db, of, &t, &window, &mut out, news);
                if still {
                    db.rest()?;
                }
                done?;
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

fn table(db: &mut dyn Driver, of: Kind, t: &Table, w: &Window, out: &mut Out, news: &mut dyn FnMut(u64)) -> Result<()> {
    let failed = |e: std::io::Error| format!("The file can't be written: {e}");
    let by_place = t.key.is_empty();
    let limit = if by_place { BY_PLACE } else { WINDOW };
    // Documents don't all have the same fields, and CSV names them in its first line. So they are looked at once more.
    let mut columns: Vec<String> = vec![];
    if of == Kind::Mongo && !out.json {
        windows(db, t, w, limit, &mut |_, r| {
            columns.extend(r.columns.iter().filter(|c| !columns.contains(c)).cloned().collect::<Vec<_>>());
            Ok(())
        })?;
    }
    let fixed = !columns.is_empty();
    let mut begun = false;
    windows(db, t, w, limit, &mut |db, r| {
        if !begun {
            out.head(if fixed { &columns } else { &r.columns }).map_err(failed)?;
            begun = true;
        }
        let at: Vec<Option<usize>> = columns.iter().map(|c| r.columns.iter().position(|x| x == c)).collect();
        for row in &r.rows {
            if fixed {
                let row: Vec<_> = at.iter().map(|i| i.and_then(|i| row[i].clone())).collect();
                out.row(db, of, &columns, &vec![String::new(); columns.len()], &row).map_err(failed)?;
            } else {
                out.row(db, of, &r.columns, &r.kinds, &row[..r.columns.len()]).map_err(failed)?;
            }
        }
        news(out.rows);
        Ok(())
    })
}
/// Goes through a whole table. Rows come at least once, so that an empty table has its columns as well.
fn windows(
    db: &mut dyn Driver,
    t: &Table,
    w: &Window,
    limit: usize,
    each: &mut dyn FnMut(&dyn Driver, &rowcomb_drivers::Rows) -> Result<()>,
) -> Result<()> {
    let mut after: Vec<String> = vec![];
    loop {
        let r = db.rows(t, &Window { after: after.clone(), limit, ..w.clone() })?;
        if r.cut {
            return Err(format!("{} holds values that are too long to be saved whole", t.shown()));
        }
        each(db, &r)?;
        let Some(last) = r.rows.last().filter(|_| r.more) else { return Ok(()) };
        after = if t.key.is_empty() {
            vec![last.last().cloned().flatten().ok_or("The place of a row isn't known")?]
        } else {
            t.key
                .iter()
                .map(|k| r.columns.iter().position(|c| c == k).and_then(|i| last[i].clone()).ok_or("The key of a row isn't known"))
                .collect::<std::result::Result<_, _>>()?
        };
    }
}
const _: () = assert!(MOST_ROWS < WINDOW);
