//! What the memory needs from PostgreSQL.
use super::{Postgres, name, said, text};
use crate::{Back, Counter, Feed, How, Keep, Object, Result, Scope, Table, Take};
use ::postgres::types::Type;
use std::io::{BufRead as _, Write as _};

/// The full name of a table in SQL.
fn full(t: &Table) -> String {
    format!("{}.{}", name(&t.schema), name(&t.name))
}
fn names(columns: &[&str]) -> String {
    columns.iter().map(|c| name(c)).collect::<Vec<_>>().join(", ")
}
/// Rows that were written by a transaction which the mark couldn't see. PostgreSQL keeps the number of that transaction with every row.
fn since(mark: &str) -> String {
    // The mark has 64 bits and rows keep 32. They mean the same as long as less than two billion transactions lie between.
    let short = mark.parse::<u64>().unwrap_or(0) & 0xffff_ffff;
    format!("age(xmin) <= age('{short}'::xid)")
}

impl Postgres {
    fn run(&mut self, sql: &str) -> Result<()> {
        self.client.batch_execute(sql).map_err(|e| said(&e))
    }

    /// Tries something without losing what was done before, if it fails.
    fn attempt(&mut self, sql: &str) -> Result<()> {
        self.run("savepoint rowcomb")?;
        match self.run(sql) {
            Ok(()) => self.run("release savepoint rowcomb"),
            Err(why) => {
                self.run("rollback to savepoint rowcomb; release savepoint rowcomb")?;
                Err(why)
            }
        }
    }

    /// Sends lines into a table.
    fn fill(&mut self, into: &str, columns: &[&str], feed: &mut dyn FnMut(Take) -> Result<()>) -> Result<()> {
        let mut w = self.client.copy_in(&format!("copy {into} ({}) from stdin", names(columns))).map_err(|e| said(&e))?;
        let mut broken = None;
        let fed = feed(&mut |line| {
            w.write_all(line).and_then(|_| w.write_all(b"\n")).map_err(|e| {
                broken = Some(e.to_string());
                "The server stopped taking rows".to_string()
            })
        });
        let done = w.finish().map_err(|e| said(&e));
        // What the server said is more useful than that the writing broke off.
        done.map(|_| ()).and(fed)
    }

    /// Puts single rows back: what is gone comes in first, then what was changed, and what is new goes last. In this order, links between
    /// tables hold at every moment.
    fn rows_back(&mut self, plan: &[&Back]) -> Result<()> {
        let one = |b: &Back| {
            if let How::Rows { remove, change, add } = &b.how {
                Some((b.table.clone(), remove.clone(), change.clone(), add.clone()))
            } else {
                None
            }
        };
        let all: Vec<_> = plan.iter().copied().filter_map(one).collect();
        let order = by_links(&all.iter().map(|a| a.0.clone()).collect::<Vec<_>>());
        let always = |t: &Table| {
            if t.columns.iter().any(|c| c.default.as_deref() == Some("counts up by itself")) { " overriding system value" } else { "" }
        };
        for &i in &order {
            let (t, remove, change, add) = &all[i];
            let kept: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
            let key: Vec<&str> = t.key.iter().map(String::as_str).collect();
            for (what, columns, lines) in [("add", &kept, add), ("change", &kept, change), ("remove", &key, remove)] {
                let types: Vec<String> = columns
                    .iter()
                    .map(|c| format!("{} {}", name(c), t.columns.iter().find(|x| x.name == **c).map_or("text", |x| &x.kind)))
                    .collect();
                self.run(&format!("create temporary table rowcomb_{what}_{i} ({}) on commit drop", types.join(", ")))?;
                self.fill(&format!("pg_temp.rowcomb_{what}_{i}"), columns, &mut |take| lines.iter().try_for_each(|l| take(l)))?;
                self.run(&format!("analyze pg_temp.rowcomb_{what}_{i}"))?;
            }
        }
        for &i in &order {
            let t = &all[i].0;
            let kept: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
            self.run(&format!("insert into {} ({}){} select * from pg_temp.rowcomb_add_{i}", full(t), names(&kept), always(t)))?;
        }
        for &i in &order {
            let t = &all[i].0;
            let set: Vec<String> =
                t.kept().iter().filter(|c| !t.key.contains(&c.name)).map(|c| format!("{0} = o.{0}", name(&c.name))).collect();
            if !set.is_empty() {
                self.run(&format!(
                    "update {} t set {} from pg_temp.rowcomb_change_{i} o where {}",
                    full(t),
                    set.join(", "),
                    same(t, "t", "o")
                ))?;
            }
        }
        for &i in order.iter().rev() {
            self.stop_if_linked(&all[i].0, i)?;
            self.run(&format!("delete from {} t using pg_temp.rowcomb_remove_{i} o where {}", full(&all[i].0), same(&all[i].0, "t", "o")))?;
        }
        Ok(())
    }

