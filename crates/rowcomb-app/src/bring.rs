//! Bringing rows in from a file, into a table that is there or a new one. The whole file is looked at first, and then it is written as one
//! step after a checkpoint: all of it, or nothing.
use crate::{
    App, Result, VERSION,
    files::{self, Csv, Form, Json, Row},
    memory::about,
    record::now,
};
use rowcomb_drivers::{Run, Table, sqlite};
use rowcomb_memory::Kind as Why;
use rowcomb_reach::{Database, address::Kind};
use serde_json::{Value, json};
use std::{collections::HashMap, fs::File, io::BufReader, path::Path};

/// More columns than any table takes.
const MOST_COLUMNS: usize = 1600;

/// What a column of the file holds, so far.
#[derive(Clone, Debug, Default)]
struct Seen {
    name: String,
    nulls: bool,
    longest: usize,
    /// Digits before and after the point of the longest number.
    digits: (usize, usize),
    /// What every value until now could be.
    not: Not,
    any: bool,
}
#[derive(Clone, Debug, Default)]
struct Not {
    whole: bool,
    number: bool,
    truth: bool,
    day: bool,
    moment: bool,
    json: bool,
}
impl Seen {
    fn add(&mut self, v: &Option<String>, structured: bool) {
        let Some(v) = v else {
            self.nulls = true;
            return;
        };
        self.any = true;
        self.longest = self.longest.max(v.chars().count());
        let digits = v.strip_prefix('-').unwrap_or(v);
        let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
        let only = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
        // `007` is no number, and neither is what has more digits than the database can keep.
        let number = !whole.is_empty() && only(whole) && only(part) && (whole == "0" || !whole.starts_with('0')) && !digits.ends_with('.');
        self.not.number |= !number;
        self.not.whole |= !number || digits.contains('.') || v.parse::<i64>().is_err();
        if number {
            self.digits = (self.digits.0.max(whole.len()), self.digits.1.max(part.len()));
        }
        self.not.truth |= !["true", "false"].contains(&v.as_str());
        let shape: String = v.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
        self.not.day |= shape != "0000-00-00";
        let time = shape.strip_prefix("0000-00-00").and_then(|r| r.strip_prefix([' ', 'T'])).and_then(|r| r.strip_prefix("00:00:00"));
        self.not.moment |=
            !time.is_some_and(|r| r.is_empty() || r.strip_prefix('.').is_some_and(|d| !d.is_empty() && d.len() <= 6 && only(d)));
        self.not.json |= !structured;
    }
    /// A type that takes every value of this column.
    fn kind(&self, of: Kind, key: bool) -> String {
        let n = &self.not;
        let text = || match of {
            Kind::MySql if key || self.longest <= 255 => format!("varchar({})", if key { self.longest.max(64) } else { 255 }),
            Kind::MySql => "longtext".into(),
            _ => "text".into(),
        };
        let (before, after) = self.digits;
        match of {
            _ if !self.any => text(),
            Kind::Sqlite if !n.whole => "integer".into(),
            Kind::Sqlite if !n.number && before + after <= 15 => "real".into(),
            Kind::Sqlite => "text".into(),
            _ if !n.whole => "bigint".into(),
            Kind::Postgres if !n.number => "numeric".into(),
            Kind::MySql if !n.number && before + after <= 65 && after <= 30 => format!("decimal({}, {after})", before + after),
            Kind::DuckDb if !n.number && before + after <= 38 => format!("decimal({}, {after})", before + after),
            Kind::Postgres | Kind::DuckDb if !n.truth => "boolean".into(),
            _ if !n.day => "date".into(),
            Kind::Postgres | Kind::DuckDb if !n.moment => "timestamp".into(),
            Kind::MySql if !n.moment => "datetime(6)".into(),
            Kind::Postgres if !n.json => "jsonb".into(),
            Kind::MySql | Kind::DuckDb if !n.json => "json".into(),
            _ => text(),
        }
    }
}

