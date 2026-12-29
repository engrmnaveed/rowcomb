//! What the memory needs from DuckDB. Everything, also structure, is put back in one step.
//!
//! DuckDB always watches over links between tables, and within one step it still counts a row that was just deleted. So tables that hang
//! together are made again when their rows can't go one by one.
use super::{Duck, ROW, full, name, text};
use crate::{Back, Counter, Feed, HOURS, How, Keep, Object, Result, Scope, Table, Take, lines};
use std::collections::BTreeMap;

/// Writes rows into these columns, all of them as text that DuckDB turns into what the column holds.
pub(super) fn insert(t: &Table, columns: &[&str], kinds: &[&str], rows: &[Vec<Option<String>>]) -> Result<String> {
    let names = columns.iter().map(|c| name(c)).collect::<Vec<_>>().join(", ");
    Ok(format!("insert into {} ({names}) select {} from {}", full(&t.schema, &t.name), values(kinds), given(rows)?))
}
fn values(kinds: &[&str]) -> String {
    kinds.iter().enumerate().map(|(i, k)| format!("cast({ROW}[{}] as {k})", i + 1)).collect::<Vec<_>>().join(", ")
}
/// Rows as something to select from: each is a list `r` of texts.
fn given(rows: &[Vec<Option<String>>]) -> Result<String> {
    let json = serde_json::to_string(rows).map_err(|e| e.to_string())?;
    Ok(format!("(select unnest(from_json({}, '[[\"VARCHAR\"]]')) as {ROW})", text(&json)))
}
fn kinds<'a>(t: &'a Table, columns: &[&str]) -> Vec<&'a str> {
    columns.iter().map(|c| t.columns.iter().find(|x| x.name == *c).map_or("varchar", |x| x.kind.as_str())).collect()
}
fn called(t: &Table) -> String {
    full(&t.schema, &t.name)
}
/// Names inside of one statement that no column has, because DuckDB would take `s.c1` for a field of a column `s`.
const SHELF: &str = "\"rowcomb's shelf\"";
const PARENT: &str = "\"rowcomb's parent\"";
/// Tables that others point to come first. If they point in a circle, that can't be, and DuckDB has no way to make such.
fn parents_first(all: &[Table]) -> Vec<Table> {
    let (mut left, mut done): (Vec<Table>, Vec<Table>) = (all.to_vec(), vec![]);
    while !left.is_empty() {
        let waits = |t: &Table| t.links.iter().any(|l| l.to != t.shown() && left.iter().any(|o| o.shown() == l.to));
        let i = left.iter().position(|t| !waits(t)).unwrap_or(0);
        done.push(left.remove(i));
    }
    done
}
/// Everything that hangs together with these tables through links, in either direction.
fn together(some: &[String], all: &[Table]) -> Vec<String> {
    let mut found = some.to_vec();
    loop {
        let more: Vec<String> = all
            .iter()
            .flat_map(|t| t.links.iter().map(|l| (t.shown(), l.to.clone())))
            .filter(|(a, b)| found.contains(a) != found.contains(b))
            .map(|(a, b)| if found.contains(&a) { b } else { a })
            .collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
        found.sort();
        found.dedup();
    }
}
/// Whether rows couldn't go or come because of a rule that DuckDB checks at once and not at the end: links, and values that are there only once.
fn is_bound(why: &str) -> bool {
    why.contains("Constraint Error")
}
/// Types whose text doesn't say everything, such as which of several kinds a value has, or where JSON inside of a list ends.
fn is_odd(kind: &str) -> bool {
    ["UNION(", "VARIANT", "GEOMETRY"].iter().any(|w| kind.contains(w)) || kind != "JSON" && kind.contains("JSON")
}

