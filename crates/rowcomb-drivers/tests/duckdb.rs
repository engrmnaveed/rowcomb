//! Looking into DuckDB and changing it: questions can only read, nothing is left behind, and a change is all or nothing.
use rowcomb_drivers::{Do, Driver as _, Edit, Run, Table, Window, duck::Duck};
use rowcomb_testing::{duck, duckdb};
use std::{collections::BTreeSet, fs, path::Path, time::Duration};

const ORCHARD: &str = "
    create table rows (id integer primary key, name varchar not null unique);
    create table trees (id integer primary key, row_id integer not null references rows (id), kind varchar default 'Apple', height double, photo blob, how enum ('ok', 'bad'));
    create table harvests (tree integer, day varchar, kilos double, twice double generated always as (kilos * 2), primary key (tree, day));
    create table notes (about varchar, said integer);
    create view heavy as select * from harvests where kilos > 5;
    insert into rows select i, 'Row ' || i from range(1, 501) t(i);
    insert into trees select id, id, 'Pear', id / 3, '\\x00\\xFF'::blob, 'ok' from rows;
    insert into harvests (tree, day, kilos) select id % 7, '2026-01-' || printf('%03d', id), id / 10 from rows;
    insert into notes values ('a', 1), ('a', 1), (null, null), ('b', 2), ('c', 3), ('d', 4), ('e', 5);
    create sequence numbers;
    create macro twice(x) as x * 2;";

struct Orchard(tempfile::TempDir);
impl Orchard {
    fn new() -> Orchard {
        let o = Orchard(tempfile::tempdir().unwrap());
        duck(&o.file(), ORCHARD).unwrap();
        o
    }
    fn file(&self) -> std::path::PathBuf {
        self.0.path().join("orchard.duckdb")
    }
    fn db(&self) -> Duck {
        Duck::connect(&duckdb(), &self.file(), false).unwrap()
    }
    /// Asked with DuckDB's own program, as anybody would.
    fn is(&self, sql: &str) -> String {
        duck(&self.file(), sql).unwrap()
    }
}
fn everything_in(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let one = |e: fs::DirEntry| (e.file_name().to_string_lossy().into_owned(), fs::read(e.path()).unwrap());
    let mut all: Vec<_> = fs::read_dir(dir).unwrap().flatten().map(one).collect();
    all.sort();
    all
}
fn of<'a>(all: &'a [Table], n: &str) -> &'a Table {
    all.iter().find(|t| t.name == n).unwrap()
}

