//! What the memory needs from MySQL and MariaDB.
//!
//! Rows are put back in one step. A change of structure is made final by the server at once, so a roll back with structure in it has several
//! steps, and [`Keep::caveat`] says so before it begins.
use super::{Mysql, hex, is_binary, literal, name, quoted};
use crate::{Astray, Back, Counter, Feed, How, Keep, Object, Result, Scope, Table, Take, lines};
use std::hash::{DefaultHasher, Hasher};

fn kinds<'a>(t: &'a Table, columns: &[&str]) -> Vec<&'a str> {
    columns.iter().map(|c| t.columns.iter().find(|x| x.name == *c).map_or("", |x| x.kind.as_str())).collect()
}
const CHANGED: &str = "Somebody changed something since you looked, so nothing was rolled back. Look at the changes again";

fn names(all: &[&str]) -> String {
    all.iter().map(|c| name(c)).collect::<Vec<_>>().join(", ")
}

impl Mysql {
    /// How many rows tables have, and a sum over these, whatever their order. So one sees whether somebody has written into one of them.
    fn sums(&mut self, of: &[Table]) -> Result<Vec<(u64, u64)>> {
        let one = |t: &Table| {
            let columns: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
            let (mut rows, mut sum) = (0, 0u64);
            Keep::lines(self, t, &columns, None, &mut |line| {
                let mut h = DefaultHasher::new();
                h.write(line);
                (rows, sum) = (rows + 1, sum.wrapping_add(h.finish()));
                Ok(())
            })?;
            Ok((rows, sum))
        };
        of.iter().map(one).collect()
    }
}

/// Collects rows and sends many of them in one statement.
struct Filling {
    head: String,
    sql: Vec<u8>,
    rows: usize,
}
impl Filling {
    fn new(m: &Mysql, t: &Table, columns: &[&str]) -> Filling {
        Filling { head: format!("insert into {} ({}) values ", m.full(&t.name), names(columns)), sql: vec![], rows: 0 }
    }
    fn add(&mut self, m: &mut Mysql, line: &[u8], kinds: &[&str]) -> Result<()> {
        self.sql.extend_from_slice(if self.rows == 0 { self.head.as_bytes() } else { b", " });
        self.sql.push(b'(');
        for (i, (v, k)) in lines::split(line).into_iter().zip(kinds).enumerate() {
            if i > 0 {
                self.sql.push(b',');
            }
            match v {
                Some(v) => self.sql.extend_from_slice(&literal(&v, k)),
                None => self.sql.extend_from_slice(b"null"),
            }
        }
        self.sql.push(b')');
        self.rows += 1;
        if self.rows >= 1000 || self.sql.len() > 512 << 10 { self.send(m) } else { Ok(()) }
    }
    fn send(&mut self, m: &mut Mysql) -> Result<()> {
        if self.rows > 0 {
            m.line.ask_bytes(&self.sql)?;
            (self.rows, self.sql) = (0, std::mem::take(&mut self.sql));
            self.sql.clear();
        }
        Ok(())
    }
}

impl Mysql {
    fn make(&mut self, o: &Object) -> Result<()> {
        // What holds statements is read under the rules that it was made with.
        let (mode, sql) = match o.sql.strip_prefix("/* ").and_then(|s| s.split_once(" */ ")) {
            Some((mode, sql)) => (Some(mode.to_string()), sql),
            None => (None, o.sql.as_str()),
        };
        let Some(mode) = mode else { return self.run(sql) };
        self.run(&format!("set @rowcomb_mode = @@sql_mode, session sql_mode = {}", quoted(&mode)))?;
        let done = self.run(sql);
        self.run("set session sql_mode = @rowcomb_mode")?;
        done
    }

