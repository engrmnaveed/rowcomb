//! What the memory needs from SQLite. Everything, also structure, is put back in one step.
use super::{
    Affinity, Sqlite, decode, name, said,
    values::{is_broken_text, write},
};
use crate::{Astray, Back, Counter, Feed, How, Keep, Object, Result, Scope, Table, Take, lines};
use rusqlite::{Connection, config::DbConfig, types::Value};

fn affinities(t: &Table, columns: &[&str]) -> Vec<Affinity> {
    columns.iter().map(|c| t.columns.iter().find(|x| x.name == *c).map_or(Affinity::None, |x| Affinity::of(&x.kind))).collect()
}
fn names(all: &[&str]) -> String {
    all.iter().map(|c| name(c)).collect::<Vec<_>>().join(", ")
}

/// Puts one line into a table.
fn insert(c: &Connection, t: &Table, columns: &[&str], kinds: &[Affinity], line: &[u8]) -> Result<()> {
    let texts = lines::split(line);
    // Text that isn't valid can only be written as bytes that are called text.
    let broken: Vec<bool> = texts.iter().map(|v| v.as_deref().is_some_and(is_broken_text)).collect();
    let places: Vec<&str> = (0..columns.len()).map(|i| if broken.get(i) == Some(&true) { "cast(? as text)" } else { "?" }).collect();
    let sql = format!("insert into {} ({}) values ({})", name(&t.name), names(columns), places.join(", "));
    let values = texts.iter().zip(kinds).map(|(v, k)| v.as_ref().map_or(Value::Null, |v| decode(v, *k)));
    c.prepare_cached(&sql).map_err(said)?.execute(rusqlite::params_from_iter(values)).map_err(said)?;
    Ok(())
}

impl Sqlite {
    fn run(&mut self, sql: &str) -> Result<()> {
        self.now()?.execute_batch(sql).map_err(said)
    }
}

impl Keep for Sqlite {
    fn identity(&mut self) -> Result<Option<String>> {
        Ok(Some("sqlite".into()))
    }
    fn tables(&mut self) -> Result<Vec<Table>> {
        Sqlite::tables(self)
    }
    fn objects(&mut self) -> Result<Vec<Object>> {
        Sqlite::objects(self)
    }
    /// Besides the counters of tables, the number that programs use to know which changes of structure a database has had.
    fn counters(&mut self) -> Result<Vec<Counter>> {
        let c = self.now()?;
        let mut all = vec![];
        for n in ["user_version", "application_id"] {
            let last = c.query_row(&format!("pragma {n}"), [], |r| r.get(0)).map_err(said)?;
            all.push(Counter { name: n.into(), of: None, last, used: true });
        }
        let has =
            c.query_row("select count(*) from sqlite_master where name = 'sqlite_sequence'", [], |r| r.get::<_, i64>(0)).map_err(said)?;
        if has > 0 {
            let mut s = c.prepare("select name, seq from sqlite_sequence order by name").map_err(said)?;
            let one = |r: &rusqlite::Row| {
                Ok(Counter { name: format!("sequence {}", r.get::<_, String>(0)?), of: Some(r.get(0)?), last: r.get(1)?, used: true })
            };
            all.extend(s.query_map([], one).map_err(said)?.collect::<rusqlite::Result<Vec<_>>>().map_err(said)?);
        }
        Ok(all)
    }
    fn hold_still(&mut self) -> Result<()> {
        // Taken before anything is read. If somebody writes in between, the file counts as another one, which costs time and nothing else.
        self.still = Some(self.stamp());
        // The moment is fixed by the first look, not by the beginning.
        self.run("begin; select 1 from sqlite_master")
    }
    fn rest(&mut self) -> Result<()> {
        self.still = None;
        let done = if self.now()?.is_autocommit() { Ok(()) } else { self.run("rollback") };
        // A file that wasn't there before and is empty now was made by us.
        let made = self.write.take().is_some() && std::fs::metadata(&self.file).is_ok_and(|m| m.len() == 0);
        if made {
            let _ = std::fs::remove_file(&self.file);
        }
        self.look = None;
        done
    }
    /// SQLite can't tell which rows are new. But if the file is the same as it was, none are, and that is what the sign is for.
    fn mark(&mut self) -> Result<Option<String>> {
        Ok(Some("0".into()))
    }
    fn sign(&mut self, _: &Table) -> Result<String> {
        Ok(self.still.clone().unwrap_or_else(|| self.stamp()))
    }
    fn count(&mut self, t: &Table, _: Option<&str>) -> Result<(u64, u64)> {
        let n: i64 = self.now()?.query_row(&format!("select count(*) from {}", name(&t.name)), [], |r| r.get(0)).map_err(said)?;
        Ok((n as u64, 0))
    }
    fn lines(&mut self, t: &Table, columns: &[&str], _: Option<&str>, take: Take) -> Result<()> {
        let kinds = affinities(t, columns);
        let key: Vec<&str> = t.key.iter().map(String::as_str).collect();
        let order = if key.is_empty() { String::new() } else { format!(" order by {}", names(&key)) };
        // A table without any column that is kept still has rows.
        let wanted = if columns.is_empty() { "1".to_string() } else { names(columns) };
        let mut s = self.now()?.prepare(&format!("select {wanted} from {}{order}", name(&t.name))).map_err(said)?;
        let mut rows = s.query([]).map_err(said)?;
        let mut line = Vec::with_capacity(1024);
        while let Some(r) = rows.next().map_err(said)? {
            line.clear();
            for (i, k) in kinds.iter().enumerate() {
                if i > 0 {
                    line.push(b'\t');
                }
                write(&mut line, r.get_ref(i).map_err(said)?, *k);
            }
            take(&line)?;
        }
        Ok(())
    }