/// Rows of a file, one by one, with the columns that they belong to.
enum From {
    Csv(Csv<BufReader<File>>, usize, For),
    /// The names of all fields.
    Json(Json<BufReader<File>>, HashMap<String, usize>, For),
}
/// Which database the rows are for, and which type each value gets there, as far as that is known.
struct For(Kind, Vec<String>);
impl For {
    fn value(&self, i: usize, v: String, quoted: bool) -> Result<String> {
        // There a value has a type of its own, and says so with a mark. A text of the file that looks like one is none.
        if self.0 == Kind::Sqlite { sqlite::given(&v, self.1.get(i).map_or("", |k| k), quoted) } else { Ok(v) }
    }
}
impl From {
    fn next(&mut self) -> Result<Option<Row>> {
        match self {
            From::Csv(c, n, to) => {
                let Some(mut row) = c.row()? else { return Ok(None) };
                if row.len() > *n && row[*n..].iter().any(Option::is_some) {
                    return Err(format!("Line {} has {} values, and there are only {n} columns", c.line, row.len()));
                }
                // It could be a text that goes on in the next line without having quotes, and then all of this would go wrong.
                if row.len() < *n {
                    return Err(format!("Line {} has only {} of {n} values. A text with several lines needs quotes", c.line, row.len()));
                }
                row.truncate(*n);
                let one = |(i, v): (usize, Option<String>)| v.map(|v| to.value(i, v, false)).transpose();
                row.into_iter().enumerate().map(one).collect::<Result<Row>>().map(Some).map_err(|e| format!("Line {}: {e}", c.line))
            }
            From::Json(j, at, to) => {
                let Some(fields) = j.fields()? else { return Ok(None) };
                let mut row: Row = vec![None; at.len()];
                for (name, v) in fields {
                    let raw = v.get().trim();
                    let i = *at.get(&name).ok_or_else(|| format!("The file has changed, and holds a field {name} now"))?;
                    row[i] = match to.0 {
                        // It tells `"5"` from `5` by the quotes, and a field that is null from one that isn't there.
                        Kind::Mongo => Some(raw.to_string()),
                        _ => files::plain(&v)
                            .and_then(|p| p.map(|p| to.value(i, p, raw.starts_with('"'))).transpose())
                            .map_err(|e| format!("Object {}: {e}", j.object))?,
                    };
                }
                Ok(Some(row))
            }
        }
    }
}