    /// Fills whole tables and puts single rows back. Links aren't checked meanwhile.
    fn write(&mut self, again: &[Table], whole: &[Table], plan: &[Back], feed: Feed) -> Result<()> {
        for t in whole {
            self.run(&format!("delete from {}", self.full(&t.name)))?;
        }
        for t in again.iter().chain(whole) {
            let columns: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
            let (kinds, mut to) = (kinds(t, &columns), Filling::new(self, t, &columns));
            feed(t, &mut |line| to.add(self, line, &kinds))?;
            to.send(self)?;
        }
        for b in plan.iter().filter(|b| !again.contains(&b.table)) {
            let How::Rows { remove, change, add } = &b.how else { continue };
            let columns: Vec<&str> = b.table.kept().iter().map(|c| c.name.as_str()).collect();
            let key: Vec<&str> = b.table.key.iter().map(String::as_str).collect();
            let key_kinds = kinds(&b.table, &key);
            let by: Vec<usize> = key.iter().filter_map(|k| columns.iter().position(|c| c == k)).collect();
            // All of them go before the first one comes back. So it doesn't matter if two rows have changed places.
            let ids: Vec<Vec<u8>> = remove.iter().cloned().chain(change.iter().map(|l| lines::pick(l, &by))).collect();
            for some in ids.chunks(200) {
                let one = |id: &Vec<u8>| {
                    let parts = lines::split(id).into_iter().zip(&key).zip(&key_kinds);
                    let same: Vec<Vec<u8>> =
                        parts.map(|((v, k), kind)| [name(k).as_bytes(), b" = ", &literal(&v.unwrap_or_default(), kind)].concat()).collect();
                    [b"(".as_slice(), &same.join(b" and ".as_slice()), b")"].concat()
                };
                let which = some.iter().map(one).collect::<Vec<_>>().join(b" or ".as_slice());
                self.line.ask_bytes(&[format!("delete from {} where ", self.full(&b.table.name)).as_bytes(), &which].concat())?;
            }
            let (kinds, mut to) = (kinds(&b.table, &columns), Filling::new(self, &b.table, &columns));
            for line in change.iter().chain(add) {
                to.add(self, line, &kinds)?;
            }
            to.send(self)?;
        }
        Ok(())
    }

    /// Tables of old kinds that write every row at once, whatever a transaction says.
    pub(super) fn without_steps(&mut self) -> Result<Vec<String>> {
        let sql = format!(
            "select t.table_name from information_schema.tables t left join information_schema.engines e on e.engine = t.engine where t.table_schema = {} and t.table_type = 'BASE TABLE' and coalesce(e.transactions, 'NO') <> 'YES'",
            quoted(&self.db)
        );
        Ok(self.texts(&sql)?.into_iter().filter_map(|r| r[0].clone()).collect())
    }
}

impl Mysql {
    /// A view can lead to a table that isn't there any more. The server only makes such a one as long as something stands in for that table,
    /// and what stands in goes again at once. It has no name of anything that is there.
    fn make_over_nothing(&mut self, o: &Object) -> Result<()> {
        // Views as well, because a table under that name would have to fit to all links that still point to it.
        let mut stands: Vec<String> = vec![];
        let mut columns = vec!["'' as `stands in`".to_string()];
        let mut done = self.make(o);
        // One step for each table and each column that is missing.
        for _ in 0..1000 {
            let Err(why) = &done else { break };
            let named = why.split('\'').nth(1).unwrap_or("");
            if why.ends_with("(1146)") {
                match named.strip_prefix(&format!("{}.", self.db)).map(name) {
                    Some(t) if !stands.contains(&t) => stands.push(t),
                    _ => break,
                }
            } else if why.ends_with("(1054)") && !stands.is_empty() {
                let column = format!("'' as {}", name(named.rsplit('.').next().unwrap_or(named)));
                if columns.contains(&column) {
                    break;
                }
                columns.push(column);
            } else {
                break;
            }
            let all = columns.join(", ");
            if let Err(e) = stands.iter().try_for_each(|t| self.run(&format!("create or replace view {t} as select {all}"))) {
                done = Err(e);
                break;
            }
            done = self.make(o);
        }
        for t in &stands {
            self.run(&format!("drop view if exists {t}"))?;
        }
        done
    }
}

