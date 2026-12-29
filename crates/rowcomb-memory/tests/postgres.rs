//! Random changes on a real PostgreSQL. What changed and what a roll back must bring back is known from the server's own programs,
//! `psql` and `pg_dump`, and never from Rowcomb.
use rowcomb_drivers::{Way, postgres::Postgres};
use rowcomb_memory::{Changes, Copy, Kind, Store, What};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::collections::{BTreeMap, BTreeSet};

/// An orchard with everything that makes a roll back hard.
const ORCHARD: &str = r#"
create schema shed;
create type grade as enum ('A', 'B', 'C');
create domain weight as numeric(8,1) check (value >= 0);
create function touch() returns trigger language plpgsql as $$ begin new.changed = now(); return new; end $$;
create table rows (id int primary key, name text not null unique);
create table trees (id int generated always as identity primary key, row_id int not null references rows on delete cascade, parent int references trees, kind text not null default 'Apple', note text, changed timestamptz);
create trigger trees_touch before update on trees for each row execute function touch();
create table harvests (tree int not null references trees on delete cascade, day date, kilos weight not null, grade grade default 'A', double numeric generated always as (kilos * 2) stored, primary key (tree, day));
create index harvests_kilos on harvests (kilos) where kilos > 1;
create table visits (who text, seconds int, extra jsonb);
create table shed."Odd ""name" (code text primary key, "The value" bytea, tags text[]);
create table readings (station int, at timestamptz, degrees real, primary key (station, at)) partition by list (station);
create table readings_1 partition of readings for values in (1);
create table readings_2 partition of readings for values in (2);
create sequence tickets start 100;
create table lent (id bigint primary key default nextval('tickets'), tool text, tree int references trees deferrable initially deferred);
alter sequence tickets owned by lent.id;
create view heavy as select t.kind, h.* from harvests h join trees t on t.id = h.tree where h.kilos > 5;
create materialized view per_row as select row_id, count(*) n from trees group by 1;
create index per_row_id on per_row (row_id);
comment on table trees is 'Every tree''s place';
do $$ begin create role gardener; exception when others then null; end $$;
alter table harvests owner to gardener; alter view heavy owner to gardener; grant usage on schema shed to gardener;
create role picker; grant select, insert on harvests to picker;
alter table visits enable row level security; create policy all_visits on visits using (seconds > 0);
insert into rows select i, 'Row ' || i from generate_series(1, 20) i;
insert into trees (row_id, parent, kind, note) select 1 + i % 20, null, (array['Apple', 'Pear', 'Quince'])[1 + i % 3], case i % 4 when 0 then null when 1 then '' when 2 then E'tab\t, \\ and\nline' else 'Äpfel' end from generate_series(1, 300) i;
update trees set parent = id - 1 where id % 5 = 0;
insert into harvests (tree, day, kilos, grade) select 1 + i % 300, date '2026-01-01' + i / 300, i % 90 / 10.0, (array['A', 'B', 'C'])[1 + i % 3]::grade from generate_series(0, 1999) i;
insert into visits select 'visitor ' || i % 7, i % 5, case when i % 2 = 0 then jsonb_build_object('i', i % 3) end from generate_series(1, 200) i;
insert into shed."Odd ""name" select 'c' || i, decode(md5(i::text), 'hex'), array['x', null, i::text] from generate_series(1, 50) i;
insert into readings select 1 + i % 2, timestamptz '2026-01-01Z' + i * interval '1 minute', i / 7.0 from generate_series(1, 400) i;
insert into lent (tool, tree) select 'ladder ' || i, i from generate_series(1, 30) i;
refresh materialized view per_row;
"#;

/// Table, its key and its other columns that are kept.
const TABLES: [(&str, &str, &str); 7] = [
    ("rows", "id", "id, name"),
    ("trees", "id", "id, row_id, parent, kind, note, changed"),
    ("harvests", "tree, day", "tree, day, kilos, grade"),
    ("visits", "", "who, seconds, extra"),
    ("shed.\"Odd \"\"name\"", "code", "code, \"The value\", tags"),
    ("readings", "station, at", "station, at, degrees"),
    ("lent", "id", "id, tool, tree"),
];

struct Orchard<'a> {
    c: &'a Container,
    name: String,
    store: Store,
    _dir: tempfile::TempDir,
}

/// Every row by its key, as the server's own program writes it.
type Truth = BTreeMap<String, String>;

