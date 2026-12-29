//! Real MySQL and MariaDB servers are changed at random, and their own programs say what is true.
use rowcomb_drivers::{Way, mysql::Mysql};
use rowcomb_memory::{Changes, Copy, Kind, Store, What};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::collections::BTreeMap;

const SERVERS: [&str; 2] = ["mysql:8.4", "mariadb:11.4"];

const ORCHARD: &str = r#"
create table `rows` (id int primary key, name varchar(40) not null unique)//
create table trees (id int auto_increment primary key, row_id int not null, parent int, kind enum('Apple','Pear','Quince') not null default 'Apple', note text, changed timestamp(6) null default current_timestamp(6) on update current_timestamp(6), foreign key (row_id) references `rows` (id) on delete cascade, foreign key (parent) references trees (id) on delete set null)//
create table harvests (tree int not null, day date not null, kilos decimal(8,1) not null, marks set('a','b','c'), twice decimal(9,1) as (kilos * 2) stored, primary key (tree, day), key by_kilos (kilos), constraint some_kilos check (kilos >= 0), foreign key (tree) references trees (id) on delete cascade)//
create table visits (who varchar(20), seconds int, extra json)//
create table `Odd ``name` (code varchar(10) character set utf8mb4 collate utf8mb4_bin primary key, `The value` varbinary(20), bits bit(9), f float, d double, y year, t time(3), at datetime(6), small tinyint unsigned zerofill)//
create table log (id bigint unsigned auto_increment primary key, what varchar(80))//
create trigger trees_log after update on trees for each row insert into log (what) values (concat('changed ', new.id))//
create view heavy as select t.kind, h.* from harvests h join trees t on t.id = h.tree where h.kilos > 5//
create view heavier as select * from heavy where kilos > 7//
create function twice(n int) returns int deterministic return n * 2//
create procedure clean() begin delete from log; delete from visits; end//
insert into `rows` with recursive n as (select 1 i union all select i + 1 from n where i < 20) select i, concat('Row ', i) from n//
insert into trees (row_id, kind, note) with recursive n as (select 1 i union all select i + 1 from n where i < 300) select 1 + i % 20, 1 + i % 3, case i % 4 when 0 then null when 1 then '' when 2 then 'tab\t, \\ and\nline\'s \0 end' else 'Äpfel 🍎' end from n//
insert into harvests (tree, day, kilos, marks) with recursive n as (select 0 i union all select i + 1 from n where i < 999) select 1 + i % 300, date '2026-01-01' + interval i div 300 day, i % 90 / 10, i % 8 from n//
insert into visits with recursive n as (select 1 i union all select i + 1 from n where i < 100) select concat('visitor ', i % 7), i % 5, if(i % 2, null, json_object('i', i % 3)) from n//
insert into `Odd ``name` values ('a', x'00ff5c', b'100000001', 0.1, 0.1, 2026, '-10:00:00.123', '2026-02-03 04:05:06.789', 7), ('A', '', null, 16777217, 1e300, null, null, null, null), ('b', 'text', 0, -3.4e38, 5e-324, 1999, '838:59:59', '1000-01-01', 255)//"#;

const TABLES: [(&str, &str, &str); 6] = [
    ("rows", "id", "id, name"),
    ("trees", "id", "id, row_id, parent, kind, note, changed"),
    ("harvests", "tree, day", "tree, day, kilos, marks"),
    ("visits", "", "who, seconds, extra"),
    ("Odd `name", "code", "code, `The value`, bits + 0, f + 0e0, d, y, t, at, small"),
    ("log", "id", "id, what"),
];

struct Orchard<'a> {
    c: &'a Container,
    name: String,
    store: Store,
    _dir: tempfile::TempDir,
}

/// Every table that is there, with every row by its key.
type Truth = BTreeMap<String, Vec<(String, String)>>;

