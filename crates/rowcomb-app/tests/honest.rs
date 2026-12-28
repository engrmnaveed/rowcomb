//! What Rowcomb says must be true. Every case here was once wrong, and an independent review found it.
use rowcomb_app::{
    App,
    change::edits,
    labels::{Nobody, Person},
};
use rowcomb_testing::Container;
use serde_json::{Value, json};
use std::fs;

struct Types(&'static str, String);
impl Person for Types {
    fn ask(&mut self, question: &str) -> Option<String> {
        self.1 += question;
        Some(format!("{}\n", self.0))
    }
}

struct Place {
    app: App,
    dir: tempfile::TempDir,
}
impl Place {
    fn new(url: &str) -> Place {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".env"), format!("DATABASE_URL={url}\n")).unwrap();
        let shell =
            [("ROWCOMB_HOME", dir.path().join("home").to_string_lossy().into_owned()), ("PATH", std::env::var("PATH").unwrap_or_default())];
        let app = App::new(dir.path().to_path_buf(), shell.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).unwrap();
        Place { app, dir }
    }
    fn sqlite(sql: &str) -> Place {
        let p = Place::new("file:./dev.db");
        p.sql(sql);
        p
    }
    fn sql(&self, sql: &str) {
        rusqlite::Connection::open(self.dir.path().join("dev.db")).unwrap().execute_batch(sql).unwrap();
    }
    fn one(&self, sql: &str) -> String {
        let c = rusqlite::Connection::open(self.dir.path().join("dev.db")).unwrap();
        c.query_row(&format!("select coalesce(cast(({sql}) as text), 'null')"), [], |r| r.get(0)).unwrap()
    }
    fn take(&self, db: &str, large: bool) -> Value {
        self.app.checkpoint(db, large, &mut Nobody, &mut |_, _, _| {}).unwrap().json
    }
    fn back(&self, db: &'static str, table: Option<&str>, since: Option<&str>) -> Result<Value, String> {
        self.app.rollback(db, table, since, &mut Types(db, String::new())).map(|a| a.json)
    }
    fn changes(&self, db: &str) -> String {
        self.app.changes(Some(db), None, None).unwrap().text
    }
}

#[test]
fn a_table_that_was_not_copied_is_never_called_unchanged() {
    let mut p = Place::sqlite(
        "create table big (id integer primary key, n int, more text); create table small (id integer primary key);
         with recursive i(i) as (select 1 union all select i + 1 from i where i < 500) insert into big select i, 1, hex(randomblob(50)) from i;
         insert into small values (1)",
    );
    p.app.large_from = 20_000;
    assert_eq!(p.take("dev.db", false)["too_large"], json!(["big"]));
    p.sql("update big set n = 2; insert into small values (2)");
    let said = p.changes("dev.db");
    assert!(said.contains("big") && said.contains("isn't known"), "{said}");
    let why = p.back("dev.db", None, None).unwrap_err();
    assert!(why.contains("big was too large to copy"), "{why}");
    assert_eq!(p.one("select count(*) from small"), "2", "nothing was done");
    p.back("dev.db", Some("small"), None).unwrap();
    assert_eq!(p.one("select count(*) from small"), "1");
    // Whoever is about to destroy it hears that it isn't in the checkpoint.
    let d = p.app.fresh("dev.db").unwrap();
    let told = p.app.before_command(&d, "sqlite3 dev.db 'drop table big'").unwrap();
    assert!(told.contains("big") && told.contains("too large"), "{told}");

    // With a copy, the way back from a roll back has one as well.
    p.take("dev.db", true);
    p.sql("update big set n = 3");
    let done = p.back("dev.db", None, None).unwrap();
    assert_eq!(p.one("select sum(n) from big"), "1000");
    p.back("dev.db", None, done["before"]["id"].as_str()).unwrap();
    assert_eq!(p.one("select sum(n) from big"), "1500");
}

