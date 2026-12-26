//! Changing data by hand, in every family of databases. The database's own program says what is true.
use rowcomb_app::{App, change::edits};
use rowcomb_testing::Container;
use serde_json::{Value, json};
use std::fs;

fn app(url: &str) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".env"), format!("DATABASE_URL={url}\n")).unwrap();
    let shell =
        [("ROWCOMB_HOME", dir.path().join("home").to_string_lossy().into_owned()), ("PATH", std::env::var("PATH").unwrap_or_default())];
    let app = App::new(dir.path().to_path_buf(), shell.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).unwrap();
    (dir, app)
}

/// The same for all that speak SQL. `sql` asks the database's own program, with `|` between values.
fn by_hand(app: &App, db: &str, sql: &dyn Fn(&str) -> String) {
    let all = || sql("select id, kind, height from trees order by id");
    let edit = |v: Value| app.edit(db, "trees", &edits(&v).unwrap());
    let first = all();
    assert_eq!(first, "1|Apple|1.5\n2|Pear|\n3|Plum|3.0", "{db}");

    // Several rows in one step, as one change.
    let done = edit(json!([
        {"what": "set", "key": ["1"], "was": {"kind": "Apple", "height": "1.5"}, "now": {"kind": "O'Neill \\ 🍎", "height": null}},
        {"what": "set", "key": ["2"], "was": {"height": null}, "now": {"height": "2.5"}},
        {"what": "add", "now": {"id": "9", "kind": "Fig"}},
        {"what": "remove", "key": ["3"], "was": {"kind": "Plum", "height": "3.0"}},
    ]))
    .unwrap();
    assert_eq!(all(), "1|O'Neill \\ 🍎|\n2|Pear|2.5\n9|Fig|", "{db}");
    let since = done["before"]["id"].as_str().unwrap();
    let keys = ["1", "2", "3", "9"].map(|k| vec![Some(k.to_string())]).to_vec();
    app.take_back(db, "trees", since, keys, &done["written"]).unwrap();
    assert_eq!(all(), first, "{db}");

    // If one of them can't be done, none is.
    let good = json!({"what": "set", "key": ["2"], "was": {"kind": "Pear"}, "now": {"kind": "Quince"}});
    for (bad, why) in [
        (json!({"what": "set", "key": ["1"], "was": {"kind": "Fig"}, "now": {"kind": "x"}}), "since you looked"),
        (json!({"what": "set", "key": ["1"], "was": {"height": null}, "now": {"height": "9"}}), "since you looked"),
        (json!({"what": "set", "key": ["77"], "now": {"kind": "x"}}), "since you looked"),
        (json!({"what": "remove", "key": ["1"], "was": {"kind": "apple"}}), "since you looked"),
        (json!({"what": "remove", "key": ["1' or '1' = '1"]}), ""),
        (json!({"what": "add", "now": {"id": "1", "kind": "again"}}), ""),
        (json!({"what": "set", "key": ["1"], "now": {"kind": null}}), ""),
        (json!({"what": "set", "key": ["1"], "now": {"nothing": "x"}}), "no column nothing"),
        (json!({"what": "set", "key": [], "now": {"kind": "x"}}), "no key"),
        // A harvest points to it.
        (json!({"what": "remove", "key": ["1"], "was": {"kind": "Apple"}}), ""),
    ] {
        let said = edit(json!([good, bad])).unwrap_err();
        assert!(said.contains(why), "{db}: {bad}: {said}");
        assert_eq!(all(), first, "{db}: {bad}");
    }

    // A statement is tried first, and nothing of that stays.
    let raise = "update trees set height = coalesce(height, 0) + 1 where id < 3";
    assert_eq!(app.try_change(db, raise).unwrap()["rows"], 2, "{db}");
    assert_eq!(all(), first, "{db}");
    for trick in
        ["delete from harvests; commit", "commit", "delete from harvests where tree = 'x' and nonsense(1)", "drop table nothing_here"]
    {
        let _ = app.try_change(db, trick);
        assert_eq!((all(), sql("select count(*) from harvests")), (first.clone(), "1".into()), "{db}: {trick}");
    }
    let why = app.change(db, raise, Some(3)).unwrap_err();
    assert!(why.contains("2 rows now, and you saw 3"), "{db}: {why}");
    assert_eq!(all(), first, "{db}");
    app.change(db, raise, Some(2)).unwrap();
    assert_eq!(all(), "1|Apple|2.5\n2|Pear|1.0\n3|Plum|3.0", "{db}");
    // Structure as well, also where it can't be tried.
    let column = "alter table trees add column note varchar(20)";
    let seen = app.try_change(db, column).unwrap()["rows"].as_u64();
    app.change(db, column, seen).unwrap();
    assert_eq!(sql("select count(*) from trees where note is null"), "3", "{db}");
    // The page asks for text and numbers, and gets nothing else.
    assert!(edits(&json!([{"what": "set", "key": [1], "now": {"kind": "x"}}])).is_err());
    assert!(edits(&json!([{"what": "set", "key": ["1"], "now": {"kind": 5}}])).is_err());
    assert!(edits(&json!([])).is_err());
}

const TABLES: &str = "create table trees (id int primary key, kind varchar(20) not null, height decimal(4,1)); \
    create table harvests (tree int not null references trees (id)); \
    insert into trees values (1, 'Apple', 1.5), (2, 'Pear', null), (3, 'Plum', 3.0); insert into harvests values (1);";