/// What was seen when the whole file was read once.
struct Look {
    form: Form,
    columns: Vec<Seen>,
    rows: u64,
    first: Vec<Row>,
}
/// The names in the first line of a CSV file.
fn named_in(line: Row) -> Vec<String> {
    let one =
        |(i, n): (usize, Option<String>)| n.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or(format!("column {}", i + 1));
    line.into_iter().enumerate().map(one).collect()
}
fn look(path: &Path) -> Result<Look> {
    let (form, from) = files::open(path)?;
    let (mut columns, mut rows, mut first): (Vec<Seen>, u64, Vec<Row>) = (vec![], 0, vec![]);
    let named = |name: String| Seen { name, ..Seen::default() };
    match form {
        Form::Csv { between } => {
            let mut c = Csv::new(from, between)?;
            let Some(names) = c.row()? else { return Err("There is nothing in this file".into()) };
            for n in named_in(names) {
                if columns.iter().any(|c| c.name == n) {
                    return Err(format!("Two columns of this file are called {n}. Its first line has to name each one"));
                }
                columns.push(named(n));
            }
            let mut all = From::Csv(c, columns.len(), For(Kind::Unknown, vec![]));
            while let Some(row) = all.next()? {
                columns.iter_mut().zip(&row).for_each(|(c, v)| c.add(v, false));
                rows += 1;
                if first.len() < 20 {
                    first.push(row);
                }
            }
        }
        Form::Json => {
            let mut j = Json::new(from);
            let mut places: HashMap<String, usize> = HashMap::new();
            while let Some(fields) = j.fields()? {
                let mut row: Row = vec![None; columns.len()];
                let mut there = vec![false; columns.len()];
                for (name, v) in fields {
                    let i = places.get(&name).copied().unwrap_or_else(|| {
                        places.insert(name.clone(), columns.len());
                        // Those before it had no such field.
                        columns.push(Seen { nulls: rows > 0, ..named(name) });
                        row.push(None);
                        there.push(true);
                        columns.len() - 1
                    });
                    if i >= MOST_COLUMNS {
                        return Err("These objects have too many different fields for a table".into());
                    }
                    let t = v.get().trim();
                    let value = files::plain(&v).map_err(|e| format!("Object {}: {e}", j.object))?;
                    columns[i].add(&value, t.starts_with(['{', '[']));
                    // A text that looks like a number was meant as a text.
                    if t.starts_with('"') {
                        (columns[i].not.whole, columns[i].not.number, columns[i].not.truth) = (true, true, true);
                    }
                    (row[i], there[i]) = (value, true);
                }
                there.iter().zip(&mut columns).filter(|(t, _)| !**t).for_each(|(_, c)| c.nulls = true);
                rows += 1;
                if first.len() < 20 {
                    first.push(row);
                }
            }
            let n = columns.len();
            first.iter_mut().for_each(|r| r.resize(n, None));
        }
    }
    if rows == 0 {
        return Err("There are no rows in this file".into());
    }
    Ok(Look { form, columns, rows, first })
}
const CHANGED: &str = "The file has changed since it was looked at, so nothing was written";
fn again(path: &Path, l: &Look, to: For) -> Result<From> {
    let (form, from) = files::open(path)?;
    if form != l.form {
        return Err(CHANGED.into());
    }
    Ok(match form {
        Form::Csv { between } => {
            let mut c = Csv::new(from, between)?;
            // With the columns in another order, every value would land in a wrong one.
            if c.row()?.map(named_in).is_none_or(|n| n.iter().ne(l.columns.iter().map(|c| &c.name))) {
                return Err(CHANGED.into());
            }
            From::Csv(c, l.columns.len(), to)
        }
        Form::Json => From::Json(Json::new(from), l.columns.iter().enumerate().map(|(i, c)| (c.name.clone(), i)).collect(), to),
    })
}

fn quoted(kind: Kind, name: &str) -> String {
    let plain = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit());
    // Words such as `order` need quotes as well, so only names of two words go without them.
    if plain && name.contains('_') {
        return name.into();
    }
    if kind == Kind::MySql { format!("`{}`", name.replace('`', "``")) } else { format!("\"{}\"", name.replace('"', "\"\"")) }
}
/// How a table for these rows is made. The person sees it, and can change it.
fn made(kind: Kind, table: &str, l: &Look) -> String {
    let key = l.columns.iter().position(|c| c.name.eq_ignore_ascii_case("id") && !c.nulls && c.any);
    let lines = l.columns.iter().enumerate().map(|(i, c)| {
        let end = if key == Some(i) {
            " primary key"
        } else if c.nulls {
            ""
        } else {
            " not null"
        };
        format!("  {} {}{end}", quoted(kind, &c.name), c.kind(kind, key == Some(i)))
    });
    format!("create table {} (\n{}\n)", quoted(kind, table), lines.collect::<Vec<_>>().join(",\n"))
}

/// Where the rows go.
pub enum Into<'a> {
    Table(&'a str),
    /// A new one with this name. The statement that makes it can come from the person.
    New(&'a str, Option<&'a str>),
}