impl Keep for Mysql {
    /// The server can't tell which rows are new, so there is nothing that a name of the server would be good for.
    fn identity(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn tables(&mut self) -> Result<Vec<Table>> {
        Mysql::tables(self)
    }
    fn objects(&mut self) -> Result<Vec<Object>> {
        Mysql::objects(self)
    }
    fn counters(&mut self) -> Result<Vec<Counter>> {
        let sql = format!(
            "select table_name, auto_increment from information_schema.tables where table_schema = {} and auto_increment is not null order by 1",
            quoted(&self.db)
        );
        let one = |r: Vec<Option<String>>| {
            Some(Counter { name: r[0].clone()?, of: r[0].clone(), last: r[1].as_ref()?.parse().ok()?, used: true })
        };
        Ok(self.texts(&sql)?.into_iter().filter_map(one).collect())
    }
    fn hold_still(&mut self) -> Result<()> {
        self.run("set transaction isolation level repeatable read")?;
        self.run("start transaction with consistent snapshot, read only")
    }
    fn rest(&mut self) -> Result<()> {
        self.half = false;
        self.counters.clear();
        self.run("rollback")?;
        self.run("set session foreign_key_checks = 1")
    }
    fn mark(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn sign(&mut self, _: &Table) -> Result<String> {
        Ok(String::new())
    }
    fn count(&mut self, t: &Table, _: Option<&str>) -> Result<(u64, u64)> {
        let r = self.texts(&format!("select count(*) from {}", self.full(&t.name)))?;
        Ok((r.first().and_then(|r| r[0].as_ref()?.parse().ok()).unwrap_or(0), 0))
    }
    fn lines(&mut self, t: &Table, columns: &[&str], _: Option<&str>, take: Take) -> Result<()> {
        let kinds = kinds(t, columns);
        // The server rounds a `float` for showing it, but not when it works with it.
        let exact = |(c, k): (&&str, &&str)| match () {
            _ if k.starts_with("float") => format!("{} + 0e0", name(c)),
            _ if k.starts_with("bit") => format!("{} + 0", name(c)),
            _ => name(c),
        };
        let wanted: Vec<String> = columns.iter().zip(&kinds).map(exact).collect();
        let wanted = if wanted.is_empty() { "1".to_string() } else { wanted.join(", ") };
        let key: Vec<&str> = t.key.iter().map(String::as_str).collect();
        let order = if key.is_empty() { String::new() } else { format!(" order by {}", names(&key)) };
        let binary: Vec<bool> = kinds.iter().map(|k| is_binary(k)).collect();
        let mut line = Vec::with_capacity(1024);
        self.line.ask(&format!("select {wanted} from {}{order}", self.full(&t.name)), &mut |_, row| {
            line.clear();
            for (i, (v, b)) in row.iter().zip(&binary).enumerate() {
                if i > 0 {
                    line.push(b'\t');
                }
                match v {
                    None => line.extend_from_slice(b"\\N"),
                    Some(v) if *b => lines::push(&mut line, format!("\\x{}", hex(v)).as_bytes()),
                    Some(v) => lines::push(&mut line, v),
                }
            }
            take(&line)
        })?;
        Ok(())
    }

    fn caveat(&mut self, structure: bool, tables: &[String], _: u64) -> Result<Option<String>> {
        let has_trigger = Mysql::objects(self)?
            .iter()
            .any(|o| o.kind == "trigger" && o.of.as_ref().is_some_and(|t| tables.iter().any(|x| name(x) == *t)));
        let old = self.without_steps()?.iter().any(|t| tables.contains(t));
        let server = if self.maria { "MariaDB" } else { "MySQL" };
        let why = match () {
            _ if structure => "a change of structure",
            _ if has_trigger => "switching off a trigger",
            _ if old => "every row of an old kind of table",
            _ => return Ok(None),
        };
        Ok(Some(format!(
            "{server} makes {why} final at once. So if something fails on the way, this is left half done, and the checkpoint of now is the way back"
        )))
    }
    fn is_half_done(&self) -> bool {
        self.half
    }

    fn begin(&mut self, tables: &[Table]) -> Result<()> {
        self.half = false;
        self.run("set session foreign_key_checks = 0")?;
        self.run("set transaction isolation level repeatable read")?;
        self.run("start transaction")?;
        let there: Vec<String> = Mysql::tables(self)?.into_iter().map(|t| t.name).collect();
        for t in tables.iter().filter(|t| there.contains(&t.name)) {
            // This locks every row, and the places between them.
            self.run(&format!("select count(*) from {} for update", self.full(&t.name)))
                .map_err(|e| format!("Another program is working on {}. {e}", t.name))?;
        }
        Ok(())
    }

    /// Views and programs say who has made them. That login may not be there on this server.
    fn as_here(&mut self, was: &[Object], _: &[Counter], is: &[Object]) -> Result<Vec<Object>> {
        let of = |sql: &str| {
            let from = sql.find("DEFINER=")? + "DEFINER=".len();
            // `ann`@`%`, where a backtick inside of a name stands there twice.
            let mut quoted = false;
            let end = sql[from..].find(|c: char| {
                quoted ^= c == '`';
                c == ' ' && !quoted
            })?;
            Some(from..from + end)
        };
        let me = self.texts("select concat('`', replace(substring_index(current_user(), '@', 1), '`', '``'), '`@`', substring_index(current_user(), '@', -1), '`')")?;
        let me = me.first().and_then(|r| r[0].clone()).ok_or("The server doesn't say who this login is")?;
        let one = |o: &Object| {
            let mut o = o.clone();
            if let Some(at) = of(&o.sql).filter(|_| o.kind != "table") {
                let here = is.iter().find(|i| i.kind == o.kind && i.name == o.name).and_then(|i| Some(i.sql[of(&i.sql)?].to_string()));
                o.sql.replace_range(at, here.as_ref().unwrap_or(&me));
            }
            o
        };
        Ok(was.iter().map(one).collect())
    }

    fn put_back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        let now = Mysql::objects(self)?;
        let planned: Vec<String> = plan.iter().map(|b| name(&b.table.name)).collect();
        let mine = |o: &Object| match scope {
            Scope::Everything => true,
            Scope::Table => o.of.as_ref().or((o.kind == "table").then_some(&o.name)).is_some_and(|n| planned.contains(n)),
            Scope::Rows => false,
        };
        let mut again: Vec<Table> = plan.iter().filter(|b| matches!(b.how, How::Whole { again: true })).map(|b| b.table.clone()).collect();
        let mut extra = vec![];
        if scope != Scope::Rows {
            for t in tables
                .iter()
                .filter(|t| !again.contains(t) && (scope == Scope::Everything || planned.contains(&name(&t.name))))
                .cloned()
                .collect::<Vec<_>>()
            {
                let find = |all: &[Object]| all.iter().find(|o| o.kind == "table" && o.name == name(&t.name)).map(|o| o.sql.clone());
                if find(&now) != find(was) {
                    extra.push(t.clone());
                    again.push(t);
                }
            }
        }
        let whole = plan.iter().filter(|b| matches!(b.how, How::Whole { again: false })).map(|b| &b.table).filter(|t| !again.contains(t));
        let whole: Vec<Table> = whole.cloned().collect();
        let touched: Vec<String> = plan.iter().map(|b| name(&b.table.name)).chain(again.iter().map(|t| name(&t.name))).collect();
        let later: Vec<&Object> =
            now.iter().filter(|o| mine(o) && !was.contains(o) && !(o.kind == "table" && touched.contains(&o.name))).collect();
        let triggers: Vec<&Object> =
            now.iter().filter(|o| o.of.as_ref().is_some_and(|t| touched.contains(t)) && !later.contains(o)).collect();
        let missing = was.iter().any(|o| mine(o) && !now.contains(o));
        // Tables of old kinds write every row at once.
        let old = self.without_steps()?;
        self.half = touched.iter().any(|t| old.iter().any(|o| name(o) == *t));
        if again.is_empty() && later.is_empty() && triggers.is_empty() && !missing {
            self.write(&[], &whole, plan, feed)?;
            return Ok(extra);
        }

        // From here on, every step is final, and the first one lets go of all rows that are locked. Whoever waited to write goes on at that
        // moment. So the tables are locked as a whole now, which waits for those, and then they have to be what they were.
        let made: Vec<String> = again.iter().map(|t| name(&t.name)).collect();
        let goes = |t: &Table| made.contains(&name(&t.name)) || later.iter().any(|o| o.kind == "table" && o.name == name(&t.name));
        let here = Mysql::tables(self)?.into_iter().filter(|t| t.holds_rows() && (goes(t) || touched.contains(&name(&t.name))));
        let here: Vec<Table> = here.collect();
        let were = self.sums(&here)?;
        if !here.is_empty() {
            let all: Vec<String> = here.iter().map(|t| format!("{} write", self.full(&t.name))).collect();
            self.run(&format!("lock tables {}", all.join(", ")))?;
            let done = match self.sums(&here) {
                Ok(are) if are == were => {
                    self.half = true;
                    here.iter().filter(|t| goes(t)).try_for_each(|t| self.run(&format!("drop table if exists {}", name(&t.name))))
                }
                other => {
                    self.half = false;
                    Err(other.err().unwrap_or(CHANGED.into()))
                }
            };
            self.run("unlock tables")?;
            done?;
        }
        self.half = true;
        for o in later.iter().chain(&triggers).rev() {
            self.run(&format!("drop {} if exists {}", o.kind, o.name))?;
        }
        for n in &made {
            self.run(&format!("drop table if exists {n}"))?;
        }
        for o in was.iter().filter(|o| o.kind == "table" && made.contains(&o.name)) {
            self.make(o)?;
        }
        self.run("start transaction")?;
        // Those that stay weren't locked for a moment.
        let (stay, were): (Vec<Table>, Vec<_>) = here.into_iter().zip(were).filter(|(t, _)| !goes(t)).unzip();
        for t in &stay {
            self.run(&format!("select count(*) from {} for update", self.full(&t.name)))?;
        }
        if self.sums(&stay)? != were {
            return Err("Another program wrote into these tables in the middle of it".into());
        }
        self.write(&again, &whole, plan, feed)?;
        self.run("commit")?;
        let there = Mysql::objects(self)?;
        let gone = |o: &&Object| !there.iter().any(|t| t.kind == o.kind && t.name == o.name);
        // What was only switched off comes back as it was a moment ago. If the checkpoint had something else to say, it stands under `later`.
        let off = |o: &&Object| triggers.iter().any(|t| t.kind == o.kind && t.name == o.name);
        let belongs = |o: &&Object| mine(o) || now.contains(o) || o.of.as_ref().is_some_and(|t| made.contains(t));
        let mut left: Vec<&Object> = was.iter().filter(gone).filter(belongs).filter(|o| !off(o)).collect();
        left.extend(triggers.iter());
        // A view can need another one, so this goes on for as long as something gets better.
        while !left.is_empty() {
            let before = left.len();
            let mut why = String::new();
            let mut next = vec![];
            for o in left {
                if let Err(e) = self.make(o) {
                    why = e;
                    next.push(o);
                }
            }
            left = next;
            if left.len() == before {
                if let Some(i) = left.iter().position(|o| o.kind == "view" && self.make_over_nothing(o).is_ok()) {
                    left.remove(i);
                    continue;
                }
                return Err(format!("The {} {} can't be made again. {why}", left[0].kind, left[0].name));
            }
        }
        Ok(extra)
    }

    /// Links are off while rows are put back, so nobody else would notice.
    fn astray(&mut self, tables: &[String]) -> Result<Vec<Astray>> {
        let all = Mysql::tables(self)?;
        let mut found = vec![];
        for (t, l) in all.iter().flat_map(|t| t.links.iter().map(move |l| (t, l))) {
            if !tables.contains(&t.name) && !tables.contains(&l.to) {
                continue;
            }
            let on: Vec<String> = l.columns.iter().zip(&l.to_columns).map(|(a, b)| format!("c.{} = p.{}", name(a), name(b))).collect();
            let set: Vec<String> = l.columns.iter().map(|a| format!("c.{} is not null", name(a))).collect();
            let values: Vec<String> = l.columns.iter().map(|a| format!("c.{}", name(a))).collect();
            let lost = if all.iter().any(|p| p.name == l.to) {
                format!(" and not exists (select 1 from {} p where {})", self.full(&l.to), on.join(" and "))
            } else {
                String::new()
            };
            let sql = format!("select distinct {} from {} c where {}{lost}", values.join(", "), self.full(&t.name), set.join(" and "));
            let values = self.texts(&sql)?.into_iter().collect();
            found.push(Astray { from: t.name.clone(), columns: l.columns.clone(), to: l.to.clone(), values });
        }
        Ok(found)
    }

    fn set_counters(&mut self, counters: &[Counter]) -> Result<()> {
        // Setting one would make everything final that isn't checked yet.
        self.counters = counters.to_vec();
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        self.run("commit")?;
        let now = self.counters()?;
        for c in std::mem::take(&mut self.counters) {
            if now.iter().any(|n| n.name == c.name && n.last != c.last) {
                // All rows are back already. A counter that is too high does no harm.
                let _ = self.run(&format!("alter table {} auto_increment = {}", self.full(&c.name), c.last));
            }
        }
        self.half = false;
        self.run("set session foreign_key_checks = 1")
    }
}
