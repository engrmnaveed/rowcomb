//! SQLite: databases that are files.
//!
//! The file belongs to the project, and other programs work with it at the same time. So it is only open while it is needed, looking at it
//! leaves nothing behind, and nothing here ever makes a file that wasn't there, except to put one back.
mod memory;
mod values;

use crate::{
    Column, Driver, Edit, HOURS, Link, Next, Object, Piece, Pieces, Plan, Result, Rights, Rows, Run, Table, Window, counted_window, edit,
    plan,
};
use rowcomb_reach::project::{Head, head_of};
use rusqlite::{
    Connection, OpenFlags,
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::Value,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
pub use values::given;
use values::{Affinity, decode, encode, show};

pub struct Sqlite {
    file: PathBuf,
    /// For looking. It is opened when it is needed.
    look: Option<Connection>,
    /// For putting back. It is there between `begin` and `finish`.
    write: Option<Connection>,
    /// What is known about the tables, as long as the file is the same.
    known: Option<(String, Vec<Table>)>,
    /// How the file was just before the moment that `hold_still` holds.
    still: Option<String>,
    /// How long a question may take.
    pub patience: Duration,
}

pub(crate) fn name(n: &str) -> String {
    format!("\"{}\"", n.replace('"', "\"\""))
}
fn said(e: rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(f.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) =>
        {
            "Another program is writing to it right now. Try again".into()
        }
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::OperationInterrupted => {
            "It took too long and was stopped".into()
        }
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::NotADatabase => {
            "This file is no SQLite database, or it is encrypted".into()
        }
        rusqlite::Error::SqliteFailure(_, Some(why)) => format!("SQLite says: {why}"),
        rusqlite::Error::MultipleStatement => "Only one question at a time".into(),
        e => format!("SQLite says: {e}"),
    }
}

/// Whether the file is in write-ahead mode. A connection that may only read would leave two more files beside such a database.
fn is_write_ahead(file: &Path) -> bool {
    matches!(head_of(file), Head::Is(start) if start[18] == 2)
}
/// A table without a key has places, and three names for them. A column can have taken one of these for itself.
fn place(t: &Table) -> Result<&'static str> {
    let free = |n: &&&str| !t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(n));
    ["rowid", "_rowid_", "oid"]
        .iter()
        .find(free)
        .copied()
        .ok_or(format!("The rows of {} have neither a key nor a place that could be named", t.name))
}

impl Sqlite {
    /// `may_be_gone` is for a file that has checkpoints. Then a missing one counts as empty, and can be put back.
    pub fn connect(file: &Path, may_be_gone: bool) -> Result<Sqlite> {
        if !file.is_file() && !may_be_gone {
            return Err(format!("There is no file {}", file.display()));
        }
        let mut db =
            Sqlite { file: file.to_path_buf(), look: None, write: None, known: None, still: None, patience: Duration::from_secs(30) };
        // Whether it is a database at all shows when something is read.
        db.now()?.query_row("select count(*) from sqlite_master", [], |_| Ok(())).map_err(said)?;
        Ok(db)
    }

