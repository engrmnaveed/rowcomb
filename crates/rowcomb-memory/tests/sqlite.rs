//! Real SQLite files are changed at random. SQLite itself says what is true, through `quote()`, which tells apart every value and its type.
use rowcomb_drivers::sqlite::Sqlite;
use rowcomb_memory::{Changes, Copy, Kind, Store, What};
use rusqlite::Connection;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const ORCHARD: &str = "
    pragma foreign_keys = on;
    create table rows (id integer primary key, name text not null unique);
    create table trees (id integer primary key autoincrement, row_id int not null references rows on delete cascade, parent int references trees, kind text not null default 'Apple', note);
    create table harvests (tree int not null references trees on delete cascade, day text not null, kilos numeric check (kilos >= 0), double as (kilos * 2) stored, primary key (tree, day)) without rowid;
    create index harvests_kilos on harvests (kilos) where kilos > 1;
    create table visits (who, seconds);
    create table \"Odd \"\"name\" (code text primary key not null, \"The value\" blob, tags any);
    create table log (id integer primary key, what text);
    create trigger trees_log after update on trees begin insert into log (what) values ('changed ' || new.id); update trees set note = 'touched' where id = new.id; end;
    create view heavy as select t.kind, h.* from harvests h join trees t on t.id = h.tree where h.kilos > 5;
    create virtual table words using fts5(note, content='trees', content_rowid='id');
    create trigger trees_words after insert on trees begin insert into words (rowid, note) values (new.id, new.note); end;
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 20) insert into rows select i, 'Row ' || i from n;
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 300) insert into trees (row_id, parent, kind, note)
        select 1 + i % 20, null, 'Pear', case i % 7 when 0 then null when 1 then '' when 2 then char(9, 10, 92) || 'line' when 3 then i when 4 then cast(i as text) when 5 then i / 2.0 else x'00ff' end from n;
    with recursive n(i) as (select 0 union all select i + 1 from n where i < 1999) insert into harvests (tree, day, kilos) select 1 + i % 300, '2026-01-' || (i / 300), i % 90 / 10.0 from n;
    with recursive n(i) as (select 1 union all select i + 1 from n where i < 100) insert into visits select 'visitor ' || i % 7, i % 5 from n;
    insert into \"Odd \"\"name\" values ('a', x'01', 5), ('b', 'text', '5'), ('c', 5, 5.0), ('d', null, cast(x'ff' as text));
    pragma user_version = 3;";

/// Everything in a file: what it is made of, and each table with every row by its key.
#[derive(Debug, PartialEq, Clone, Default)]
struct Truth {
    objects: Vec<String>,
    numbers: Vec<String>,
    rows: BTreeMap<String, Vec<(String, String)>>,
}
const KEYS: [(&str, &str); 6] =
    [("rows", "id"), ("trees", "id"), ("harvests", "tree, day"), ("Odd \"name", "code"), ("log", "id"), ("visits", "")];

fn truth(file: &Path) -> Truth {
    if !file.exists() {
        return Truth::default();
    }
    let c = Connection::open(file).unwrap();
    let list = |sql: &str| -> Vec<String> {
        let mut s = c.prepare(sql).unwrap();
        s.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    };
    let objects = list("select type || ' ' || name || ' ' || tbl_name || ' ' || coalesce(sql, '') from sqlite_master order by 1");
    let mut numbers =
        list("select cast(user_version as text) from pragma_user_version").into_iter().map(|v| format!("version {v}")).collect::<Vec<_>>();
    if !objects.is_empty() && objects.iter().any(|o| o.contains("sqlite_sequence")) {
        numbers.extend(list("select name || ' ' || seq from sqlite_sequence order by 1"));
    }
    let mut rows = BTreeMap::new();
    for t in list("select name from sqlite_master where type = 'table' and name not like 'sqlite%' and name not like 'words%'") {
        let q = |n: &str| format!("\"{}\"", n.replace('"', "\"\""));
        // Text is shown as its bytes, because it can hold anything.
        let quote = |n: &str| format!("case typeof({0}) when 'text' then 'text ' || hex({0}) else quote({0}) end", q(n));
        let columns: Vec<String> = {
            let mut s = c.prepare("select name from pragma_table_xinfo(?)").unwrap();
            s.query_map([&t], |r| r.get::<_, String>(0)).unwrap().map(|r| quote(&r.unwrap())).collect()
        };
        let key = KEYS
            .iter()
            .find(|k| k.0 == t && !k.1.is_empty())
            .map_or("''".to_string(), |k| k.1.split(", ").map(quote).collect::<Vec<_>>().join(" || '|' || "));
        let mut s = c.prepare(&format!("select {key}, {} from {} order by 1, 2", columns.join(" || '|' || "), q(&t))).unwrap();
        rows.insert(t, s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect());
    }
    Truth { objects, numbers, rows }
}