#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_it_tells_what_there_is() {
    let o = Orchard::new();
    let before = everything_in(o.0.path());
    let mut db = o.db();
    let all = db.tables().unwrap();
    let names: Vec<_> = all.iter().map(|t| (t.name.as_str(), t.kind.as_str())).collect();
    assert_eq!(names, [("harvests", "table"), ("heavy", "view"), ("notes", "table"), ("rows", "table"), ("trees", "table")]);
    let (harvests, trees, rows) = (of(&all, "harvests"), of(&all, "trees"), of(&all, "rows"));
    assert_eq!((harvests.key.join(" "), trees.key.join(" ")), ("tree day".into(), "id".into()));
    assert_eq!((trees.links[0].to.as_str(), trees.links[0].to_columns.join(" ")), ("rows", "id".into()));
    assert!(harvests.columns[3].generated && !harvests.columns[2].generated && rows.rows == Some(500) && rows.bytes > 0);
    assert!(db.server().unwrap().starts_with("DuckDB 2."));

    // Windows from every side meet without a gap.
    let by_height = Some(("height".to_string(), true));
    for (table, sort) in [("rows", None), ("harvests", None), ("notes", None), ("heavy", None), ("trees", by_height)] {
        let t = of(&all, table);
        let (mut seen, mut after): (Vec<Vec<Option<String>>>, Vec<String>) = (vec![], vec![]);
        loop {
            let r = db.rows(t, &Window { after: after.clone(), limit: 90, sort: sort.clone(), ..Window::default() }).unwrap();
            seen.extend(r.rows);
            let last = seen.last().unwrap();
            let at = |k: &String| last[t.columns.iter().position(|c| c.name == *k).unwrap()].clone().unwrap();
            after = match () {
                _ if sort.is_some() => vec![seen.len().to_string()],
                _ if t.key.is_empty() => vec![last.last().unwrap().clone().unwrap()],
                _ => t.key.iter().map(at).collect(),
            };
            if !r.more {
                break;
            }
        }
        db.let_go();
        assert_eq!(seen.len().to_string(), o.is(&format!("select count(*) from {table};")), "{table}");
        assert_eq!(seen.iter().collect::<BTreeSet<_>>().len(), seen.len(), "{table}");
    }
    let back = db.rows(rows, &Window { back: true, limit: 2, ..Window::default() }).unwrap();
    assert_eq!((back.rows[0][0].as_deref(), back.rows[1][0].as_deref(), back.more), (Some("499"), Some("500"), true));
    let found = db.rows(rows, &Window { find: Some("ROW 49".into()), limit: 50, ..Window::default() }).unwrap();
    assert_eq!(found.rows.len(), 11);
    let filter = |f: &str| Window { filter: Some(f.into()), limit: 50, ..Window::default() };
    assert_eq!(db.rows(rows, &filter("id > 495 -- the last ones")).unwrap().rows.len(), 5);
    assert_eq!(db.matching(rows, &filter("id > 495 or twice(id) = 2")).unwrap(), 6);
    let mut n = 0;
    db.stream(trees, &filter("how = 'ok'"), &mut |r| {
        n += r.rows.len();
        Ok(())
    })
    .unwrap();
    assert_eq!(n, 500);
    db.let_go();
    assert!(everything_in(o.0.path()) == before, "looking leaves nothing behind");
    // Others can write now, and that is noticed.
    let pulse = db.pulse().unwrap();
    o.is("insert into rows values (1000, 'New');");
    assert_ne!(db.pulse().unwrap(), pulse);
    assert_eq!(db.ask("select count(*) from rows", 1).unwrap().rows[0][0].as_deref(), Some("501"));
}