impl App {
    /// Which column of the table each column of the file goes to. `leave` names those that go nowhere.
    fn fit(&self, t: &Table, l: &Look, leave: &[String]) -> Result<Vec<Option<String>>> {
        let mut taken = vec![];
        for c in &l.columns {
            if leave.contains(&c.name) {
                taken.push(None);
                continue;
            }
            let found =
                t.columns.iter().find(|x| x.name == c.name).or_else(|| t.columns.iter().find(|x| x.name.eq_ignore_ascii_case(&c.name)));
            // A collection takes every field.
            let name = match found {
                Some(x) if x.generated => {
                    return Err(format!("The database works out {} itself, so it can't be brought in. Leave it out", x.name));
                }
                Some(x) => x.name.clone(),
                None if t.kind == "collection" => c.name.clone(),
                None => {
                    let own = t.columns.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
                    return Err(format!(
                        "{} has no column {}. Its columns are: {own}. Leave this one out, or name it like one of them",
                        t.shown(),
                        c.name
                    ));
                }
            };
            if taken.contains(&Some(name.clone())) {
                return Err(format!("Two columns of the file would go to {name}"));
            }
            taken.push(Some(name));
        }
        if taken.iter().all(Option::is_none) {
            return Err("Nothing of this file would be brought in".into());
        }
        Ok(taken)
    }

    fn may_bring(&self, name: &str) -> Result<Database> {
        let d = self.fresh(name)?;
        self.may_change(&d)?;
        if d.address.kind == Kind::Redis {
            return Err("Redis has no tables that rows could be brought into".into());
        }
        Ok(d)
    }

    /// What would happen, without writing anything.
    pub fn look_at_file(&self, name: &str, path: &Path, into: &Into, leave: &[String]) -> Result<Value> {
        let d = self.may_bring(name)?;
        let l = look(path)?;
        let mut db = self.open(&d)?;
        let mut too_large = false;
        let (table, statement, goes) = match into {
            Into::Table(t) => {
                let t = self.find_table(&db.tables()?, t)?;
                let goes = self.fit(&t, &l, leave);
                too_large = t.bytes > self.large_from;
                (t.shown(), None, goes)
            }
            Into::New(n, own) => {
                if db.tables()?.iter().any(|t| t.shown() == *n) {
                    return Err(format!("There is a table {n} already"));
                }
                let statement =
                    if d.address.kind == Kind::Mongo { None } else { Some(own.map_or_else(|| made(d.address.kind, n, &l), String::from)) };
                (n.to_string(), statement, Ok(l.columns.iter().map(|c| Some(c.name.clone())).collect()))
            }
        };
        let kind = match l.form {
            Form::Json => "JSON".to_string(),
            Form::Csv { between: b',' } => "CSV".into(),
            Form::Csv { between: b'\t' } => "CSV with tabs between the values".into(),
            Form::Csv { between } => format!("CSV with {} between the values", between as char),
        };
        let (goes, why) = goes.map_or_else(|e| (vec![], Some(e)), |g| (g, None));
        Ok(
            json!({"version": VERSION, "database": d.name, "table": table, "form": kind, "rows": l.rows, "columns": l.columns.iter().map(|c| &c.name).collect::<Vec<_>>(),
            "first": l.first, "statement": statement, "goes": goes, "why": why, "too_large": too_large}),
        )
    }