/// Rows whose link leads nowhere, worked out without SQLite. `of` says which columns the trees have.
fn nowhere(t: &Truth, of: &Truth) -> BTreeSet<String> {
    let column = |table: &str, n: usize| -> Vec<String> {
        t.rows.get(table).into_iter().flatten().filter_map(|r| r.1.split('|').nth(n).map(|v| v.trim().to_string())).collect()
    };
    let (rows, trees) = (column("rows", 0), column("trees", 0));
    let mut all: BTreeSet<String> = column("harvests", 0).into_iter().filter(|v| !trees.contains(v)).map(|v| format!("tree {v}")).collect();
    if of.objects.iter().any(|o| o.starts_with("table trees ") && o.contains("row_id")) {
        all.extend(column("trees", 1).into_iter().filter(|v| !rows.contains(v)).map(|v| format!("row {v}")));
    }
    all
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self, most: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % most
    }
}

struct Orchard {
    dir: tempfile::TempDir,
    file: PathBuf,
    store: Store,
}
impl Orchard {
    fn new(write_ahead: bool) -> Orchard {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("orchard.db");
        let store = Store::new(&dir.path().join("state"), "orchard");
        let c = Connection::open(&file).unwrap();
        if write_ahead {
            c.pragma_update(None, "journal_mode", "wal").unwrap();
        }
        c.execute_batch(ORCHARD).unwrap();
        Orchard { dir, file, store }
    }
    fn sql(&self, sql: &str) {
        // What an agent does may fail, for example because a tree is already gone.
        let _ = Connection::open(&self.file).unwrap().execute_batch(sql);
    }
    fn db(&self) -> Sqlite {
        Sqlite::connect(&self.file, true).unwrap()
    }
    fn changes(&self) -> Changes {
        let c = self.store.start().unwrap();
        self.store.changes(&mut self.db(), &c, None, 1000).unwrap()
    }
    fn back(&self, what: &What) -> Result<(), String> {
        let (c, seen) = (self.store.start().unwrap(), self.changes().seen);
        let seen = if *what == What::Everything { Some(seen.as_str()) } else { None };
        self.store.roll_back(&mut self.db(), &c, what, seen).map(|_| ())
    }
}

/// What Rowcomb says must be what SQLite says.
fn compare(o: &Orchard, before: &Truth, what: &str) {
    numbers(before, &truth(&o.file), &o.changes(), what);
}
fn numbers(before: &Truth, now: &Truth, changes: &Changes, what: &str) {
    // Whatever is different has to be shown, or nobody would think of rolling it back.
    let shown = !changes.others.is_empty() || changes.tables.iter().any(|t| t.is_any());
    assert!(shown || now.objects == before.objects && now.rows == before.rows, "nothing is shown after {what}");
    for (table, key) in KEYS {
        let empty = vec![];
        let (a, b) = (before.rows.get(table).unwrap_or(&empty), now.rows.get(table).unwrap_or(&empty));
        let said = changes.tables.iter().find(|t| t.table == table);
        let made_again = said.is_some_and(|s| !s.structure.is_empty() || s.dropped);
        if made_again {
            continue;
        }
        let counts = said.map_or((0, 0, 0), |s| (s.new, s.changed, s.gone));
        let want = if key.is_empty() {
            let count = |of: &Vec<(String, String)>| {
                of.iter().fold(BTreeMap::new(), |mut m: BTreeMap<String, i64>, r| {
                    *m.entry(r.1.clone()).or_default() += 1;
                    m
                })
            };
            let (x, y) = (count(a), count(b));
            let more = |x: &BTreeMap<String, i64>, y: &BTreeMap<String, i64>| {
                y.iter().map(|(k, n)| (n - x.get(k).unwrap_or(&0)).max(0) as u64).sum::<u64>()
            };
            (more(&x, &y), 0, more(&y, &x))
        } else {
            let (x, y): (BTreeMap<_, _>, BTreeMap<_, _>) = (a.iter().cloned().collect(), b.iter().cloned().collect());
            let new = y.keys().filter(|k| !x.contains_key(*k)).count() as u64;
            let gone = x.keys().filter(|k| !y.contains_key(*k)).count() as u64;
            (new, x.iter().filter(|(k, v)| y.get(*k).is_some_and(|w| w != *v)).count() as u64, gone)
        };
        assert_eq!(counts, want, "{table} after {what}");
    }
}

