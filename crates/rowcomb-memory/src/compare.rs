//! What changed since a checkpoint.
use crate::{Checkpoint, Kept, Names, Print, Result, Store, short, store::is_later};
use rowcomb_drivers::{Keep, Object, Table, lines};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// One row that isn't the same any more. New rows have no `before`, and gone ones no `now`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub key: Vec<Option<String>>,
    pub before: Option<Vec<Option<String>>>,
    pub now: Option<Vec<Option<String>>>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct TableChanges {
    pub table: String,
    /// The columns that both have, in the order in which the rows show them.
    pub columns: Vec<String>,
    pub key: Vec<String>,
    pub new: u64,
    pub changed: u64,
    pub gone: u64,
    /// Some of the rows, as many as were asked for.
    pub rows: Vec<Row>,
    /// What changed about the table itself, in sentences.
    pub structure: Vec<String>,
    /// The table is new since the checkpoint, or it is gone.
    pub made: bool,
    pub dropped: bool,
    /// The rows weren't copied, so only numbers are known.
    pub too_large: bool,
    /// It was too large to copy, and nothing else tells whether something changed in it. This is no change and no "nothing".
    pub unknown: bool,
    /// Tells these changes from all others, also those that aren't among `rows`. It is what `Changes::seen` is for this table alone.
    #[serde(skip)]
    pub seen: String,
}
impl TableChanges {
    pub fn is_any(&self) -> bool {
        self.new + self.changed + self.gone > 0 || !self.structure.is_empty() || self.made || self.dropped || self.unknown
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Changes {
    pub tables: Vec<TableChanges>,
    /// Other things than tables: views, functions, types.
    pub others: Vec<String>,
    /// Names exactly these changes. If somebody changes something meanwhile, it is another one.
    pub seen: String,
    /// What a person has to know before they roll this back.
    pub careful: Option<String>,
}

/// How a comparison is done. Rolling back needs whole lines, and showing needs some rows.
pub(crate) struct Difference {
    /// Keys of rows that are new, as lines.
    pub new: Vec<Vec<u8>>,
    /// Rows as they were.
    pub changed: Vec<Vec<u8>>,
    pub gone: Vec<Vec<u8>>,
    /// The same rows as they are now, by the short number of their key.
    pub now: HashMap<u64, Vec<u8>>,
    pub counts: (u64, u64, u64),
    /// Names the rows that differ, as they are now.
    pub seen: Print,
    /// There were more than could be kept, so the lists aren't complete.
    pub cut: bool,
}

/// Where the values of these columns stand in a line of the table.
fn places(t: &Table, columns: &[String]) -> Vec<usize> {
    let kept = t.kept();
    columns.iter().filter_map(|c| kept.iter().position(|k| k.name == *c)).collect()
}

/// Compares a table with its copy. `most` is how many rows of each kind are kept as lines.
pub(crate) fn difference(
    db: &mut dyn Keep,
    store: &Store,
    c: &Checkpoint,
    k: &Kept,
    now: &Table,
    trusted: bool,
    most: usize,
) -> Result<Difference> {
    let columns: Vec<String> =
        now.kept().iter().filter(|n| k.table.kept().iter().any(|o| o.name == n.name)).map(|n| n.name.clone()).collect();
    let names: Vec<&str> = columns.iter().map(String::as_str).collect();
    let same_columns = k.table.kept().iter().map(|c| &c.name).eq(columns.iter());
    let key: Vec<String> = if k.table.key == now.key && now.key.iter().all(|n| columns.contains(n)) { now.key.clone() } else { vec![] };
    let by: Vec<usize> = key.iter().filter_map(|n| columns.iter().position(|c| c == n)).collect();
    let old_places = places(&k.table, &columns);
    let mut d = Difference {
        new: vec![],
        changed: vec![],
        gone: vec![],
        now: HashMap::new(),
        counts: (0, 0, 0),
        seen: Print::default(),
        cut: false,
    };

    // The server may know which rows were written since. If it does, only they are looked at.
    let mark = c.mark.as_deref().filter(|_| trusted && same_columns);
    let (rows, written) = db.count(now, mark)?;
    if mark.is_some() && written == 0 && rows == k.rows {
        return Ok(d);
    }
    if key.is_empty() {
        return without_key(db, store, c, k, now, &names, &old_places, most, d);
    }

    // Every row that may be new or changed, as two short numbers: its key and all of it.
    let mut open: HashMap<u64, u64> = HashMap::new();
    db.lines(now, &names, mark, &mut |line| {
        open.insert(short(&lines::pick(line, &by)), short(line));
        Ok(())
    })?;
    // Whether rows are gone shows in the numbers. Only then are all keys worth asking for.
    // A sorted list takes less than half the memory of a set, and a table can have many millions of rows.
    let mut there: Option<Vec<u64>> = None;
    if mark.is_some() {
        let mut fresh = open.clone();
        store.read(c, k, &mut |line| {
            fresh.remove(&short(&lines::pick(line, &by)));
            Ok(())
        })?;
        if k.rows + fresh.len() as u64 != rows {
            let mut all = Vec::with_capacity(rows as usize);
            db.lines(now, &key.iter().map(String::as_str).collect::<Vec<_>>(), None, &mut |line| {
                all.push(short(line));
                Ok(())
            })?;
            all.sort_unstable();
            there = Some(all);
        }
    }
    let mut wanted: HashSet<u64> = HashSet::new();
    store.read(c, k, &mut |line| {
        if db.is_over(line) {
            return Ok(());
        }
        let line = if same_columns { line.to_vec() } else { lines::pick(line, &old_places) };
        let id = short(&lines::pick(&line, &by));
        match open.remove(&id) {
            Some(now) if now == short(&line) => {}
            Some(now) => {
                d.counts.1 += 1;
                d.seen.add(&now.to_le_bytes());
                if d.changed.len() < most {
                    d.changed.push(line);
                    wanted.insert(id);
                } else {
                    d.cut = true;
                }
            }
            None => {
                let gone = match &there {
                    Some(all) => all.binary_search(&id).is_err(),
                    // Everything was looked at, or nothing is gone.
                    None => mark.is_none(),
                };
                if gone {
                    d.counts.2 += 1;
                    d.seen.add(&[&b"gone"[..], &id.to_le_bytes()].concat());
                    if d.gone.len() < most {
                        d.gone.push(line);
                    } else {
                        d.cut = true;
                    }
                }
            }
        }
        Ok(())
    })?;
    // What is left was never in the checkpoint.
    d.counts.0 = open.len() as u64;
    open.values().for_each(|now| d.seen.add(&now.to_le_bytes()));
    if !open.is_empty() || !wanted.is_empty() {
        db.lines(now, &names, mark, &mut |line| {
            let id_line = lines::pick(line, &by);
            let id = short(&id_line);
            if wanted.contains(&id) {
                d.now.insert(id, line.to_vec());
            } else if open.contains_key(&id) {
                if d.new.len() < most {
                    d.new.push(id_line);
                    d.now.insert(id, line.to_vec());
                } else {
                    d.cut = true;
                }
            }
            Ok(())
        })?;
    }
    Ok(d)
}

/// Without a key nothing says that two rows are the same one, so there are only new and gone rows.
#[allow(clippy::too_many_arguments)]
fn without_key(
    db: &mut dyn Keep,
    store: &Store,
    c: &Checkpoint,
    k: &Kept,
    now: &Table,
    names: &[&str],
    old: &[usize],
    most: usize,
    mut d: Difference,
) -> Result<Difference> {
    // How often each row is there now, less how often it was there before.
    let mut more: HashMap<u64, i64> = HashMap::new();
    db.lines(now, names, None, &mut |line| {
        *more.entry(short(line)).or_default() += 1;
        Ok(())
    })?;
    store.read(c, k, &mut |line| {
        let line = lines::pick(line, old);
        let n = more.entry(short(&line)).or_default();
        *n -= 1;
        if *n < 0 {
            *n = 0;
            d.counts.2 += 1;
            d.seen.add(&[&b"gone"[..], &line].concat());
            if d.gone.len() < most { d.gone.push(line) } else { d.cut = true }
        }
        Ok(())
    })?;
    more.retain(|_, n| *n > 0);
    d.counts.0 = more.values().sum::<i64>() as u64;
    if d.counts.0 > 0 {
        more.iter().for_each(|(id, n)| (0..*n).for_each(|_| d.seen.add(&id.to_le_bytes())));
        db.lines(now, names, None, &mut |line| {
            if let Some(n) = more.get_mut(&short(line)).filter(|n| **n > 0) {
                *n -= 1;
                if d.new.len() < most { d.new.push(line.to_vec()) } else { d.cut = true }
            }
            Ok(())
        })?;
    }
    Ok(d)
}

/// What is different about a table itself.
fn structure(old: &Table, new: &Table, was: &[Object], is: &[Object], say: Words) -> Vec<String> {
    let mut all = vec![];
    for c in &new.columns {
        match old.columns.iter().find(|o| o.name == c.name) {
            None => all.push(say.here(&format!("The column {}", c.name))),
            Some(o) if o.kind != c.kind => all.push(match say.0 {
                None => format!("The column {} was {} and is {}", c.name, o.kind, c.kind),
                Some(n) => format!("The column {} is {} in {}, and {} in {}", c.name, o.kind, n.there, c.kind, n.here),
            }),
            Some(o) if o.nullable != c.nullable => {
                let may = if c.nullable { "may" } else { "may not" };
                all.push(match say.0 {
                    None => format!("The column {} {may} be empty now", c.name),
                    Some(n) => format!("Only in {}, the column {} may be empty", if c.nullable { &n.here } else { &n.there }, c.name),
                })
            }
            Some(o) if o != c => all.push(say.changed(&format!("The default of the column {}", c.name))),
            _ => {}
        }
    }
    all.extend(
        old.columns.iter().filter(|o| !new.columns.iter().any(|c| c.name == o.name)).map(|o| say.there(&format!("The column {}", o.name))),
    );
    let of = |all: &[Object], t: &Table| {
        all.iter().filter(|o| o.kind != "table" && o.of.as_ref().is_some_and(|n| t.is_called(n))).cloned().collect::<Vec<_>>()
    };
    all.extend(objects(&of(was, old), &of(is, new), say));
    // Whatever else the table is made with, such as a rule for its values.
    let own = |all: &[Object], t: &Table| all.iter().find(|o| o.kind == "table" && t.is_called(&o.name)).map(|o| o.sql.clone());
    if all.is_empty() && own(was, old) != own(is, new) {
        all.push("The table itself is made in another way".into());
    }
    all
}

/// What belongs to no table.
fn alone(all: &[Object]) -> Vec<Object> {
    all.iter().filter(|o| o.of.is_none()).cloned().collect()
}
/// What is different about them. A table that is listed already, with what is different about it, doesn't have to be named once more.
fn others(was: &[Object], is: &[Object], known: &[&Table], listed: &[TableChanges], say: Words) -> Vec<String> {
    let listed = |name: &str| listed.iter().any(|t| t.table == name && (t.made || t.dropped || !t.structure.is_empty()));
    let told: Vec<&&Table> = known.iter().filter(|t| listed(&t.shown())).collect();
    let new =
        |all: Vec<Object>| all.into_iter().filter(|o| o.kind != "table" || !told.iter().any(|t| t.is_called(&o.name))).collect::<Vec<_>>();
    objects(&new(alone(was)), &new(alone(is)), say)
}

/// Everything about a database but its rows.
pub struct Made {
    pub tables: Vec<Table>,
    pub objects: Vec<Object>,
}
/// Compares two databases in how they are made, for those whose rows may not be copied. No row is read, and none is counted.
pub fn compare_made(there: &Made, here: &Made, names: &Names) -> Changes {
    let say = Words(Some(names));
    let find = |all: &'_ [Table], t: &Table| all.iter().find(|x| x.schema == t.schema && x.name == t.name).cloned();
    let mut all = Changes::default();
    for t in &there.tables {
        let mut one = TableChanges { table: t.shown(), key: t.key.clone(), ..TableChanges::default() };
        match find(&here.tables, t) {
            None => one.dropped = true,
            Some(now) => one.structure = structure(t, &now, &there.objects, &here.objects, say),
        }
        if one.is_any() {
            all.tables.push(one);
        }
    }
    let new = here.tables.iter().filter(|t| find(&there.tables, t).is_none());
    all.tables.extend(new.map(|t| TableChanges { table: t.shown(), key: t.key.clone(), made: true, ..TableChanges::default() }));
    let known: Vec<&Table> = there.tables.iter().chain(&here.tables).collect();
    all.others = others(&there.objects, &here.objects, &known, &all.tables, say);
    all
}

/// How the things that are new or different are made now. The sentences about them stay the same when they change once more.
fn made_now(was: &[Object], is: &[Object]) -> Vec<String> {
    is.iter().filter(|o| !was.contains(o)).map(|o| format!("{} {} {}", o.kind, o.name, o.sql)).collect()
}

/// The same difference is one between two times, or one between two places.
#[derive(Clone, Copy)]
pub(crate) struct Words<'a>(pub Option<&'a Names>);
impl Words<'_> {
    fn here(&self, what: &str) -> String {
        self.0.map_or(format!("{what} is new"), |n| format!("{what} is only in {}", n.here))
    }
    fn there(&self, what: &str) -> String {
        self.0.map_or(format!("{what} is gone"), |n| format!("{what} is only in {}", n.there))
    }
    fn changed(&self, what: &str) -> String {
        format!("{what} {}", if self.0.is_some() { "is another one" } else { "changed" })
    }
}