impl Orchard<'_> {
    fn new<'a>(c: &'a Container, name: &str) -> Orchard<'a> {
        Self::made(c, name, ORCHARD)
    }
    fn made<'a>(c: &'a Container, name: &str, orchard: &str) -> Orchard<'a> {
        c.mysql_ask("mysql", &format!("create database {name}; set global log_bin_trust_function_creators = 1"));
        c.mysql_ask(name, &format!("delimiter //{orchard}"));
        let dir = tempfile::tempdir().unwrap();
        Orchard { c, name: name.into(), store: Store::new(dir.path(), name), _dir: dir }
    }
    fn db(&self) -> Mysql {
        Mysql::connect(&Address::read(&format!("mysql://root:s3cret@localhost:{}/{}", self.c.port, self.name)).unwrap(), &Way::default())
            .unwrap()
    }
    fn structure(&self) -> String {
        // The counters are looked at on their own.
        let text = self.c.mysql_structure(&self.name);
        text.lines()
            .map(|l| match l.find(" AUTO_INCREMENT=") {
                Some(i) => format!("{}{}\n", &l[..i], l[i + 1..].find(' ').map_or("", |e| &l[i + 1 + e..])),
                None => format!("{l}\n"),
            })
            .collect()
    }
    fn truth(&self) -> Truth {
        let there = self.c.mysql_ask(&self.name, "show full tables where table_type = 'BASE TABLE'");
        let mut all = Truth::new();
        for t in there.lines().filter_map(|l| l.split('\t').next()) {
            let known = TABLES.iter().find(|x| x.0 == t);
            let q = format!("`{}`", t.replace('`', "``"));
            // Another table, or one that has other columns now, is shown as the server likes.
            let hex = |c: &str| format!("coalesce(hex(cast({c} as binary)), 'null')");
            let row = |of: &str| {
                if of.is_empty() {
                    "''".to_string()
                } else {
                    format!("concat_ws('|', {})", of.split(", ").map(hex).collect::<Vec<_>>().join(", "))
                }
            };
            let ask = |key: &str, all: &str| {
                self.c.try_mysql(&self.name, &format!("set time_zone = '+00:00'; select {}, {} from {q}", row(key), row(all)))
            };
            let text = known
                .and_then(|k| ask(k.1, k.2).ok())
                .unwrap_or_else(|| self.c.mysql_ask(&self.name, &format!("set time_zone = '+00:00'; select '', t.* from {q} t")));
            let mut rows: Vec<(String, String)> = text
                .lines()
                .filter(|l| !l.is_empty())
                .map(|l| l.split_once('\t').map(|(k, v)| (k.to_string(), v.to_string())).unwrap())
                .collect();
            rows.sort();
            all.insert(t.to_string(), rows);
        }
        all
    }
    fn counter(&self, t: &str) -> String {
        let sql =
            format!("select auto_increment from information_schema.tables where table_schema = '{}' and table_name = '{t}'", self.name);
        let first = if self.c.try_mysql(&self.name, "set session information_schema_stats_expiry = 0").is_ok() {
            "set session information_schema_stats_expiry = 0; "
        } else {
            ""
        };
        self.c.mysql_ask(&self.name, &format!("{first}{sql}"))
    }
    fn changes(&self) -> Changes {
        self.store.changes(&mut self.db(), &self.store.start().unwrap(), None, 1000).unwrap()
    }
    fn back(&self, what: &What) -> Result<(), String> {
        let seen = self.changes().seen;
        let seen = if *what == What::Everything { Some(seen.as_str()) } else { None };
        self.store.roll_back(&mut self.db(), &self.store.start().unwrap(), what, seen).map(|_| ())
    }
    fn take(&self) {
        self.store.take(&mut self.db(), Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    }
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self, most: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % most
    }
}

