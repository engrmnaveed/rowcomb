//! Rolling back.
use crate::{
    Changes, Checkpoint, Copy, Kept, Kind, Print, Result, Store,
    compare::{difference, same_columns},
    short,
    store::is_later,
};
use rowcomb_drivers::{Back, Counter, How, Keep, Object, Scope, Table, lines};
use std::collections::HashSet;

/// What shall be rolled back.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Everything,
    Table(String),
    /// Only the rows with these keys.
    Rows(String, Vec<Vec<Option<String>>>),
}

/// What a roll back did.
#[derive(Debug)]
pub struct Done {
    pub changes: Changes,
    /// The checkpoint that was taken before, with which the roll back can be rolled back.
    pub before: Checkpoint,
}

/// So many rows are put back one by one. Above that, the whole table is filled again, which is quicker then.
const SINGLE: usize = 200_000;

const CHANGED: &str = "Somebody changed something since you looked, so nothing was rolled back. Look at the changes again";

impl Store {
    /// Rolls back to a checkpoint. `seen` names the changes that the user has looked at. If something else changed meanwhile, nothing is done.
    pub fn roll_back(&self, db: &mut dyn Keep, c: &Checkpoint, what: &What, seen: Option<&str>) -> Result<Done> {
        self.make_like(self, db, c, what, seen)
    }