#[test]
fn a_table_comes_back_with_what_belongs_to_it() {
    let p = Place::sqlite(
        "create table trees (id integer primary key, kind text); create unique index kinds on trees (kind);
         create table log (what text); create trigger logged after delete on trees begin insert into log values ('x'); end;
         insert into trees values (1, 'Apple'), (2, 'Pear')",
    );
    p.take("dev.db", false);
    p.sql("drop index kinds; drop trigger logged; create index later on trees (id, kind); update trees set kind = 'Fig' where id = 1");
    p.back("dev.db", Some("trees"), None).unwrap();
    assert_eq!(
        p.one("select group_concat(name, ' ') from (select name from sqlite_master where tbl_name = 'trees' order by name)"),
        "kinds logged trees"
    );
    assert!(p.changes("dev.db").contains("Nothing has changed"), "{}", p.changes("dev.db"));
    // Also if only that is different, and no row.
    p.sql("drop index kinds");
    p.back("dev.db", Some("trees"), None).unwrap();
    assert_eq!(p.one("select count(*) from sqlite_master where name = 'kinds'"), "1");
    // One row is one row, and takes nothing else along.
    p.sql("drop index kinds; update trees set kind = 'Fig' where id = 1");
    let keys = vec![vec![Some("1".to_string())]];
    let c = p.app.store(&p.app.fresh("dev.db").unwrap()).start().unwrap();
    p.app.roll_back(&p.app.fresh("dev.db").unwrap(), &c, &rowcomb_app::What::Rows("trees".into(), keys), None).unwrap();
    assert_eq!(
        (p.one("select kind from trees where id = 1"), p.one("select count(*) from sqlite_master where name = 'kinds'")),
        ("Apple".into(), "0".into())
    );
}

#[test]
fn a_roll_back_leaves_no_link_that_leads_nowhere() {
    let p = Place::sqlite(
        "create table rows (id integer primary key); create table trees (id integer primary key, row_id int references rows); insert into rows values (1)",
    );
    p.take("dev.db", false);
    p.sql("insert into rows values (2); insert into trees values (1, 2)");
    let why = p.back("dev.db", Some("rows"), None).unwrap_err();
    assert!(why.contains("trees") && why.contains("rows"), "{why}");
    assert_eq!(p.one("select count(*) from rows"), "2");
    p.back("dev.db", None, None).unwrap();
    assert_eq!(p.one("select count(*) from rows"), "1");
}

#[test]
fn a_link_that_was_broken_before_is_nobodys_fault() {
    let p = Place::sqlite(
        "pragma foreign_keys = off; create table trees (id integer primary key); insert into trees values (1), (2);
         create table harvests (id text primary key, tree references trees); insert into harvests values ('b', 99), ('a', 1);
         create table visits (id text primary key, tree references trees) without rowid; insert into visits values ('x', 98)",
    );
    p.take("dev.db", false);
    // What comes back pointed nowhere at the checkpoint as well.
    p.sql("pragma foreign_keys = off; update harvests set tree = 1 where id = 'b'");
    p.back("dev.db", Some("harvests"), None).unwrap();
    assert_eq!(p.one("select tree from harvests where id = 'b'"), "99");
    p.sql("alter table harvests add column more");
    p.back("dev.db", Some("harvests"), None).unwrap();
    // One that is broken already must not hide a new one, and here a row has no number of its own.
    p.sql("insert into trees values (3); pragma foreign_keys = off; insert into visits values ('y', 3)");
    let why = p.back("dev.db", Some("trees"), None).unwrap_err();
    assert!(why.contains("visits") && why.contains("trees"), "{why}");
    // A tree that is gone now was there at the checkpoint, so this row would have lost it.
    p.sql("pragma foreign_keys = off; delete from visits where id = 'y'; delete from harvests where id = 'a'; delete from trees");
    assert!(p.back("dev.db", Some("harvests"), None).unwrap_err().contains("trees"));
    p.back("dev.db", None, None).unwrap();
    assert_eq!(p.one("select count(*) from pragma_foreign_key_check"), "2");
}