fn step(d: &mut Dice) -> String {
    let (n, m) = (d.roll(320), 1 + d.roll(300));
    match d.roll(24) {
        0 => format!("insert into `rows` values ({}, 'New {n}')", 100 + n),
        1 => format!("update `rows` set name = concat('Renamed ', id) where id % 7 = {}", n % 7),
        2 => format!("delete from trees where id = {m}"),
        3 => format!("insert into trees (row_id, note) values (1, {n})"),
        4 => format!("update trees set note = {} where id = {m}", ["null", "''", "'\\\\x41'", "'\\\\N'", "'a\\tb'", "'🍎'"][n as usize % 6]),
        5 => format!("update harvests set kilos = {} where tree = {m}", n % 10),
        6 => format!("delete from harvests where tree % 11 = {}", n % 11),
        7 => format!("insert into visits values ('visitor {}', {}, null)", n % 7, n % 5),
        8 => "delete from visits limit 3".into(),
        9 => format!("update `rows` set name = 'x' where id = 1; update `rows` set name = 'Row 1' where id = {0}; update `rows` set name = 'Row {0}' where id = 1", 2 + n % 15),
        10 => format!("update `Odd ``name` set f = {}, bits = {} where code = 'a'", ["0.1", "1e-7", "null", "123456.789"][n as usize % 4], n),
        11 => format!("update `Odd ``name` set `The value` = x'{:02x}00' where code = 'A'; insert into `Odd ``name` (code) values ('ä{n}')", n % 256),
        12 => "alter table visits add column mood varchar(10) default 'fine'".into(),
        13 => "alter table visits rename column seconds to took".into(),
        14 => "drop table visits".into(),
        15 => "drop table harvests".into(),
        16 => "alter table harvests drop key by_kilos".into(),
        17 => "drop view heavy".into(),
        18 => "drop trigger trees_log; create trigger trees_other before insert on trees for each row set new.note = 'other'".into(),
        19 => "create table wrong (id int auto_increment primary key, x int); insert into wrong (x) values (1); create view wrong_too as select * from wrong; create procedure wrong_as_well() select 1".into(),
        20 => "drop function twice; create function twice(n int) returns int deterministic return n * 3".into(),
        21 => "set foreign_key_checks = 0; drop table trees".into(),
        22 => "truncate log; truncate harvests".into(),
        _ => "alter table trees modify kind varchar(30) null; update trees set kind = null where id < 9".into(),
    }
}

