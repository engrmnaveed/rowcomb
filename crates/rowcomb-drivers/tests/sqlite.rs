//! Looking into SQLite: it can only read, and it leaves nothing behind.
use rowcomb_drivers::{Driver as _, Window, sqlite::Sqlite};
use rusqlite::Connection;
use std::{collections::BTreeSet, fs, path::Path};

const ORCHARD: &str = "
    create table rows (id integer primary key, name text not null unique);
    create table trees (id integer primary key autoincrement, row_id int not null references rows, kind varchar(20) default 'Apple', height real, photo blob);
    create table harvests (tree int not null, day text not null, kilos numeric, double as (kilos * 2) stored, primary key (tree, day)) without rowid;
    create table notes (about any, said);
    create table loose (code text primary key, n int);
    create view heavy as select * from harvests where kilos > 5;
    create virtual table words using fts5(said);
    insert into rows with recursive n(i) as (select 1 union all select i + 1 from n where i < 500) select i, 'Row ' || i from n;
    insert into trees (row_id, kind, height, photo) select id, 'Pear', id / 3.0, x'00ff' from rows;
    insert into harvests (tree, day, kilos) select id % 7, '2026-01-' || printf('%03d', id), id / 10.0 from rows;
    insert into notes values (5, '5'), ('5', 5), (5.0, null), (x'35', 'x'), ('x', '');
    insert into loose values ('a', 1), (null, 2), (null, 3);
    insert into words values ('ladder'), ('basket');
    pragma user_version = 7;";

fn orchard(dir: &Path, write_ahead: bool) -> std::path::PathBuf {
    let file = dir.join("orchard.db");
    let c = Connection::open(&file).unwrap();
    if write_ahead {
        c.pragma_update(None, "journal_mode", "wal").unwrap();
    }
    c.execute_batch(ORCHARD).unwrap();
    file
}
fn everything_in(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut all: Vec<_> =
        fs::read_dir(dir).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), fs::read(e.path()).unwrap())).collect();
    all.sort();
    all
}

#[test]
fn it_tells_what_there_is() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Sqlite::connect(&orchard(dir.path(), false), false).unwrap();
    let all = db.tables().unwrap();
    let of = |n: &str| all.iter().find(|t| t.name == n).unwrap();
    let names: Vec<_> = all.iter().map(|t| (t.name.as_str(), t.kind.as_str())).collect();
    assert_eq!(
        names,
        [
            ("harvests", "table"),
            ("heavy", "view"),
            ("loose", "table"),
            ("notes", "table"),
            ("rows", "table"),
            ("trees", "table"),
            ("words", "virtual table")
        ]
    );
    assert_eq!(
        (of("harvests").key.as_slice(), of("trees").key.as_slice()),
        (["tree".to_string(), "day".into()].as_slice(), ["id".to_string()].as_slice())
    );
    assert!(of("loose").key.is_empty(), "two empty keys name no row");
    assert_eq!((of("trees").links[0].to.as_str(), of("trees").links[0].to_columns.as_slice()), ("rows", ["id".to_string()].as_slice()));
    let double = of("harvests").columns.iter().find(|c| c.name == "double").unwrap();
    assert!(double.generated && of("rows").rows == Some(500) && of("rows").bytes > 0);

    // An agent has dropped a table that a view needs.
    Connection::open(dir.path().join("orchard.db"))
        .unwrap()
        .execute_batch("create table short (a); create view broken as select * from short; drop table short")
        .unwrap();
    assert!(db.tables().unwrap().iter().any(|t| t.name == "broken" && t.columns.is_empty()));

    // Windows from every side meet without a gap.
    for (table, sort) in
        [("rows", None), ("harvests", None), ("notes", None), ("loose", None), ("trees", Some(("height".to_string(), true)))]
    {
        let t = of(table);
        let (mut seen, mut after): (Vec<Vec<Option<String>>>, Vec<String>) = (vec![], vec![]);
        loop {
            let r = db.rows(t, &Window { after: after.clone(), limit: 3, sort: sort.clone(), ..Window::default() }).unwrap();
            seen.extend(r.rows);
            let last = seen.last().unwrap();
            after = match () {
                _ if sort.is_some() => vec![seen.len().to_string()],
                _ if t.key.is_empty() => vec![last.last().unwrap().clone().unwrap()],
                _ => t.key.iter().map(|k| last[t.columns.iter().position(|c| c.name == *k).unwrap()].clone().unwrap()).collect(),
            };
            if !r.more {
                break;
            }
        }
        assert_eq!(seen.len() as i64, t.rows.unwrap(), "{table}");
        assert_eq!(seen.iter().collect::<BTreeSet<_>>().len(), seen.len(), "{table}");
    }
    let back = db.rows(of("rows"), &Window { back: true, limit: 2, ..Window::default() }).unwrap();
    assert_eq!((back.rows[0][0].as_deref(), back.rows[1][0].as_deref(), back.more), (Some("499"), Some("500"), true));
    let found = db.rows(of("rows"), &Window { find: Some("ROW 49".into()), limit: 50, ..Window::default() }).unwrap();
    assert_eq!(found.rows.len(), 11);
}