impl Orchard<'_> {
    fn new<'a>(c: &'a Container, name: &str) -> Orchard<'a> {
        c.psql("postgres", &format!("create database {name}"));
        // The role is the same for all databases of a server.
        c.psql(name, &ORCHARD.replace("create role picker;", "do $$ begin create role picker; exception when others then null; end $$;"));
        let dir = tempfile::tempdir().unwrap();
        Orchard { c, name: name.into(), store: Store::new(dir.path(), name), _dir: dir }
    }
    fn sql(&self, sql: &str) -> String {
        self.c.psql(&self.name, sql)
    }
    fn open(&self) -> Postgres {
        let a = Address::read(&format!("postgres://postgres@localhost:{}/{}", self.c.port, self.name)).unwrap();
        Postgres::connect(&a, &Way::default()).unwrap()
    }
    /// The structure and the counters, from `pg_dump`.
    fn structure(&self) -> String {
        let text = self.c.run(&["pg_dump", "-U", "postgres", "--schema-only", &self.name]);
        let counters =
            self.sql("select string_agg(format('%s %s', schemaname || '.' || sequencename, last_value), ' ' order by sequencename) from pg_sequences");
        // Newer versions put a random word around the dump.
        text.lines().filter(|l| !l.starts_with("\\restrict") && !l.starts_with("\\unrestrict")).collect::<Vec<_>>().join("\n") + &counters
    }
    /// All tables in one go, because every call of Docker costs a tenth of a second.
    fn all(&self) -> Vec<Option<Truth>> {
        let known = |t: (&str, &str, &str)| {
            let n = t.2.split(", ").count();
            format!(
                "select case when to_regclass('{0}') is null then 'no' when (select count(*) from pg_attribute where attrelid = to_regclass('{0}') and not attisdropped and attname = any('{{{1}}}')) = {n} then 'yes' else 'other' end",
                t.0, t.2
            )
        };
        let known = self.sql(&TABLES.map(known).join("; "));
        // One that has other columns now is shown as a whole.
        let known: Vec<&str> = known.lines().collect();
        let there: Vec<bool> = known.iter().map(|l| *l != "no").collect();
        let ask = |i: usize, t: &(&str, &str, &str)| {
            if known[i] == "other" {
                return format!("select {i}, '', md5(x::text) from {} x order by 3", t.0);
            }
            let key = if t.1.is_empty() { "''".to_string() } else { format!("row({})::text", t.1) };
            format!("select {i}, {key}, md5(row({})::text) from {} order by 2, 3", t.2, t.0)
        };
        let text = self.sql(&TABLES.iter().enumerate().filter(|t| there[t.0]).map(|(i, t)| ask(i, t)).collect::<Vec<_>>().join("; "));
        let mut all: Vec<Option<Truth>> = there.iter().map(|t| t.then(Truth::new)).collect();
        for (n, line) in text.lines().enumerate() {
            let (i, rest) = line.split_once('|').unwrap();
            let (key, row) = rest.rsplit_once('|').unwrap();
            let i: usize = i.parse().unwrap();
            let key = if TABLES[i].1.is_empty() || known[i] == "other" { format!("{row} {n}") } else { key.to_string() };
            all[i].as_mut().unwrap().insert(key, row.to_string());
        }
        all
    }
}

/// Fails with the lines that differ, and not with two whole dumps.
fn same_text(is: &str, was: &str, what: &str) {
    let (a, b): (BTreeSet<_>, BTreeSet<_>) = (is.lines().collect(), was.lines().collect());
    let more: Vec<_> = a.difference(&b).collect();
    let less: Vec<_> = b.difference(&a).collect();
    assert!(is == was, "after: {what}\nmore: {more:#?}\nless: {less:#?}");
}

/// New, changed and gone rows between two states, worked out without Rowcomb.
fn truth(t: &(&str, &str, &str), before: &Truth, now: &Truth) -> (u64, u64, u64) {
    if t.1.is_empty() {
        let count =
            |all: &Truth| all.values().fold(BTreeMap::<String, i64>::new(), |mut m, v| (*m.entry(v.clone()).or_default() += 1, m).1);
        let (a, b) = (count(before), count(now));
        let of = |m: &BTreeMap<String, i64>, k: &String| m.get(k).copied().unwrap_or(0);
        let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
        let new: i64 = keys.iter().map(|k| (of(&b, k) - of(&a, k)).max(0)).sum();
        let gone: i64 = keys.iter().map(|k| (of(&a, k) - of(&b, k)).max(0)).sum();
        return (new as u64, 0, gone as u64);
    }
    let new = now.keys().filter(|k| !before.contains_key(*k)).count();
    let gone = before.keys().filter(|k| !now.contains_key(*k)).count();
    let changed = now.iter().filter(|(k, v)| before.get(*k).is_some_and(|b| b != *v)).count();
    (new as u64, changed as u64, gone as u64)
}