#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_questions_can_only_read() {
    let o = Orchard::new();
    let dir = o.0.path();
    duck(&dir.join("other.duckdb"), "create table secrets (x int);").unwrap();
    fs::write(dir.join("secret.csv"), "a\nhidden\n").unwrap();
    let at = |n: &str| dir.join(n).display().to_string();
    let before = everything_in(dir);
    let mut db = o.db();
    let answers = db.ask("select kind, count(*) as n, [1, 2] as l, null as e, 'it''s' as kind from trees group by 1;", 10).unwrap();
    assert_eq!(answers.columns, ["kind", "n", "l", "e", "kind_1"]);
    let text = |t: &str| Some(t.to_string());
    assert_eq!(answers.rows, [vec![text("Pear"), text("500"), text("[1, 2]"), None, text("it's")]]);
    let first = db.ask("select id from trees order by height desc", 2).unwrap();
    assert_eq!((first.rows, first.more), (vec![vec![text("500")], vec![text("499")]], true));
    assert_eq!(db.ask("pragma table_info('rows')", 10).unwrap().rows.len(), 2);
    assert_eq!(db.ask("describe rows", 10).unwrap().rows.len(), 2);
    assert!(db.ask("explain select 1", 10).unwrap().rows.len() > 1);
    assert!(db.ask("with a as (values (1), (2)) select sum(col0) from a -- all", 10).unwrap().rows[0][0] == text("3"));

    for q in [
        "delete from trees".to_string(),
        "insert into notes values ('x', 1) returning about".into(),
        "update rows set name = 'x'".into(),
        "drop table notes".into(),
        "create table x (a int)".into(),
        "select nextval('numbers')".into(),
        "select 1; delete from notes".into(),
        "select 1; select 2".into(),
        format!("attach '{}'", at("other.duckdb")),
        format!("select * from read_csv('{}')", at("secret.csv")),
        format!("select * from '{}'", at("secret.csv")),
        format!("select * from read_text('{}')", at("secret.csv")),
        format!("copy trees to '{}'", at("out.csv")),
        format!("export database '{}'", at("out")),
        "install httpfs".into(),
        "load httpfs".into(),
        "set enable_external_access = true".into(),
        "set lock_configuration = false".into(),
        "select getenv('HOME')".into(),
        ".tables".into(),
        ".shell ls".into(),
        "pragma table_info('rows');\n.shell ls".into(),
        "select 1 /*".into(),
        "select 'a".into(),
        "select 1) q(c0) limit 5 --".into(),
        "checkpoint; delete from notes".into(),
        "begin; delete from notes; commit".into(),
        "prepare p as delete from notes; execute p".into(),
        String::new(),
        // The folder where DuckDB puts what doesn't fit into the memory, which it lets everybody use.
        format!("export database '{}'", at("orchard.duckdb.tmp")),
        format!("copy (select 1) to '{}'", at("orchard.duckdb.tmp/run.py")),
        format!("explain analyze copy (select 1) to '{}'", at("orchard.duckdb.tmp/run.py")),
        "set temp_directory = '/tmp'".into(),
        "reset temp_directory".into(),
        "set memory_limit = '90%'".into(),
        "explain analyze delete from notes".into(),
        "with a as (delete from notes returning 1) select * from a".into(),
        "merge into notes using rows on false when not matched then insert values ('x', 1)".into(),
        "select 1\0; delete from notes".into(),
    ] {
        assert!(db.ask(&q, 5).is_err(), "{q}: {:?}", db.ask(&q, 5));
        assert!(everything_in(dir) == before, "{q}");
    }
    let all = db.tables().unwrap();
    for f in [
        "true); delete from notes; --",
        "id in (delete from notes returning 1)",
        "true /*",
        "nextval('numbers') > 0",
        "1 = 1) or (nextval('numbers') = 1",
    ] {
        let w = Window { filter: Some(f.into()), limit: 5, ..Window::default() };
        assert!(db.rows(of(&all, "rows"), &w).is_err(), "{f}");
        assert!(everything_in(dir) == before, "{f}");
    }
    db.patience = Duration::from_millis(300);
    let long = "select count(*) from range(100000000) a, range(100000) b where a.range * b.range % 7 = 3";
    assert_eq!(db.ask(long, 1).unwrap_err(), "It took too long and was stopped");
    assert_eq!(db.ask("select 1", 1).unwrap().rows.len(), 1, "the next question is answered");

    assert!(Duck::connect(&duckdb(), &dir.join("none.duckdb"), false).is_err());
    let why = Duck::connect(&duckdb(), &dir.join("secret.csv"), false).err().unwrap();
    assert!(why.contains("no DuckDB database"), "{why}");
    assert!(Duck::connect(&duckdb(), &dir.join("gone.duckdb"), true).unwrap().tables().unwrap().is_empty());
    assert!(!dir.join("gone.duckdb").exists());
}