    fn open(&self, writing: bool) -> Result<Connection> {
        let base = OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_EXRESCODE;
        let c = if writing {
            Connection::open_with_flags(&self.file, base | OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)
        } else if !self.file.is_file() {
            Connection::open_in_memory()
        } else if is_write_ahead(&self.file) {
            // The file or its folder may be locked against writing. Then nothing can be left behind either.
            Connection::open_with_flags(&self.file, base | OpenFlags::SQLITE_OPEN_READ_WRITE)
                .or_else(|_| Connection::open_with_flags(&self.file, base | OpenFlags::SQLITE_OPEN_READ_ONLY))
        } else {
            Connection::open_with_flags(&self.file, base | OpenFlags::SQLITE_OPEN_READ_ONLY)
        }
        .map_err(said)?;
        c.busy_timeout(Duration::from_secs(10)).map_err(said)?;
        // What a file says about itself must not run anything beyond SQLite's own functions.
        c.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false).map_err(said)?;
        // With no other file attached, a question can't reach other databases, and can't copy this one either.
        c.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0).map_err(said)?;
        if !writing {
            c.pragma_update(None, "query_only", true).map_err(said)?;
        }
        Ok(c)
    }

    /// For a change by hand, with links and triggers as everybody has them.
    fn open_to_change(&mut self) -> Result<Connection> {
        self.look = None;
        if !self.file.is_file() {
            return Err(format!("There is no file {}", self.file.display()));
        }
        let c = self.open(true)?;
        c.pragma_update(None, "foreign_keys", true).map_err(said)?;
        Ok(c)
    }

    fn now(&mut self) -> Result<&mut Connection> {
        if self.write.is_none() && self.look.is_none() {
            self.look = Some(self.open(false)?);
        }
        self.write.as_mut().or(self.look.as_mut()).ok_or("It isn't open".into())
    }

    /// Different when the file was written.
    fn stamp(&self) -> String {
        let mut wal = self.file.clone().into_os_string();
        wal.push("-wal");
        let one = |p: &Path| {
            let m = fs::metadata(p).ok()?;
            let when = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(format!("{} {}", m.len(), when.as_nanos()))
        };
        // An empty log is the same as none. It comes and goes when somebody only looks.
        let log = one(Path::new(&wal)).filter(|w| !w.starts_with("0 "));
        format!("{:?} {log:?}", one(&self.file))
    }

    pub fn tables(&mut self) -> Result<Vec<Table>> {
        let stamp = self.stamp();
        if self.write.is_none()
            && let Some((s, all)) = &self.known
            && *s == stamp
        {
            return Ok(all.clone());
        }
        let c = self.now()?;
        let list = |sql: &str, one: &str| -> Result<Vec<Vec<Value>>> {
            let mut s = c.prepare(sql).map_err(said)?;
            let n = s.column_count();
            let given: Vec<&str> = if one.is_empty() { vec![] } else { vec![one] };
            let all = s.query_map(rusqlite::params_from_iter(given), |r| (0..n).map(|i| r.get(i)).collect()).map_err(said)?;
            all.collect::<rusqlite::Result<_>>().map_err(said)
        };
        let text = |v: &Value| match v {
            Value::Text(t) => t.clone(),
            Value::Integer(i) => i.to_string(),
            _ => String::new(),
        };
        let whole = |v: &Value| if let Value::Integer(i) = v { *i } else { 0 };
        // How much each takes, with its indexes.
        let sizes =
            list("select m.tbl_name, sum(s.pgsize) from dbstat('main', 1) s join sqlite_master m on m.name = s.name group by 1", "")?;
        let mut all = vec![];
        for t in list(
            "select name, type, wr, strict from pragma_table_list where schema = 'main' and type <> 'shadow' and name not like 'sqlite\\_%' escape '\\' order by name",
            "",
        )? {
            let n = text(&t[0]);
            let mut key: Vec<(i64, String, bool)> = vec![];
            let mut columns = vec![];
            // A view on a table that is gone can't be read. Everything else in the database still can.
            let found = match list("select name, type, \"notnull\", dflt_value, pk, hidden from pragma_table_xinfo(?)", &n) {
                Err(_) if text(&t[1]) == "view" => vec![],
                found => found?,
            };
            for x in found {
                let (column, kind, hidden) = (text(&x[0]), text(&x[1]).to_lowercase(), whole(&x[5]));
                if whole(&x[4]) > 0 {
                    // Only this one is never empty by itself.
                    let safe = whole(&x[2]) == 1 || whole(&t[2]) == 1 || kind == "integer";
                    key.push((whole(&x[4]), column.clone(), safe));
                }
                let default = if x[3] == Value::Null { None } else { Some(text(&x[3])) };
                if hidden != 1 {
                    columns.push(Column {
                        name: column,
                        kind,
                        nullable: whole(&x[2]) == 0 && whole(&x[4]) == 0,
                        default,
                        generated: hidden > 1,
                    });
                }
            }
            key.sort();
            // SQLite allows a key to be empty, and several times. Then it names no row.
            for (_, k, safe) in &key {
                if !safe && !list(&format!("select 1 from {} where {} is null limit 1", name(&n), name(k)), "")?.is_empty() {
                    key.clear();
                    break;
                }
            }
            let mut links: Vec<(i64, Link)> = vec![];
            for l in list("select id, \"table\", \"from\", \"to\" from pragma_foreign_key_list(?) order by id, seq", &n)? {
                if links.last().is_none_or(|x| x.0 != whole(&l[0])) {
                    links.push((whole(&l[0]), Link { columns: vec![], to: text(&l[1]), to_columns: vec![] }));
                }
                if let Some((_, link)) = links.last_mut() {
                    link.columns.push(text(&l[2]));
                    link.to_columns.push(text(&l[3]));
                }
            }
            let kind = match text(&t[1]).as_str() {
                "virtual" => "virtual table".to_string(),
                k => k.to_string(),
            };
            let bytes = sizes.iter().find(|s| text(&s[0]) == n).map_or(0, |s| whole(&s[1]));
            // Counting reads the whole table, so in a large one the highest number of a row has to do.
            let rows = match kind.as_str() {
                "table" if bytes < 50 << 20 || whole(&t[2]) == 1 => Some(format!("select count(*) from {}", name(&n))),
                "table" => Some(format!("select max(rowid) from {}", name(&n))),
                _ => None,
            };
            let rows = match rows {
                Some(sql) => list(&sql, "")?.first().map(|r| whole(&r[0])),
                None => None,
            };
            let links = links.into_iter().map(|l| l.1).collect();
            all.push(Table {
                schema: "main".into(),
                name: n,
                kind,
                columns,
                key: key.into_iter().map(|k| k.1).collect(),
                links,
                rows,
                bytes,
            });
        }
        // A link that names no column means the other table's key.
        let keys: Vec<(String, Vec<String>)> = all.iter().map(|t| (t.name.clone(), t.key.clone())).collect();
        for l in all.iter_mut().flat_map(|t| &mut t.links).filter(|l| l.to_columns.iter().all(String::is_empty)) {
            l.to_columns = keys.iter().find(|k| k.0 == l.to).map(|k| k.1.clone()).unwrap_or_default();
        }
        if self.write.is_none() {
            self.known = Some((stamp, all.clone()));
        }
        Ok(all)
    }

    pub fn objects(&mut self) -> Result<Vec<Object>> {
        let sql = "select m.type, m.name, m.tbl_name, m.sql from sqlite_master m left join pragma_table_list l on l.schema = 'main' and l.name = m.tbl_name \
            where m.sql is not null and m.name not like 'sqlite\\_%' escape '\\' and coalesce(l.type, '') not in ('virtual', 'shadow') \
            order by case m.type when 'table' then 0 when 'index' then 1 when 'view' then 2 else 3 end, m.name";
        let mut s = self.now()?.prepare(sql).map_err(said)?;
        let one = |r: &rusqlite::Row| {
            let kind: String = r.get(0)?;
            let of = if kind == "index" || kind == "trigger" { Some(name(&r.get::<_, String>(2)?)) } else { None };
            Ok(Object { kind, name: name(&r.get::<_, String>(1)?), of, sql: r.get(3)? })
        };
        s.query_map([], one).map_err(said)?.collect::<rusqlite::Result<_>>().map_err(said)
    }

    /// What a row has to fulfil, and the values for it. A condition can end with a comment, so its bracket stands on a line of its own.
    fn wanted(t: &Table, w: &Window) -> (Vec<String>, Vec<Value>) {
        let (mut wanted, mut given) = (vec![], vec![]);
        if let Some(find) = w.find.as_ref().filter(|f| !f.is_empty()) {
            given.push(Value::Text(format!("%{}%", find.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))));
            let any: Vec<_> = t.columns.iter().map(|c| format!("{} like ?1 escape '\\'", name(&c.name))).collect();
            wanted.push(format!("({})", any.join(" or ")));
        }
        wanted.extend(w.condition().map(|c| format!("(\n{c}\n)")));
        (wanted, given)
    }
    /// Like `timed`, and with everything refused but reading if somebody else has written a part of it.
    fn carefully<T>(&mut self, foreign: bool, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        self.timed(|c| {
            if foreign {
                c.authorizer(Some(only_reading)).map_err(said)?;
            }
            let done = f(c);
            if foreign {
                c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>).map_err(said)?;
            }
            done
        })
    }
    /// How many rows there are for which that holds.
    pub fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        let (wanted, given) = Self::wanted(t, w);
        let condition = if wanted.is_empty() { String::new() } else { format!(" where {}", wanted.join(" and ")) };
        let sql = format!("select count(*) from {}{condition}", name(&t.name));
        self.carefully(w.condition().is_some(), |c| {
            c.query_row(&sql, rusqlite::params_from_iter(given), |r| r.get::<_, i64>(0)).map(|n| n as u64).map_err(refused)
        })
    }

    pub fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        let is_table = t.kind == "table";
        let by_place = t.key.is_empty() && is_table;
        let place = if by_place { place(t)? } else { "" };
        let key: Vec<String> = if by_place { vec![place.into()] } else { t.key.iter().map(|k| name(k)).collect() };
        let affinity = |c: &str| t.columns.iter().find(|x| x.name == c).map_or(Affinity::Integer, |x| Affinity::of(&x.kind));
        let (mut wanted, mut given) = Self::wanted(t, w);
        // What has neither a key nor places of its own, such as a view, is counted from the start.
        let counted = t.key.is_empty() && !is_table && w.sort.is_none();
        let (up, down) = if w.back { ("<", "desc") } else { (">", "asc") };
        let mut order: Vec<String> = key.iter().map(|k| format!("{k} {down}")).collect();
        let mut skip = String::new();
        if let Some((column, falling)) = &w.sort {
            if !t.columns.iter().any(|c| c.name == *column) {
                return Err(format!("{} has no column {column}", t.name));
            }
            order.insert(0, format!("{} {}", name(column), if *falling != w.back { "desc" } else { "asc" }));
            skip = format!(" offset {}", w.after.first().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0));
        } else if !w.after.is_empty() && !counted {
            if w.after.len() != key.len() {
                return Err(format!("The key of {} has {} parts", t.name, key.len()));
            }
            let mut places = vec![];
            for (i, v) in w.after.iter().enumerate() {
                given.push(decode(v.as_bytes(), if by_place { Affinity::Integer } else { affinity(&t.key[i]) }));
                places.push(format!("?{}", given.len()));
            }
            wanted.push(format!("({}) {up} ({})", key.join(", "), places.join(", ")));
        }
        let mut columns: Vec<String> = t.columns.iter().map(|c| name(&c.name)).collect();
        if by_place {
            columns.push(place.into());
        }
        let mut sql = format!("select {} from {}", columns.join(", "), name(&t.name));
        if !wanted.is_empty() {
            sql += &format!(" where {}", wanted.join(" and "));
        }
        if !order.is_empty() {
            sql += &format!(" order by {}", order.join(", "));
        }
        let (first, most) = if counted { counted_window(w, || self.matching(t, w))? } else { (0, w.limit as u64 + 1) };
        if counted {
            skip = format!(" offset {first}");
        }
        // As a value that has to be given. If a condition swallowed the end of all this, as with an open comment, or if it has a value of its own
        // that nobody gave, the numbers don't fit, and that is an error.
        given.push(Value::Integer(most as i64));
        sql += &format!(" limit :rowcomb_limit{skip}");
        let kinds: Vec<Affinity> = t.columns.iter().map(|c| Affinity::of(&c.kind)).chain([Affinity::Integer]).collect();
        self.carefully(w.condition().is_some(), |c| {
            let mut s = c.prepare(&sql).map_err(refused)?;
            let mut from = s.query(rusqlite::params_from_iter(given)).map_err(said)?;
            let mut rows: Vec<Vec<Option<String>>> = vec![];
            while let Some(r) = from.next().map_err(said)? {
                let one = (0..columns.len()).map(|i| Ok(encode(r.get_ref(i)?, kinds[i]).map(|v| String::from_utf8_lossy(&v).into_owned())));
                rows.push(one.collect::<rusqlite::Result<_>>().map_err(said)?);
                // It can't come to this, and nobody's memory should depend on that.
                if rows.len() > w.limit {
                    break;
                }
            }
            let more = if counted && w.back { first > 0 } else { rows.len() > w.limit };
            rows.truncate(w.limit);
            if counted {
                (first + 1..).zip(&mut rows).for_each(|(n, r)| r.push(Some(n.to_string())));
            } else if w.back {
                rows.reverse();
            }
            let names = |f: fn(&Column) -> &String| t.columns.iter().map(|c| f(c).clone()).collect();
            Ok(Rows { columns: names(|c| &c.name), kinds: names(|c| &c.kind), rows, more, cut: false })
        })
    }

    fn all_rows(&mut self, t: &Table, w: &Window, out: &mut Pieces) -> Result<()> {
        let (wanted, given) = Self::wanted(t, w);
        let mut order: Vec<String> = t.key.iter().map(|k| name(k)).collect();
        if let Some((column, falling)) = &w.sort {
            if !t.columns.iter().any(|c| c.name == *column) {
                return Err(format!("{} has no column {column}", t.name));
            }
            order.insert(0, format!("{} {}", name(column), if *falling { "desc" } else { "asc" }));
        }
        let columns: Vec<String> = t.columns.iter().map(|c| name(&c.name)).collect();
        let mut sql = format!("select {} from {}", columns.join(", "), name(&t.name));
        if !wanted.is_empty() {
            sql += &format!(" where {}", wanted.join(" and "));
        }
        if !order.is_empty() {
            sql += &format!(" order by {}", order.join(", "));
        }
        let kinds: Vec<Affinity> = t.columns.iter().map(|c| Affinity::of(&c.kind)).collect();
        self.carefully(w.condition().is_some(), |c| {
            let mut s = c.prepare(&sql).map_err(refused)?;
            let mut from = s.query(rusqlite::params_from_iter(given)).map_err(said)?;
            while let Some(r) = from.next().map_err(said)? {
                let one = (0..columns.len()).map(|i| Ok(encode(r.get_ref(i)?, kinds[i]).map(|v| String::from_utf8_lossy(&v).into_owned())));
                out.push(one.collect::<rusqlite::Result<_>>().map_err(said)?)?;
            }
            Ok(())
        })
    }

    /// Does something that may take too long.
    fn timed<T>(&mut self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let end = Instant::now() + self.patience;
        let c = self.now()?;
        c.progress_handler(10_000, Some(move || Instant::now() > end)).map_err(said)?;
        let done = f(c);
        c.progress_handler(0, None::<fn() -> bool>).map_err(said)?;
        done
    }

    /// One question by somebody else. SQLite asks back about everything that a statement would do, before it runs, and everything but
    /// reading is refused. The connection can't write either, and can't reach another file.
    pub fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        self.timed(|c| {
            c.authorizer(Some(only_reading)).map_err(said)?;
            let done = (|| {
                let mut s = c.prepare(question.trim().trim_end_matches(';')).map_err(refused)?;
                if s.column_count() == 0 {
                    return Err("There is no question".into());
                }
                let columns: Vec<String> = s.column_names().map(String::from).collect();
                let kinds = s.columns().map(|c| c.decl_type().unwrap_or("").to_lowercase()).collect();
                let mut from = s.query([]).map_err(said)?;
                let mut rows = vec![];
                while let Some(r) = from.next().map_err(said)? {
                    if rows.len() == limit {
                        return Ok(Rows { columns, kinds, rows, more: true, cut: false });
                    }
                    rows.push((0..columns.len()).map(|i| r.get_ref(i).map(show)).collect::<rusqlite::Result<_>>().map_err(said)?);
                }
                Ok(Rows { columns, kinds, rows, more: false, cut: false })
            })();
            c.authorizer(None::<fn(AuthContext<'_>) -> Authorization>).map_err(said)?;
            done
        })
    }
}