impl Duck {
    fn run(&mut self, sql: &str) -> Result<()> {
        self.now()?.run(sql)
    }
    fn fill(&mut self, t: &Table, feed: Feed) -> Result<()> {
        let columns: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
        let kinds = kinds(t, &columns);
        // A table that points to itself takes a row only when the one that it points to is there.
        // Its columns have names of ours there, because one of its own can be called as the place of a row is.
        let own: Vec<_> = t.links.iter().filter(|l| l.to == t.shown()).collect();
        let shelf = Table { schema: "temp".into(), name: "rowcomb_shelf".into(), ..t.clone() };
        let names = columns.iter().map(|c| name(c)).collect::<Vec<_>>().join(", ");
        let ours: Vec<String> = (0..columns.len()).map(|i| format!("c{i}")).collect();
        let there: Vec<&str> = ours.iter().map(String::as_str).collect();
        let (to, into) = if own.is_empty() { (t, &columns) } else { (&shelf, &there) };
        if !own.is_empty() {
            let as_ours = columns.iter().zip(&ours).map(|(c, o)| format!("{} as {o}", name(c))).collect::<Vec<_>>().join(", ");
            self.run(&format!("create or replace temp table rowcomb_shelf as select {as_ours} from {} limit 0", called(t)))?;
        }
        let (mut rows, mut bytes) = (vec![], 0);
        let c = self.now()?;
        feed(t, &mut |line| {
            bytes += line.len();
            rows.push(if columns.is_empty() { vec![] } else { lines::texts(line) });
            if rows.len() >= 5_000 || bytes >= 2 << 20 {
                c.run(&insert(to, into, &kinds, &rows)?)?;
                (rows, bytes) = (vec![], 0);
            }
            Ok(())
        })?;
        if !rows.is_empty() {
            c.run(&insert(to, into, &kinds, &rows)?)?;
        }
        if own.is_empty() {
            return Ok(());
        }
        let on_shelf = |c: &String| columns.iter().position(|x| x == c).map_or("null".into(), |i| format!("{SHELF}.{}", ours[i]));
        let fits: Vec<String> = own
            .iter()
            .map(|l| {
                let empty = l.columns.iter().map(|c| format!("{} is null", on_shelf(c))).collect::<Vec<_>>().join(" or ");
                let same: Vec<String> =
                    l.to_columns.iter().zip(&l.columns).map(|(p, c)| format!("{PARENT}.{} = {}", name(p), on_shelf(c))).collect();
                format!("({empty} or exists (select 1 from {} as {PARENT} where {}))", called(t), same.join(" and "))
            })
            .collect();
        let count = |c: &mut super::Line| -> Result<i64> {
            Ok(c.all("select count(*) n from temp.rowcomb_shelf")?.first().and_then(|n| n["n"].as_i64()).unwrap_or(0))
        };
        let c = self.now()?;
        let mut left = count(c)?;
        while left > 0 {
            c.run(&format!(
                "create or replace temp table rowcomb_next as select {SHELF}.rowid as place, {SHELF}.* from temp.rowcomb_shelf as {SHELF} where {}",
                fits.join(" and ")
            ))?;
            c.run(&format!("insert into {} ({names}) select {} from temp.rowcomb_next", called(t), ours.join(", ")))?;
            c.run("delete from temp.rowcomb_shelf where rowid in (select place from temp.rowcomb_next)")?;
            let now = count(c)?;
            if now == left {
                return Err(format!(
                    "Rows of {} point to each other in a circle, and DuckDB takes no such rows one after the other",
                    t.shown()
                ));
            }
            left = now;
        }
        c.run("drop table temp.rowcomb_shelf; drop table temp.rowcomb_next")
    }