    fn begin(&mut self, _: &[Table]) -> Result<()> {
        (self.look, self.still) = (None, None);
        let c = self.open(true)?;
        // Links and triggers would change what is written back. Both are only off for this connection.
        c.pragma_update(None, "foreign_keys", false).map_err(said)?;
        c.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false).map_err(said)?;
        c.execute_batch("begin immediate").map_err(said)?;
        self.write = Some(c);
        Ok(())
    }

    fn put_back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        let now = Sqlite::objects(self)?;
        let planned: Vec<String> = plan.iter().map(|b| name(&b.table.name)).collect();
        let mine = |o: &Object| match scope {
            Scope::Everything => true,
            Scope::Table => o.of.as_ref().or((o.kind == "table").then_some(&o.name)).is_some_and(|n| planned.contains(n)),
            Scope::Rows => false,
        };
        let mut again: Vec<Table> = plan.iter().filter(|b| matches!(b.how, How::Whole { again: true })).map(|b| b.table.clone()).collect();
        let mut extra = vec![];
        if scope != Scope::Rows {
            // A table can have the same columns and still be another one, for example with a check that wasn't there.
            for t in tables
                .iter()
                .filter(|t| scope == Scope::Everything || planned.contains(&name(&t.name)))
                .filter(|t| !plan.iter().any(|b| b.table == **t && matches!(b.how, How::Whole { again: true })))
            {
                let find = |all: &[Object]| all.iter().find(|o| o.kind == "table" && o.name == name(&t.name)).map(|o| o.sql.clone());
                if find(&now) != find(was) {
                    extra.push(t.clone());
                    again.push(t.clone());
                }
            }
            for o in now.iter().rev().filter(|o| mine(o) && !was.contains(o)) {
                self.run(&format!("drop {} if exists {}", o.kind, o.name))?;
            }
        }
        let made: Vec<String> = again.iter().map(|t| name(&t.name)).collect();
        for n in &made {
            self.run(&format!("drop table if exists {n}"))?;
        }
        for o in was.iter().filter(|o| o.kind == "table" && made.contains(&o.name)) {
            self.run(&o.sql)?;
        }
        let whole = plan.iter().filter(|b| matches!(b.how, How::Whole { again: false })).map(|b| &b.table).filter(|t| !again.contains(t));
        let whole: Vec<Table> = whole.cloned().collect();
        for t in &whole {
            self.run(&format!("delete from {}", name(&t.name)))?;
        }
        let c = self.now()?;
        for t in again.iter().chain(&whole) {
            let columns: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
            let kinds = affinities(t, &columns);
            feed(t, &mut |line| insert(c, t, &columns, &kinds, line))?;
        }
        for b in plan.iter().filter(|b| !again.contains(&b.table)) {
            let How::Rows { remove, change, add } = &b.how else { continue };
            let columns: Vec<&str> = b.table.kept().iter().map(|c| c.name.as_str()).collect();
            let kinds = affinities(&b.table, &columns);
            let key: Vec<&str> = b.table.key.iter().map(String::as_str).collect();
            let key_kinds = affinities(&b.table, &key);
            let by: Vec<usize> = key.iter().filter_map(|k| columns.iter().position(|c| c == k)).collect();
            let same: Vec<String> = key.iter().map(|k| format!("{} = ?", name(k))).collect();
            let sql = format!("delete from {} where {}", name(&b.table.name), same.join(" and "));
            let mut gone = c.prepare(&sql).map_err(said)?;
            // All of them go before the first one comes back. So it doesn't matter if two rows have changed places.
            for id in remove.iter().cloned().chain(change.iter().map(|l| lines::pick(l, &by))) {
                let values = lines::split(&id)
                    .into_iter()
                    .zip(&key_kinds)
                    .map(|(v, k)| v.map_or(Value::Null, |v| decode(&v, *k)))
                    .collect::<Vec<_>>();
                gone.execute(rusqlite::params_from_iter(values)).map_err(said)?;
            }
            for line in change.iter().chain(add) {
                insert(c, &b.table, &columns, &kinds, line)?;
            }
        }
        // Whatever leans on a table comes last.
        let there = Sqlite::objects(self)?;
        for o in was.iter().filter(|o| !there.iter().any(|t| t.kind == o.kind && t.name == o.name)) {
            if mine(o) || now.contains(o) || o.of.as_ref().is_some_and(|t| made.contains(t)) {
                self.run(&o.sql)?;
            }
        }
        // A full-text index that belongs to a table is filled by its triggers, and those were off.
        let index = "select name from sqlite_master where sql like 'create virtual table%using fts%content%=%'";
        let c = self.now()?;
        let found: Vec<String> = {
            let mut s = c.prepare(index).map_err(said)?;
            s.query_map([], |r| r.get(0)).map_err(said)?.collect::<rusqlite::Result<_>>().map_err(said)?
        };
        for n in found.iter().map(|n| name(n)) {
            let _ = c.execute(&format!("insert into {n} ({n}) values ('rebuild')"), []);
        }
        Ok(extra)
    }

    fn astray(&mut self, tables: &[String]) -> Result<Vec<Astray>> {
        let all = Sqlite::tables(self)?;
        let mut found = vec![];
        for (t, l) in all.iter().flat_map(|t| t.links.iter().map(move |l| (t, l))) {
            let parent = all.iter().find(|p| p.name.eq_ignore_ascii_case(&l.to));
            let to = parent.map_or(l.to.clone(), |p| p.name.clone());
            if !tables.contains(&t.name) && !tables.contains(&to) {
                continue;
            }
            // Without names, a link leads to the key.
            let ends: Vec<String> = match parent {
                Some(p) if l.to_columns.iter().all(String::is_empty) => p.key.clone(),
                _ => l.to_columns.clone(),
            };
            let set: Vec<String> = l.columns.iter().map(|c| format!("c.{} is not null", name(c))).collect();
            let values: Vec<String> = l.columns.iter().map(|c| format!("quote(c.{})", name(c))).collect();
            let on: Vec<String> = ends.iter().zip(&l.columns).map(|(p, c)| format!("p.{} = c.{}", name(p), name(c))).collect();
            let lost =
                parent.map_or(String::new(), |p| format!(" and not exists (select 1 from {} p where {})", name(&p.name), on.join(" and ")));
            let sql = format!("select distinct {} from {} c where {}{lost}", values.join(", "), name(&t.name), set.join(" and "));
            // A link that names columns which aren't there leads nowhere for everybody, and SQLite itself refuses to look at it.
            let c = self.now()?;
            let Ok(mut s) = c.prepare(&sql) else { continue };
            let one = |r: &rusqlite::Row| (0..values.len()).map(|i| r.get(i)).collect::<rusqlite::Result<Vec<Option<String>>>>();
            let values = s.query_map([], one).map_err(said)?.collect::<rusqlite::Result<_>>().map_err(said)?;
            found.push(Astray { from: t.name.clone(), columns: l.columns.clone(), to, values });
        }
        Ok(found)
    }

    fn set_counters(&mut self, counters: &[Counter]) -> Result<()> {
        let c = self.now()?;
        for n in counters {
            match n.name.strip_prefix("sequence ") {
                None => c.execute_batch(&format!("pragma {} = {}", n.name, n.last)).map_err(said)?,
                Some(t) => {
                    c.execute("delete from sqlite_sequence where name = ?", [t]).map_err(said)?;
                    c.execute("insert into sqlite_sequence (name, seq) values (?, ?)", rusqlite::params![t, n.last]).map_err(said)?;
                }
            }
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        self.run("commit")?;
        self.write = None;
        Ok(())
    }
}