/// Whether the full-text index holds what its table holds.
fn fits(file: &Path) -> bool {
    Connection::open(file).unwrap().execute("insert into words(words, rank) values ('integrity-check', 1)", []).is_ok()
}

fn step(d: &mut Dice) -> String {
    let n = d.roll(320);
    let m = 1 + d.roll(300);
    match d.roll(24) {
        0 => format!("insert into rows values ({}, 'New {n}')", 100 + n),
        1 => format!("update rows set name = 'Renamed ' || id where id % 7 = {}", n % 7),
        2 => format!("pragma foreign_keys = on; delete from trees where id = {m}"),
        3 => format!("insert into trees (row_id, note) values (1, {n})"),
        4 => format!("update trees set note = {} where id = {m}", ["null", "''", "5", "'5'", "5.0", "x'35'", "'\\x35'", "'\\N'", "char(0)"][n as usize % 9]),
        5 => format!("update harvests set kilos = {} where tree = {m}", n as f64 / 7.0),
        6 => format!("delete from harvests where tree % 11 = {}", n % 11),
        7 => format!("insert into visits values ('visitor {}', {})", n % 7, n % 5),
        8 => "delete from visits where rowid in (select rowid from visits limit 3)".into(),
        // Two rows change places in a column where every value may stand only once.
        9 => format!("update rows set name = 'x' where id = 1; update rows set name = 'Row 1' where id = {0}; update rows set name = 'Row {0}' where id = 1", 2 + n % 15),
        10 => format!("update rows set id = {} where id = {}", 500 + n, 1 + n % 20),
        11 => format!("update \"Odd \"\"name\" set tags = {} where code = 'a'", ["5", "'5'", "5.0", "x'35'", "null"][n as usize % 5]),
        12 => "alter table visits add column mood text default 'fine'".into(),
        13 => "alter table harvests rename column kilos to weight".into(),
        14 => "drop table visits".into(),
        15 => "drop table harvests".into(),
        16 => "drop index harvests_kilos; create index harvests_kilos on harvests (kilos)".into(),
        17 => "drop view heavy".into(),
        18 => "drop trigger trees_log; create trigger trees_log after delete on trees begin select 1; end".into(),
        19 => "create table wrong (id integer primary key autoincrement, x); insert into wrong (x) values (1); create view wrong_too as select * from wrong".into(),
        20 => format!("pragma user_version = {n}"),
        21 => "vacuum".into(),
        22 => "create table trees_new (id integer primary key autoincrement, kind text); insert into trees_new select id, kind from trees; drop table trees; alter table trees_new rename to trees".into(),
        _ => "delete from harvests; delete from log".into(),
    }
}

