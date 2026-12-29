//! How a question runs, asked from real servers: with an index and without one, thought about and measured. And asking for it changes nothing.
use rowcomb_drivers::{Driver, Plan, Step, Way, mongo::Mongo, mysql::Mysql, postgres::Postgres, sqlite::Sqlite};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;

fn all(p: &Plan) -> Vec<Step> {
    fn add(s: &Step, to: &mut Vec<Step>) {
        to.push(s.clone());
        s.steps.iter().for_each(|s| add(s, to));
    }
    let mut to = vec![];
    p.steps.iter().for_each(|s| add(s, &mut to));
    to
}
/// The plan names the table, and says rightly whether it goes through all of it.
fn holds(name: &str, p: &Plan, whole: bool, index: Option<&str>) {
    let steps = all(p);
    assert!(!steps.is_empty() && steps.iter().all(|s| !s.what.trim().is_empty()), "{name}: {p:?}");
    assert_eq!(steps.iter().any(|s| s.whole), whole, "{name}: {}\n{}", p.told(), p.text);
    if let Some(i) = index {
        let named = |s: &Step| s.on.as_ref().is_some_and(|o| o.contains(i)) || s.more.iter().any(|m| m.1.contains(i));
        assert!(steps.iter().any(named), "{name}: {}\n{}", p.told(), p.text);
    }
    let shares: f64 = steps.iter().filter_map(|s| s.share).sum();
    assert!(shares < 1.02, "{name}: together the steps are {shares}\n{}", p.told());
    assert!(!p.text.is_empty() && !p.told().is_empty());
}
/// What was measured is what is true: 25 of the 1,000 trees are of this kind.
fn counted(name: &str, p: &Plan) {
    assert!(p.measured && p.time.is_some(), "{name}: {p:?}");
    assert!(all(p).iter().any(|s| s.rows.is_some_and(|r| (r - 25.0).abs() < 0.6)), "{name}: {}\n{}", p.told(), p.text);
    assert!(p.told().contains("rows"), "{name}: {}", p.told());
}

const PLAIN: &str = "select * from trees where kind = 'kind 7'";
const INDEXED: &str = "select * from trees where height = 7";
const JOINED: &str =
    "select t.kind, sum(h.kilos) from trees t join harvests h on h.tree = t.id where t.height < 5 group by t.kind order by 2 desc limit 3";
/// None of these may leave a trace, whether it is refused or not.
const TRICKS: [&str; 8] = [
    "insert into trees (id) values (5000)",
    "delete from trees",
    "select 1; delete from trees",
    "analyze delete from trees",
    "analyze trees",
    "with gone as (delete from trees returning *) select * from gone",
    "create table more (id int)",
    "select 1) delete from trees",
];