    /// Writes all rows of a file, after a checkpoint. If one doesn't fit, nothing stays, not even a table that was made for them.
    pub fn bring(&self, name: &str, path: &Path, into: &Into, leave: &[String]) -> Result<Value> {
        let d = self.may_bring(name)?;
        let l = look(path)?;
        let before = self.take(&d, Why::Command, "Before a file was brought in", false, &mut |_, _, _| {})?;
        let mut db = self.open(&d)?;
        let there = db.tables()?;
        let mongo = d.address.kind == Kind::Mongo;
        let (t, new) = match into {
            Into::Table(t) => (self.find_table(&there, t)?, false),
            Into::New(n, _) if there.iter().any(|t| t.shown() == *n) => return Err(format!("There is a table {n} already")),
            Into::New(n, _) if mongo => (
                Table {
                    schema: String::new(),
                    name: n.to_string(),
                    kind: "collection".into(),
                    columns: vec![],
                    key: vec!["_id".into()],
                    links: vec![],
                    rows: None,
                    bytes: 0,
                },
                false,
            ),
            Into::New(n, own) => {
                let statement = own.map_or_else(|| made(d.address.kind, n, &l), String::from);
                db.run_one(&statement, Run::Write(None))?;
                // It is final by now, whatever it was.
                self.note("changed by hand", Some(&d.name), Some(&statement), "");
                // The statement may give it another name. If another table is gone, it was no new one, and isn't ours to fill or to drop.
                let mut now = db.tables()?;
                let same = |a: &Table, b: &Table| a.schema == b.schema && a.name == b.name;
                let stay = there.iter().all(|o| now.iter().any(|t| same(t, o)));
                now.retain(|t| !there.iter().any(|o| same(o, t)));
                match now.pop().filter(|t| now.is_empty() && stay && t.holds_rows()) {
                    Some(t) => (t, true),
                    None => {
                        return Err(format!(
                            "This statement did something else than making one table, so no rows were brought in. What it did can be rolled back: {} is the checkpoint from before",
                            before.id
                        ));
                    }
                }
            }
        };
        let done = self.fit(&t, &l, leave).and_then(|goes| {
            let all = goes.clone();
            let (which, columns): (Vec<usize>, Vec<String>) = goes.into_iter().enumerate().filter_map(|(i, g)| Some((i, g?))).unzip();
            let kinds =
                |g: &Option<String>| t.columns.iter().find(|c| Some(&c.name) == g.as_ref()).map_or(String::new(), |c| c.kind.clone());
            let mut from = again(path, &l, For(d.address.kind, all.iter().map(kinds).collect()))?;
            let mut n = 0u64;
            // Before anything is final, it has to be as many rows as there were at the look.
            db.bring(&t, &columns, &mut || {
                let row = from.next().map_err(|e| format!("Nothing was written. {e}"))?;
                n += row.is_some() as u64;
                if n > l.rows || row.is_none() && n < l.rows {
                    return Err(CHANGED.into());
                }
                Ok(row.map(|mut r| which.iter().map(|i| r[*i].take()).collect()))
            })
        });
        if done.is_err() && new {
            // It was made a moment ago for these rows, and nobody else has put anything into it.
            let full = if d.address.kind != Kind::Postgres {
                quoted(d.address.kind, &t.name)
            } else {
                // Without its schema it could be another one, wherever this login looks first.
                format!("{}.{}", quoted(d.address.kind, &t.schema), quoted(d.address.kind, &t.name))
            };
            db.run_one(&format!("drop table {full}"), Run::Write(None))
                .map_err(|e| format!("The rows don't fit, and the new table {} is still there: {e}", t.shown()))?;
        }
        let n = done?;
        drop(db);
        self.note("brought in", Some(&d.name), None, &format!("{n} rows into {}", t.shown()));
        // A trigger of the table can leave some out.
        Ok(
            json!({"version": VERSION, "database": d.name, "table": t.shown(), "rows": n, "left_out": l.rows.saturating_sub(n), "before": about(&before), "at": now()}),
        )
    }
}