    /// Rows of other tables can point to a row that has to go. Depending on the link, they would silently go too, so this has to stop.
    fn stop_if_linked(&mut self, t: &Table, i: usize) -> Result<()> {
        let sql = "select n.nspname::text, r.relname::text,
                (select array_agg(a.attname::text order by k.n) from unnest(c.conkey) with ordinality k(num, n) join pg_attribute a on a.attrelid = c.conrelid and a.attnum = k.num),
                (select array_agg(a.attname::text order by k.n) from unnest(c.confkey) with ordinality k(num, n) join pg_attribute a on a.attrelid = c.confrelid and a.attnum = k.num)
             from pg_constraint c join pg_class r on r.oid = c.conrelid join pg_namespace n on n.oid = r.relnamespace
             where c.contype = 'f' and c.conparentid = 0 and c.confrelid = to_regclass($1)";
        for r in self.client.query_typed(sql, &[(&full(t), Type::TEXT)]).map_err(|e| said(&e))? {
            let (schema, table, from, to): (String, String, Vec<String>, Vec<String>) = (r.get(0), r.get(1), r.get(2), r.get(3));
            let on: Vec<String> = from.iter().zip(&to).map(|(f, t)| format!("c.{} = t.{}", name(f), name(t))).collect();
            let own = if schema == t.schema && table == t.name {
                format!(" and not exists (select from pg_temp.rowcomb_remove_{i} x where {})", same(t, "c", "x"))
            } else {
                String::new()
            };
            let count = format!(
                "select count(*) from {}.{} c join {} t on {} join pg_temp.rowcomb_remove_{i} o on {}{own}",
                name(&schema),
                name(&table),
                full(t),
                on.join(" and "),
                same(t, "t", "o")
            );
            let n: i64 = self.client.query_typed_one(&count, &[]).map_err(|e| said(&e))?.get(0);
            if n > 0 {
                return Err(format!(
                    "{n} rows of {table} point to rows of {} that would go. Roll {table} back as well, or everything",
                    t.name
                ));
            }
        }
        Ok(())
    }

    fn drop_object(&mut self, o: &Object) -> Result<()> {
        let of = o.of.clone().unwrap_or_default();
        let own = o.name.strip_prefix(&format!("{of} ")).unwrap_or(&o.name);
        let n = &o.name;
        let sql = match o.kind.as_str() {
            "schema" => format!("drop schema if exists {n} cascade"),
            "extension" => format!("drop extension if exists {n} cascade"),
            "type" if o.sql.starts_with("create domain") => format!("drop domain if exists {n} cascade"),
            "type" => format!("drop type if exists {n} cascade"),
            "sequence" => format!("drop sequence if exists {n} cascade"),
            "function" => format!("drop routine if exists {n} cascade"),
            "table" => format!("drop table if exists {n} cascade"),
            "view" if o.sql.starts_with("create materialized") => format!("drop materialized view if exists {n} cascade"),
            "view" => format!("drop view if exists {n} cascade"),
            "index" => format!("drop index if exists {n} cascade"),
            "constraint" | "link" => format!("alter table if exists {of} drop constraint if exists {own} cascade"),
            "trigger" => format!("drop trigger if exists {own} on {of}"),
            "policy" => format!("drop policy if exists {own} on {of}"),
            "row security" => format!("alter table if exists {of} disable row level security"),
            // `grant … on … to …` and `comment on … is …`
            "rights" => match o.sql.split_once(" on ").and_then(|s| s.1.rsplit_once(" to ")) {
                Some((what, who)) => format!("revoke all on {what} from {who}"),
                None => return Ok(()),
            },
            "comment" => match o.sql.split_once(" is ") {
                Some((what, _)) => format!("{what} is null"),
                None => return Ok(()),
            },
            // An owner says something about an object and is none itself.
            _ => return Ok(()),
        };
        self.run(&sql)
    }