/// Which things are new, gone or different, in sentences.
fn objects(was: &[Object], is: &[Object], say: Words) -> Vec<String> {
    let find = |all: &[Object], o: &Object| all.iter().find(|x| x.kind == o.kind && x.name == o.name).cloned();
    let mut all = vec![];
    // That something new or gone has an owner goes without saying.
    let telling = |o: &&Object| o.kind != "owner" || (find(was, o).is_some() && find(is, o).is_some());
    let what = |o: &Object| format!("The {} {}", o.kind, o.short());
    for o in is.iter().filter(telling) {
        match find(was, o) {
            None => all.push(say.here(&what(o))),
            Some(w) if w.sql != o.sql && o.kind == "owner" => all.push(format!("{} has another owner", o.short())),
            Some(w) if w.sql != o.sql => all.push(say.changed(&what(o))),
            _ => {}
        }
    }
    all.extend(was.iter().filter(telling).filter(|o| find(is, o).is_none()).map(|o| say.there(&what(o))));
    all
}

/// Whether two tables are made of the same columns, so that rows fit from one into the other.
pub(crate) fn same_columns(a: &Table, b: &Table) -> bool {
    a.columns == b.columns && a.key == b.key
}

/// Adds what is different about one table to the print of the whole, and returns the print of this table alone.
fn tell(all: &mut Print, told: &[String]) -> String {
    let mut own = Print::default();
    for t in told {
        all.add(t.as_bytes());
        own.add(t.as_bytes());
    }
    own.text()
}