    /// `anew` are tables that have to be made again, whatever the plan says.
    fn put(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed, anew: &[String]) -> Result<Vec<Table>> {
        let (now, there) = (Duck::objects(self)?, Duck::tables(self)?);
        let there: Vec<Table> = there.into_iter().filter(|t| t.kind == "table").collect();
        let planned: Vec<String> = plan.iter().map(|b| called(&b.table)).collect();
        let mine = |o: &Object| match scope {
            Scope::Everything => true,
            Scope::Table => o.of.as_ref().or((o.kind == "table").then_some(&o.name)).is_some_and(|n| planned.contains(n)),
            Scope::Rows => false,
        };
        let is_again = |b: &Back| matches!(b.how, How::Whole { again: true }) || anew.contains(&b.table.shown());
        let mut again: Vec<Table> = plan.iter().filter(|b| is_again(b)).map(|b| b.table.clone()).collect();
        let mut extra: Vec<Table> =
            plan.iter().filter(|b| is_again(b) && !matches!(b.how, How::Whole { again: true })).map(|b| b.table.clone()).collect();
        let mut take = |t: &Table, again: &mut Vec<Table>| {
            if !again.contains(t) {
                extra.push(t.clone());
                again.push(t.clone());
            }
        };
        if scope != Scope::Rows {
            // A table can have the same columns and still be another one, for example with a rule that wasn't there.
            for t in tables.iter().filter(|t| scope == Scope::Everything || planned.contains(&called(t))) {
                let find = |all: &[Object]| all.iter().find(|o| o.kind == "table" && o.name == called(t)).map(|o| o.sql.clone());
                if find(&now) != find(was) || anew.contains(&t.shown()) {
                    take(t, &mut again);
                }
            }
        }
        // A table can only go if nobody points to it any more. So those that do are made again as well.
        loop {
            let points = |t: &Table| t.links.iter().any(|l| l.to != t.shown() && again.iter().any(|a| a.shown() == l.to));
            let more: Vec<&Table> = there.iter().filter(|t| points(t) && !again.iter().any(|a| a.shown() == t.shown())).collect();
            let mut found = false;
            for t in more {
                match tables.iter().find(|o| o.shown() == t.shown()) {
                    _ if scope != Scope::Everything => {
                        return Err(format!(
                            "{} points to it, and DuckDB doesn't let a table go to which others point. Roll back everything instead",
                            t.shown()
                        ));
                    }
                    Some(o) => {
                        take(&o.clone(), &mut again);
                        found = true;
                    }
                    // One that is new goes anyway.
                    None => {}
                }
            }
            if !found {
                break;
            }
        }

        // What isn't wanted goes: first what leans on tables, then the tables, then what tables need.
        let gone: Vec<&Object> = now.iter().filter(|o| mine(o) && !was.contains(o)).collect();
        for o in gone.iter().rev().filter(|o| ["view", "index", "comment"].contains(&o.kind.as_str())) {
            match o.kind.as_str() {
                "comment" => self.run(&format!("comment on {} is null", o.name))?,
                kind => self.run(&format!("drop {kind} if exists {}", o.name))?,
            }
        }
        let made: Vec<String> = again.iter().map(called).collect();
        for t in parents_first(&there)
            .iter()
            .rev()
            .filter(|t| made.contains(&called(t)) || gone.iter().any(|o| o.kind == "table" && o.name == called(t)))
        {
            self.run(&format!("drop table {}", called(t)))?;
        }
        for o in gone.iter().rev().filter(|o| ["sequence", "type", "schema"].contains(&o.kind.as_str())) {
            self.run(&format!("drop {} {}", o.kind, o.name))?;
        }
        // Then what was there comes back, the other way round.
        let is = Duck::objects(self)?;
        let missing = |is: &[Object], o: &Object| !is.iter().any(|t| t.kind == o.kind && t.name == o.name);
        for o in was.iter().filter(|o| ["schema", "type", "sequence"].contains(&o.kind.as_str()) && missing(&is, o) && mine(o)) {
            self.run(o.sql.trim_end_matches(';'))?;
        }
        let again = parents_first(&again);
        for t in &again {
            let o =
                was.iter().find(|o| o.kind == "table" && o.name == called(t)).ok_or(format!("Nothing says how {} was made", t.shown()))?;
            self.run(o.sql.trim_end_matches(';'))?;
        }
        let kept: Vec<&Back> = plan.iter().filter(|b| !again.contains(&b.table)).collect();
        let order: Vec<String> = parents_first(tables).iter().map(Table::shown).collect();
        let at = |b: &&&Back| order.iter().position(|n| *n == b.table.shown());
        let mut up: Vec<&&Back> = kept.iter().collect();
        up.sort_by_key(at);
        // Rows to which others point stay where they are, and get their values back in place.
        let pointed = |t: &Table| there.iter().chain(tables).any(|o| o.links.iter().any(|l| l.to == t.shown()));
        // Children go before their parents, and all of them before the first row comes back. So it doesn't matter if two have changed places.
        for b in up.iter().rev() {
            match &b.how {
                How::Whole { .. } => self.run(&format!("delete from {}", called(&b.table)))?,
                How::Rows { remove, change, .. } => {
                    let columns: Vec<&str> = b.table.kept().iter().map(|c| c.name.as_str()).collect();
                    let by: Vec<usize> = b.table.key.iter().filter_map(|k| columns.iter().position(|c| c == k)).collect();
                    let change = change.iter().filter(|_| !pointed(&b.table)).map(|l| lines::pick(l, &by));
                    let gone: Vec<Vec<u8>> = remove.iter().cloned().chain(change).collect();
                    self.remove(&b.table, &gone)?;
                }
            }
        }
        for t in &again {
            self.fill(t, feed)?;
        }
        for b in up {
            match &b.how {
                How::Whole { .. } => self.fill(&b.table, feed)?,
                How::Rows { change, add, .. } => {
                    let columns: Vec<&str> = b.table.kept().iter().map(|c| c.name.as_str()).collect();
                    let kinds = kinds(&b.table, &columns);
                    let stay = pointed(&b.table);
                    if stay {
                        self.set(&b.table, &columns, &kinds, change)?;
                    }
                    let all: Vec<&Vec<u8>> = change.iter().filter(|_| !stay).chain(add).collect();
                    for some in all.chunks(2_000) {
                        let rows: Vec<_> = some.iter().map(|l| lines::texts(l)).collect();
                        self.run(&insert(&b.table, &columns, &kinds, &rows)?)?;
                    }
                }
            }
        }
        // Whatever leans on a table comes last.
        let is = Duck::objects(self)?;
        for o in was.iter().filter(|o| missing(&is, o)) {
            if mine(o) || now.contains(o) || o.of.as_ref().is_some_and(|t| made.contains(t)) {
                self.run(o.sql.trim_end_matches(';'))?;
            }
        }
        // A comment can be there with other words.
        for o in was.iter().filter(|o| o.kind == "comment" && mine(o) && !is.contains(o) && !missing(&is, o)) {
            self.run(&o.sql)?;
        }
        Ok(extra)
    }

