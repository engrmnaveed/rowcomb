//! Real DuckDB files are changed at random. DuckDB's own program says what is true, asked as anybody would ask it.
use rowcomb_drivers::duck::Duck;
use rowcomb_memory::{Changes, Copy, Kind, Store, What};
use rowcomb_testing::{duck, duckdb};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
};

const ORCHARD: &str = "
    create type mood as enum ('ok', 'it''s bad');
    create sequence tree_numbers start 500;
    create schema \"my farm\";
    create table rows (id integer primary key, name varchar not null unique);
    create table trees (id integer primary key default nextval('tree_numbers'), row_id integer references rows (id), kind varchar default 'Apple', height decimal(9, 2) check (height >= 0), note varchar);
    create table harvests (tree integer, day date, kilos double, twice double generated always as (kilos * 2), primary key (tree, day), foreign key (tree) references trees (id));
    create table odd (code varchar primary key, tags varchar[], place struct(x integer, \"the y\" varchar), more map(varchar, integer), raw blob, big hugeint, seen timestamptz, how mood, doc json, long interval);
    create table visits (who varchar, seconds integer);
    create table \"my farm\".\"T 1\" (\"a b\" integer primary key, up integer references \"my farm\".\"T 1\" (\"a b\"), \"o\"\"d\" float);
    create index harvests_kilos on harvests (kilos);
    create view heavy as select t.kind, h.* from harvests h join trees t on t.id = h.tree where h.kilos > 5;
    create view heavier as select * from heavy where kilos > 8;
    create view \"my farm\".\"all AS one\" (\"as\") as select count(*) from heavier where kind <> ' AS ';
    create view a_few as select * from \"my farm\".\"all AS one\";
    comment on table trees is 'All of them';
    comment on column trees.note is 'It''s for people';
    comment on view heavy is 'A view';
    insert into rows select i, 'Row ' || i from range(1, 21) t(i);
    insert into trees select i, 1 + i % 20, 'Pear', i / 10, case i % 5 when 0 then null when 1 then '' when 2 then chr(9) || chr(10) || '\\\\N' when 3 then '🌳 it''s' else 'plain' end from range(1, 301) t(i);
    insert into harvests (tree, day, kilos) select 1 + i % 300, date '2026-01-01' + (i // 300)::integer, (i % 90) / 10 from range(2000) t(i);
    insert into visits select 'visitor ' || i % 7, i % 5 from range(100) t(i);
    insert into odd values
        ('a', ['x, y', 'NULL', null, '', '[z]', '\"q\"'], {'x': 1, 'the y': 'a, b: }'}, map {'k=1': 2, '': null}, '\\xAA\\x00b'::blob, 170141183460469231731687303715884105727, '2026-01-01 10:00:00.5+02', 'it''s bad', '{\"a\": [1, null]}', interval '1 month 3 days'),
        ('b', [], {'x': null, 'the y': null}, map {}, ''::blob, -1, null, null, 'null', null),
        ('c', null, null, null, null, null, 'infinity', 'ok', '\"text\"', interval '-1 second');
    insert into \"my farm\".\"T 1\" values (1, null, 0.1);
    insert into \"my farm\".\"T 1\" values (2, 1, 'nan');
    insert into \"my farm\".\"T 1\" values (3, 2, 'inf');";

/// Everything in a file: what it is made of, and each table with every row by its key.
#[derive(Debug, PartialEq, Clone, Default)]
struct Truth {
    objects: Vec<String>,
    rows: BTreeMap<String, Vec<(String, String)>>,
}
const KEYS: [(&str, &str); 6] = [
    ("rows", "id"),
    ("trees", "id"),
    ("harvests", "tree || ' ' || day"),
    ("odd", "code"),
    ("\"my farm\".\"T 1\"", "\"a b\""),
    ("extra", "id"),
];

fn ask(file: &Path, sql: &str) -> Vec<String> {
    duck(file, sql).unwrap_or_else(|e| panic!("{sql}: {e}")).lines().map(String::from).collect()
}
fn truth(file: &Path) -> Truth {
    if !file.exists() {
        return Truth::default();
    }
    // Where a sequence stands belongs to it. In a program that has just begun, the first value is the one that comes next.
    let objects = ask(
        file,
        "select replace(x, chr(10), ' ') from (
            select 'table ' || schema_name || ' ' || sql || ' ' || coalesce(comment, '-') x from duckdb_tables()
            union all select 'view ' || schema_name || ' ' || sql || ' ' || coalesce(comment, '-') from duckdb_views() where not internal
            union all select 'index ' || schema_name || ' ' || sql from duckdb_indexes()
            union all select 'sequence ' || schema_name || ' ' || sequence_name || ' ' || increment_by || ' ' || start_value from duckdb_sequences()
            union all select 'type ' || type_name || ' ' || labels::varchar from duckdb_types() where not internal and logical_type = 'ENUM'
            union all select 'schema ' || schema_name from duckdb_schemas() where not internal
            union all select 'comment ' || table_name || ' ' || column_name || ' ' || comment from duckdb_columns() where comment is not null
        ) order by 1;",
    );
    let mut rows = BTreeMap::new();
    let names = ask(
        file,
        "select case schema_name when 'main' then '' else '\"' || schema_name || '\".' end || case when regexp_full_match(table_name, '[a-z_]+') then table_name else '\"' || table_name || '\"' end from duckdb_tables() order by 1;",
    );
    for t in names.into_iter().filter(|t| !t.is_empty()) {
        let key = KEYS.iter().find(|k| k.0 == t).map_or("''".to_string(), |k| k.1.to_string());
        // Each row as bytes, because it can hold anything.
        let all = ask(file, &format!("select hex({key}) || ' ' || hex(x::varchar) from {t} x order by 1;"));
        rows.insert(t, all.iter().filter_map(|l| l.split_once(' ')).map(|(k, r)| (k.to_string(), r.to_string())).collect());
    }
    Truth { objects, rows }
}

struct Orchard {
    _dir: tempfile::TempDir,
    file: PathBuf,
    store: Store,
}
impl Orchard {
    fn new() -> Orchard {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("orchard.duckdb");
        duck(&file, ORCHARD).unwrap();
        Orchard { store: Store::new(&dir.path().join("state"), "orchard"), file, _dir: dir }
    }
    fn db(&self) -> Duck {
        Duck::connect(&duckdb(), &self.file, true).unwrap()
    }
    fn take(&self) {
        self.store.take(&mut self.db(), Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    }
    fn changes(&self) -> Changes {
        self.store.changes(&mut self.db(), &self.store.start().unwrap(), None, 1000).unwrap()
    }
    fn back(&self, what: &What) -> Result<(), String> {
        self.store.roll_back(&mut self.db(), &self.store.start().unwrap(), what, None).map(drop)
    }
}

/// Always the same numbers, unless somebody wants to try others: ROWCOMB_DICE=7
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

fn step(d: &mut Dice) -> String {
    let (a, b, n) = (d.roll(300) + 1, d.roll(300) + 1, d.roll(40) + 1);
    match d.roll(30) {
        0 => format!("update trees set kind = 'Plum {a}' where id between {a} and {}", a + n),
        1 => format!("delete from harvests where tree between {a} and {}", a + n),
        2 => format!("delete from harvests where tree = {a}; delete from trees where id = {a}"),
        3 => format!("insert into trees (row_id, kind) select 1 + i % 20, 'New' from range({n}) t(i)"),
        4 => format!("update harvests set kilos = kilos + 1 where tree = {a}"),
        5 => format!("insert into harvests (tree, day, kilos) select id, date '2027-01-01', {n} from trees where id <= {n}"),
        6 => format!("insert into rows values ({}, 'More {a}')", 100 + a),
        7 => "delete from visits where rowid % 3 = 0".into(),
        8 => format!("insert into visits values ('visitor {a}', {b})"),
        9 => "alter table visits add column day date default '2026-05-05'".into(),
        10 => "alter table odd drop column long".into(),
        11 => "drop index harvests_kilos".into(),
        12 => "drop view heavier; create view heavier as select 1 as one".into(),
        13 => "drop view if exists heavier".into(),
        14 => format!("create table if not exists extra (id integer primary key, note varchar); insert into extra values ({a}, 'x') on conflict do nothing"),
        15 => "drop table harvests; create table harvests (tree integer, day date, kilos double, primary key (tree, day))".into(),
        16 => "drop table visits".into(),
        17 => format!("select nextval('tree_numbers') from range({n})"),
        18 => "update odd set tags = ['new, one', null], place = {'x': 7, 'the y': 'q'}, raw = '\\x01'::blob where code = 'a'".into(),
        19 => format!("insert into odd (code, big, how) values ('n{a}', {b}, 'ok') on conflict do nothing"),
        20 => "comment on table trees is 'Other words'".into(),
        21 => "comment on column trees.note is null".into(),
        22 => format!("insert into \"my farm\".\"T 1\" values ({}, {}, {n})", a + 3, d.roll(3) + 1),
        23 => "delete from \"my farm\".\"T 1\" where \"a b\" = 3".into(),
        24 => "create sequence if not exists more_numbers; create schema if not exists other; create table if not exists other.things (id integer default nextval('more_numbers'))".into(),
        25 => format!("update trees set height = {n} / 4, note = null where id % 7 = {}", d.roll(7)),
        26 => "alter table trees rename column note to notes".into(),
        27 => "drop table \"my farm\".\"T 1\"".into(),
        28 => "create type size as enum ('s', 'l'); create table if not exists sizes (id integer, s size)".into(),
        _ => format!("update rows set name = 'Renamed {b}' where id = {}", a % 20 + 1),
    }
}

/// What Rowcomb says must be what the rows themselves say.
fn numbers(before: &Truth, now: &Truth, found: &Changes, what: &str) {
    for (t, was) in before.rows.iter().filter(|(t, _)| KEYS.iter().any(|k| k.0 == *t)) {
        let Some(is) = now.rows.get(t) else { continue };
        let (was, is): (BTreeMap<_, _>, BTreeMap<_, _>) = (was.iter().cloned().collect(), is.iter().cloned().collect());
        let new = is.keys().filter(|k| !was.contains_key(*k)).count() as u64;
        let gone = was.keys().filter(|k| !is.contains_key(*k)).count() as u64;
        let plain = t.replace('"', "");
        let one = found.tables.iter().find(|c| c.table == plain);
        // A row as a whole also reads differently with other columns, and then Rowcomb compares what is left.
        if one.is_none_or(|c| c.structure.is_empty()) {
            let changed = was.iter().filter(|(k, r)| is.get(*k).is_some_and(|n| n != *r)).count() as u64;
            assert_eq!(one.map_or((0, 0, 0), |c| (c.new, c.changed, c.gone)), (new, changed, gone), "{t} after {what}");
        }
    }
}

/// Says what isn't alike, and not everything that is.
fn alike(is: &Truth, wanted: &Truth, what: &str) {
    if is == wanted {
        return;
    }
    let only = |a: &Truth, b: &Truth| a.objects.iter().filter(|o| !b.objects.contains(o)).cloned().collect::<Vec<_>>();
    let rows: Vec<_> =
        wanted.rows.iter().filter(|(t, r)| is.rows.get(*t) != Some(r)).map(|(t, r)| (t, r.len(), is.rows.get(t).map(Vec::len))).collect();
    panic!("{what}:\n  too much: {:?}\n  missing: {:?}\n  other rows in: {rows:?}", only(is, wanted), only(wanted, is));
}

fn rounds(count: u64, one: impl Fn(u64, &mut Dice) + Sync) {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    std::thread::scope(|s| {
        for n in 0..count {
            let one = &one;
            s.spawn(move || one(n, &mut Dice(given * 1000 + n * 7919 + 17)));
        }
    });
}

#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_whatever_happened_comes_back() {
    rounds(8, |n, d| {
        let o = Orchard::new();
        for round in 0..6 {
            let before = truth(&o.file);
            o.take();
            assert_eq!(truth(&o.file), before, "a checkpoint wrote something");
            // Some of them fail, as when a table is gone already. Then they do nothing.
            let steps: Vec<String> = (0..1 + d.roll(4)).map(|_| step(d)).filter(|s| duck(&o.file, s).is_ok()).collect();
            let what = format!("run {n}, round {round}: {}", steps.join(" / "));
            let now = truth(&o.file);
            let found = o.changes();
            numbers(&before, &now, &found, &what);
            let same = |a: &Truth, b: &Truth| {
                let plain = |t: &Truth| t.objects.iter().filter(|o| !o.starts_with("sequence")).cloned().collect::<Vec<_>>();
                plain(a) == plain(b) && a.rows == b.rows
            };
            assert_eq!(found.tables.is_empty() && found.others.is_empty(), same(&before, &now), "{what}: {found:?}");
            let done = o.store.roll_back(&mut o.db(), &o.store.start().unwrap(), &What::Everything, Some(&found.seen));
            let done = done.unwrap_or_else(|e| panic!("{what}: {e}"));
            alike(&truth(&o.file), &before, &format!("after {what}"));
            assert!(!o.file.with_extension("duckdb.wal").exists(), "nothing is left beside the file");
            // And the other way.
            o.store.roll_back(&mut o.db(), &done.before, &What::Everything, None).unwrap_or_else(|e| panic!("back, {what}: {e}"));
            alike(&truth(&o.file), &now, &format!("back after {what}"));
        }
    });
}

#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_what_differs_between_two_files_is_made_alike() {
    rounds(4, |n, d| {
        let (a, b) = (Orchard::new(), Orchard::new());
        for round in 0..3 {
            let mut some = |o: &Orchard| (0..d.roll(4)).map(|_| step(d)).filter(|s| duck(&o.file, s).is_ok()).collect::<Vec<_>>();
            let (one, two) = (some(&a), some(&b));
            let what = format!("run {n}, round {round}: {} // {}", one.join(" / "), two.join(" / "));
            let (there, here) = (truth(&a.file), truth(&b.file));
            let c = a.store.take(&mut a.db(), Kind::Compare, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap().against("A", "B");
            let found = a.store.changes(&mut b.db(), &c, None, 1000).unwrap();
            numbers(&there, &here, &found, &what);
            assert_eq!((truth(&a.file), truth(&b.file)), (there.clone(), here), "comparing wrote something: {what}");
            a.store.make_like(&b.store, &mut b.db(), &c, &What::Everything, Some(&found.seen)).unwrap_or_else(|e| panic!("{what}: {e}"));
            alike(&truth(&b.file), &there, &format!("after {what}"));
        }
    });
}

#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_single_rows_tables_and_a_file_that_is_gone() {
    let o = Orchard::new();
    let before = truth(&o.file);
    o.take();
    let change = "update trees set kind = 'Plum' where id in (3, 4); delete from harvests where tree = 5; delete from trees where id = 5; insert into trees (id, row_id) values (900, 1); update visits set seconds = 9";
    duck(&o.file, change).unwrap();
    let key = |k: &str| vec![Some(k.to_string())];
    o.back(&What::Rows("trees".into(), vec![key("3"), key("5"), key("900")])).unwrap();
    let now = truth(&o.file);
    let differs = now.rows["trees"].iter().zip(&before.rows["trees"]).filter(|(a, b)| a != b).count();
    assert_eq!((differs, now.rows["trees"].len()), (1, 300));
    o.back(&What::Table("visits".into())).unwrap();
    assert_eq!(truth(&o.file).rows["visits"], before.rows["visits"]);
    // Others point to this one, and DuckDB lets nobody take it away under them.
    duck(&o.file, "alter table rows add column more integer").unwrap();
    let why = o.back(&What::Table("rows".into())).unwrap_err();
    assert!(why.contains("trees points to it") && why.contains("Roll back everything"), "{why}");
    // Somebody else has it open. Nothing may be half done, and the message says who it is.
    let now = truth(&o.file);
    let mut other = std::process::Command::new(duckdb())
        .args(["-no-init", "-batch", "-no-agent"])
        .arg(&o.file)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Its first answer says that it has the file.
    other.stdin.as_mut().unwrap().write_all(b"select 1;\n").unwrap();
    other.stdout.as_mut().unwrap().read_exact(&mut [0; 1]).unwrap();
    let why = Duck::connect(&duckdb(), &o.file, true).unwrap().tables().unwrap_err();
    assert!(why.contains("has orchard.duckdb open"), "{why}");
    drop(other.stdin.take());
    other.wait().unwrap();
    assert_eq!(truth(&o.file), now);
    o.back(&What::Everything).unwrap();
    assert_eq!(truth(&o.file), before);

    fs::remove_file(&o.file).unwrap();
    let gone = o.changes();
    assert!(gone.tables.len() == 6 && gone.tables.iter().all(|t| t.dropped), "{gone:?}");
    assert!(!o.file.exists(), "looking doesn't make it again");
    o.back(&What::Everything).unwrap();
    assert_eq!(truth(&o.file), before);
}

/// What DuckDB tells about itself in a way that is easy to misread.
#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_odd_things_come_back() {
    let o = Orchard::new();
    let odd = r#"
        create table "trees (old)" (id integer primary key, "b(" integer generated always as (id * 2) virtual, c varchar);
        insert into "trees (old)" (id, c) values (1, 'x'), (2, e'line\r\nline');
        create view "Zed" as select * from trees;
        create view "Able" as select * from zed where id > 3;
        create view "by name" as select * from query_table('able');
        create view "A sum" as select * from (summarize "by name");
        create or replace view "Zed" as select * from trees where id > 1;
        create sequence few maxvalue 3;
        create sequence down increment by -2 minvalue 1 maxvalue 5 start 5;
        select nextval('few'), nextval('few'), nextval('few'), nextval('down'), nextval('down'), nextval('down');
        create sequence last start 9223372036854775806;
        select nextval('last'), nextval('last');
        create table "r" ("r" integer primary key, "t" varchar, "g" integer);
        insert into "r" select i, 'x', i from range(50) x(i);
        create table up (place integer primary key, "rowid" integer references up (place), "r" varchar, c1 varchar);
        insert into up values (3, null, 'a', 'b'); insert into up values (2, 3, 'a', 'c'); insert into up values (1, 2, 'a', 'd');
        create table chain (id integer primary key, p integer references chain (id), s struct(c1 integer, c0 integer));
        insert into chain values (2, null, {'c1': 1, 'c0': 2}); insert into chain values (1, 2, null);
        create sequence half increment by 5 maxvalue 9;
        select nextval('half');
        select nextval('half');
        comment on view "Able" is 'Two
lines';"#;
    duck(&o.file, odd).unwrap();
    let before = truth(&o.file);
    o.take();
    duck(&o.file, "drop view \"A sum\"; drop view \"by name\"; drop view \"Able\"; drop view \"Zed\"; drop table \"trees (old)\"; drop sequence few; drop sequence down; drop sequence half; drop sequence last; drop table up; drop table chain;")
        .unwrap();
    o.back(&What::Everything).unwrap();
    assert_eq!(truth(&o.file), before);
    // Rows of a table whose columns are called as Rowcomb calls its own things.
    let change =
        "update \"r\" set t = 'y', g = 5 where r between 3 and 9; delete from \"r\" where r > 45; insert into \"r\" values (99, 'new', 1);
        update up set c1 = 'z' where place = 1;";
    for what in [What::Everything, What::Table("r".into())] {
        duck(&o.file, change).unwrap();
        o.back(&what).unwrap();
        duck(&o.file, "update up set c1 = 'd' where place = 1;").unwrap();
        assert_eq!(truth(&o.file), before, "{what:?}");
    }
    assert!(duck(&o.file, "select nextval('few');").is_err() && duck(&o.file, "select nextval('down');").is_err());
    // As if somebody had made all of it again in another order.
    fs::remove_file(&o.file).unwrap();
    o.back(&What::Everything).unwrap();
    assert_eq!(truth(&o.file), before);

    // Where the text of a value doesn't say everything, nobody is told that it is remembered.
    duck(&o.file, r#"create table docs (id integer primary key, j json[]); insert into docs values (1, ['{"a": "b, c"}', 'null', null]);"#)
        .unwrap();
    let c = o.store.take(&mut o.db(), Kind::Command, "Test", Copy::Usual, &mut |_, _, _| {});
    let said = c.map_or_else(|e| e, |c| format!("{:?}", c.not_kept()));
    assert!(said.contains("docs"), "{said}");
}