#[test]
fn whatever_happened_comes_back() {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    let runs: Vec<_> = (0..12u64)
        .map(|n| {
            std::thread::spawn(move || {
                let mut d = Dice(given * 1000 + n);
                let o = Orchard::new(n % 2 == 0);
                for round in 0..6 {
                    let (before, fitted) = (truth(&o.file), fits(&o.file));
                    o.store.take(&mut o.db(), Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
                    assert!(o.changes().tables.is_empty());
                    let steps: Vec<String> = (0..1 + d.roll(5)).map(|_| step(&mut d)).collect();
                    let what = format!("run {n}, round {round}: {}", steps.join(" / "));
                    steps.iter().for_each(|s| o.sql(s));
                    compare(&o, &before, &what);
                    match d.roll(4) {
                        // Some of it stays for the next round.
                        0 => {
                            let one = o.changes().tables.iter().find(|t| !t.made).map(|t| t.table.clone());
                            if let Some(t) = one {
                                let now = truth(&o.file);
                                let done = o.back(&What::Table(t.clone()));
                                // What there would be if only this table were as before.
                                let mut alone = now.clone();
                                alone.rows.insert(t.clone(), before.rows[&t].clone());
                                let of = if t == "trees" { &before } else { &now };
                                let broken = nowhere(&alone, of).difference(&nowhere(&now, &now)).count();
                                match done {
                                    Ok(()) => {
                                        assert_eq!(truth(&o.file).rows[&t], before.rows[&t], "{t} after {what}");
                                        assert_eq!(broken, 0, "{t} left links that lead nowhere after {what}");
                                    }
                                    // It may only refuse for this reason, and then it has done nothing.
                                    Err(why) => {
                                        assert!(why.contains("would point to rows") && broken > 0, "{t} after {what}: {why}");
                                        assert_eq!(truth(&o.file), now, "{t} was refused after {what}");
                                    }
                                }
                            }
                        }
                        _ => {
                            o.back(&What::Everything).unwrap_or_else(|e| panic!("{what}: {e}"));
                            assert_eq!(truth(&o.file), before, "after {what}");
                            // The full-text index fits its table again, if it did before.
                            assert!(!fitted || fits(&o.file), "{what}");
                        }
                    }
                    let left: Vec<_> = fs::read_dir(o.dir.path())
                        .unwrap()
                        .flatten()
                        .map(|e| e.file_name())
                        .filter(|n| n != "state" && n != "orchard.db")
                        .collect();
                    assert!(left.is_empty(), "{left:?} after {what}");
                }
            })
        })
        .collect();
    let failed = runs.into_iter().filter_map(|r| r.join().err()).count();
    assert_eq!(failed, 0);
}

/// Two files that began alike and went different ways.
#[test]
fn what_differs_between_two_files_is_found_and_made_alike() {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    std::thread::scope(|s| {
        for n in 0..8u64 {
            s.spawn(move || {
                let mut d = Dice(given * 1000 + 500 + n);
                let (a, b) = (Orchard::new(n % 2 == 0), Orchard::new(n % 3 == 0));
                for round in 0..5 {
                    let (one, two): (Vec<String>, Vec<String>) =
                        ((0..d.roll(4)).map(|_| step(&mut d)).collect(), (0..d.roll(4)).map(|_| step(&mut d)).collect());
                    one.iter().for_each(|s| a.sql(s));
                    two.iter().for_each(|s| b.sql(s));
                    let what = format!("run {n}, round {round}: {} // {}", one.join(" / "), two.join(" / "));
                    let (there, here) = (truth(&a.file), truth(&b.file));
                    let c = a.store.take(&mut a.db(), Kind::Compare, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap().against("A", "B");
                    let found = a.store.changes(&mut b.db(), &c, None, 1000).unwrap();
                    numbers(&there, &here, &found, &what);
                    let none = found.tables.is_empty() && found.others.is_empty();
                    assert_eq!(none, there.objects == here.objects && there.rows == here.rows, "{what}: {found:?}");
                    assert_eq!((truth(&a.file), truth(&b.file)), (there.clone(), here.clone()), "comparing wrote something: {what}");
                    let done = a
                        .store
                        .make_like(&b.store, &mut b.db(), &c, &What::Everything, Some(&found.seen))
                        .unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(truth(&b.file), there, "after {what}");
                    b.store.roll_back(&mut b.db(), &done.before, &What::Everything, None).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(truth(&b.file), here, "back after {what}");
                    assert_eq!(truth(&a.file), there, "the other one after {what}");
                    if d.roll(2) == 0 {
                        // They go on alike.
                        a.store.make_like(&b.store, &mut b.db(), &c, &What::Everything, None).unwrap();
                    }
                }
            });
        }
    });
}

#[test]
fn a_deleted_file_comes_back() {
    for write_ahead in [false, true] {
        let o = Orchard::new(write_ahead);
        let before = truth(&o.file);
        o.store.take(&mut o.db(), Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
        fs::remove_file(&o.file).unwrap();
        let gone = o.changes();
        assert!(gone.tables.len() == 6 && gone.tables.iter().all(|t| t.dropped));
        assert!(!o.file.exists(), "looking doesn't make it again");
        // The words belong to a full-text index, which no checkpoint holds.
        let without = |mut t: Truth| {
            t.objects.retain(|o| !o.contains("words"));
            t
        };
        o.back(&What::Everything).unwrap();
        assert_eq!(without(truth(&o.file)), without(before));
    }
}

#[test]
fn single_rows_and_a_busy_file() {
    let o = Orchard::new(false);
    let before = truth(&o.file);
    o.store.take(&mut o.db(), Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    o.sql(
        "update trees set kind = 'Plum' where id in (3, 4); delete from trees where id = 5; insert into trees (id, row_id) values (900, 1)",
    );
    let key = |k: &str| vec![Some(k.to_string())];
    o.back(&What::Rows("trees".into(), vec![key("3"), key("5"), key("900")])).unwrap();
    let now = truth(&o.file);
    let differs: Vec<_> = now.rows["trees"].iter().zip(&before.rows["trees"]).filter(|(a, b)| a != b).map(|(a, _)| a.0.clone()).collect();
    assert_eq!(differs, ["4"]);
    // Somebody else is writing. Nothing may be half done.
    let c = Connection::open(&o.file).unwrap();
    c.execute_batch("begin immediate; update trees set kind = 'Fig' where id = 7").unwrap();
    let start = std::time::Instant::now();
    assert!(o.back(&What::Everything).unwrap_err().contains("Another program"));
    assert!(start.elapsed().as_secs() < 30);
    c.execute_batch("rollback").unwrap();
    assert_eq!(truth(&o.file), now);
    o.back(&What::Everything).unwrap();
    // The trigger wrote into the log when the kind was changed. That is gone as well.
    assert_eq!(truth(&o.file).rows, before.rows);
}

/// What somebody has seen isn't what is there any more, although the number of rows and every sentence about it are the same.
#[test]
fn a_second_change_is_another_one() {
    let o = Orchard::new(false);
    o.store.take(&mut o.db(), Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    o.sql(
        "create table pickers (id integer primary key, name text); insert into pickers values (1, 'Ann'), (2, 'Bo');
        drop view heavy; create view heavy as select * from harvests where kilos > 6;
        drop index harvests_kilos; create index harvests_kilos on harvests (kilos) where kilos > 2",
    );
    let c = o.store.start().unwrap();
    for (what, sql) in [
        ("a row of a new table", "delete from pickers where id = 2; insert into pickers values (3, 'Cem')"),
        ("a view", "drop view heavy; create view heavy as select * from harvests where kilos > 7"),
        ("an index", "drop index harvests_kilos; create index harvests_kilos on harvests (kilos) where kilos > 3"),
    ] {
        let looked = o.changes();
        assert_eq!(looked.seen, o.changes().seen, "{what}: looking twice");
        o.sql(sql);
        let now = o.changes();
        let told =
            |c: &Changes| format!("{:?} {:?}", c.others, c.tables.iter().map(|t| (&t.table, t.new, &t.structure)).collect::<Vec<_>>());
        assert_eq!(told(&looked), told(&now), "{what}: it reads the same");
        let there = truth(&o.file);
        let why = o.store.roll_back(&mut o.db(), &c, &What::Everything, Some(&looked.seen)).map(|_| ()).unwrap_err();
        assert!(why.contains("Somebody changed something"), "{what}: {why}");
        assert_eq!(truth(&o.file), there, "{what}");
    }
    o.back(&What::Everything).unwrap();
}