    /// Makes everything that isn't there. Things can need each other in any order, so what fails is tried again after the others.
    fn make(&mut self, wanted: &[&Object]) -> Result<()> {
        self.run("set local check_function_bodies = off")?;
        let mut left: Vec<&Object> = wanted.to_vec();
        while !left.is_empty() {
            let (mut next, mut why) = (vec![], String::new());
            for o in &left {
                if let Err(e) = self.attempt(&o.sql) {
                    why = format!("The {} {} can't be made again. {e}", o.kind, o.name);
                    next.push(*o);
                }
            }
            if next.len() == left.len() {
                return Err(why);
            }
            left = next;
        }
        Ok(())
    }
}

/// The same row in two tables, by the key.
fn same(t: &Table, a: &str, b: &str) -> String {
    t.key.iter().map(|k| format!("{a}.{0} = {b}.{0}", name(k))).collect::<Vec<_>>().join(" and ")
}

/// Tables in an order in which each comes after those that it points to. Where they point to each other, any order is as good.
fn by_links(tables: &[Table]) -> Vec<usize> {
    let mut order: Vec<usize> = vec![];
    fn visit(i: usize, tables: &[Table], order: &mut Vec<usize>, open: &mut Vec<usize>) {
        if order.contains(&i) || open.contains(&i) {
            return;
        }
        open.push(i);
        for l in &tables[i].links {
            if let Some(j) = tables.iter().position(|t| t.shown() == l.to) {
                visit(j, tables, order, open);
            }
        }
        open.pop();
        order.push(i);
    }
    (0..tables.len()).for_each(|i| visit(i, tables, &mut order, &mut vec![]));
    order
}