fn same_rows(is: &[Option<Truth>], was: &[Option<Truth>], what: &str) {
    for (i, t) in TABLES.iter().enumerate() {
        let count = |t: &Option<Truth>| t.as_ref().map(|t| t.len());
        assert!(is[i] == was[i], "{} has {:?} rows and had {:?}, after: {what}", t.0, count(&is[i]), count(&was[i]));
    }
}

/// The same numbers every time for the same start.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, most: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % most
    }
}

/// One random change of the rows. Some fail because of a link, which is fine.
fn change_rows(d: &mut Dice) -> String {
    let (n, m) = (1 + d.roll(300), 2 + d.roll(9));
    let all = [
        format!("update trees set note = 'changed {n}' where id % {m} = 0"),
        format!("update trees set kind = kind where id % {m} = 0"),
        format!("update harvests set kilos = kilos + 1 where tree = {n}"),
        format!("update harvests set day = day + 1000 where tree % {m} = 1"),
        format!("delete from harvests where tree % {m} = 0"),
        format!("delete from trees where id = {n}"),
        format!("delete from rows where id = {}", 1 + n % 20),
        format!("update rows set id = id + 1000 where id = {} and not exists (select from trees where row_id = rows.id)", 1 + n % 20),
        format!("insert into rows values ({}, 'New row {n}') on conflict do nothing", 500 + n),
        format!("insert into trees (row_id, note) select id, 'new {n}' from rows limit {m}"),
        format!("insert into harvests (tree, day, kilos) select id, date '2030-01-01' + {}, 1 from trees where id % {m} = 0 on conflict do nothing", n as i64),
        format!("insert into visits select 'visitor {n}', {m}, null from generate_series(1, {m})"),
        format!("delete from visits where seconds = {}", n % 5),
        format!("update visits set who = 'visitor 1' where who = 'visitor {}'", n % 7),
        format!("update shed.\"Odd \"\"name\" set \"The value\" = null where code < 'c{m}'"),
        format!("delete from shed.\"Odd \"\"name\" where code like 'c{m}%'"),
        format!("update readings set station = 3 - station where extract(minute from at) = {}", n % 60),
        "delete from readings where station = 2".to_string(),
        format!("insert into lent (tool) values ('saw {n}'), ('saw')"),
        "truncate visits".to_string(),
        "truncate harvests".to_string(),
        "truncate rows cascade".to_string(),
        "begin; delete from trees; rollback".to_string(),
        "refresh materialized view per_row".to_string(),
        // The names change places, which no order of single steps can do while they have to be different.
        "begin; update rows set name = 'x' where id = 1; update rows set name = 'Row 1' where id = 2; update rows set name = 'Row 2' where id = 1; commit".to_string(),
    ];
    all[d.roll(all.len() as u64) as usize].clone()
}

fn change_structure(d: &mut Dice) -> String {
    let all = [
        "alter table trees drop column note",
        "alter table trees add column height numeric default 3",
        "alter table harvests alter column kilos type numeric(9,2)",
        "alter table rows rename column name to title",
        "alter table visits add column id serial primary key",
        "drop table harvests cascade",
        "drop table trees cascade",
        "drop table visits",
        "drop table readings",
        "drop table readings_2",
        "drop view heavy",
        "drop materialized view per_row",
        "drop index harvests_kilos",
        "drop trigger trees_touch on trees",
        "drop function touch() cascade",
        "drop type grade cascade",
        "alter type grade add value if not exists 'D'",
        "create table later (id int primary key references rows on delete cascade); insert into later select id from rows limit 3",
        "create index later_index on trees (kind)",
        "create or replace view heavy as select t.kind, h.* from harvests h join trees t on t.id = h.tree where h.kilos > 7",
        "drop schema shed cascade",
        "drop schema public cascade; create schema public",
        "alter table lent alter column tool set default 'rake'",
        "alter table harvests drop constraint harvests_tree_fkey",
        "drop policy all_visits on visits",
        "alter table harvests owner to postgres",
        "revoke all on harvests from picker",
        "revoke usage on schema shed from gardener; comment on table trees is 'Other words'",
    ];
    all[d.roll(all.len() as u64) as usize].to_string()
}