impl Store {
    /// Compares the database with a checkpoint. `most` is how many rows of each kind and table are shown. `only` looks at one table.
    pub fn changes(&self, db: &mut dyn Keep, c: &Checkpoint, only: Option<&str>, most: usize) -> Result<Changes> {
        let identity = db.identity()?;
        db.hold_still()?;
        let compared = db.objects().and_then(|is| {
            let c = c.as_here(db, &is)?;
            self.changes_now(db, &c, &identity, &is, only, most)
        });
        let done = compared.and_then(|mut found| {
            let structure = !found.others.is_empty() || found.tables.iter().any(|t| t.made || t.dropped || !t.structure.is_empty());
            let tables: Vec<String> = found.tables.iter().map(|t| t.table.clone()).collect();
            if !tables.is_empty() || structure {
                let rows = found.tables.iter().map(|t| t.new + t.changed + t.gone).sum();
                found.careful = db.caveat(structure, &tables, rows)?;
            }
            Ok(found)
        });
        db.rest()?;
        done
    }

    /// The same inside of something that has begun already.
    pub(crate) fn changes_now(
        &self,
        db: &mut dyn Keep,
        c: &Checkpoint,
        identity: &Option<String>,
        is: &[Object],
        only: Option<&str>,
        most: usize,
    ) -> Result<Changes> {
        let (mark, say) = (db.mark()?, Words(c.elsewhere.as_ref()));
        // The server's own knowledge about new rows only counts for the same server, the same database and the same history.
        let known = c.identity.is_some() && c.identity == *identity && c.mark.as_deref().is_some_and(|m| is_later(mark.as_deref(), m));
        let tables: Vec<Table> = db.tables()?.into_iter().filter(|t| t.holds_rows()).collect();
        let mut all = Changes::default();
        let mut seen = Print::default();
        for k in c.tables.iter().filter(|k| only.is_none_or(|o| k.table.shown() == o)) {
            let mut t = TableChanges { table: k.table.shown(), key: k.table.key.clone(), ..TableChanges::default() };
            let Some(now) = tables.iter().find(|n| n.schema == k.table.schema && n.name == k.table.name) else {
                (t.dropped, t.gone) = (true, k.rows);
                t.columns = k.table.kept().iter().map(|c| c.name.clone()).collect();
                if k.file.is_some() {
                    let by = places(&k.table, &k.table.key);
                    self.read(c, k, &mut |line| {
                        if t.rows.len() < most {
                            t.rows.push(Row { key: lines::texts(&lines::pick(line, &by)), before: Some(lines::texts(line)), now: None });
                        }
                        Ok(())
                    })?;
                }
                t.seen = tell(&mut seen, &[format!("dropped {}", t.table)]);
                all.tables.push(t);
                continue;
            };
            t.structure = structure(&k.table, now, &c.objects, is, say);
            let mut told = vec![];
            t.columns = now.kept().iter().filter(|n| k.table.kept().iter().any(|o| o.name == n.name)).map(|n| n.name.clone()).collect();
            let sign = db.sign(now)?;
            let trusted = known && sign == k.sign;
            if k.file.is_none() {
                let (rows, written) = db.count(now, c.mark.as_deref().filter(|_| trusted))?;
                (t.too_large, t.unknown) = (true, !trusted);
                // Without the old rows, a changed one can't be told from a new one.
                (t.new, t.gone) = if trusted {
                    (written, (k.rows + written).saturating_sub(rows))
                } else {
                    (rows.saturating_sub(k.rows), k.rows.saturating_sub(rows))
                };
                told.push(format!("large {} {rows} {written}", t.table));
            } else {
                let d = difference(db, self, c, k, now, trusted, most)?;
                (t.new, t.changed, t.gone) = d.counts;
                if d.counts != (0, 0, 0) {
                    told.push(format!("{} {}", t.table, d.seen.text()));
                }
                let by: Vec<usize> = t.key.iter().filter_map(|n| t.columns.iter().position(|c| c == n)).collect();
                let key = |line: &[u8]| if by.is_empty() { vec![] } else { lines::texts(&lines::pick(line, &by)) };
                let id = |line: &[u8]| short(&lines::pick(line, &by));
                for old in &d.changed {
                    t.rows.push(Row { key: key(old), before: Some(lines::texts(old)), now: d.now.get(&id(old)).map(|l| lines::texts(l)) });
                }
                for new in &d.new {
                    let line = if by.is_empty() { Some(new) } else { d.now.get(&short(new)) };
                    t.rows.push(Row { key: line.map_or(vec![], |l| key(l)), before: None, now: line.map(|l| lines::texts(l)) });
                }
                for old in &d.gone {
                    t.rows.push(Row { key: key(old), before: Some(lines::texts(old)), now: None });
                }
            }
            told.extend(t.structure.iter().map(|s| format!("{} {s}", t.table)));
            if !t.structure.is_empty() {
                let own = |o: &&Object| o.of.as_ref().is_some_and(|n| now.is_called(n)) || o.kind == "table" && now.is_called(&o.name);
                told.extend(made_now(&c.objects, &is.iter().filter(own).cloned().collect::<Vec<_>>()));
            }
            t.seen = tell(&mut seen, &told);
            if t.is_any() {
                all.tables.push(t);
            }
        }
        for n in tables
            .iter()
            .filter(|n| !c.tables.iter().any(|k| k.table.schema == n.schema && k.table.name == n.name))
            .filter(|n| only.is_none_or(|o| n.shown() == o))
        {
            // Its rows count one by one, because others in their place are another change. Of a table that is too large to copy, only how
            // many there are.
            let (mut rows, _) = db.count(n, None)?;
            let mut own = Print::default();
            if n.bytes <= self.large_from {
                let names: Vec<&str> = n.kept().iter().map(|c| c.name.as_str()).collect();
                db.lines(n, &names, None, &mut |line| {
                    own.add(line);
                    Ok(())
                })?;
                // A server's own number can be wrong after a crash.
                rows = own.rows;
            }
            let own = tell(&mut seen, &[format!("made {} {rows} {}", n.shown(), own.text())]);
            all.tables.push(TableChanges {
                seen: own,
                table: n.shown(),
                columns: n.kept().iter().map(|c| c.name.clone()).collect(),
                key: n.key.clone(),
                new: rows,
                made: true,
                ..TableChanges::default()
            });
        }
        if only.is_none() {
            objects(&alone(&c.objects), &alone(is), say).iter().for_each(|s| seen.add(s.as_bytes()));
            made_now(&alone(&c.objects), &alone(is)).iter().for_each(|s| seen.add(s.as_bytes()));
            let known: Vec<&Table> = c.tables.iter().map(|k| &k.table).chain(&tables).collect();
            all.others = others(&c.objects, is, &known, &all.tables, say);
        }
        all.seen = seen.text();
        Ok(all)
    }
}