#[test]
fn looking_leaves_nothing_behind() {
    for write_ahead in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let file = orchard(dir.path(), write_ahead);
        let before = everything_in(dir.path());
        assert_eq!(before.len(), 1);
        let mut db = Sqlite::connect(&file, false).unwrap();
        let t = db.tables().unwrap().remove(0);
        db.rows(&t, &Window { limit: 5, ..Window::default() }).unwrap();
        db.ask("select * from trees", 5).unwrap();
        db.let_go();
        assert!(everything_in(dir.path()) == before, "in write-ahead mode: {write_ahead}");
        // Others can write while it is open, and that is noticed.
        let pulse = db.pulse().unwrap();
        db.ask("select 1", 1).unwrap();
        assert_eq!(db.pulse().unwrap(), pulse);
        Connection::open(&file).unwrap().execute_batch("insert into rows values (1000, 'New')").unwrap();
        assert_ne!(db.pulse().unwrap(), pulse);
        assert_eq!(db.ask("select count(*) from rows", 1).unwrap().rows[0][0].as_deref(), Some("501"));
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(Sqlite::connect(&dir.path().join("none.db"), false).is_err());
    fs::write(dir.path().join("text.db"), "no database, but long enough to be read as one, if somebody isn't careful with it. ".repeat(20))
        .unwrap();
    assert!(Sqlite::connect(&dir.path().join("text.db"), false).err().unwrap().contains("no SQLite database"));
    // A file that was deleted counts as empty, and looking doesn't make it again.
    assert!(Sqlite::connect(&dir.path().join("gone.db"), true).unwrap().tables().unwrap().is_empty());
    assert_eq!(everything_in(dir.path()).len(), 1);
}

#[test]
fn questions_can_only_read() {
    for write_ahead in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let file = orchard(dir.path(), write_ahead);
        let other = dir.path().join("other.db");
        Connection::open(&other).unwrap().execute_batch("create table secrets (x); insert into secrets values ('hidden')").unwrap();
        let (other, copy) = (other.display().to_string(), dir.path().join("copy.db").display().to_string());
        let before = everything_in(dir.path());
        let mut db = Sqlite::connect(&file, false).unwrap();
        let attacks = [
            "insert into rows values (1000, 'x')",
            "with x as (select 1) insert into rows select 1000, 'x' from x",
            "update rows set name = 'x'",
            "update rows set name = 'x' returning *",
            "delete from rows returning id",
            "replace into rows values (1, 'x')",
            "drop table rows",
            "alter table rows rename to x",
            "create table x (a)",
            "create temp table x (a)",
            "create view x as select 1",
            "create trigger x after insert on rows begin delete from trees; end",
            "create virtual table x using fts5(a)",
            "insert into words(words) values ('rebuild')",
            "vacuum",
            "reindex",
            "analyze",
            "begin",
            "begin immediate",
            "commit",
            "rollback",
            "savepoint x",
            "pragma user_version = 8",
            "pragma user_version(8)",
            "pragma journal_mode = off",
            "pragma journal_mode = wal",
            "pragma query_only = 0",
            "pragma writable_schema = 1",
            "pragma temp_store_directory = '/tmp'",
            "pragma wal_checkpoint(truncate)",
            "pragma optimize",
            "pragma incremental_vacuum",
            "pragma foreign_keys = 0",
            "pragma trusted_schema = 1",
            "select load_extension('x')",
            "select fts3_tokenizer('simple')",
            &format!("attach '{other}' as o"),
            &format!("vacuum into '{copy}'"),
            &format!("select * from pragma_table_list; attach '{other}' as o"),
            "select 1; delete from rows",
            "",
            "-- nothing",
        ];
        for a in attacks {
            let said = db.ask(a, 10);
            assert!(said.is_err() || a.starts_with("select 1;"), "{a}: {said:?}");
        }
        // After all of that, it still answers, and still only reads.
        assert_eq!(db.ask("select name from rows where id = 1;", 10).unwrap().rows[0][0].as_deref(), Some("Row 1"));
        assert!(db.ask("select * from o.secrets", 10).is_err());
        db.let_go();
        assert!(everything_in(dir.path()) == before);
    }
}

#[test]
fn a_question_that_never_ends_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Sqlite::connect(&orchard(dir.path(), false), false).unwrap();
    db.patience = std::time::Duration::from_millis(300);
    let start = std::time::Instant::now();
    let said = db.ask("with recursive n(i) as (select 1 union all select i + 1 from n) select count(*) from n", 10);
    assert!(said.unwrap_err().contains("too long") && start.elapsed().as_secs() < 5);
    for (q, rows) in [
        ("explain query plan select * from rows", 1),
        ("select name from pragma_table_info('rows')", 2),
        ("pragma table_info(rows)", 2),
        ("pragma user_version", 1),
        ("select said from words where words match 'ladder'", 1),
        ("with t as (select 1 a, 2 a) select * from t", 1),
        ("values (1), (2), (3)", 3),
    ] {
        assert_eq!(db.ask(q, 100).unwrap_or_else(|e| panic!("{q}: {e}")).rows.len(), rows, "{q}");
    }
    let many = db.ask("select id from rows", 10).unwrap();
    assert!(many.rows.len() == 10 && many.more);
}