#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_changes_are_all_or_nothing() {
    let o = Orchard::new();
    let mut db = o.db();
    let all = db.tables().unwrap();
    let (rows, trees, harvests) = (of(&all, "rows"), of(&all, "trees"), of(&all, "harvests"));
    let some = |t: &str| Some(t.to_string());
    let edit = |what, key: &[&str], was: &[(&str, Option<String>)], now: &[(&str, Option<String>)]| {
        let own = |all: &[(&str, Option<String>)]| all.iter().map(|(c, v)| (c.to_string(), v.clone())).collect();
        Edit { what, key: key.iter().map(|k| k.to_string()).collect(), was: own(was), now: own(now) }
    };
    let change = [
        edit(Do::Set, &["3"], &[("kind", some("Pear"))], &[("kind", some("it's Plum")), ("how", some("bad")), ("photo", None)]),
        edit(Do::Add, &[], &[], &[("id", some("900")), ("row_id", some("1"))]),
        edit(Do::Remove, &["4"], &[], &[]),
    ];
    db.change(trees, &change).unwrap();
    assert_eq!(o.is("select kind, how, photo from trees where id = 3;"), "it's Plum|bad|NULL");
    assert_eq!(o.is("select count(*), max(id) from trees;"), "500|900");
    // The second one doesn't fit any more, so the first isn't written either.
    let stale = [
        edit(Do::Set, &["5"], &[], &[("kind", some("Fig"))]),
        edit(Do::Set, &["6"], &[("kind", some("Cherry"))], &[("kind", some("Fig"))]),
    ];
    assert!(db.change(trees, &stale).unwrap_err().contains("Somebody has changed this row"));
    let wrong = [edit(Do::Set, &["5"], &[], &[("kind", some("Fig"))]), edit(Do::Set, &["6"], &[], &[("row_id", some("77777"))])];
    assert!(db.change(trees, &wrong).unwrap_err().contains("foreign key"));
    assert_eq!(o.is("select count(*) from trees where kind = 'Fig';"), "0");

    // Many rows, with a value that is worked out, and one that doesn't fit.
    let bring = |db: &mut Duck, t: &Table, columns: &[&str], rows: Vec<Vec<Option<String>>>| {
        let mut rows = rows.into_iter();
        db.bring(t, &columns.iter().map(|c| c.to_string()).collect::<Vec<_>>(), &mut || Ok(rows.next()))
    };
    let many = (0..12_000).map(|i| vec![some("9"), some(&format!("d{i}")), some("1.5")]).collect();
    assert_eq!(bring(&mut db, harvests, &["tree", "day", "kilos"], many).unwrap(), 12_000);
    assert_eq!(o.is("select count(*), sum(twice) from harvests where tree = 9;"), "12000|36000.0");
    let bad = (0..7_000).map(|i| vec![some(&(2_000 + i).to_string()), if i == 6_100 { None } else { some(&format!("r{i}")) }]).collect();
    let why = bring(&mut db, rows, &["id", "name"], bad).unwrap_err();
    assert!(why.starts_with("Row 6101 doesn't fit"), "{why}");
    assert_eq!(o.is("select count(*) from rows;"), "500");

    // One statement: how many rows it is about shows first, and only that many are written.
    let sql = "update trees set kind = 'Quince' where id <= 10";
    assert_eq!(db.run_one(sql, Run::Try).unwrap(), Some(9));
    assert_eq!(o.is("select count(*) from trees where kind = 'Quince';"), "0");
    assert!(db.run_one(sql, Run::Write(Some(5))).unwrap_err().contains("9 rows now"));
    assert_eq!(db.run_one(sql, Run::Write(Some(9))).unwrap(), Some(9));
    assert_eq!(o.is("select count(*) from trees where kind = 'Quince';"), "9");
    assert_eq!(db.run_one("alter table notes add column more integer", Run::Write(None)).unwrap(), None);
    let notes = o.is("select count(*) from notes;");
    assert_ne!(notes, "0");
    for sql in [
        "delete from trees; commit",
        "delete from trees;\n.shell ls",
        "delete from trees /*",
        "copy trees to '/tmp/rowcomb-test.csv'",
        ".tables",
        // What looks like one statement, unless it is read exactly as DuckDB does.
        r"delete from notes where about not like'\'; commit; --'",
        r"delete from notes where about like 'x' escape'\'; commit; --'",
        "delete from notes as t$x$; commit; --$x$",
        "delete from notes -- all\r; commit",
        "update notes set about = 'a\0' \n'; commit; --'",
        // One statement that ends the trial by itself.
        "commit",
        "rollback",
    ] {
        for how in [Run::Try, Run::Write(None)] {
            assert!(db.run_one(sql, how).is_err(), "{sql}");
        }
    }
    let mine = format!("copy (select 1) to '{}.tmp/run.py'", o.file().display());
    assert!(db.run_one(&mine, Run::Try).is_err() && !o.file().with_extension("duckdb.tmp").exists());
    assert_eq!(o.is("select count(*) from notes;"), notes);
    assert_eq!(o.is("select count(*) from trees;"), "500");

    // The system keeps a trial from writing, also where it would have to before the end. Then nobody can say how many rows it is about.
    let many = "insert into notes select 'x', 1, 2 from range(3000000)";
    let before = everything_in(o.0.path());
    assert_eq!(db.run_one(many, Run::Try).unwrap(), if cfg!(unix) { None } else { Some(3_000_000) });
    // Windows has no such limit. There, DuckDB makes the file larger before the end, but no row is in it.
    assert!(cfg!(windows) || everything_in(o.0.path()) == before, "a trial leaves nothing behind");
    assert_eq!(o.is("select count(*) from notes;"), notes);
    assert_eq!(db.run_one("update trees set kind = 'x' returning *", Run::Try).unwrap(), Some(500));
    assert_eq!(db.run_one("insert into notes values ('a',\n.5, 1)", Run::Try).unwrap(), Some(1));
    assert_eq!(db.run_one("select 'returning' from trees", Run::Try).unwrap(), None);
    assert_eq!(db.ask("show notes", 5).unwrap().rows.len(), 3);

    // A column can be called as anything that Rowcomb needs a name for.
    db.let_go();
    duck(&o.file(), "create table odd (r integer primary key, place integer, rowid integer, t integer, g integer); insert into odd select i, 200 - i, i, i, i from range(1, 121) x(i);")
        .unwrap();
    let all = db.tables().unwrap();
    let odd = of(&all, "odd");
    let (mut seen, mut after) = (vec![], vec![]);
    loop {
        let r = db.rows(odd, &Window { after, limit: 7, ..Window::default() }).unwrap();
        seen.extend(r.rows.iter().map(|r| r[0].clone().unwrap()));
        after = vec![seen.last().unwrap().clone()];
        if !r.more {
            break;
        }
    }
    assert_eq!(seen, (1..121).map(|i| i.to_string()).collect::<Vec<_>>());
    for (column, first) in [("r", "120"), ("place", "1"), ("rowid", "120"), ("t", "120"), ("g", "120")] {
        let w = Window { sort: Some((column.into(), true)), limit: 1, ..Window::default() };
        assert_eq!(db.rows(odd, &w).unwrap().rows[0][0].as_deref(), Some(first), "{column}");
    }

    // Every character arrives, also those at which its program would stop reading.
    for odd in ["a\r\nb\rc\nd", "a\0b\0", "\0", "\r\n", "\\\r\n'", "e'\\", ".quit\n.quit", "\u{1a}\u{4}x", ";\n.print x"] {
        db.change(trees, &[edit(Do::Set, &["7"], &[], &[("kind", some(odd))])]).unwrap();
        assert_eq!(
            o.is("select hex(kind) from trees where id = 7;"),
            odd.bytes().map(|b| format!("{b:02X}")).collect::<String>(),
            "{odd:?}"
        );
        db.change(trees, &[edit(Do::Set, &["7"], &[("kind", some(odd))], &[("kind", some("Pear"))])]).unwrap();
    }
    assert!(!o.file().with_extension("duckdb.wal").exists());
}