#[test]
fn a_table_that_was_made_again_counts_on_where_it_was() {
    let p = Place::sqlite(
        "create table trees (id integer primary key autoincrement, kind text check (kind <> '')); insert into trees (kind) values ('a'), ('b'), ('c'); delete from trees where id = 3",
    );
    p.take("dev.db", false);
    p.sql("create table other (id integer primary key autoincrement, kind text); insert into other select * from trees; drop table trees; alter table other rename to trees");
    p.back("dev.db", Some("trees"), None).unwrap();
    assert!(p.one("select sql from sqlite_master where name = 'trees'").contains("check"));
    p.sql("insert into trees (kind) values ('d')");
    assert_eq!(p.one("select max(id) from trees"), "4", "an old number must not come back");
}

#[test]
fn only_the_counters_of_the_table_are_set_back() {
    let p = Place::sqlite(
        "create table user (id integer primary key autoincrement, name text); create table user_log (id integer primary key autoincrement);
         insert into user (name) values ('Ann'); insert into user_log values (1); pragma user_version = 7",
    );
    p.take("dev.db", false);
    p.sql("alter table user add column more text; insert into user_log values (4); pragma user_version = 8");
    p.back("dev.db", Some("user"), None).unwrap();
    assert_eq!(
        (p.one("select user_version from pragma_user_version"), p.one("select seq from sqlite_sequence where name = 'user_log'")),
        ("8".into(), "4".into())
    );
}