/// What Rowcomb says must be what the server says.
fn compare(o: &Orchard, before: &Truth, what: &str) {
    numbers(before, &o.truth(), &o.changes(), what);
}
fn numbers(before: &Truth, now: &Truth, changes: &Changes, what: &str) {
    for (table, key, _) in TABLES {
        let empty = vec![];
        let said = changes.tables.iter().find(|t| t.table == table);
        if said.is_some_and(|s| !s.structure.is_empty() || s.dropped) {
            continue;
        }
        let (a, b) = (before.get(table).unwrap_or(&empty), now.get(table).unwrap_or(&empty));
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
        assert_eq!(said.map_or((0, 0, 0), |s| (s.new, s.changed, s.gone)), want, "{table} after {what}");
    }
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_whatever_happened_to_mysql_comes_back() {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    std::thread::scope(|s| {
        for image in SERVERS {
            s.spawn(move || {
                let c = Container::mysql(image, "first", &[]);
                std::thread::scope(|s| {
                    for n in 0..4u64 {
                        let c = &c;
                        s.spawn(move || {
                            let mut d = Dice(given * 1000 + n);
                            let o = Orchard::new(c, &format!("orchard_{n}"));
                            for round in 0..4 {
                                let (before, structure, counter) = (o.truth(), o.structure(), o.counter("trees"));
                                o.take();
                                let none = o.changes();
                                assert!(none.tables.is_empty() && none.others.is_empty() && none.careful.is_none(), "{image}: {none:?}");
                                let steps: Vec<String> = (0..1 + d.roll(5)).map(|_| step(&mut d)).collect();
                                let what = format!("{image}, run {n}, round {round}: {}", steps.join(" / "));
                                // What an agent does may fail, for example because a tree is already gone.
                                steps.iter().for_each(|s| drop(c.try_mysql(&o.name, s)));
                                compare(&o, &before, &what);
                                let changed = o.structure() != structure;
                                let shown = o.changes();
                                let shown = !shown.others.is_empty() || shown.tables.iter().any(|t| t.is_any());
                                assert!(shown || !changed && o.truth() == before, "nothing is shown after {what}");
                                assert!(!changed || o.changes().careful.is_some_and(|c| c.contains("final at once")), "{what}");
                                o.back(&What::Everything).unwrap_or_else(|e| panic!("{what}: {e}"));
                                assert_eq!(o.truth(), before, "after {what}");
                                assert_eq!(o.structure(), structure, "after {what}");
                                assert_eq!(o.counter("trees"), counter, "after {what}");
                            }
                        });
                    }
                });
            });
        }
    });
}

/// Two databases that began alike and went different ways. In one of them, somebody else has made the views and programs.
#[test]
#[ignore = "needs Docker"]
fn with_docker_what_differs_between_two_databases_of_mysql_is_found_and_made_alike() {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    let other = ORCHARD
        .replace("create view ", "create definer = 'gard ener'@'%' view ")
        .replace("create trigger ", "create definer = 'gard ener'@'%' trigger ");
    // Who has made something is the only thing that may stay different.
    let plain = |o: &Orchard| {
        let text = o.structure().replace(&o.name, "orchard");
        ["`root`@`%`", "`root`@`localhost`", "`gard ener`@`%`"].iter().fold(text, |t, d| t.replace(d, "somebody"))
    };
    let makers = |o: &Orchard| {
        o.c.mysql_ask("mysql", &format!("select 'view', table_name, definer from information_schema.views where table_schema = '{0}' union all select 'trigger', trigger_name, definer from information_schema.triggers where trigger_schema = '{0}' order by 1, 2", o.name))
    };
    std::thread::scope(|s| {
        for image in SERVERS {
            let (other, plain, makers) = (&other, &plain, &makers);
            s.spawn(move || {
                let c = Container::mysql(image, "first", &[]);
                c.mysql_ask("mysql", "create user 'gard ener'@'%'; grant all on *.* to 'gard ener'@'%'");
                std::thread::scope(|s| {
                    for n in 0..3u64 {
                        let c = &c;
                        s.spawn(move || {
                            let mut d = Dice(given * 1000 + 500 + n);
                            let (a, b) = (Orchard::new(c, &format!("one_{n}")), Orchard::made(c, &format!("other_{n}"), other));
                            for round in 0..3 {
                                let (one, two): (Vec<String>, Vec<String>) =
                                    ((0..d.roll(4)).map(|_| step(&mut d)).collect(), (0..d.roll(4)).map(|_| step(&mut d)).collect());
                                one.iter().for_each(|s| drop(c.try_mysql(&a.name, s)));
                                two.iter().for_each(|s| drop(c.try_mysql(&b.name, s)));
                                let what = format!("{image}, run {n}, round {round}: {} // {}", one.join(" / "), two.join(" / "));
                                let (there, here, made) = ((a.truth(), plain(&a)), (b.truth(), plain(&b)), makers(&b));
                                let p = a
                                    .store
                                    .take(&mut a.db(), Kind::Compare, "Test", Copy::Usual, &mut |_, _, _| {})
                                    .unwrap()
                                    .against("A", "B");
                                let found = a.store.changes(&mut b.db(), &p, None, 1000).unwrap();
                                numbers(&there.0, &here.0, &found, &what);
                                assert_eq!(found.tables.is_empty() && found.others.is_empty(), there == here, "{what}: {found:?}");
                                let done = a
                                    .store
                                    .make_like(&b.store, &mut b.db(), &p, &What::Everything, Some(&found.seen))
                                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                                assert_eq!((b.truth(), plain(&b)), there, "after {what}");
                                // What was there in both of them still belongs to whom it belonged here.
                                let (was, is, theirs) = (made.clone(), makers(&b), makers(&a));
                                let called = |l: &str| l.rsplit_once('\t').map(|(n, _)| n.to_string());
                                for l in was.lines().filter(|l| theirs.lines().any(|t| called(t) == called(l))) {
                                    assert!(is.lines().any(|i| i == l), "{l} isn't in {is}, after {what}");
                                }
                                b.store
                                    .roll_back(&mut b.db(), &done.before, &What::Everything, None)
                                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                                assert_eq!((b.truth(), plain(&b), makers(&b)), (here.0, here.1, made), "back after {what}");
                                assert_eq!((a.truth(), plain(&a)), there, "the other one after {what}");
                            }
                        });
                    }
                });
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_what_mysql_does_in_one_step() {
    std::thread::scope(|s| {
        for image in SERVERS {
            s.spawn(move || {
                let c = Container::mysql(image, "first", &[]);
                let o = Orchard::new(&c, "orchard");
                let before = o.truth();
                o.take();
                // Rows alone, in tables without triggers, are one step. If it fails, nothing happened.
                c.mysql_ask("orchard", "update harvests set kilos = 1 where tree < 5; delete from visits");
                assert!(o.changes().careful.is_none());
                let changed = o.truth();
                std::thread::scope(|s| {
                    // Somebody else holds a row for longer than we wait.
                    s.spawn(|| {
                        c.try_mysql("orchard", "start transaction; update harvests set kilos = 2 where tree = 200; select sleep(14)")
                    });
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let why = o.back(&What::Everything).unwrap_err();
                    assert!(why.contains("Another program is working on harvests") && !why.contains("half done"), "{image}: {why}");
                });
                assert_eq!(o.truth(), changed, "{image}");
                let key = |a: &str, b: &str| vec![Some(a.to_string()), Some(b.to_string())];
                o.back(&What::Rows("harvests".into(), vec![key("2", "2026-01-01")])).unwrap();
                let left = "select group_concat(distinct tree) from harvests where kilos = 1 and tree < 5 and day = '2026-01-01'";
                assert_eq!(c.mysql_ask("orchard", left), "1,3,4", "{image}");
                o.back(&What::Table("visits".into())).unwrap();
                assert_eq!(o.truth()["visits"], before["visits"]);
                o.back(&What::Everything).unwrap();
                assert_eq!(o.truth(), before, "{image}");

                // With a trigger, there are several steps, and the person is told before.
                c.mysql_ask("orchard", "update trees set note = 'x' where id = 3");
                assert!(o.changes().careful.unwrap().contains("trigger"));
                o.back(&What::Everything).unwrap();
                assert_eq!(o.truth(), before, "{image}");
                assert!(o.structure().contains("trees_log"));
            });
        }
    });
}

/// An app writes without a pause into a table that is to go. Every row that it was told is written has to be there afterwards, or in the
/// checkpoint that was taken before.
#[test]
#[ignore = "needs Docker"]
fn with_docker_no_row_of_a_busy_app_is_lost() {
    std::thread::scope(|s| {
        for image in SERVERS {
            s.spawn(move || {
                let c = Container::mysql(image, "first", &[]);
                let o = Orchard::new(&c, "orchard");
                let before = o.truth();
                o.take();
                c.mysql_ask("orchard", "create table pickers (id int auto_increment primary key, name text)");
                c.mysql_ask("mysql", "create database app; create table app.said (id int primary key); create table app.enough (id int)");
                c.mysql_ask(
                    "app",
                    "delimiter //\ncreate procedure go_on() begin declare exit handler for sqlexception begin end; while not exists (select 1 from app.enough) do insert into orchard.pickers (name) values ('x'); insert into app.said values (last_insert_id()); end while; end//",
                );
                let count = |t: &str| c.mysql_ask("app", &format!("select count(*) from {t}")).parse::<u64>().unwrap();
                std::thread::scope(|s| {
                    s.spawn(|| c.mysql_ask("app", "call go_on()"));
                    rowcomb_testing::wait_for("the app", || count("app.said") > 20);
                    let start = o.store.start().unwrap();
                    for _ in 0..3 {
                        let done = o.store.roll_back(&mut o.db(), &start, &What::Everything, None).map(|_| ());
                        let why = done.err().unwrap_or_else(|| "it was dropped".into());
                        if !why.contains("Somebody changed something") || why.contains("half done") {
                            c.mysql_ask("app", "insert into enough values (1)");
                            panic!("{image}: {why}");
                        }
                    }
                    c.mysql_ask("app", "insert into enough values (1)");
                });
                assert_eq!(count("app.said"), count("orchard.pickers"), "{image}");
                o.back(&What::Everything).unwrap();
                assert_eq!(o.truth(), before, "{image}");
            });
        }
    });
}
