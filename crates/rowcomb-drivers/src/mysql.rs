//! MySQL and MariaDB.
//!
//! Times of the type `timestamp` are shown in UTC, because the server would show them in the zone of the session otherwise, where one hour
//! exists twice each year.
mod memory;
mod protocol;

use crate::{
    Column, Driver, Edit, HOURS, Link, Next, Object, Piece, Pieces, Plan, Result, Rights, Rows, Run, Table, Way, Window, edit, plan,
};
use protocol::{Cell, Line, Told};
use rowcomb_reach::address::Address;
use std::time::Duration;

pub struct Mysql {
    line: Line,
    /// The database that all of this is about.
    db: String,
    maria: bool,
    /// Something was made final although the whole isn't done.
    half: bool,
    /// Counters that wait until everything else is final, because setting them would make it so.
    counters: Vec<crate::Counter>,
    /// How long a question may take.
    pub patience: Duration,
    /// What stands in front of a question if its plan is wanted and not its answer.
    why: Option<&'static str>,
}

pub(crate) fn name(n: &str) -> String {
    format!("`{}`", n.replace('`', "``"))
}
/// Text in a statement. Backslashes count, because our sessions say so.
pub(crate) fn text(t: &[u8]) -> Vec<u8> {
    let mut out = vec![b'\''];
    for b in t {
        match b {
            0 => out.extend_from_slice(b"\\0"),
            b'\'' | b'\\' => out.extend_from_slice(&[b'\\', *b]),
            b => out.push(*b),
        }
    }
    out.push(b'\'');
    out
}
fn quoted(t: &str) -> String {
    String::from_utf8_lossy(&text(t.as_bytes())).into_owned()
}
/// Whatever holds statements was made under rules that say how to read them.
fn with_mode(mode: &Option<String>, sql: &Option<String>) -> String {
    format!("/* {} */ {}", mode.as_deref().unwrap_or(""), sql.as_deref().unwrap_or(""))
}
/// The indexes, rules and links of a table. MySQL makes them together with it, and writes each on a line of its own.
fn made_with(table: &str, sql: &str) -> Vec<Object> {
    let own = |line: &str| -> Option<Object> {
        let line = line.strip_prefix("  ")?;
        let line = line.strip_suffix(',').unwrap_or(line);
        let (words, rest) = line.split_once('`')?;
        // The name ends with a single quote. Two of them are one that belongs to it.
        let mut end = rest.find('`')?;
        while rest[end + 1..].starts_with('`') {
            end = end + 2 + rest[end + 2..].find('`')?;
        }
        let kind = match words.trim() {
            "KEY" | "UNIQUE KEY" | "FULLTEXT KEY" | "SPATIAL KEY" => "index",
            "CONSTRAINT" if rest[end + 1..].starts_with(" FOREIGN KEY ") => "link",
            "CONSTRAINT" => "constraint",
            _ => return None,
        };
        let sql = format!("alter table {} add {line}", name(table));
        Some(Object { kind: kind.into(), name: format!("`{}`", &rest[..end]), of: Some(name(table)), sql })
    };
    sql.lines().skip(1).take_while(|l| !l.starts_with(')')).filter_map(own).collect()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
/// Columns that hold bytes and no text. They are shown as `\x` and the bytes.
pub(crate) fn is_binary(kind: &str) -> bool {
    let first = kind.split(['(', ' ']).next().unwrap_or("");
    first.ends_with("blob")
        || ["binary", "varbinary", "vector", "geometry", "point", "linestring", "polygon", "geometrycollection", "geomcollection"]
            .contains(&first)
        || first.starts_with("multi")
}
/// How a value stands in a statement.
pub(crate) fn literal(value: &[u8], kind: &str) -> Vec<u8> {
    if let Some(bytes) = value.strip_prefix(b"\\x").filter(|h| is_binary(kind) && h.iter().all(u8::is_ascii_hexdigit)) {
        return [b"x'", bytes, b"'"].concat();
    }
    // As text, `5` would mean the bits of the letter 5.
    if kind.starts_with("bit") && !value.is_empty() && value.iter().all(u8::is_ascii_digit) {
        return value.to_vec();
    }
    text(value)
}
/// What `enum('a','b''c')` or a `set` lists.
fn members(kind: &str) -> Option<Vec<String>> {
    let (what, mut rest) = kind.split_once('(')?;
    if !["enum", "set"].contains(&what) {
        return None;
    }
    let mut all = vec![];
    while let Some(own) = rest.strip_prefix('\'') {
        let mut one = String::new();
        let mut letters = own.char_indices().peekable();
        while let Some((i, c)) = letters.next() {
            match c {
                '\'' if letters.peek().is_some_and(|n| n.1 == '\'') => {
                    letters.next();
                    one.push(c);
                }
                '\'' => {
                    rest = own[i + 1..].trim_start_matches(',');
                    break;
                }
                _ => one.push(c),
            }
        }
        all.push(one);
    }
    Some(all)
}
/// The server sorts these by their place in the list, and compares them with a text by their letters. So their number is compared.
fn number_of(value: &str, kind: &str) -> Option<u64> {
    let all = members(kind)?;
    let at = |v: &str| all.iter().position(|m| m == v);
    if kind.starts_with("set(") {
        return value.split(',').filter(|v| !v.is_empty()).map(|v| at(v).map(|i| 1u64 << i)).sum();
    }
    at(value).map(|i| i as u64 + 1).or(value.is_empty().then_some(0))
}

fn shown(v: Cell, binary: bool) -> Option<String> {
    v.map(|v| if binary { format!("\\x{}", hex(v)) } else { String::from_utf8_lossy(v).into_owned() })
}

impl Mysql {
    pub fn connect(address: &Address, way: &Way) -> Result<Mysql> {
        let (user, password) = address.login();
        let set = |n: &str| way.shell.get(n).filter(|v| !v.is_empty()).cloned();
        let user = user.or_else(|| set("USER")).or_else(|| set("USERNAME")).unwrap_or("root".into());
        let password =
            password.or_else(|| way.password.clone()).map(|p| p.reveal().to_string()).or_else(|| set("MYSQL_PWD")).unwrap_or_default();
        if address.database.is_empty() {
            return Err("The address names no database".into());
        }
        let line = Line::connect(address, way, &user, &password, &address.database)?;
        let maria = line.version.contains("MariaDB");
        let mut db = Mysql {
            line,
            db: address.database.clone(),
            maria,
            half: false,
            counters: vec![],
            patience: Duration::from_secs(30),
            why: None,
        };
        db.settle()?;
        Ok(db)
    }

    /// Brings the session into the state that everything here counts on.
    fn settle(&mut self) -> Result<()> {
        self.line.patience(Duration::from_secs(600));
        self.run("set names utf8mb4")?;
        self.run("set session sql_mode = 'STRICT_ALL_TABLES,NO_AUTO_VALUE_ON_ZERO,ALLOW_INVALID_DATES', time_zone = '+00:00', lock_wait_timeout = 10, innodb_lock_wait_timeout = 10")?;
        if !self.maria {
            // Otherwise the server tells what it knew yesterday. Old ones don't know this setting, and have no such memory.
            let _ = self.run("set session information_schema_stats_expiry = 0");
        }
        Ok(())
    }

    fn run(&mut self, sql: &str) -> Result<()> {
        self.line.ask(sql, &mut |_, _| Ok(())).map(|_| ())
    }
    /// Our own questions, with every value as text.
    fn texts(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
        let mut all = vec![];
        self.line.ask(sql, &mut |_, row| {
            all.push(row.iter().map(|v| shown(*v, false)).collect());
            Ok(())
        })?;
        Ok(all)
    }
    fn full(&self, t: &str) -> String {
        format!("{}.{}", name(&self.db), name(t))
    }

    pub fn tables(&mut self) -> Result<Vec<Table>> {
        let db = quoted(&self.db);
        let of = |r: &[Option<String>], i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        let columns = self.texts(&format!(
            "select table_name, column_name, column_type, is_nullable, column_default, extra from information_schema.columns where table_schema = {db} order by table_name, ordinal_position"
        ))?;
        let keys = self.texts(&format!(
            "select table_name, column_name from information_schema.statistics where table_schema = {db} and index_name = 'PRIMARY' order by table_name, seq_in_index"
        ))?;
        let links = self.texts(&format!(
            "select table_name, constraint_name, column_name, referenced_table_name, referenced_column_name from information_schema.key_column_usage \
             where table_schema = {db} and referenced_table_name is not null order by table_name, constraint_name, ordinal_position"
        ))?;
        let list = self.texts(&format!(
            "select table_name, table_type, table_rows, coalesce(data_length, 0) + coalesce(index_length, 0) from information_schema.tables where table_schema = {db} order by table_name"
        ))?;
        let mut all = vec![];
        for t in &list {
            let n = of(t, 0);
            let mut own: Vec<(String, Link)> = vec![];
            for l in links.iter().filter(|l| of(l, 0) == n) {
                if own.last().is_none_or(|x| x.0 != of(l, 1)) {
                    own.push((of(l, 1), Link { columns: vec![], to: of(l, 3), to_columns: vec![] }));
                }
                if let Some((_, link)) = own.last_mut() {
                    link.columns.push(of(l, 2));
                    link.to_columns.push(of(l, 4));
                }
            }
            let column = |c: &Vec<Option<String>>| {
                let extra = of(c, 5).to_uppercase();
                let generated = extra.contains("VIRTUAL GENERATED") || extra.contains("STORED GENERATED") || extra.contains("PERSISTENT");
                Column {
                    name: of(c, 1),
                    kind: of(c, 2),
                    nullable: of(c, 3) == "YES",
                    default: c.get(4).cloned().flatten().filter(|d| d != "NULL"),
                    generated,
                }
            };
            let kind = match of(t, 1).as_str() {
                "BASE TABLE" => "table",
                "SEQUENCE" => "sequence",
                _ => "view",
            };
            if kind == "sequence" {
                continue;
            }
            all.push(Table {
                schema: String::new(),
                kind: kind.into(),
                columns: columns.iter().filter(|c| of(c, 0) == n).map(column).collect(),
                key: keys.iter().filter(|k| of(k, 0) == n).map(|k| of(k, 1)).collect(),
                links: own.into_iter().map(|l| l.1).collect(),
                rows: of(t, 2).parse().ok().filter(|_| kind == "table"),
                bytes: of(t, 3).parse().unwrap_or(0),
                name: n,
            });
        }
        Ok(all)
    }

    /// Everything that can be made again. Indexes, checks and links are a part of their table here.
    /// Triggers, for which something more can hold.
    fn triggers(&mut self, more: &str) -> Result<Vec<Object>> {
        let mut all = vec![];
        for r in self.texts(&format!("select trigger_name, event_object_table from information_schema.triggers where trigger_schema = {}{more} order by event_object_table, action_timing, event_manipulation, action_order", quoted(&self.db)))? {
            let (Some(n), Some(t)) = (&r[0], &r[1]) else { continue };
            let found = self.texts(&format!("show create trigger {}", self.full(n)))?;
            let sql = found.first().map(|f| with_mode(&f[1], &f[2])).unwrap_or_default();
            all.push(Object { kind: "trigger".into(), name: name(n), of: Some(name(t)), sql });
        }
        Ok(all)
    }

    pub fn objects(&mut self) -> Result<Vec<Object>> {
        let db = quoted(&self.db);
        let mut all = vec![];
        let list = self.texts(&format!(
            "select table_name, table_type from information_schema.tables where table_schema = {db} order by table_type, table_name"
        ))?;
        for t in &list {
            let (Some(n), Some(kind)) = (&t[0], &t[1]) else { continue };
            let is_table = kind == "BASE TABLE";
            if !is_table && kind != "VIEW" {
                continue;
            }
            let sql = self.texts(&format!("show create {} {}", if is_table { "table" } else { "view" }, self.full(n)))?;
            let mut sql = sql.first().and_then(|r| r.get(1).cloned().flatten()).unwrap_or_default();
            if is_table && let Some(i) = sql.rfind("\n) ").and_then(|end| sql[end..].find(" AUTO_INCREMENT=").map(|i| end + i)) {
                // The counter is kept on its own.
                let end = sql[i + 1..].find(' ').map_or(sql.len(), |e| i + 1 + e);
                sql.replace_range(i..end, "");
            }
            all.push(Object { kind: if is_table { "table" } else { "view" }.into(), name: name(n), of: None, sql });
        }
        for r in self.texts(&format!(
            "select routine_type, routine_name from information_schema.routines where routine_schema = {db} order by 1, 2"
        ))? {
            let (Some(kind), Some(n)) = (&r[0], &r[1]) else { continue };
            let found = self.texts(&format!("show create {kind} {}", self.full(n)))?;
            let sql = found.first().map(|f| with_mode(&f[1], &f[2])).unwrap_or_default();
            all.push(Object { kind: kind.to_lowercase(), name: name(n), of: None, sql });
        }
        all.extend(self.triggers("")?);
        for r in self.texts(&format!("select event_name from information_schema.events where event_schema = {db} order by 1"))? {
            let Some(n) = &r[0] else { continue };
            let found = self.texts(&format!("show create event {}", self.full(n)))?;
            let sql = found.first().map(|f| with_mode(&f[1], &f[3])).unwrap_or_default();
            all.push(Object { kind: "event".into(), name: name(n), of: None, sql });
        }
        Ok(all)
    }

    /// What a row has to fulfil. A condition can end with a comment, so its bracket stands on a line of its own.
    fn wanted(t: &Table, w: &Window) -> Vec<String> {
        let mut wanted: Vec<String> = w.condition().map(|c| format!("(\n{c}\n)")).into_iter().collect();
        if let Some(find) = w.find.as_ref().filter(|f| !f.is_empty()) {
            let like = quoted(&format!("%{}%", find.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
            let any: Vec<_> = t
                .columns
                .iter()
                .filter(|c| !is_binary(&c.kind))
                .map(|c| format!("convert({} using utf8mb4) like {like}", name(&c.name)))
                .collect();
            wanted.push(if any.is_empty() { "false".into() } else { format!("({})", any.join(" or ")) });
        }
        wanted
    }

    /// How many rows there are for which that holds.
    pub fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        let wanted = Self::wanted(t, w);
        let condition = if wanted.is_empty() { String::new() } else { format!(" where {}", wanted.join(" and ")) };
        let mut n = None;
        let sql = format!("select count(*) from {}{condition}", self.full(&t.name));
        self.read_rows(&sql, w.condition().is_some(), &mut |row| {
            n = row[0].and_then(|v| std::str::from_utf8(v).ok()?.parse().ok());
            Ok(())
        })?;
        n.ok_or("The database didn't count".into())
    }

    /// Reads rows of a table. A condition that somebody has written makes all of it a question, with the protections that questions have. But
    /// it runs in our own session, so that a time in the condition means the same as one on the screen.
    #[allow(clippy::type_complexity)]
    fn read_rows(&mut self, sql: &str, foreign: bool, each: &mut dyn FnMut(&[Option<&[u8]>]) -> Result<()>) -> Result<()> {
        if !foreign {
            return self.limited(|m| m.line.ask(sql, &mut |_, row| each(row)).map(drop));
        }
        let done = self.only_known_functions().and_then(|()| self.only_reads(sql)).and_then(|()| {
            self.limited(|m| {
                m.run("start transaction read only")?;
                m.line.ask(sql, &mut |_, row| each(row)).map(drop)
            })
        });
        // Whatever happened, the session forgets it.
        if !self.line.is_broken() {
            self.run("rollback")?;
            self.line.reset()?;
            self.settle()?;
        }
        done
    }
    /// Functions that somebody has added to the server itself can do anything. Whoever may see this list may often call them.
    fn only_known_functions(&mut self) -> Result<()> {
        match self.texts("select name from mysql.func").ok().and_then(|own| own.first()?.first()?.clone()) {
            Some(n) => Err(format!(
                "This server has a function that was added to it, {n}, which can do anything. Use another server for questions"
            )),
            None => Ok(()),
        }
    }
    /// Asks the server itself whether something is one single question that only reads.
    fn only_reads(&mut self, question: &str) -> Result<()> {
        const ONLY: &str = "Only questions that read are answered here";
        match self.line.read_only_check(question) {
            Ok(0) => return Err(ONLY.into()),
            Err((_, why)) => return Err(why),
            Ok(_) => {}
        }
        match self.line.read_only_check(&format!("select 1 from (\n{question}\n) as rowcomb_question")) {
            // Two columns with one name are fine in an answer, and only not in the middle of a question.
            Ok(_) | Err((1060, _)) => Ok(()),
            Err(_) => Err(ONLY.into()),
        }
    }

    /// All columns of a table, for a statement that reads them.
    fn listed(t: &Table) -> String {
        let one = |c: &crate::Column| if c.kind.starts_with("bit") { format!("{} + 0", name(&c.name)) } else { name(&c.name) };
        t.columns.iter().map(one).collect::<Vec<_>>().join(", ")
    }
    fn all_rows(&mut self, t: &Table, w: &Window, out: &mut Pieces) -> Result<()> {
        let wanted = Self::wanted(t, w);
        let mut order: Vec<String> = t.key.iter().map(|k| name(k)).collect();
        if let Some((column, falling)) = &w.sort {
            if !t.columns.iter().any(|c| c.name == *column) {
                return Err(format!("{} has no column {column}", t.name));
            }
            order.insert(0, format!("{} {}", name(column), if *falling { "desc" } else { "asc" }));
        }
        let mut sql = format!("select {} from {}", Self::listed(t), self.full(&t.name));
        if !wanted.is_empty() {
            sql += &format!(" where {}", wanted.join(" and "));
        }
        if !order.is_empty() {
            sql += &format!(" order by {}", order.join(", "));
        }
        let binary: Vec<bool> = t.columns.iter().map(|c| is_binary(&c.kind)).collect();
        self.read_rows(&sql, w.condition().is_some(), &mut |row| out.push(row.iter().zip(&binary).map(|(v, b)| shown(*v, *b)).collect()))
    }

    pub fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        let kind = |c: &str| t.columns.iter().find(|x| x.name == c).map_or("", |x| x.kind.as_str());
        let from = self.full(&t.name);
        // Nothing names a row of a table without a key, so only its place can be counted.
        let by_place = t.key.is_empty();
        let mut wanted = Self::wanted(t, w);
        let condition = |wanted: &[String]| if wanted.is_empty() { String::new() } else { format!(" where {}", wanted.join(" and ")) };
        let down = if w.back { "desc" } else { "asc" };
        let mut order: Vec<String> = t.key.iter().map(|k| format!("{} {down}", name(k))).collect();
        let (mut skip, mut limit) = (0u64, w.limit as u64 + 1);
        if let Some((column, falling)) = &w.sort {
            if !t.columns.iter().any(|c| c.name == *column) {
                return Err(format!("{} has no column {column}", t.name));
            }
            order.insert(0, format!("{} {}", name(column), if *falling != w.back { "desc" } else { "asc" }));
            skip = w.after.first().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if by_place {
            let at: Option<u64> = w.after.first().and_then(|n| n.parse().ok());
            if w.back {
                let end = match at {
                    Some(n) => n.saturating_sub(1),
                    None => self.matching(t, w)?,
                };
                skip = end.saturating_sub(w.limit as u64);
                limit = end - skip;
            } else {
                skip = at.unwrap_or(0);
            }
        } else if !w.after.is_empty() {
            if w.after.len() != t.key.len() {
                return Err(format!("The key of {} has {} parts", t.name, t.key.len()));
            }
            let (keys, values): (Vec<String>, Vec<String>) = t
                .key
                .iter()
                .zip(&w.after)
                .map(|(k, v)| match number_of(v, kind(k)) {
                    Some(n) => (format!("({} + 0)", name(k)), n.to_string()),
                    None => (name(k), String::from_utf8_lossy(&literal(v.as_bytes(), kind(k))).into_owned()),
                })
                .unzip();
            let up = if w.back { "<" } else { ">" };
            // The server uses its index for this form, and not for `(a, b) > (1, 2)`.
            let steps: Vec<String> = (0..values.len())
                .map(|i| {
                    let same = (0..i).map(|j| format!("{} = {}", keys[j], values[j]));
                    format!("({})", same.chain([format!("{} {up} {}", keys[i], values[i])]).collect::<Vec<_>>().join(" and "))
                })
                .collect();
            wanted.push(format!("{} {up}= {}", keys[0], values[0]));
            wanted.push(format!("({})", steps.join(" or ")));
        }
        let order = if order.is_empty() { String::new() } else { format!(" order by {}", order.join(", ")) };
        let sql = format!("select {} from {from}{}{order} limit {limit} offset {skip}", Self::listed(t), condition(&wanted));
        let binary: Vec<bool> = t.columns.iter().map(|c| is_binary(&c.kind)).collect();
        let mut rows: Vec<Vec<Option<String>>> = vec![];
        self.read_rows(&sql, w.condition().is_some(), &mut |row| {
            let mut one: Vec<Option<String>> = row.iter().zip(&binary).map(|(v, b)| shown(*v, *b)).collect();
            if by_place {
                one.push(Some((skip + rows.len() as u64 + 1).to_string()));
            }
            rows.push(one);
            Ok(())
        })?;
        let from_place = by_place && w.back && w.sort.is_none();
        let more = if from_place { skip > 0 } else { rows.len() > w.limit };
        rows.truncate(w.limit);
        if w.back && !from_place {
            rows.reverse();
        }
        Ok(Rows {
            columns: t.columns.iter().map(|c| c.name.clone()).collect(),
            kinds: t.columns.iter().map(|c| c.kind.clone()).collect(),
            rows,
            more,
            cut: false,
        })
    }

    /// Does something that may take too long.
    fn limited<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let most = self.patience.as_millis();
        self.run(&if self.maria {
            format!("set session max_statement_time = {}", most as f64 / 1000.0)
        } else {
            format!("set session max_execution_time = {most}")
        })?;
        // If the server doesn't stop by itself, we stop listening.
        self.line.patience(self.patience + Duration::from_secs(5));
        let done = f(self);
        self.line.patience(Duration::from_secs(600));
        if !self.line.is_broken() {
            self.run(if self.maria { "set session max_statement_time = 0" } else { "set session max_execution_time = 0" })?;
        }
        done.map_err(|e| if e.contains("(3024)") || e.contains("(1969)") { "It took too long and was stopped".into() } else { e })
    }

    /// One question by somebody else. The server keeps it from writing:
    ///
    /// - First it only reads the statement. One that has no rows to give isn't a question
    /// - Then it reads it once more as a part of another question. Only something that can stand there passes, and that is never a
    ///   statement that does something, calls a procedure or writes a file
    /// - It runs in a transaction that can't write, and that is always taken back
    /// - We never tell the server that we could send several statements at once
    /// - Afterwards the session forgets everything
    pub fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        let done = self.ask_carefully(question, limit);
        // Whatever happened, the session forgets it.
        if !self.line.is_broken() {
            self.run("rollback")?;
            self.line.reset()?;
            self.settle()?;
        }
        done
    }
    fn ask_carefully(&mut self, question: &str, limit: usize) -> Result<Rows> {
        let question = question.trim().trim_end_matches(';').trim_end();
        if question.is_empty() {
            return Err("There is no question".into());
        }
        // As the server's owner has set it up, so that the answer is the one that others get. The checks need the same, or they would read
        // another question than the one that runs.
        self.run("set session sql_mode = @@global.sql_mode")?;
        self.only_known_functions()?;
        let first = question.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_lowercase();
        // These can't be a part of a question, and all of them only read.
        let tells = ["show", "explain", "describe", "desc"].contains(&first.as_str());
        if !tells || self.why.is_some() {
            self.only_reads(question)?;
        }
        self.limited(|m| {
            m.run(&format!("set session time_zone = @@global.time_zone, sql_select_limit = {}", limit + 1))?;
            m.run("start transaction read only")?;
            let mut rows = vec![];
            // It has been read by now, so whatever stands in front of it can't make another question of it.
            let question = m.why.map_or(question.to_string(), |how| format!("{how} {question}"));
            let told: Vec<Told> = m.line.ask(&question, &mut |told, row| {
                if rows.len() <= limit {
                    rows.push(row.iter().zip(told).map(|(v, t)| shown(*v, t.binary)).collect());
                }
                Ok(())
            })?;
            let more = rows.len() > limit;
            rows.truncate(limit);
            Ok(Rows {
                columns: told.iter().map(|t| t.name.clone()).collect(),
                kinds: told.iter().map(|t| t.kind.to_string()).collect(),
                rows,
                more,
                cut: false,
            })
        })
    }
}