/// Files that the page has sent, part by part, because a browser doesn't say where a file is.
impl App {
    fn coming(&self) -> std::path::PathBuf {
        self.places.state.join("incoming")
    }
    /// The file with this name, if it is one that the page has sent.
    pub fn sent(&self, id: &str) -> Result<std::path::PathBuf> {
        let good = (8..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit());
        Some(self.coming().join(id)).filter(|p| good && p.is_file()).ok_or("This file is gone. Choose it again".into())
    }
    /// Takes the next part, or the first one, and says how the file is called here.
    pub fn take_part(&self, id: Option<&str>, part: &[u8]) -> Result<String> {
        const MOST: u64 = 1 << 30;
        const TOGETHER: u64 = 3 << 30;
        let failed = |e: std::io::Error| format!("The file can't be kept here: {e}");
        let dir = self.coming();
        let path = match id {
            Some(id) => self.sent(id)?,
            None => {
                std::fs::create_dir_all(&dir).map_err(failed)?;
                #[cfg(unix)]
                std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(failed)?;
                self.drop_left_behind();
                let all = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len());
                if all.sum::<u64>() > TOGETHER {
                    return Err("Too many files are waiting to be brought in. Close the windows that they were chosen in".into());
                }
                let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                dir.join(format!("{:024x}{:08x}", time.as_nanos(), std::process::id()))
            }
        };
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(failed)?;
        if f.metadata().map_err(failed)?.len() + part.len() as u64 > MOST {
            let _ = std::fs::remove_file(&path);
            return Err("This file is too large for the page. In a terminal: rowcomb bring".into());
        }
        std::io::Write::write_all(&mut f, part).map_err(failed)?;
        let id = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.coming_in.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone());
        Ok(id)
    }
    /// Copies of a page or a program that ended without saying so. Whoever still needs one has touched it in the last hours.
    pub fn drop_left_behind(&self) {
        const HOURS: u64 = 3 * 3600;
        for e in std::fs::read_dir(self.coming()).into_iter().flatten().flatten() {
            let rest = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if rest.is_some_and(|t| t.as_secs() > HOURS) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    /// All that came to this program, when it ends.
    pub fn drop_all_sent(&self) {
        let all = std::mem::take(&mut *self.coming_in.lock().unwrap_or_else(|e| e.into_inner()));
        all.iter().for_each(|id| self.drop_sent(id));
    }
    pub fn drop_sent(&self, id: &str) {
        if let Ok(p) = self.sent(id) {
            let _ = std::fs::remove_file(p);
        }
    }
    /// The same as `bring`, for the user in a terminal, after a look and a yes.
    pub fn bring_by_hand(
        &self,
        name: &str,
        path: &Path,
        into: &Into,
        leave: &[String],
        person: &mut dyn crate::labels::Person,
    ) -> Result<crate::Answer> {
        let command = format!("rowcomb bring {name} <table> {}", path.display());
        if !person.is_there() {
            return Err(format!("Only a person can do this, in their own terminal: {command}"));
        }
        let look = self.look_at_file(name, path, into, leave)?;
        if let Some(why) = look["why"].as_str() {
            return Err(why.into());
        }
        let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        let mut what = format!(
            "{} rows of {} go into {} of {name}, into the columns {}.",
            look["rows"],
            look["form"].as_str().unwrap_or(""),
            look["table"].as_str().unwrap_or(""),
            list(&look["goes"])
        );
        if let Some(s) = look["statement"].as_str() {
            what += &format!("\nThe table is made first:\n{s}");
        }
        what += if look["too_large"] == true {
            "\nThis table is too large to be copied, so there is no way back with Rowcomb. If one row doesn't fit, nothing is written."
        } else {
            "\nA checkpoint is taken before that, so it can be rolled back. If one row doesn't fit, nothing is written."
        };
        crate::labels::confirm(person, &what, &self.fresh(name)?, &command)?;
        let done = self.bring(name, path, into, leave)?;
        let left = done["left_out"]
            .as_u64()
            .filter(|n| *n > 0)
            .map(|n| format!(" The database left {n} out, as a trigger can do."))
            .unwrap_or_default();
        let text = format!(
            "{} rows are in {} now.{left} To take them back: rowcomb rollback {name} --since {}",
            done["rows"],
            done["table"].as_str().unwrap_or(""),
            done["before"]["id"].as_str().unwrap_or("")
        );
        Ok(crate::Answer { json: done, text })
    }
}