#[test]
fn taking_back_writes_over_nobody() {
    let p = Place::sqlite(
        "create table trees (id integer primary key, kind text, height real); insert into trees values (1, 'Apple', 5.0), (2, 'Pear', 1.0)",
    );
    let edit =
        |now: &str| p.app.edit("dev.db", "trees", &edits(&json!([{"what": "set", "key": ["1"], "now": {"kind": now}}])).unwrap()).unwrap();
    let keys = || vec![vec![Some("1".to_string())]];
    let back = |done: &Value| p.app.take_back("dev.db", "trees", done["before"]["id"].as_str().unwrap(), keys(), &done["written"]);
    let done = edit("Fig");
    // Another row is no reason to refuse.
    p.sql("update trees set height = 2 where id = 2");
    back(&done).unwrap();
    assert_eq!(p.one("select kind from trees where id = 1"), "Apple");
    let done = edit("Fig");
    p.sql("update trees set height = 99 where id = 1");
    assert!(back(&done).unwrap_err().contains("changed"));
    assert_eq!(p.one("select kind || height from trees where id = 1"), "Fig99.0");
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_what_was_not_true_about_postgresql() {
    let c = Container::postgres("orchard_dev", &[]);
    let sql = |s: &str| c.psql("orchard_dev", s);
    let p = Place::new(&format!("postgres://postgres@localhost:{}/orchard_dev", c.port));
    const DB: &str = "orchard_dev";
    sql("create type mood as enum ('good', 'bad'); create table trees (id int primary key, mood mood, kind varchar(5), note text);
         insert into trees select i, 'good', 'Apple', 'note ' || i from generate_series(1, 100) i;
         create table \"order\" (id serial primary key, n int); insert into \"order\" (n) values (1);
         create table order_items (id serial primary key); insert into order_items default values;
         create function shout() returns trigger language plpgsql as $$ begin new.note = 'shouted'; return new; end $$;
         create trigger quiet before update on trees for each row execute function shout(); alter table trees disable trigger quiet;
         create trigger always before insert on trees for each row when (false) execute function shout(); alter table trees enable always trigger always");
    p.take(DB, false);

    // A column that went and came back has lost its values, although no row was written.
    sql("alter table trees drop column note; alter table trees add column note text");
    assert!(p.changes(DB).contains("~100"), "{}", p.changes(DB));
    p.back(DB, Some("trees"), None).unwrap();
    assert_eq!(sql("select count(note) from trees"), "100");
    // The same goes for a value of a type that got another name.
    p.take(DB, false);
    sql("alter type mood rename value 'good' to 'fine'");
    assert!(p.changes(DB).contains("~100"), "{}", p.changes(DB));
    sql("alter type mood rename value 'fine' to 'good'");

    // Triggers are afterwards as they were before, whatever that was.
    sql("update trees set kind = 'Fig' where id = 1");
    p.back(DB, Some("trees"), None).unwrap();
    let states = "select string_agg(tgname || tgenabled::text, ' ' order by tgname) from pg_trigger where not tgisinternal";
    assert_eq!(sql(states), "alwaysA quietD");

    // One that somebody has added since goes, and one that was off is off again.
    for table in [Some("trees"), None] {
        sql(
            "create trigger audit after update on trees for each row execute function shout(); create trigger \"Odd one\" after update on trees for each row execute function shout(); alter table trees enable trigger quiet; update trees set kind = 'Fig' where id = 2",
        );
        p.back(DB, table, None).unwrap();
        assert_eq!(sql(states), "alwaysA quietD", "{table:?}");
    }
    // The same for rights and comments, which only say something about a table.
    sql("create role app; grant select on trees to app; comment on column trees.kind is 'What it bears'");
    p.take(DB, false);
    for table in [Some("trees"), None] {
        sql(
            "grant insert on trees to app; grant select on trees to public; comment on table trees is 'New'; comment on column trees.kind is 'Other'; update trees set kind = 'Fig' where id = 2",
        );
        p.back(DB, table, None).unwrap();
        let said = "select has_table_privilege('app', 'trees', 'insert'), has_table_privilege('app', 'trees', 'select'), (select count(*) from pg_class, aclexplode(relacl) where relname = 'trees' and grantee = 0), obj_description('trees'::regclass), col_description('trees'::regclass, 3)";
        assert_eq!(sql(said), "f|t|0||What it bears", "{table:?}");
    }

    // Rolling back one table takes nothing along that somebody has made since.
    p.take(DB, false);
    sql(
        "alter table trees add column height int; create view tall as select id, height from trees; create view all_trees as select id from trees",
    );
    let why = p.back(DB, Some("trees"), None).unwrap_err();
    assert!(why.contains("tall"), "{why}");
    assert_eq!(sql("select count(*) from pg_views where viewname in ('tall', 'all_trees')"), "2");
    sql("drop view tall");
    p.back(DB, Some("trees"), None).unwrap();
    assert_eq!(sql("select count(*) from all_trees"), "100");

    // An index that belongs to the table comes back with it.
    sql("create index by_kind on trees (kind)");
    p.take(DB, false);
    sql("drop index by_kind; update trees set kind = 'Fig' where id = 1");
    p.back(DB, Some("trees"), None).unwrap();
    assert_eq!(sql("select count(*) from pg_indexes where indexname = 'by_kind'"), "1");

    // The counter of another table, whose name only looks alike, stays.
    sql("alter table \"order\" add column more int; insert into order_items default values; insert into order_items default values");
    p.back(DB, Some("order"), None).unwrap();
    assert_eq!(sql("insert into order_items default values returning id"), "4");
    sql("alter table \"order\" add column more int; insert into \"order\" (n) values (2)");
    p.back(DB, Some("order"), None).unwrap();
    assert_eq!(sql("insert into \"order\" (n) values (3) returning id"), "2", "its own counter is set back");

    // A roll back that fails has done nothing, not even to a counter. This login can't switch off a trigger.
    sql("create role ann login; grant all on schema public to ann; grant all on all tables in schema public to ann; grant all on all sequences in schema public to ann;
         create table shy (id serial primary key, note text); insert into shy (note) values ('a'); grant all on shy, shy_id_seq to ann;
         create trigger shouts before insert or update on shy for each row execute function shout()");
    let ann = Place::new(&format!("postgres://ann@localhost:{}/orchard_dev", c.port));
    ann.take(DB, false);
    sql("delete from shy; insert into shy (note) values ('b'), ('c')");
    assert!(ann.back(DB, None, None).is_err());
    assert_eq!(sql("select last_value from shy_id_seq"), "3");

    // What doesn't fit is refused, and never cut off.
    let edit = |now: Value| p.app.edit(DB, "trees", &edits(&json!([{"what": "set", "key": ["1"], "now": now}])).unwrap());
    let why = edit(json!({"kind": "Boskoop"})).unwrap_err();
    assert!(why.contains("too long"), "{why}");
    edit(json!({"kind": "Fig", "mood": "bad"})).unwrap();
    assert_eq!(sql("select kind || mood from trees where id = 1"), "Figbad");
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_what_was_not_true_about_mysql() {
    std::thread::scope(|s| {
        for image in ["mysql:8.4", "mariadb:11.4"] {
            s.spawn(move || {
                const DB: &str = "orchard_dev";
                let c = Container::mysql(image, DB, &[]);
                let sql = |s: &str| c.mysql_ask(DB, s);
                let p = Place::new(&format!("mysql://root:s3cret@localhost:{}/orchard_dev", c.port));
                sql("set global log_bin_trust_function_creators = 1; create database other; create table other.trees (id int primary key); insert into other.trees values (7);
                     create table `rows` (id int primary key); create table trees (id int primary key, row_id int, kind varchar(9), foreign key (row_id) references `rows` (id));
                     insert into `rows` values (1); insert into trees values (1, 1, 'Apple'), (2, 1, 'Pear');
                     create trigger t before update on trees for each row set new.kind = new.kind");
                p.take(DB, false);

                // A trigger that somebody has changed stays, when only one row goes back.
                sql("drop trigger t; create trigger t before update on trees for each row set new.kind = upper(new.kind); insert into trees values (3, 1, 'Fig')");
                let d = p.app.fresh(DB).unwrap();
                let start = p.app.store(&d).start().unwrap();
                p.app.roll_back(&d, &start, &rowcomb_app::What::Rows("trees".into(), vec![vec![Some("3".to_string())]]), None).unwrap();
                assert_eq!(sql("select count(*) from trees"), "2", "{image}");
                assert!(sql("show create trigger t").contains("upper("), "{image}");

                // No link may lead nowhere afterwards.
                sql("insert into `rows` values (2); insert into trees values (4, 2, 'Plum')");
                let why = p.back(DB, Some("rows"), None).unwrap_err();
                assert!(why.contains("trees"), "{image}: {why}");
                assert_eq!(sql("select count(*) from `rows`"), "2", "{image}");

                // A statement that moves on to another database must not take Rowcomb along.
                p.app.change(DB, "use other", None).unwrap();
                p.back(DB, None, None).unwrap();
                assert_eq!((sql("select count(*) from other.trees"), sql("select count(*) from trees")), ("1".into(), "2".into()), "{image}");
                assert!(p.changes(DB).contains("Nothing has changed"), "{image}");

                // An old kind of table writes at once, so nothing can be tried in it.
                sql("create table log (id int primary key, what varchar(9)) engine = MyISAM; insert into log values (1, 'a'), (2, 'b')");
                assert_eq!(p.app.try_change(DB, "delete from log").unwrap()["rows"], Value::Null, "{image}");
                assert_eq!(sql("select count(*) from log"), "2", "{image}");
                let two = json!([{"what": "set", "key": ["1"], "now": {"what": "x"}}, {"what": "set", "key": ["9"], "now": {"what": "x"}}]);
                assert!(p.app.edit(DB, "log", &edits(&two).unwrap()).unwrap_err().contains("one by one"), "{image}");
                assert_eq!(sql("select what from log where id = 1"), "a", "{image}");
                p.app.edit(DB, "log", &edits(&json!([two[0]])).unwrap()).unwrap();
                assert_eq!(sql("select what from log where id = 1"), "x", "{image}");
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_what_was_not_true_about_redis() {
    let c = Container::redis("redis:8-alpine", &[]);
    c.redis_ask("0", &["MSET", "a", "1", "b", "2"]);
    c.redis_ask("1", &["SET", "precious", "x"]);
    let p = Place::new(&format!("redis://localhost:{}/0", c.port));
    p.take("redis", false);
    p.app.change("redis", "SELECT 1", None).unwrap();
    assert!(p.changes("redis").contains("Nothing has changed"), "{}", p.changes("redis"));
    c.redis_ask("0", &["DEL", "a"]);
    p.back("redis", None, None).unwrap();
    assert_eq!(
        (c.redis_ask("1", &["GET", "precious"]), c.redis_ask("1", &["DBSIZE"]), c.redis_ask("0", &["DBSIZE"])),
        ("x".into(), "1".into(), "2".into())
    );
    // A new name that somebody else has already.
    let why = p.app.edit("redis", "keys", &edits(&json!([{"what": "set", "key": ["a"], "now": {"key": "b"}}])).unwrap()).unwrap_err();
    assert!(why.contains("already"), "{why}");
    assert_eq!(c.redis_ask("0", &["--raw", "MGET", "a", "b"]).trim_end(), "1\n2");
}

/// With several servers, a tunnel behind one of them is as good as a tunnel. Tomorrow it can lead somewhere else.
#[test]
fn a_tunnel_among_several_servers_is_never_development() {
    use rowcomb_reach::listening::{Listener, Listening};
    struct Ports;
    impl Listening for Ports {
        fn who(&self, port: u16) -> Listener {
            match port {
                5432 => Listener::Database("postgres".into()),
                5433 => Listener::Unknown("node".into()),
                _ => Listener::Tunnel("ssh".into()),
            }
        }
    }
    for (hosts, may) in [
        ("localhost:5432,localhost:5433", true),
        ("localhost:5432,localhost:5499", false),
        ("localhost:5433,localhost:5499", false),
        ("localhost:5499,localhost:5433", false),
    ] {
        let mut p = Place::new(&format!("postgres://{hosts}/orchard"));
        p.app.here = Box::new(Ports);
        let done = p.app.label("orchard", "development", &mut Types("orchard", String::new()));
        assert_eq!(done.is_ok(), may, "{hosts}");
        if let Err(why) = done {
            assert!(why.contains("ssh on port 5499") && why.contains("not development"), "{why}");
        }
    }
}

/// A label from a version that knew an address by its first server only. It still counts, and a person can take it back.
#[test]
fn an_older_word_about_one_server_can_be_taken_back() {
    use rowcomb_reach::listening::{Listener, Listening};
    struct Local;
    impl Listening for Local {
        fn who(&self, _: u16) -> Listener {
            Listener::Database("postgres".into())
        }
    }
    let mut p = Place::new("postgres://localhost:5432,localhost:5433/orchard");
    p.app.here = Box::new(Local);
    let label = |p: &Place| p.app.list().unwrap().json["databases"][0]["label"].as_str().map(String::from);
    assert_eq!(label(&p).as_deref(), Some("local"));
    let settings = p.dir.path().join("home/settings");
    fs::create_dir_all(&settings).unwrap();
    let old = json!({"version": 1, "databases": {"postgresql localhost:5432 orchard": {"label": "production"}}});
    fs::write(settings.join("labels.json"), old.to_string()).unwrap();
    assert_eq!(label(&p).as_deref(), Some("production"), "{}", p.app.list().unwrap().json);
    p.app.label("orchard", "none", &mut Types("orchard", String::new())).unwrap();
    assert_eq!(label(&p).as_deref(), Some("local"));
}