#[test]
fn sqlite_by_hand() {
    let (dir, app) = app("file:./dev.db");
    let file = dir.path().join("dev.db");
    let c = || rusqlite::Connection::open(&file).unwrap();
    c().execute_batch(&TABLES.replace("decimal(4,1)", "real")).unwrap();
    by_hand(&app, "dev.db", &|sql| {
        let c = c();
        let mut s = c.prepare(sql).unwrap();
        let n = s.column_count();
        let show = |v: rusqlite::types::Value| match v {
            rusqlite::types::Value::Null => String::new(),
            rusqlite::types::Value::Integer(i) => i.to_string(),
            rusqlite::types::Value::Real(r) => format!("{r:?}"),
            rusqlite::types::Value::Text(t) => t,
            v => format!("{v:?}"),
        };
        let rows = s.query_map([], |r| (0..n).map(|i| r.get(i).map(show)).collect::<rusqlite::Result<Vec<_>>>()).unwrap();
        rows.map(|r| r.unwrap().join("|")).collect::<Vec<_>>().join("\n")
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_postgresql_by_hand() {
    let c = Container::postgres("orchard_dev", &[]);
    c.psql("orchard_dev", TABLES);
    let (_dir, app) = app(&format!("postgres://postgres@localhost:{}/orchard_dev", c.port));
    by_hand(&app, "orchard_dev", &|sql| c.psql("orchard_dev", sql));
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mysql_by_hand() {
    std::thread::scope(|s| {
        for image in ["mysql:8.4", "mariadb:11.4"] {
            s.spawn(move || {
                let c = Container::mysql(image, "orchard_dev", &[]);
                c.mysql_ask(
                    "orchard_dev",
                    &TABLES.replace("not null references trees (id)", "not null, foreign key (tree) references trees (id)"),
                );
                let (_dir, app) = app(&format!("mysql://root:s3cret@localhost:{}/orchard_dev", c.port));
                by_hand(&app, "orchard_dev", &|sql| c.mysql_ask("orchard_dev", sql).replace('\t', "|").replace("NULL", ""));
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_redis_by_hand() {
    let c = Container::redis("redis:8-alpine", &[]);
    let ask = |w: &[&str]| c.redis_ask("0", &[&["--raw"], w].concat());
    ask(&["SET", "tree", "Apple"]);
    ask(&["RPUSH", "queue", "a", "b"]);
    ask(&["EVAL", "for i = 1, 300 do redis.call('RPUSH', 'long', i) end", "0"]);
    let (_dir, app) = app(&format!("redis://localhost:{}", c.port));
    let edit = |v: Value| app.edit("redis", "keys", &edits(&v).unwrap());
    let done = edit(json!([
        {"what": "set", "key": ["tree"], "was": {"value": "Apple", "expires": null}, "now": {"value": "Pear", "expires": "2099-01-01 00:00:00.000"}},
        {"what": "set", "key": ["queue"], "was": {"value": "[\"a\",\"b\"]"}, "now": {"value": "[\"b\"]", "key": "jobs"}},
        {"what": "add", "now": {"key": "rows", "kind": "hash", "value": "{\"one\": \"1\"}"}},
    ]))
    .unwrap();
    assert_eq!((ask(&["GET", "tree"]), ask(&["PEXPIRETIME", "tree"])), ("Pear".into(), "4070908800000".into()));
    assert_eq!(
        (ask(&["LRANGE", "jobs", "0", "-1"]), ask(&["EXISTS", "queue"]), ask(&["HGET", "rows", "one"])),
        ("b".into(), "0".into(), "1".into())
    );
    let keys = ["tree", "queue", "jobs", "rows"].map(|k| vec![Some(k.to_string())]).to_vec();
    app.take_back("redis", "keys", done["before"]["id"].as_str().unwrap(), keys, &done["written"]).unwrap();
    assert_eq!(
        (ask(&["GET", "tree"]), ask(&["TTL", "tree"]), ask(&["LRANGE", "queue", "0", "-1"]), ask(&["DBSIZE"])),
        ("Apple".into(), "-1".into(), "a\nb".into(), "3".into())
    );

    // What is shown of a long value is only its beginning. Writing that back would lose the rest.
    let shown = app
        .rows(
            "redis",
            "keys",
            &rowcomb_app::Window { find: Some("long".into()), limit: 5, ..Default::default() },
            rowcomb_app::data::Who::Person,
        )
        .unwrap();
    let value = shown.json["rows"][0][3].clone();
    let good = json!({"what": "set", "key": ["tree"], "was": {"value": "Apple"}, "now": {"value": "x"}});
    for (bad, why) in [
        (json!({"what": "set", "key": ["long"], "was": {"value": value}, "now": {"value": "[\"1\"]"}}), "too long"),
        (json!({"what": "set", "key": ["queue"], "was": {"value": "[\"a\"]"}, "now": {"value": "[]"}}), "since you looked"),
        (json!({"what": "set", "key": ["queue"], "now": {"value": "no list"}}), "doesn't fit"),
        (json!({"what": "set", "key": ["queue"], "now": {"expires": "tomorrow"}}), "A time looks like"),
        (json!({"what": "add", "now": {"key": "tree", "value": "x"}}), "already"),
        (json!({"what": "add", "now": {"value": "x"}}), "needs a name"),
        (json!({"what": "remove", "key": ["none"]}), "since you looked"),
    ] {
        let said = edit(json!([good, bad])).unwrap_err();
        assert!(said.contains(why), "{bad}: {said}");
        assert_eq!(
            (ask(&["GET", "tree"]), ask(&["LLEN", "long"]), ask(&["LLEN", "queue"])),
            ("Apple".into(), "300".into(), "2".into()),
            "{bad}"
        );
    }
    assert_eq!(app.try_change("redis", "DEL tree").unwrap()["rows"], Value::Null);
    assert_eq!(ask(&["EXISTS", "tree"]), "1");
    app.change("redis", "DEL tree", None).unwrap();
    assert_eq!(ask(&["EXISTS", "tree"]), "0");
}