    /// Gives rows that are there their values back. Only what is different is written, because DuckDB takes a row away and puts it back if a
    /// column is named that an index or a link needs, also with the same value.
    fn set(&mut self, t: &Table, columns: &[&str], kinds: &[&str], rows: &[Vec<u8>]) -> Result<()> {
        let of = |i: usize| format!("cast(g.{ROW}[{}] as {})", i + 1, kinds[i]);
        let (key, others): (Vec<usize>, Vec<usize>) = (0..columns.len()).partition(|i| t.key.iter().any(|k| k == columns[*i]));
        let same = key.iter().map(|i| format!("t.{} = {}", name(columns[*i]), of(*i))).collect::<Vec<_>>().join(" and ");
        for some in rows.chunks(2_000) {
            let rows: Vec<_> = some.iter().map(|l| lines::texts(l)).collect();
            // For each row, which columns differ: `0110`
            let differs: Vec<String> =
                others.iter().map(|i| format!("(t.{} is distinct from {})::integer", name(columns[*i]), of(*i))).collect();
            if differs.is_empty() {
                return Ok(());
            }
            let sql = format!(
                "select [concat({}), {}] as {ROW} from {} as t, {} as g where {same}",
                differs.join(", "),
                (0..columns.len()).map(|i| format!("g.{ROW}[{}]", i + 1)).collect::<Vec<_>>().join(", "),
                called(t),
                given(&rows)?
            );
            let mut groups: BTreeMap<String, Vec<Vec<Option<String>>>> = BTreeMap::new();
            self.now()?.rows(&sql, HOURS, &mut |mut r| {
                let which = r.remove(0).unwrap_or_default();
                groups.entry(which).or_default().push(r);
                Ok(())
            })?;
            for (which, rows) in groups {
                let new =
                    others.iter().zip(which.chars()).filter(|(_, d)| *d == '1').map(|(i, _)| format!("{} = {}", name(columns[*i]), of(*i)));
                let new = new.collect::<Vec<_>>().join(", ");
                if !new.is_empty() {
                    self.run(&format!("update {} as t set {new} from {} as g where {same}", called(t), given(&rows)?))?;
                }
            }
        }
        Ok(())
    }
    /// Deletes the rows with these keys.
    fn remove(&mut self, t: &Table, keys: &[Vec<u8>]) -> Result<()> {
        let key: Vec<&str> = t.key.iter().map(String::as_str).collect();
        let same: Vec<String> = key
            .iter()
            .zip(kinds(t, &key))
            .enumerate()
            .map(|(i, (k, kind))| format!("t.{} = cast(g.{ROW}[{}] as {kind})", name(k), i + 1))
            .collect();
        for some in keys.chunks(2_000) {
            let rows: Vec<_> = some.iter().map(|k| lines::texts(k)).collect();
            self.run(&format!("delete from {} as t using {} as g where {}", called(t), given(&rows)?, same.join(" and ")))?;
        }
        Ok(())
    }
}