    /// The same with a checkpoint that can be one of another database, which is in this store. The one that is taken before goes into `own`,
    /// where those of the database are that is written to.
    pub fn make_like(&self, own: &Store, db: &mut dyn Keep, c: &Checkpoint, what: &What, seen: Option<&str>) -> Result<Done> {
        // Whatever can be written over or goes has to be in there, however large it is. Otherwise there would be no way back. Tables that
        // the checkpoint doesn't hold aren't touched.
        let left_out = c.left_out();
        let wanted = |t: &str| match what {
            What::Everything => !left_out.iter().any(|l| l == t),
            What::Table(only) | What::Rows(only, _) => only == t,
        };
        let copy = Copy::Where(&wanted);
        let (why, beside) = match &c.elsewhere {
            Some(n) => (format!("Before it was made like {}", n.there), None),
            None => ("Before rolling back".to_string(), Some(c.id.as_str())),
        };
        let before = own.take_beside(db, Kind::Back, &why, copy, beside, &mut |_, _, _| {})?;
        let identity = db.identity()?;
        let is = db.objects()?;
        let c = &*c.as_here(db, &is)?;
        let now: Vec<Table> = db.tables()?.into_iter().filter(|t| t.holds_rows()).collect();
        let only = match what {
            What::Everything => None,
            What::Table(t) | What::Rows(t, _) => Some(t.as_str()),
        };
        if let Some(t) = only
            && !c.tables.iter().any(|k| k.table.shown() == t)
        {
            return Err(match &c.elsewhere {
                Some(n) => format!("{t} isn't in {}, so there is nothing to make it like", n.there),
                None => format!("{t} wasn't there at the checkpoint, so there is nothing to put back"),
            });
        }
        let locked: Vec<Table> = now.iter().filter(|t| only.is_none_or(|o| t.shown() == o)).cloned().collect();
        if let Err(why) = db.begin(&locked) {
            db.rest()?;
            return Err(why);
        }
        let done = self.roll(db, c, what, seen, &identity, &is, &now, only);
        match done {
            Ok(changes) => db.finish().map(|_| Done { changes, before }),
            Err(why) => {
                let half = db.is_half_done();
                db.rest()?;
                if half {
                    let why = why.trim_end_matches(", so nothing was rolled back");
                    return Err(format!(
                        "{why}. This is left half done, because the database makes some steps final at once. The way back to how it was before is the checkpoint {}",
                        before.id
                    ));
                }
                Err(why)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn roll(
        &self,
        db: &mut dyn Keep,
        c: &Checkpoint,
        what: &What,
        seen: Option<&str>,
        identity: &Option<String>,
        is: &[Object],
        now: &[Table],
        only: Option<&str>,
    ) -> Result<Changes> {
        let changes = self.changes_now(db, c, identity, is, only, 0)?;
        if seen.is_some_and(|s| s != changes.seen) {
            return Err(CHANGED.into());
        }
        let scope = match what {
            What::Everything => Scope::Everything,
            What::Table(_) => Scope::Table,
            What::Rows(..) => Scope::Rows,
        };
        let mark = db.mark()?;
        let known = c.identity.is_some() && c.identity == *identity && c.mark.as_deref().is_some_and(|m| is_later(mark.as_deref(), m));
        let touched: Vec<&Kept> = c.tables.iter().filter(|k| changes.tables.iter().any(|t| t.table == k.table.shown())).collect();
        let mut plan = vec![];
        for k in &touched {
            let name = k.table.shown();
            if k.file.is_none() {
                return Err(format!("{name} was too large to copy, so it can't be rolled back"));
            }
            let there = now.iter().find(|n| n.schema == k.table.schema && n.name == k.table.name);
            let how = match there {
                Some(n) if same_columns(&k.table, n) => {
                    let trusted = known && db.sign(n)? == k.sign;
                    let mut d = difference(db, self, c, k, n, trusted, SINGLE)?;
                    if let What::Rows(_, keys) = what {
                        if n.key.is_empty() {
                            return Err(format!("{name} has no key, so it can only be rolled back as a whole"));
                        }
                        if d.cut {
                            return Err(format!("{name} has too many changes to pick single rows. Roll the whole table back"));
                        }
                        let wanted: HashSet<u64> =
                            keys.iter().map(|k| short(&lines::join(k.iter().map(|v| v.as_ref().map(String::as_bytes))))).collect();
                        let by: Vec<usize> = n.key.iter().filter_map(|x| k.table.kept().iter().position(|c| c.name == *x)).collect();
                        d.new.retain(|l| wanted.contains(&short(l)));
                        d.changed.retain(|l| wanted.contains(&short(&lines::pick(l, &by))));
                        d.gone.retain(|l| wanted.contains(&short(&lines::pick(l, &by))));
                        if d.new.len() + d.changed.len() + d.gone.len() != wanted.len() {
                            return Err("Some of these rows aren't different any more. Look at the changes again".into());
                        }
                    }
                    let around = changes.tables.iter().any(|t| t.table == name && !t.structure.is_empty());
                    if d.counts == (0, 0, 0) {
                        if scope != Scope::Table || !around {
                            continue;
                        }
                        // No row is different, but something that belongs to the table is.
                        How::Rows { remove: vec![], change: vec![], add: vec![] }
                    } else if d.cut || n.key.is_empty() {
                        How::Whole { again: false }
                    } else {
                        How::Rows { remove: d.new, change: d.changed, add: d.gone }
                    }
                }
                _ if matches!(what, What::Rows(..)) => {
                    return Err(format!("The columns of {name} changed, so single rows don't fit any more. Roll the whole table back"));
                }
                _ => How::Whole { again: true },
            };
            plan.push(Back { table: k.table.clone(), how });
        }
        let mut feed = |t: &Table, take: &mut dyn FnMut(&[u8]) -> Result<()>| {
            let k = c
                .tables
                .iter()
                .find(|k| k.table.schema == t.schema && k.table.name == t.name)
                .ok_or("This table isn't in the checkpoint")?;
            self.read(c, k, take)
        };
        // What somebody has made since these changes were compared would go without anybody having seen it.
        if scope != Scope::Rows && db.objects()?.iter().any(|o| !is.contains(o)) {
            return Err(CHANGED.into());
        }
        let tables: Vec<Table> = c.tables.iter().map(|k| k.table.clone()).collect();
        let planned: Vec<String> = plan.iter().map(|b| b.table.shown()).collect();
        let links = if scope == Scope::Everything { vec![] } else { db.astray(&planned)? };
        for table in db.put_back(&plan, &tables, &c.objects, scope, &mut feed)? {
            match plan.iter_mut().find(|b| b.table == table) {
                Some(b) => b.how = How::Whole { again: true },
                None => plan.push(Back { table, how: How::Whole { again: true } }),
            }
        }
        // Rolling back everything brings back what there was, also if that wasn't right.
        for a in if scope == Scope::Everything { vec![] } else { db.astray(&planned)? } {
            let before = links.iter().find(|b| b.from == a.from && b.columns == a.columns && b.to == a.to);
            if a.values.iter().all(|v| before.is_some_and(|b| b.values.contains(v))) {
                continue;
            }
            // A row that comes back may point nowhere if it did so at the checkpoint. That is certain if the other table has lost no row since.
            let alone = a.from != a.to || scope == Scope::Table;
            let lost = |t: &crate::TableChanges| t.gone > 0 || t.dropped || t.too_large;
            if planned.contains(&a.from) && alone && !self.changes_now(db, c, identity, is, Some(&a.to), 0)?.tables.iter().any(lost) {
                continue;
            }
            return Err(format!("Rows of {} would point to rows of {} that are gone. Roll back both, or everything", a.from, a.to));
        }

        // Read again and compare, before it is final.
        if scope != Scope::Rows {
            let is = db.objects()?;
            let mine = |o: &Object| match scope {
                Scope::Everything => true,
                _ => plan
                    .iter()
                    .any(|b| o.of.as_ref().is_some_and(|n| b.table.is_called(n)) || o.kind == "table" && b.table.is_called(&o.name)),
            };
            if let Some(o) = c.objects.iter().find(|o| mine(o) && !is.contains(o)) {
                return Err(format!("The {} {} didn't come back as it was, so nothing was rolled back", o.kind, o.name));
            }
        }
        for b in &plan {
            let k = c.tables.iter().find(|k| k.table == b.table).unwrap();
            let columns: Vec<&str> = b.table.kept().iter().map(|c| c.name.as_str()).collect();
            if let What::Rows(..) = what {
                self.check_rows(db, b, &columns)?;
                continue;
            }
            let mut print = Print::default();
            db.lines(&b.table, &columns, None, &mut |line| {
                print.add(line);
                Ok(())
            })?;
            let mut fits = print.text() == k.print;
            if !fits {
                // Some rows can be over by now, and then they aren't missing.
                let mut left = Print::default();
                self.read(c, k, &mut |line| {
                    if !db.is_over(line) {
                        left.add(line);
                    }
                    Ok(())
                })?;
                fits = left.text() == print.text();
            }
            if !fits {
                return Err(format!(
                    "{} didn't come back as it was, maybe because a trigger has changed what was written, so nothing was rolled back",
                    b.table.shown()
                ));
            }
        }
        // Only now, because nobody can take them back. A table that was made again has counters of its own.
        let made: Vec<String> = plan.iter().filter(|b| matches!(b.how, How::Whole { again: true })).map(|b| b.table.shown()).collect();
        let own = |n: &&Counter| scope == Scope::Everything || n.of.as_ref().is_some_and(|t| made.contains(t));
        let mut counters: Vec<_> = c.counters.iter().filter(own).cloned().collect();
        // Rows of another database bring numbers that weren't given out here yet, and the next one would be there already.
        if c.elsewhere.is_some() && scope != Scope::Everything {
            let here = db.counters()?;
            let ahead = |n: &&Counter| {
                n.of.as_ref().is_some_and(|t| planned.contains(t))
                    && !counters.contains(n)
                    && here.iter().any(|h| h.name == n.name && (n.last, n.used) > (h.last, h.used))
            };
            let more: Vec<_> = c.counters.iter().filter(ahead).cloned().collect();
            counters.extend(more);
        }
        db.set_counters(&counters)?;
        Ok(changes)
    }

    /// Single rows: each one has to be there as it was, and the new ones have to be gone.
    fn check_rows(&self, db: &mut dyn Keep, b: &Back, columns: &[&str]) -> Result<()> {
        let How::Rows { remove, change, add } = &b.how else { return Ok(()) };
        let by: Vec<usize> = b.table.key.iter().filter_map(|k| columns.iter().position(|c| c == k)).collect();
        let mut wanted: HashSet<u64> = change.iter().chain(add).map(|l| short(l)).collect();
        let gone: HashSet<u64> = remove.iter().map(|l| short(l)).collect();
        let mut left = false;
        db.lines(&b.table, columns, None, &mut |line| {
            wanted.remove(&short(line));
            left |= !gone.is_empty() && gone.contains(&short(&lines::pick(line, &by)));
            Ok(())
        })?;
        if wanted.is_empty() && !left {
            Ok(())
        } else {
            Err(format!("Some rows of {} didn't come back as they were, so nothing was rolled back", b.table.shown()))
        }
    }
}