impl Driver for Mysql {
    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()> {
        let mut out = Pieces::new(t, each);
        let patience = std::mem::replace(&mut self.patience, HOURS);
        let done = self.all_rows(t, w, &mut out);
        self.patience = patience;
        done.and_then(|()| out.end())
    }
    fn bring(&mut self, t: &Table, columns: &[String], next: Next) -> Result<u64> {
        edit::check(t, &[])?;
        if self.without_steps()?.contains(&t.name) {
            return Err(format!(
                "{} is an old kind of table, which writes every row at once. So nothing could be taken back if a row didn't fit",
                t.name
            ));
        }
        let kinds: Vec<&str> = columns.iter().map(|c| t.columns.iter().find(|x| x.name == *c).map_or("", |x| x.kind.as_str())).collect();
        let into = format!("insert into {} ({})", self.full(&t.name), columns.iter().map(|c| name(c)).collect::<Vec<_>>().join(", "));
        self.run("start transaction")?;
        self.run("savepoint rowcomb")?;
        let done = edit::many(
            self,
            (&into, ""),
            next,
            &|i, v| v.as_ref().map_or("null".into(), |v| String::from_utf8_lossy(&literal(v.as_bytes(), kinds[i])).into_owned()),
            |m, sql| {
                let n = m.line.ask_bytes(sql.as_bytes())?;
                m.run("savepoint rowcomb").map(|()| n)
            },
            // This fails if the server has given up the whole transaction, and then nothing more may be written.
            |m| m.run("rollback to savepoint rowcomb"),
        );
        self.run(if done.is_ok() { "commit" } else { "rollback" })?;
        done
    }
    fn plan(&mut self, question: &str, run: bool) -> Result<Plan> {
        let how = match (self.maria, run) {
            (true, true) => "analyze format=json",
            (true, false) => "explain format=json",
            (false, true) => "explain analyze",
            (false, false) => "explain format=tree",
        };
        self.why = Some(how);
        let done = self.ask(question, 10_000);
        self.why = None;
        let text = done?.rows.iter().filter_map(|r| r[0].clone()).collect::<Vec<_>>().join("\n");
        if self.maria { plan::mariadb(&text, run) } else { Ok(plan::mysql(&text, run)) }
    }
    fn server(&mut self) -> Result<String> {
        let version = self.line.version.trim_start_matches("5.5.5-").split('-').next().unwrap_or("").to_string();
        Ok(format!("{} {version}", if self.maria { "MariaDB" } else { "MySQL" }))
    }
    fn rights(&mut self, tables: &[Table]) -> Result<Option<Rights>> {
        let one = |r: Vec<Vec<Option<String>>>| r.into_iter().next().and_then(|r| r.into_iter().next().flatten());
        let login = one(self.texts("select current_user()")?);
        // MySQL only counts what comes from roles if they are named.
        let roles = if self.maria { None } else { one(self.texts("select current_role()")?).filter(|r| r != "NONE") };
        let sql = roles.map_or("show grants".to_string(), |r| format!("show grants for current_user() using {r}"));
        let lines: Vec<String> = self.texts(&sql)?.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect();
        let own: Vec<String> = tables.iter().filter(|t| t.kind != "view").map(|t| t.name.clone()).collect();
        let all = lines.iter().any(|l| l.starts_with("GRANT ALL PRIVILEGES ON *.* ") || l.contains("SUPER") && l.contains(" ON *.* "));
        let (reads, changes) = crate::rights::from_grants(&lines, &self.db, &own);
        Ok(Some(Rights { login, all, tables: own.len(), reads, changes }))
    }
    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        Mysql::rows(self, t, w)
    }
    fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        Mysql::matching(self, t, w)
    }
    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        Mysql::ask(self, question, limit)
    }
    fn change(&mut self, t: &Table, edits: &[Edit]) -> Result<()> {
        edit::check(t, edits)?;
        let kind = |c: &str| t.columns.iter().find(|x| x.name == c).map_or("", |x| x.kind.as_str());
        let full = self.full(&t.name);
        if edits.len() > 1 && self.without_steps()?.contains(&t.name) {
            return Err(format!(
                "{} is an old kind of table, which writes every row at once. So these can only be written one by one",
                t.name
            ));
        }
        self.run("start transaction")?;
        for e in edits {
            let mut value = |c: &str, v: &Option<String>, _: bool| {
                v.as_ref().map_or("null".into(), |v| String::from_utf8_lossy(&literal(v.as_bytes(), kind(c))).into_owned())
            };
            // As text, because a `float` is never equal to what is shown of it.
            let same = |c: &str, v: String| match () {
                _ if is_binary(kind(c)) => format!("{} <=> {v}", name(c)),
                _ if kind(c).starts_with("bit") => format!("{} + 0 <=> {v}", name(c)),
                _ => format!("cast({} as char character set utf8mb4) collate utf8mb4_bin <=> {v}", name(c)),
            };
            let sql = edit::sql(t, e, &full, &|c| name(c), &mut value, &same);
            let done = self.line.ask_bytes(sql.as_bytes()).and_then(|n| if n == 1 { Ok(()) } else { Err(edit::NOT_THE_SAME.into()) });
            if done.is_err() {
                self.run("rollback")?;
                return done;
            }
        }
        self.run("commit")
    }
    fn run_one(&mut self, statement: &str, how: Run) -> Result<Option<u64>> {
        let statement = statement.trim().trim_end_matches(';');
        // Everything else is made final by the server at once, so it can't be tried. This only decides whether we try, and not whether it
        // is allowed.
        let rows_only = edit::is_about_rows(statement);
        // A table of an old kind writes at once as well, and a trigger can lead there from any other.
        if !rows_only || !self.without_steps()?.is_empty() {
            return match how {
                Run::Try => Ok(None),
                Run::Write(_) => self.line.ask_bytes(statement.as_bytes()).map(|n| rows_only.then_some(n)),
            };
        }
        self.run("start transaction")?;
        let done = self.line.ask_bytes(statement.as_bytes());
        let good = match (&done, how) {
            (Ok(n), Run::Write(Some(seen))) if *n != seen => Err(edit::other_number(seen, *n)),
            (Ok(_), Run::Write(_)) => Ok(true),
            _ => Ok(false),
        };
        self.run(if good == Ok(true) { "commit" } else { "rollback" })?;
        good?;
        done.map(Some)
    }
    fn pulse(&mut self) -> Result<String> {
        let own = if self.maria {
            "'Handler_write', 'Handler_update', 'Handler_delete'"
        } else {
            "'Innodb_rows_inserted', 'Innodb_rows_updated', 'Innodb_rows_deleted'"
        };
        let sql = format!(
            "show global status where variable_name in ({own}, 'Com_create_table', 'Com_drop_table', 'Com_alter_table', 'Com_truncate', 'Com_rename_table', 'Com_drop_db')"
        );
        let mut all: Vec<_> = self.texts(&sql)?.iter().map(|r| r[1].clone().unwrap_or_default()).collect();
        // These count a row when it is written, and nobody else sees it before the end of its transaction. So that is news as well: one less
        // that has written something. Not everybody may know that, and then every end of a transaction has to do.
        let open = self.texts("select count(*) from information_schema.innodb_trx where trx_rows_modified > 0");
        let open = open.or_else(|_| self.texts("show global status like 'Com_commit'"))?;
        all.extend(open.iter().filter_map(|r| r.last().cloned().flatten()));
        Ok(all.join(" "))
    }
    fn parts(&mut self, t: &Table) -> Result<Vec<Object>> {
        let kind = if t.kind == "view" { "view" } else { "table" };
        let sql = self.texts(&format!("show create {kind} {}", self.full(&t.name)))?;
        let sql = sql.first().and_then(|r| r.get(1).cloned().flatten()).unwrap_or_default();
        let mut all = made_with(&t.name, &sql);
        all.insert(0, Object { kind: kind.into(), name: name(&t.name), of: None, sql });
        all.extend(self.triggers(&format!(" and event_object_table = {}", quoted(&t.name)))?);
        Ok(all)
    }
    fn is_closed(&self) -> bool {
        self.line.is_broken() || !self.line.is_alive()
    }
}