impl Keep for Duck {
    fn identity(&mut self) -> Result<Option<String>> {
        Ok(Some("duckdb".into()))
    }
    fn tables(&mut self) -> Result<Vec<Table>> {
        Duck::tables(self)
    }
    fn objects(&mut self) -> Result<Vec<Object>> {
        Duck::objects(self)
    }
    /// The number that comes next. In a program that has just begun, DuckDB shows it as the first one, and what it calls the last one can be
    /// from before somebody has set it back.
    fn counters(&mut self) -> Result<Vec<Counter>> {
        let sql = "select schema_name s, sequence_name n, start_value b, increment_by i, min_value l, max_value h from duckdb_sequences()
            where database_name = current_database() and not temporary order by s, n";
        let all = self.now()?.all(sql)?;
        let one = |c: &serde_json::Value| {
            let of = |n: &str, or: i64| c[n].as_i64().unwrap_or(or);
            let next = of("b", 1);
            // One that is used up has no next number. Then the last one says it.
            let over = next < of("l", i64::MIN) || next > of("h", i64::MAX);
            // At the very end of all numbers, the next one has begun from the other side.
            let last = if over { next.wrapping_sub(of("i", 1)) } else { next };
            Counter { name: full(&super::of(c, "s"), &super::of(c, "n")), of: None, last, used: over }
        };
        Ok(all.iter().map(one).collect())
    }
    fn hold_still(&mut self) -> Result<()> {
        // Taken before anything is read. If somebody writes in between, the file counts as another one, which costs time and nothing else.
        self.still = Some(self.stamp());
        self.run("begin transaction")
    }
    fn rest(&mut self) -> Result<()> {
        (self.still, self.look) = (None, None);
        // The program ends without having made anything final. A file that wasn't there before is ours.
        if self.write.take().is_some() && self.made {
            let _ = std::fs::remove_file(&self.file);
            let mut wal = self.file.clone().into_os_string();
            wal.push(".wal");
            let _ = std::fs::remove_file(wal);
        }
        self.made = false;
        Ok(())
    }
    /// DuckDB doesn't say which rows are new. But if the file is the same as it was, none are, and that is what the sign is for.
    fn mark(&mut self) -> Result<Option<String>> {
        Ok(Some("0".into()))
    }
    fn sign(&mut self, _: &Table) -> Result<String> {
        Ok(self.still.clone().unwrap_or_else(|| self.stamp()))
    }
    fn count(&mut self, t: &Table, _: Option<&str>) -> Result<(u64, u64)> {
        let all = self.now()?.all(&format!("select count(*) n from {}", called(t)))?;
        Ok((all.first().and_then(|n| n["n"].as_u64()).unwrap_or(0), 0))
    }
    fn lines(&mut self, t: &Table, columns: &[&str], _: Option<&str>, take: Take) -> Result<()> {
        let odd: Vec<(&&str, &str)> = columns.iter().zip(kinds(t, columns)).filter(|(_, k)| is_odd(k)).collect();
        for (c, kind) in odd {
            let n = name(c);
            let sql = format!("select 1 as one from {} where (try_cast({n}::varchar as {kind})) is distinct from {n} limit 1", called(t));
            if !self.now()?.all(&sql)?.is_empty() {
                return Err(format!(
                    "{} has values in {c} that DuckDB can't write as text and read again, so its rows can't be remembered",
                    t.shown()
                ));
            }
        }
        // A table without any column that is kept still has rows.
        let texts = if columns.is_empty() {
            "'1'".into()
        } else {
            columns.iter().map(|c| format!("{}::varchar", name(c))).collect::<Vec<_>>().join(", ")
        };
        let key = t.key.iter().map(|k| name(k)).collect::<Vec<_>>().join(", ");
        let order = if key.is_empty() { String::new() } else { format!(" order by {key}") };
        let mut line = Vec::with_capacity(1024);
        self.now()?.values(&format!("select [{texts}] as {ROW} from {}{order}", called(t)), HOURS, &mut |r| {
            line.clear();
            for (i, v) in r.iter().enumerate() {
                if i > 0 {
                    line.push(b'\t');
                }
                match v {
                    Some(v) => lines::push(&mut line, v.as_bytes()),
                    None => line.extend_from_slice(b"\\N"),
                }
            }
            take(&line)
        })
    }