impl Keep for Postgres {
    fn identity(&mut self) -> Result<Option<String>> {
        // Products that only speak PostgreSQL's language may not know this. Then nothing is known about their history.
        let sql = "select (select system_identifier from pg_control_system())::text || '/' || (select oid from pg_database where datname = current_database())::text";
        Ok(self.client.query_typed_one(sql, &[]).ok().map(|r| r.get(0)))
    }
    fn tables(&mut self) -> Result<Vec<Table>> {
        Postgres::tables(self)
    }
    fn objects(&mut self) -> Result<Vec<Object>> {
        Postgres::objects(self)
    }
    fn counters(&mut self) -> Result<Vec<Counter>> {
        let sql = "select format('%I.%I', n.nspname, c.relname),
                (select case tn.nspname when 'public' then t.relname::text else tn.nspname || '.' || t.relname end
                    from pg_depend d join pg_class t on t.oid = d.refobjid join pg_namespace tn on tn.oid = t.relnamespace
                    where d.classid = 'pg_class'::regclass and d.objid = c.oid and d.refclassid = 'pg_class'::regclass and d.deptype in ('a', 'i') limit 1)
            from pg_class c join pg_namespace n on n.oid = c.relnamespace where c.relkind = 'S' and n.nspname !~ '^pg_' and n.nspname <> 'information_schema' order by 1";
        self.looking(|p| {
            let all: Vec<(String, Option<String>)> =
                p.client.query_typed(sql, &[]).map_err(|e| said(&e))?.iter().map(|r| (r.get(0), r.get(1))).collect();
            all.into_iter()
                .map(|(n, of)| {
                    let r = p.client.query_typed_one(&format!("select last_value, is_called from {n}"), &[]).map_err(|e| said(&e))?;
                    Ok(Counter { name: n, of, last: r.get(0), used: r.get(1) })
                })
                .collect()
        })
    }
    fn hold_still(&mut self) -> Result<()> {
        self.start("begin transaction isolation level repeatable read read only")
    }
    fn rest(&mut self) -> Result<()> {
        self.end("rollback")
    }
    fn mark(&mut self) -> Result<Option<String>> {
        // The oldest transaction that is still open. Whatever it or a later one writes may be new.
        let r = self.client.query_typed_one("select txid_snapshot_xmin(txid_current_snapshot())::text", &[]);
        Ok(r.ok().map(|r| r.get(0)))
    }
    fn sign(&mut self, t: &Table) -> Result<String> {
        // Besides the table itself: its file, which is another one after a `truncate`, the numbers of its columns, because one that went and
        // came back has lost its values without a row being written, its partitions, and the names of values that types bring along.
        let sql = "select concat_ws(' ', c.oid, c.relfilenode,
                (select string_agg(a.attnum::text, ',' order by a.attnum) from pg_attribute a where a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped),
                (select string_agg(concat_ws(':', p.oid, p.relfilenode), ',' order by p.oid) from pg_class p
                    where p.oid in (select inhrelid from pg_inherits where inhparent = c.oid union select relid from pg_partition_tree(c.oid))),
                (select md5(string_agg(concat_ws(':', e.oid, e.enumlabel), ',' order by e.oid)) from pg_enum e),
                (select md5(string_agg(concat_ws(':', a.attrelid, a.attnum, a.attname, a.atttypid), ',' order by a.attrelid, a.attnum))
                    from pg_attribute a join pg_class k on k.oid = a.attrelid where k.relkind = 'c' and a.attnum > 0 and not a.attisdropped))
            from pg_class c where c.oid = to_regclass($1)";
        let r = self.client.query_typed_opt(sql, &[(&full(t), Type::TEXT)]).map_err(|e| said(&e))?;
        Ok(r.map(|r| r.get(0)).unwrap_or_default())
    }
    fn count(&mut self, t: &Table, mark: Option<&str>) -> Result<(u64, u64)> {
        let written = mark.map_or("0::int8".into(), |m| format!("count(*) filter (where {})", since(m)));
        let r = self.client.query_typed_one(&format!("select count(*), {written} from {}", full(t)), &[]).map_err(|e| said(&e))?;
        Ok((r.get::<_, i64>(0) as u64, r.get::<_, i64>(1) as u64))
    }
    fn lines(&mut self, t: &Table, columns: &[&str], mark: Option<&str>, take: Take) -> Result<()> {
        let only = mark.map(|m| format!(" where {}", since(m))).unwrap_or_default();
        let order = if t.key.is_empty() {
            String::new()
        } else {
            format!(" order by {}", names(&t.key.iter().map(String::as_str).collect::<Vec<_>>()))
        };
        self.run("set local work_mem = '64MB'")?;
        let mut from = self
            .client
            .copy_out(&format!("copy (select {} from {}{only}{order}) to stdout", names(columns), full(t)))
            .map_err(|e| said(&e))?;
        let mut line = Vec::with_capacity(1024);
        while from.read_until(b'\n', &mut line).map_err(|e| format!("Reading {} broke off: {e}", t.name))? > 0 {
            line.pop();
            take(&line)?;
            line.clear();
        }
        Ok(())
    }

    fn begin(&mut self, tables: &[Table]) -> Result<()> {
        self.start("begin")?;
        for t in tables {
            // A table that is gone can't be locked, and doesn't have to be.
            if !self.sign(t)?.is_empty() {
                self.run(&format!("lock table {} in share row exclusive mode", full(t)))
                    .map_err(|e| format!("Another program is working on {}. {e}", t.name))?;
            }
        }
        Ok(())
    }

    fn as_here(&mut self, was: &[Object], counters: &[Counter], is: &[Object]) -> Result<Vec<Object>> {
        let belongs = |o: &&Object| ["owner", "rights"].contains(&o.kind.as_str());
        // Whatever there is to own there. The sequences that go with a table have no owner of their own, but a counter.
        let owned = was.iter().filter(|o| o.kind == "owner").map(|o| &o.name);
        let there: Vec<&String> = owned.chain(counters.iter().map(|c| &c.name)).collect();
        let about = |o: &&Object| {
            let rest = |t: &&String| {
                o.name.strip_prefix(t.as_str()).is_some_and(|r| if o.kind == "owner" { r.is_empty() } else { r.starts_with(' ') })
            };
            there.iter().any(rest)
        };
        Ok(was.iter().filter(|o| !belongs(o)).chain(is.iter().filter(belongs).filter(about)).cloned().collect())
    }

    fn put_back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>> {
        let all = scope == Scope::Everything;
        let now = Postgres::objects(self)?;
        // Triggers would change what is written back. Whoever doesn't own the table can't switch them off, and then the look afterwards tells.
        // Each one is switched on again as it was, and one that was off stays off.
        let mut quiet = vec![];
        for b in plan.iter().filter(|b| !matches!(b.how, How::Whole { again: true })) {
            let sql = "select tgname::text, tgenabled::text, format('%I', tgname) from pg_trigger where tgrelid = to_regclass($1) and not tgisinternal and tgenabled <> 'D'";
            let found: Vec<(String, String, String)> = self
                .client
                .query_typed(sql, &[(&full(&b.table), Type::TEXT)])
                .map_err(|e| said(&e))?
                .iter()
                .map(|r| (r.get(0), r.get(1), r.get(2)))
                .collect();
            for (n, state, written) in found {
                if self.attempt(&format!("alter table {} disable trigger {}", full(&b.table), name(&n))).is_ok() {
                    quiet.push((b.table.clone(), n, state, written));
                }
            }
        }
        let is = |a: &Object, b: &Object| a.kind == b.kind && a.name == b.name;
        // The names of tables as the list of objects writes them.
        let mut listed = std::collections::HashMap::new();
        for t in tables {
            let sql = "select format('%I.%I', $1::text, $2::text)";
            let n: String =
                self.client.query_typed_one(sql, &[(&t.schema, Type::TEXT), (&t.name, Type::TEXT)]).map_err(|e| said(&e))?.get(0);
            listed.insert(full(t), n);
        }
        let of = |t: &Table| listed.get(&full(t)).cloned().unwrap_or_else(|| full(t));
        let mut again: Vec<Table> = plan.iter().filter(|b| matches!(b.how, How::Whole { again: true })).map(|b| b.table.clone()).collect();
        let whole: Vec<Table> = plan.iter().filter(|b| matches!(b.how, How::Whole { again: false })).map(|b| b.table.clone()).collect();
        let mut extra = vec![];
        let planned: Vec<String> = plan.iter().map(|b| of(&b.table)).collect();
        let mine = |o: &Object| all || scope == Scope::Table && o.of.as_ref().is_some_and(|t| planned.contains(t));
        // What came later goes, and what was changed has to be made again as it was.
        let later: Vec<&Object> = now.iter().rev().filter(|o| mine(o) && !was.contains(o)).collect();
        for o in &later {
            if !(o.kind == "table" && was.iter().any(|w| is(w, o))) {
                self.drop_object(o)?;
            }
        }
        if all {
            // With a type or a function, columns can have gone too. Tables that lost some are made again as well.
            let left = Postgres::objects(self)?;
            for t in tables {
                if again.contains(t) {
                    continue;
                }
                let n = of(t);
                let find = |all: &[Object]| all.iter().find(|o| o.kind == "table" && o.name == n).map(|o| o.sql.clone());
                if find(&left) != find(was) {
                    if !plan.iter().any(|b| b.table == *t) {
                        extra.push(t.clone());
                    }
                    again.push(t.clone());
                }
            }
        }
        let made: Vec<String> = again.iter().map(&of).collect();
        for n in &made {
            self.run(&format!("drop table if exists {n} cascade"))?;
        }
        let whole: Vec<Table> = whole.into_iter().filter(|t| !again.contains(t)).collect();
        let filled: Vec<String> = whole.iter().map(&of).collect();
        // Links and indexes go before a table is filled, and are made again afterwards. That is more than four times faster.
        let leans = |o: &Object, on: &[String], kinds: &[&str]| {
            let own = o.of.as_ref().is_some_and(|t| on.contains(t)) && kinds.contains(&o.kind.as_str()) && !o.sql.contains(" CHECK (");
            own || o.kind == "link" && on.iter().any(|w| o.sql.contains(&format!("REFERENCES {w}(")))
        };
        let there = Postgres::objects(self)?;
        let mut lifted: Vec<Object> = there.iter().filter(|o| leans(o, &filled, &["index", "constraint", "link"])).cloned().collect();
        lifted.sort_by_key(|o| o.kind != "link");
        for o in &lifted {
            self.drop_object(o)?;
        }
        if !filled.is_empty() {
            self.run(&format!("truncate {}", filled.join(", ")))?;
        }
        // Tables first, then their rows, and everything that leans on them last.
        let there = Postgres::objects(self)?;
        let part_of = |o: &Object| made.iter().any(|m| o.sql.contains(&format!(" partition of {m} ")));
        let parts: Vec<&String> = was.iter().filter(|o| part_of(o)).map(|o| &o.name).collect();
        let missing = |o: &&Object| {
            // Of what only says something about an object, such as its owner, the content counts as well.
            let says = ["owner", "rights", "comment"].contains(&o.kind.as_str());
            let gone = !there.iter().any(|t| is(t, o) && (!says || t.sql == o.sql));
            // Without `all`, only what was there a moment ago or belongs to a table that is made again comes back.
            let belongs = |n: &String| made.contains(n) || parts.contains(&n);
            gone && (mine(o) || now.iter().any(|n| n == *o) || o.of.as_ref().is_some_and(belongs) || belongs(&o.name))
        };
        // Beyond what is rolled back, something that somebody has made since can hang on a table that had to go. It has to come back too,
        // and if it can't, nothing is rolled back.
        let beyond = |o: &&Object| {
            !mine(o)
                && o.kind != "table"
                && !was.contains(o)
                && !there.iter().any(|t| is(t, o))
                && !o.of.as_ref().is_some_and(|t| made.contains(t))
        };
        let lost: Vec<&Object> = now.iter().filter(beyond).collect();
        let early = ["schema", "extension", "type", "sequence", "function", "table", "sequence owner"];
        let (first, last): (Vec<&Object>, Vec<&Object>) = was.iter().filter(missing).partition(|o| early.contains(&o.kind.as_str()));
        self.make(&first)?;
        for t in again.iter().chain(&whole) {
            let kept: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
            self.fill(&full(t), &kept, &mut |take| feed(t, take))?;
        }
        let single: Vec<&Back> = plan.iter().filter(|b| matches!(b.how, How::Rows { .. }) && !again.contains(&b.table)).collect();
        self.run("savepoint rowcomb_rows")?;
        if let Err(why) = self.rows_back(&single) {
            // Two rows can have changed places in a column where every value may stand only once. Then no order of single steps works, and
            // whatever insists on that has to wait until all rows are back.
            if !why.contains("unique constraint") && !why.contains("exclusion constraint") {
                return Err(why);
            }
            self.run("rollback to savepoint rowcomb_rows")?;
            let names: Vec<String> = single.iter().map(|b| of(&b.table)).collect();
            let strict = |o: &&Object| {
                leans(o, &names, &["index", "constraint", "link"])
                    && !o.sql.contains(" PRIMARY KEY ")
                    && (o.kind == "link" || o.sql.contains("UNIQUE") || o.sql.contains("EXCLUDE"))
            };
            let mut more: Vec<Object> = Postgres::objects(self)?.iter().filter(strict).cloned().collect();
            more.sort_by_key(|o| o.kind != "link");
            for o in &more {
                self.drop_object(o)?;
            }
            self.rows_back(&single)?;
            lifted.extend(more);
        }
        // What was lifted comes back as it was a moment ago, or as it was at the checkpoint.
        let own: Vec<&Object> = lifted.iter().filter(|o| !last.iter().any(|l| is(l, o))).filter(|o| !all || was.contains(o)).collect();
        let lost = lost.into_iter().filter(|o| !lifted.iter().any(|l| is(l, o)));
        self.make(&own.into_iter().chain(last.iter().copied()).chain(lost).collect::<Vec<_>>())?;
        for o in last.iter().filter(|o| o.sql.starts_with("create materialized")) {
            self.run(&format!("refresh materialized view {}", o.name))?;
        }
        // Triggers can't be switched on again while a link still waits to be checked.
        self.run("set constraints all immediate")?;
        for (t, n, state, written) in quiet {
            // One that was made again has the state that it had at the checkpoint.
            let t_is = of(&t);
            let again = made.contains(&t_is) || later.iter().any(|o| o.kind == "trigger" && o.name == format!("{t_is} {written}"));
            if !again {
                let how = match state.as_str() {
                    "A" => "enable always",
                    "R" => "enable replica",
                    _ => "enable",
                };
                self.run(&format!("alter table {} {how} trigger {}", full(&t), name(&n)))?;
            }
        }
        Ok(extra)
    }

    fn set_counters(&mut self, counters: &[Counter]) -> Result<()> {
        for c in counters {
            self.run(&format!(
                "select setval(to_regclass({}), {}, {}) where to_regclass({}) is not null",
                text(&c.name),
                c.last,
                c.used,
                text(&c.name)
            ))?;
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        self.end("commit")
    }
}