fn compare_numbers(o: &Orchard, found: &Changes, before: &[Option<Truth>], what: &str) {
    let after = o.all();
    for (i, t) in TABLES.iter().enumerate() {
        let shown = t.0.replace("\"Odd \"\"name\"", "Odd \"name");
        let is = found.tables.iter().find(|f| f.table == shown);
        let (Some(b), Some(now)) = (&before[i], &after[i]) else { continue };
        let numbers = is.map_or((0, 0, 0), |f| (f.new, f.changed, f.gone));
        assert_eq!(numbers, truth(t, b, now), "{} after: {what}", t.0);
        if let Some(f) = is {
            assert_eq!(f.rows.len() as u64, f.new + f.changed + f.gone, "every row is shown");
            assert!(f.rows.iter().all(|r| r.before.is_some() || r.now.is_some()));
        }
    }
}

/// Many rounds, each with its own database, at the same time.
fn rounds(c: &Container, name: &str, count: u64, one: impl Fn(&Orchard, &mut Dice) + Sync) {
    // Always the same dice, unless somebody wants to try others: ROWCOMB_DICE=7
    let start: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|n| n.parse().ok()).unwrap_or(0) * 1_000_003;
    std::thread::scope(|s| {
        let all: Vec<_> = (0..count)
            .map(|n| {
                let one = &one;
                s.spawn(move || one(&Orchard::new(c, &format!("{name}_{n}")), &mut Dice(start + n * 7919 + 17)))
            })
            .collect();
        all.into_iter().for_each(|h| h.join().unwrap());
    });
}