    fn begin(&mut self, _: &[Table]) -> Result<()> {
        (self.look, self.still) = (None, None);
        self.made = !self.file.is_file();
        let mut c = self.start(super::Use::Write)?;
        c.run("begin transaction")?;
        self.write = Some(c);
        Ok(())
    }

    fn put_back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        // Rows of a table to which others point can't all go at once.
        let there = Duck::tables(self)?;
        let whole = |b: &&Back| matches!(b.how, How::Whole { .. });
        let whole: Vec<String> = plan.iter().filter(whole).map(|b| b.table.shown()).collect();
        let pointed = |n: &String| tables.iter().chain(&there).any(|t| t.links.iter().any(|l| l.to == *n));
        let anew: Vec<String> = if scope == Scope::Everything { whole.into_iter().filter(pointed).collect() } else { vec![] };
        // What isn't final can't be seen in the file by anybody, so this is how it was when it was locked.
        let before = self.stamp();
        match self.put(plan, tables, was, scope, feed, &anew) {
            Err(why) if scope == Scope::Everything && is_bound(&why) => {
                // The error has ended the program and taken back everything. Now all tables that hang together are made again.
                self.write = None;
                if self.stamp() != before {
                    return Err("Somebody wrote to it in the meantime, so nothing was rolled back. Look at the changes again".into());
                }
                let made = self.made;
                Keep::begin(self, &[])?;
                self.made = made;
                let touched: Vec<String> = plan.iter().map(|b| b.table.shown()).collect();
                self.put(plan, tables, was, scope, feed, &together(&touched, tables))
            }
            Err(why) if is_bound(&why) => Err(format!(
                "DuckDB doesn't let these rows change while rows of another table point to them. Roll back everything instead. {why}"
            )),
            done => done,
        }
    }

    fn set_counters(&mut self, counters: &[Counter]) -> Result<()> {
        for n in counters {
            self.run(&format!("select setval({}, {}, {})", text(&n.name), n.last, n.used))?;
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        self.run("commit")?;
        // It is final now. When the program ends, it takes everything into the one file.
        self.made = false;
        self.write.take().map_or(Ok(()), |c| c.end())
    }
}