/// A page looks at a file while somebody rolls back, and an application writes to it now and then. Nobody hears of the other.
#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_several_at_once_wait_for_each_other() {
    let o = Orchard::new();
    std::thread::scope(|s| {
        for n in 0..3 {
            let (one, two) = (&o, &o);
            s.spawn(move || {
                for _ in 0..12 {
                    let mut db = one.db();
                    assert_eq!(db.ask("select count(*) from rows", 1).unwrap().rows[0][0].as_deref(), Some("500"));
                    drop(db);
                    std::thread::sleep(Duration::from_millis(30));
                }
            });
            s.spawn(move || {
                for i in 0..4 {
                    let sql = format!("insert into notes values ('{n}', {i})");
                    assert_eq!(two.db().run_one(&sql, Run::Write(Some(1))).unwrap(), Some(1));
                    std::thread::sleep(Duration::from_millis(60));
                }
            });
        }
    });
    assert_eq!(o.is("select count(*) from notes where about in ('0', '1', '2');"), "12");
}

#[test]
#[ignore = "needs DuckDB"]
fn with_duckdb_a_plan_has_steps() {
    let o = Orchard::new();
    let mut db = o.db();
    let sql = "select t.kind, count(*) from harvests h join trees t on t.id = h.tree group by 1";
    let plan = db.plan(sql, false).unwrap();
    let told = plan.told();
    assert!(!plan.measured && told.contains("Seq scan harvests") && told.contains("Hash join") && told.contains("Conditions: "), "{told}");
    assert!(db.plan("select sum(kilos) from harvests", false).unwrap().told().contains("reads all of it"));
    let run = db.plan(sql, true).unwrap();
    assert!(run.measured && run.time.is_some() && !run.told().contains("ollector") && run.told().contains(" ms"), "{}", run.told());
    assert!(db.plan("delete from trees", true).is_err());
    db.let_go();
    assert_eq!(o.is("select count(*) from trees;"), "500");
}