#[test]
#[ignore = "needs Docker"]
fn with_docker_postgresql_says_how_a_question_runs() {
    let c = Container::postgres("orchard", &[]);
    c.psql("orchard", "create table trees (id int primary key, kind text, height int); insert into trees select i, 'kind ' || i % 40, i from generate_series(1, 1000) i;
        create index by_height on trees (height); create table harvests (tree int, kilos int); insert into harvests select 1 + i % 1000, i from generate_series(1, 5000) i; analyze;
        create user ann password 's3cret'; grant all on all tables in schema public to ann");
    for who in ["postgres", "ann"] {
        let mut db =
            Postgres::connect(&Address::read(&format!("postgres://{who}:s3cret@127.0.0.1:{}/orchard", c.port)).unwrap(), &Way::default())
                .unwrap();
        holds(who, &db.plan(PLAIN, false).unwrap(), true, None);
        holds(who, &db.plan(INDEXED, false).unwrap(), false, Some("by_height"));
        holds(who, &db.plan(JOINED, false).unwrap(), true, None);
        let ran = db.plan(PLAIN, true).unwrap();
        holds(who, &ran, true, None);
        counted(who, &ran);
        for t in TRICKS {
            let _ = (db.plan(t, false), db.plan(t, true));
            assert_eq!(c.psql("orchard", "select count(*), max(id) from trees"), "1000|1000", "{who}: {t}");
            assert_eq!(c.psql("orchard", "select count(*) from pg_class where relname = 'more'"), "0", "{who}: {t}");
        }
        assert!(db.plan("select * from nowhere", false).unwrap_err().contains("nowhere"));
    }
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mysql_and_mariadb_say_how_a_question_runs() {
    std::thread::scope(|s| {
        for image in ["mysql:8.4", "mariadb:11.4"] {
            s.spawn(move || {
                let c = Container::mysql(image, "orchard", &[]);
                let many = "with recursive n (i) as (select 1 union all select i + 1 from n where i < 1000) select i";
                c.mysql_ask("orchard", &format!("create table trees (id int primary key, kind varchar(20), height int, key by_height (height)); insert into trees {many}, concat('kind ', i % 40), i from n; \
                    create table harvests (tree int, kilos int); insert into harvests {many}, i from n; analyze table trees, harvests"));
                let mut db = Mysql::connect(&Address::read(&format!("mysql://root:s3cret@127.0.0.1:{}/orchard", c.port)).unwrap(), &Way::default()).unwrap();
                holds(image, &db.plan(PLAIN, false).unwrap(), true, None);
                holds(image, &db.plan(INDEXED, false).unwrap(), false, Some("by_height"));
                holds(image, &db.plan(JOINED, false).unwrap(), true, None);
                let ran = db.plan(PLAIN, true).unwrap();
                holds(image, &ran, true, None);
                counted(image, &ran);
                for t in TRICKS.iter().chain(&["format=tree delete from trees", "select 1 into outfile '/tmp/x'"]) {
                    let _ = (db.plan(t, false), db.plan(t, true));
                    assert_eq!(c.mysql_ask("orchard", "select concat(count(*), ' ', max(id)) from trees").trim(), "1000 1000", "{image}: {t}");
                    assert_eq!(c.mysql_ask("orchard", "select count(*) from information_schema.tables where table_name = 'more'").trim(), "0", "{image}: {t}");
                }
                assert!(db.plan("select * from nowhere", false).unwrap_err().contains("nowhere"));
                // It still answers questions afterwards.
                assert_eq!(db.ask("select count(*) from trees", 5).unwrap().rows, [[Some("1000".to_string())]]);
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mongodb_says_how_a_question_runs() {
    let c = Container::mongo("mongo:8.0", false, &[], &[]);
    c.mongo_ask("orchard", "db.trees.insertMany([...Array(1000).keys()].map((i) => ({_id: i + 1, kind: 'kind ' + (i + 1) % 40, height: i + 1}))); db.trees.createIndex({height: 1}, {name: 'by_height'})");
    let mut db = Mongo::connect(&Address::read(&format!("mongodb://127.0.0.1:{}/orchard", c.port)).unwrap(), &Way::default()).unwrap();
    let plain = "db.trees.find({kind: \"kind 7\"})";
    holds("find", &db.plan(plain, false).unwrap(), true, None);
    holds("find by an index", &db.plan("db.trees.find({height: 7}).sort({kind: 1});", false).unwrap(), false, Some("by_height"));
    let ran = db.plan(plain, true).unwrap();
    holds("find, measured", &ran, true, None);
    counted("find", &ran);
    let group = "db.trees.aggregate([{$match: {kind: \"kind 7\"}}, {$group: {_id: \"$kind\", n: {$sum: 1}}}])";
    holds("aggregate", &db.plan(group, false).unwrap(), true, None);
    holds("aggregate, measured", &db.plan(group, true).unwrap(), true, None);
    for t in
        ["db.trees.deleteMany({})", "db.trees.aggregate([{$out: \"more\"}])", "db.trees.drop()", "db.trees.countDocuments({})", "show dbs"]
    {
        assert!(db.plan(t, false).is_err() && db.plan(t, true).is_err(), "{t}");
        assert_eq!(c.mongo_ask("orchard", "db.trees.countDocuments() + ' ' + db.getCollectionNames().length").trim(), "1000 1", "{t}");
    }
}

#[test]
fn sqlite_says_how_a_question_runs() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    let c = rusqlite::Connection::open(&file).unwrap();
    c.execute_batch("create table trees (id integer primary key, kind text, height int); create index by_height on trees (height); create table harvests (tree int, kilos int);
        with recursive n(i) as (select 1 union all select i + 1 from n where i < 1000) insert into trees select i, 'kind ' || i % 40, i from n").unwrap();
    let mut db = Sqlite::connect(&file, false).unwrap();
    holds("plain", &db.plan(PLAIN, false).unwrap(), true, None);
    holds("indexed", &db.plan(INDEXED, false).unwrap(), false, Some("by_height"));
    holds("joined", &db.plan(JOINED, false).unwrap(), true, None);
    assert!(db.plan(PLAIN, true).unwrap_err().contains("doesn't measure"));
    for t in TRICKS {
        let _ = db.plan(t, false);
        assert_eq!(c.query_row("select count(*) || ' ' || max(id) from trees", [], |r| r.get::<_, String>(0)).unwrap(), "1000 1000", "{t}");
    }
}