fn try_sql(o: &Orchard, sql: &str) {
    let ask = ["exec", &o.c.name, "psql", "-h", "127.0.0.1", "-U", "postgres", "-d", &o.name, "-qAtX", "-c", sql];
    let _ = std::process::Command::new("docker").args(ask).output().unwrap();
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_random_changes_are_seen_and_rolled_back() {
    let c = Container::postgres("postgres", &[]);
    rounds(&c, "orchard", 8, |o, d| {
        let mut db = o.open();
        let point = o.store.take(&mut db, Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
        let (before, structure) = (o.all(), o.structure());
        assert!(o.store.changes(&mut db, &point, None, 1000).unwrap().tables.is_empty(), "nothing has changed yet");
        for round in 0..4 {
            let mut done = vec![];
            for _ in 0..1 + d.roll(6) {
                let sql = change_rows(d);
                try_sql(o, &sql);
                done.push(sql);
            }
            let what = done.join("; ");
            let found = o.store.changes(&mut db, &point, None, 100_000).unwrap();
            compare_numbers(o, &found, &before, &what);
            // One table alone, or everything. A table alone can be refused because of a link, and then nothing may have happened.
            if round % 2 == 1
                && let Some(t) = found.tables.first().map(|t| t.table.clone())
            {
                let was = o.all();
                match o.store.roll_back(&mut db, &point, &What::Table(t.clone()), None) {
                    Ok(_) => {
                        let i = TABLES.iter().position(|x| x.0.replace("\"Odd \"\"name\"", "Odd \"name") == t).unwrap();
                        assert_eq!(o.all()[i], before[i], "{t} alone after: {what}");
                    }
                    Err(why) => assert_eq!(o.all(), was, "{why}"),
                }
            }
            o.store.roll_back(&mut db, &point, &What::Everything, None).unwrap_or_else(|e| panic!("{e}\nafter: {what}"));
            same_rows(&o.all(), &before, &what);
            same_text(&o.structure(), &structure, &what);
            assert!(o.store.changes(&mut db, &point, None, 10).unwrap().tables.is_empty(), "after: {what}");
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_changes_of_structure_are_rolled_back() {
    let c = Container::postgres("postgres", &[]);
    rounds(&c, "structure", 8, |o, d| {
        let mut db = o.open();
        let point = o.store.take(&mut db, Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
        let (before, structure) = (o.all(), o.structure());
        for _ in 0..4 {
            let mut done = vec![];
            for _ in 0..1 + d.roll(3) {
                let sql = if d.roll(3) == 0 { change_rows(d) } else { change_structure(d) };
                try_sql(o, &sql);
                done.push(sql);
            }
            let what = done.join("; ");
            let found = o.store.changes(&mut db, &point, None, 10).unwrap();
            let differs = o.structure() != structure || o.all() != before;
            assert_eq!(
                differs,
                !found.tables.is_empty() || !found.others.is_empty(),
                "something changed or not, after: {what}\n{found:#?}"
            );
            o.store.roll_back(&mut db, &point, &What::Everything, None).unwrap_or_else(|e| panic!("{e}\nafter: {what}"));
            same_rows(&o.all(), &before, &what);
            same_text(&o.structure(), &structure, &what);
        }
    });
}

/// Two databases that began alike and went different ways. Who owns something, and who may do what, belongs to each of them.
#[test]
#[ignore = "needs Docker"]
fn with_docker_what_differs_between_two_databases_is_found_and_made_alike() {
    let c = Container::postgres("postgres", &[]);
    let made = |o: &Orchard| {
        let text = o.c.run(&["pg_dump", "-U", "postgres", "--schema-only", "--no-owner", "--no-acl", &o.name]);
        text.lines().filter(|l| !l.starts_with("\\restrict") && !l.starts_with("\\unrestrict")).collect::<Vec<_>>().join("\n")
    };
    let counters = |o: &Orchard| o.sql("select schemaname, sequencename, last_value from pg_sequences order by 1, 2");
    let rights = |o: &Orchard| {
        o.sql("select concat(relkind, ' ', relnamespace::regnamespace, '.', relname, ' ', relowner::regrole, ' ', relacl) from pg_class where relnamespace::regnamespace::text in ('public', 'shed') and relkind in ('r', 'p', 'v', 'm', 'S') order by 1")
    };
    rounds(&c, "one", 6, |a, d| {
        let b = Orchard::new(a.c, &a.name.replace("one", "other"));
        // Another login has rights here that nobody has there, also on the counter of a table.
        b.sql("alter table trees owner to gardener; grant usage on sequence trees_id_seq to picker; grant select on heavy to picker; alter function touch() owner to gardener");
        for _ in 0..3 {
            let mut some = |o: &Orchard| {
                let all: Vec<String> = (0..d.roll(4)).map(|_| if d.roll(3) == 0 { change_structure(d) } else { change_rows(d) }).collect();
                all.iter().for_each(|s| try_sql(o, s));
                all.join("; ")
            };
            let what = format!("{} // {}", some(a), some(&b));
            let (there, here, may) = ((a.all(), made(a), counters(a)), (b.all(), made(&b), counters(&b)), rights(&b));
            let p = a.store.take(&mut a.open(), Kind::Compare, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap().against("A", "B");
            let found = a.store.changes(&mut b.open(), &p, None, 100_000).unwrap();
            for (i, t) in TABLES.iter().enumerate() {
                let (Some(x), Some(y)) = (&there.0[i], &here.0[i]) else { continue };
                let is = found.tables.iter().find(|f| f.table == t.0.replace("\"Odd \"\"name\"", "Odd \"name"));
                // Rows without their key, because the columns are others.
                let whole = |t: &Truth| t.iter().any(|(k, v)| k.starts_with(v.as_str()));
                if !t.1.is_empty() && (whole(x) || whole(y)) || is.is_some_and(|f| !f.structure.is_empty()) {
                    continue;
                }
                assert_eq!(is.map_or((0, 0, 0), |f| (f.new, f.changed, f.gone)), truth(t, x, y), "{} after: {what}", t.0);
            }
            let same = there.0 == here.0 && there.1 == here.1;
            assert_eq!(found.tables.is_empty() && found.others.is_empty(), same, "after: {what}\n{found:#?}");
            let done = a
                .store
                .make_like(&b.store, &mut b.open(), &p, &What::Everything, Some(&found.seen))
                .unwrap_or_else(|e| panic!("{e}\nafter: {what}"));
            same_rows(&b.all(), &there.0, &what);
            same_text(&made(&b), &there.1, &what);
            assert_eq!(counters(&b), there.2, "counters after: {what}");
            // What is in both of them still belongs to whom it belonged here.
            let (now, theirs) = (rights(&b), rights(a));
            let called = |l: &str| l.split(' ').take(2).collect::<Vec<_>>().join(" ");
            for l in may.lines().filter(|l| theirs.lines().any(|t| called(t) == called(l))) {
                assert!(now.lines().any(|n| n == l), "{l} isn't in\n{now}\nafter: {what}");
            }
            b.store.roll_back(&mut b.open(), &done.before, &What::Everything, None).unwrap_or_else(|e| panic!("{e}\nback after: {what}"));
            same_rows(&b.all(), &here.0, &what);
            same_text(&made(&b), &here.1, &what);
            assert_eq!((counters(&b), rights(&b)), (here.2, may), "back after: {what}");
            assert!((a.all(), made(a), counters(a)) == there, "the other one after: {what}");
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_roll_back_is_careful() {
    let c = Container::postgres("postgres", &[]);
    let o = Orchard::new(&c, "careful");
    let mut db = o.open();
    let point = o.store.take(&mut db, Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    let start = o.all();

    // Somebody changes something after the user has looked.
    o.sql("update harvests set kilos = 77 where tree = 5");
    let seen = o.store.changes(&mut db, &point, None, 10).unwrap();
    o.sql("update harvests set kilos = 78 where tree = 5");
    let was = o.all();
    let why = o.store.roll_back(&mut db, &point, &What::Everything, Some(&seen.seen)).unwrap_err();
    assert!(why.contains("since you looked") && o.all() == was, "{why}");

    // Single rows. The others stay as they are.
    o.sql("update harvests set kilos = 1 where tree = 6; delete from harvests where tree = 7");
    let h = &o.store.changes(&mut db, &point, Some("harvests"), 1000).unwrap().tables[0];
    let of = |tree: &str| h.rows.iter().filter(|r| r.key[0].as_deref() == Some(tree)).map(|r| r.key.clone()).collect::<Vec<_>>();
    o.store.roll_back(&mut db, &point, &What::Rows("harvests".into(), [of("5"), of("7")].concat()), None).unwrap();
    let left = o.store.changes(&mut db, &point, None, 1000).unwrap();
    assert_eq!((left.tables.len(), left.tables[0].changed, left.tables[0].gone), (1, of("6").len() as u64, 0));

    // A roll back can be rolled back.
    let before = o.all();
    let done = o.store.roll_back(&mut db, &point, &What::Everything, None).unwrap();
    assert_eq!(o.all(), start);
    o.store.roll_back(&mut db, &done.before, &What::Everything, None).unwrap();
    assert_eq!(o.all(), before);
    o.store.roll_back(&mut db, &point, &What::Everything, None).unwrap();

    // Other rows point to a new one, and they would silently go with it.
    o.sql("insert into rows values (900, 'New'); insert into trees (row_id) values (900)");
    let was = o.all();
    let why = o.store.roll_back(&mut db, &point, &What::Table("rows".into()), None).unwrap_err();
    assert!(why.contains("trees") && o.all() == was, "{why}");

    // After a mistake, the connection still works.
    assert!(o.store.roll_back(&mut db, &point, &What::Table("nowhere".into()), None).is_err());
    o.store.roll_back(&mut db, &point, &What::Everything, None).unwrap();
    assert_eq!(o.all(), start);
}

/// Whatever the server's numbers for transactions say, a checkpoint of one server must not be trusted on another.
#[test]
#[ignore = "needs Docker"]
fn with_docker_another_server_is_noticed_and_unchanged_tables_are_shared() {
    let (a, b) = (Container::postgres("postgres", &[]), Container::postgres("postgres", &[]));
    let (first, second) = (Orchard::new(&a, "same"), Orchard::new(&b, "same"));
    // Many transactions, so that the second server's numbers all look old to the first one's mark.
    first.sql("do $$ begin for i in 1..3000 loop insert into visits values ('x', 1); commit; end loop; end $$");
    let mut db = first.open();
    let one = first.store.take(&mut db, Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    let found = first.store.changes(&mut second.open(), &one, None, 10).unwrap();
    let visits = found.tables.iter().find(|t| t.table == "visits").expect("the second server has fewer visits");
    assert_eq!((visits.new, visits.gone), (0, 3000));

    first.sql("update harvests set kilos = 5 where tree = 1");
    let two = first.store.take(&mut db, Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    assert_ne!(one.id, two.id);
    let prints = |c: &rowcomb_memory::Checkpoint| c.tables.iter().map(|t| (t.table.name.clone(), t.print.clone())).collect::<Vec<_>>();
    assert_eq!(prints(&one).iter().zip(prints(&two)).filter(|(a, b)| **a != *b).count(), 1, "only the harvests are different");
    first.store.forget(&one.id).unwrap();
    assert!(first.store.changes(&mut db, &two, None, 10).unwrap().tables.is_empty(), "what was shared is still there");
}