fn refused(e: rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::AuthorizationForStatementDenied => {
            "Only questions that read are answered here".into()
        }
        e => said(e),
    }
}
/// What a question by somebody else may do. SQLite asks this about everything that a statement would do, before it runs.
fn only_reading(a: AuthContext<'_>) -> Authorization {
    match a.action {
        AuthAction::Select | AuthAction::Read { .. } | AuthAction::Recursive => Authorization::Allow,
        AuthAction::Function { function_name } if !["load_extension", "fts3_tokenizer"].contains(&function_name) => Authorization::Allow,
        AuthAction::Pragma { pragma_name, pragma_value } => {
            // With a value, these name a table. The others would set something.
            let about_one = ["table_info", "table_xinfo", "index_list", "index_info", "index_xinfo", "foreign_key_list", "table_list"];
            let plain = [
                "user_version",
                "data_version",
                "application_id",
                "page_count",
                "page_size",
                "encoding",
                "journal_mode",
                "database_list",
                "collation_list",
                "function_list",
                "compile_options",
            ];
            if about_one.contains(&pragma_name) || plain.contains(&pragma_name) && pragma_value.is_none() {
                Authorization::Allow
            } else {
                Authorization::Deny
            }
        }
        _ => Authorization::Deny,
    }
}

impl Driver for Sqlite {
    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()> {
        let mut out = Pieces::new(t, each);
        let patience = std::mem::replace(&mut self.patience, HOURS);
        let done = self.all_rows(t, w, &mut out);
        self.patience = patience;
        done.and_then(|()| out.end())
    }
    fn bring(&mut self, t: &Table, columns: &[String], next: Next) -> Result<u64> {
        edit::check(t, &[])?;
        let kinds: Vec<Affinity> =
            columns.iter().map(|c| t.columns.iter().find(|x| x.name == *c).map_or(Affinity::None, |x| Affinity::of(&x.kind))).collect();
        let places = (1..=columns.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
        let sql =
            format!("insert into {} ({}) values ({places})", name(&t.name), columns.iter().map(|c| name(c)).collect::<Vec<_>>().join(", "));
        let mut c = self.open_to_change()?;
        let all = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(said)?;
        let (mut n, mut written) = (0, 0);
        {
            let mut one = all.prepare(&sql).map_err(said)?;
            while let Some(row) = next()? {
                let given = row.iter().zip(&kinds).map(|(v, k)| v.as_ref().map_or(Value::Null, |v| decode(v.as_bytes(), *k)));
                written += one.execute(rusqlite::params_from_iter(given)).map_err(|e| edit::misfit(n + 1, &said(e)))? as u64;
                n += 1;
            }
        }
        all.commit().map_err(said)?;
        Ok(written)
    }
    fn plan(&mut self, question: &str, run: bool) -> Result<Plan> {
        if run {
            return Err("SQLite says how it would answer, and doesn't measure it".into());
        }
        Ok(plan::sqlite(&self.ask(&format!("explain query plan {question}"), 10_000)?.rows))
    }
    fn server(&mut self) -> Result<String> {
        Ok(format!("SQLite {}", rusqlite::version()))
    }
    fn rights(&mut self, tables: &[Table]) -> Result<Option<Rights>> {
        let n = tables.iter().filter(|t| t.holds_rows()).count();
        // SQLite opens it for writing if it can, and says whether it could. That changes nothing in it.
        let flags = OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_READ_WRITE;
        let may = Connection::open_with_flags(&self.file, flags).and_then(|c| c.is_readonly("main")).is_ok_and(|only| !only);
        Ok(Some(Rights { login: None, all: false, tables: n, reads: n, changes: if may { n } else { 0 } }))
    }
    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        Sqlite::rows(self, t, w)
    }
    fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        Sqlite::matching(self, t, w)
    }
    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        Sqlite::ask(self, question, limit)
    }
    fn change(&mut self, t: &Table, edits: &[Edit]) -> Result<()> {
        edit::check(t, edits)?;
        let kind = |c: &str| t.columns.iter().find(|x| x.name == c).map_or(Affinity::None, |x| Affinity::of(&x.kind));
        let mut c = self.open_to_change()?;
        let all = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(said)?;
        for e in edits {
            let mut given: Vec<Value> = vec![];
            let mut value = |c: &str, v: &Option<String>, _: bool| {
                given.push(v.as_ref().map_or(Value::Null, |v| decode(v.as_bytes(), kind(c))));
                format!("?{}", given.len())
            };
            let sql = edit::sql(t, e, &name(&t.name), &|c| name(c), &mut value, &|c, v| format!("{} is {v}", name(c)));
            if all.execute(&sql, rusqlite::params_from_iter(given)).map_err(said)? != 1 {
                return Err(edit::NOT_THE_SAME.into());
            }
        }
        all.commit().map_err(said)
    }
    fn run_one(&mut self, statement: &str, how: Run) -> Result<Option<u64>> {
        let mut c = self.open_to_change()?;
        let all = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(said)?;
        let before = all.total_changes();
        {
            let mut s = all.prepare(statement.trim().trim_end_matches(';')).map_err(said)?;
            let mut rows = s.query([]).map_err(said)?;
            while rows.next().map_err(said)?.is_some() {}
        }
        // With what its triggers and links have changed.
        let n = all.total_changes() - before;
        match how {
            Run::Try => all.rollback().map_err(said)?,
            Run::Write(Some(seen)) if seen != n => return Err(edit::other_number(seen, n)),
            Run::Write(_) => all.commit().map_err(said)?,
        }
        Ok((n > 0 || edit::is_about_rows(statement)).then_some(n))
    }
    fn pulse(&mut self) -> Result<String> {
        Ok(self.stamp())
    }
    /// It is quick to open, and while it is open, Windows lets nobody delete the file.
    fn is_closed(&self) -> bool {
        true
    }
    fn let_go(&mut self) {
        self.look = None;
    }
}
