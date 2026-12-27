//! A filter that somebody has written, in the language of each database. It must show the same cells as the table itself, and it must never
//! do more than read, whatever stands in it.
use rowcomb_drivers::{Driver, Table, Way, Window, mongo::Mongo, mysql::Mysql, postgres::Postgres, redis::Redis, sqlite::Sqlite};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;

type Row = Vec<Option<String>>;

fn table(db: &mut dyn Driver, name: &str) -> Table {
    db.tables().unwrap().into_iter().find(|t| t.name == name).unwrap()
}
/// Goes through all windows of a table, forwards or backwards.
fn walk(db: &mut dyn Driver, t: &Table, w: &Window) -> Result<Vec<Row>, String> {
    let (mut all, mut after): (Vec<Row>, Vec<String>) = (vec![], vec![]);
    for _ in 0..500 {
        let r = db.rows(t, &Window { after: after.clone(), limit: 7, ..w.clone() })?;
        let edge = if w.back { r.rows.first() } else { r.rows.last() };
        let Some(edge) = edge.cloned() else { return Ok(all) };
        all = if w.back { r.rows.into_iter().chain(all).collect() } else { all.into_iter().chain(r.rows).collect() };
        if !r.more {
            return Ok(all);
        }
        after = if w.sort.is_some() {
            vec![all.len().to_string()]
        } else if t.key.is_empty() {
            vec![edge.last().unwrap().clone().unwrap()]
        } else {
            t.key.iter().map(|k| edge[r.columns.iter().position(|c| c == k).unwrap()].clone().unwrap()).collect()
        };
    }
    panic!("it never ends")
}
/// Each cell with the name of its column. Documents don't all have the same fields, and the place of a row in a table without a key is another
/// one when some rows are left out.
fn cells(db: &mut dyn Driver, t: &Table, w: &Window) -> Result<Vec<Vec<String>>, String> {
    let rows = walk(db, t, w)?;
    let columns = db.rows(t, &Window { limit: 1000, after: vec![], sort: None, ..w.clone() })?.columns;
    let of_documents = ["collection", "view"].contains(&t.kind.as_str()) && t.columns.len() != columns.len();
    let one = |r: Row| {
        let all = columns.iter().zip(r).filter(|(_, v)| !of_documents || v.is_some());
        all.map(|(c, v)| format!("{c}: {v:?}")).collect()
    };
    Ok(rows.into_iter().map(one).collect())
}
/// Checks that a filter shows `n` rows, exactly as they are in the table, in every way in which the page asks for them.
fn shows(db: &mut dyn Driver, t: &Table, filter: &str, n: usize) {
    let w = Window { filter: Some(filter.into()), ..Window::default() };
    let everything = cells(db, t, &Window::default()).unwrap();
    let some = cells(db, t, &w).unwrap_or_else(|e| panic!("{filter}: {e}"));
    assert_eq!(some.len(), n, "{filter}");
    let mut rest = everything.iter();
    assert!(some.iter().all(|r| rest.any(|e| e == r)), "{filter} shows other cells or another order: {some:?}\n{everything:?}");
    assert_eq!(cells(db, t, &Window { back: true, ..w.clone() }).unwrap(), some, "{filter}, from the end");
    assert_eq!(db.matching(t, &w).unwrap(), n as u64, "{filter}, counted");
}
/// The ways in which a statement could get out of a filter. Some of them are fine, but none may change anything.
fn ways(statement: &str) -> Vec<String> {
    vec![
        statement.to_string(),
        format!("1=1); {statement}; --"),
        format!("1=1)\n; {statement} --"),
        format!("1=1) union {statement} --"),
        format!("({statement}) is not null"),
        format!("exists ({statement})"),
        format!("1=1 /* ) */; {statement}"),
    ]
}

const MANY: &str =
    "insert into rows select i, case i % 3 when 0 then 'Apple' when 1 then 'Pear' else 'PEAR' end, i / 10.0, null, null from";

#[test]
fn a_filter_for_sqlite_reads_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    let c = rusqlite::Connection::open(&file).unwrap();
    c.execute_batch(&format!(
        "create table rows (id integer primary key, kind text, kilos real, raw blob, odd);
         {MANY} (with recursive n(i) as (select 1 union all select i + 1 from n where i < 60) select i from n);
         insert into rows values (100, 'It''s', 1.0, x'00ff', 5), (101, null, 1e300, x'', '5'), (102, '', null, null, x'35');
         create table plain (a, b); insert into plain select id, kind from rows; create view seen as select kind, kilos from rows;"
    ))
    .unwrap();
    let mut db = Sqlite::connect(&file, false).unwrap();
    let t = table(&mut db, "rows");
    for (filter, n) in [
        ("kilos > 5", 11),
        ("id >= 100", 3),
        ("kind = 'Apple' and id < 31;", 10),
        ("kind like 'pear' -- both of them", 40),
        ("kind is null or kind = 'It''s'", 2),
        ("id in (select tree from (select 5 as tree union select 100))", 2),
        ("id between 1 and 60 /* all */", 60),
        ("false", 0),
        ("  ", 63),
    ] {
        shows(&mut db, &t, filter, n);
    }
    let plain = table(&mut db, "plain");
    shows(&mut db, &plain, "a > 50", 13);
    // A view has no key and no places, and is longer than one window.
    let seen = table(&mut db, "seen");
    shows(&mut db, &seen, "kilos > 1", 51);
    shows(&mut db, &seen, "", 63);
    // An open comment swallows whatever stands behind a condition. Then nothing may run without its limit.
    for swallows in ["1) /*", "1=1) order by 1 /*", "1) union all select * from rows /*"] {
        let w = Window { filter: Some(swallows.into()), limit: 5, ..Window::default() };
        assert!(db.rows(&t, &w).is_err(), "{swallows}");
    }
    // A place for a value that nobody has given. It must not become the value that we give ourselves.
    for open in ["id = ?", "id = ?1", "id = :a", "id = @a"] {
        let w = Window { filter: Some(open.into()), limit: 5, ..Window::default() };
        assert!(db.rows(&t, &w).is_err() && db.matching(&t, &w).is_err(), "{open}");
    }
    let sorted = Window { filter: Some("kind = 'Apple'".into()), sort: Some(("kilos".into(), true)), ..Window::default() };
    assert_eq!(walk(&mut db, &t, &sorted).unwrap()[0][0].as_deref(), Some("60"));
    let both = Window { filter: Some("id < 10".into()), find: Some("pear".into()), ..Window::default() };
    assert_eq!((walk(&mut db, &t, &both).unwrap().len(), db.matching(&t, &both).unwrap()), (6, 6));
    assert!(walk(&mut db, &t, &Window { filter: Some("kilo > 5".into()), ..Window::default() }).unwrap_err().contains("kilo"));
    let other = dir.path().join("other.db").display().to_string();
    let before = std::fs::read(&file).unwrap();
    for s in [
        "delete from rows",
        "delete from rows returning id",
        "drop table rows",
        "pragma user_version = 7",
        "vacuum",
        "select load_extension('x')",
    ]
    .into_iter()
    .chain([format!("attach '{other}' as x").as_str(), format!("vacuum into '{other}'").as_str()])
    {
        for way in ways(s) {
            let w = Window { filter: Some(way), limit: 5, ..Window::default() };
            let _ = (db.rows(&t, &w), db.matching(&t, &w));
        }
    }
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(!std::path::Path::new(&other).exists());
    assert_eq!(db.rows(&t, &Window { limit: 5, ..Window::default() }).unwrap().rows.len(), 5, "it still works");
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_filter_for_postgresql_reads_and_nothing_else() {
    let c = Container::postgres("orchard_dev", &[]);
    c.psql(
        "orchard_dev",
        r#"create table rows (id int primary key, kind text, kilos numeric(8,1), day timestamptz, more jsonb, yes bool, code char(5), list int[], raw bytea, place inet, net cidr, spans interval, dots point);
           insert into rows select i, case i % 3 when 0 then 'Apple' when 1 then 'Pear' else 'PEAR' end, i / 10.0, now(), '{"a": [1, null]}', i % 2 = 0, 'ab', '{1,null}', '\x00ff', '10.0.0.1', '10.0.0.0/8', '1 day 2 hours', '(1,2)'
             from generate_series(1, 60) i"#,
    );
    c.psql("orchard_dev", "insert into rows (id, kind) values (100, 'It''s'), (101, null); create table plain as select id, kind from rows; create view seen as select kind, kilos from rows;
        create table visits (page text); insert into visits values ('/'); create sequence counter; create role ann login;
        create function writes() returns int language plpgsql as $$ begin delete from visits; return 1; end $$;
        grant select on all tables in schema public to ann; grant insert, update, delete on visits to ann; grant usage on sequence counter to ann");
    let state = || {
        c.psql("orchard_dev", "select (select count(*) from rows), (select count(*) from visits), (select count(*) from pg_class), (select last_value from counter), (select count(*) from pg_replication_slots)")
    };
    let before = state();
    for user in ["postgres", "ann"] {
        let a = Address::read(&format!("postgres://{user}@localhost:{}/orchard_dev?schema=public", c.port)).unwrap();
        let mut db = Postgres::connect(&a, &Way::default()).unwrap();
        let t = table(&mut db, "rows");
        for (filter, n) in [
            ("kilos > 5", 10),
            ("kind ilike 'pear' and yes -- both", 20),
            ("kind = 'It''s';", 1),
            ("more->'a'->>0 = '1' and id <= 5", 5),
            ("day > now() - interval '1 day'", 60),
            ("id in (select id from plain where kind is null)", 1),
            ("code = 'ab' /* spaces don't count */ and 1 = any(list) and id < 4", 3),
            ("", 62),
        ] {
            shows(&mut db, &t, filter, n);
        }
        let plain = table(&mut db, "plain");
        shows(&mut db, &plain, "id > 50", 12);
        let seen = table(&mut db, "seen");
        shows(&mut db, &seen, "kilos > 5", 10);
        shows(&mut db, &seen, "", 62);
        // A lock would outlive the question, and a migration elsewhere would wait for it.
        let w = Window { filter: Some("pg_advisory_lock(42) is not null".into()), limit: 3, ..Window::default() };
        assert!(db.rows(&t, &w).is_ok() && db.matching(&t, &w).is_ok());
        assert_eq!(c.psql("orchard_dev", "select count(*) from pg_locks where locktype = 'advisory'"), "0", "{user} leaves a lock");
        let sorted = Window {
            filter: Some("kind = 'Apple'".into()),
            sort: Some(("kilos".into(), true)),
            find: Some("app".into()),
            ..Window::default()
        };
        assert_eq!((walk(&mut db, &t, &sorted).unwrap()[0][0].as_deref(), db.matching(&t, &sorted).unwrap()), (Some("60"), 20));
        assert!(walk(&mut db, &t, &Window { filter: Some("kilo > 5".into()), ..Window::default() }).unwrap_err().contains("kilo"));
        for s in [
            "delete from visits returning 1",
            "commit",
            "rollback; delete from visits",
            "drop table visits",
            "select writes()",
            "select nextval('counter')",
            "select set_config('transaction_read_only', 'off', true)::int + writes()",
            "copy (select 1) to program 'touch /tmp/was_here'",
            "select length(pg_read_file('/etc/passwd'))",
            "select set_config('role', 'none', true), pg_create_physical_replication_slot('was_here', true)",
            "select * into copied from visits",
            "reset all",
            "set default_transaction_read_only = off",
        ] {
            for way in ways(s) {
                let w = Window { filter: Some(way.clone()), limit: 5, ..Window::default() };
                let (rows, n) = (db.rows(&t, &w), db.matching(&t, &w));
                // PostgreSQL never runs what stands in the list of an `exists`, so that one reads nothing.
                if s.contains("pg_read_file") && !way.starts_with("exists") {
                    assert!(rows.is_err() && n.is_err(), "{user} may read the server's files with {way}");
                }
                assert_eq!(db.ask("select 1", 1).unwrap().rows.len(), 1, "the connection still works after: {way}");
            }
        }
    }
    assert_eq!(c.psql("orchard_dev", "select exists (select pg_read_file('/there/is/none'))"), "t", "nothing was read for this");
    assert_eq!(state(), before);
    assert_eq!(c.run(&["sh", "-c", "ls /tmp/was_here 2>/dev/null | wc -l"]).trim(), "0");
}

/// A server starts to read a large table where the last reader stopped, and reads it with several processes. A view has nothing by which its
/// rows could be told apart, so they have to come in the same order each time.
#[test]
#[ignore = "needs Docker"]
fn with_docker_a_view_of_postgresql_has_every_row_once() {
    let c = Container::postgres("orchard_dev", &[]);
    // Larger than a quarter of what the server keeps in its memory, because only then it does so.
    c.psql(
        "orchard_dev",
        "alter database orchard_dev set min_parallel_table_scan_size = 0; alter database orchard_dev set parallel_setup_cost = 0; alter database orchard_dev set parallel_tuple_cost = 0;
         create table harvests as select i as id, 'some picker ' || i as picker, repeat('x', 220) as note from generate_series(1, 150000) i; analyze harvests;
         create view seen as select id, picker from harvests where id > 0; create view sums as select id % 9000 as tree, count(*) as n from harvests group by 1;
         create role ann login; grant select on all tables in schema public to ann",
    );
    for user in ["postgres", "ann"] {
        let a = Address::read(&format!("postgres://{user}@localhost:{}/orchard_dev?schema=public", c.port)).unwrap();
        let mut db = Postgres::connect(&a, &Way::default()).unwrap();
        for (view, filter, n) in [("seen", None, 150_000), ("seen", Some("id > 50000"), 100_000), ("sums", None, 9000)] {
            let t = table(&mut db, view);
            let (mut seen, mut after) = (std::collections::BTreeSet::new(), vec![]);
            loop {
                // Somebody else reads the same table meanwhile, and stops somewhere.
                c.psql("orchard_dev", "select id from harvests limit 777");
                let w = Window { after, limit: 5000, filter: filter.map(String::from), ..Window::default() };
                let r = db.rows(&t, &w).unwrap();
                for row in &r.rows {
                    assert!(seen.insert(row[0].clone()), "{user}: {view} shows {:?} twice", row[0]);
                }
                if !r.more {
                    break;
                }
                after = vec![r.rows.last().unwrap().last().unwrap().clone().unwrap()];
            }
            assert_eq!(seen.len(), n, "{user}: {view} {filter:?}");
        }
    }
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_filter_for_mysql_reads_and_nothing_else() {
    std::thread::scope(|s| {
        for image in ["mysql:8.4", "mariadb:11.4"] {
            s.spawn(move || {
                let c = Container::mysql(image, "orchard", &[]);
                c.mysql_ask("orchard", "set global log_bin_trust_function_creators = 1;
                    create table n (i int primary key); insert into n with recursive x(i) as (select 1 union all select i + 1 from x where i < 60) select i from x;
                    create table `rows` (id int primary key, kind varchar(20) collate utf8mb4_bin, kilos decimal(8,1), at timestamp(3) null, more json, bits bit(5), raw varbinary(9), f float, e enum('a','b'));
                    insert into `rows` select i, case i % 3 when 0 then 'Apple' when 1 then 'Pear' else 'PEAR' end, i / 10.0, '2026-10-01 08:00:00.5', '{\"a\": [1, null]}', i % 32, x'00ff', 0.1, 'b' from n;
                    insert into `rows` (id, kind) values (100, 'It''s'), (101, null); create table plain as select id, kind from `rows`; create table visits (page varchar(9)); insert into visits values ('/');
                    create user ann identified by 's3cret'; grant all on orchard.* to ann;
delimiter //
create function sneaky() returns int deterministic modifies sql data begin delete from visits; return 1; end//");
                let truth = || (c.mysql_structure("orchard"), c.mysql_ask("orchard", "select (select count(*) from `rows`), (select count(*) from visits), @@global.max_connections"));
                let before = truth();
                for user in ["root", "ann"] {
                    let a = Address::read(&format!("mysql://{user}:s3cret@127.0.0.1:{}/orchard", c.port)).unwrap();
                    let mut db = Mysql::connect(&a, &Way::default()).unwrap();
                    let t = table(&mut db, "rows");
                    for (filter, n) in [
                        ("kilos > 5", 10),
                        ("kind = 'Apple' and id < 31;", 10),
                        ("lower(kind) = 'pear' -- both", 40),
                        ("kind = 'It''s' # and a comment", 1),
                        ("json_extract(more, '$.a[0]') = 1 and id <= 5", 5),
                        ("at = '2026-10-01 08:00:00.5'", 60),
                        ("id in (select id from plain where kind is null)", 1),
                        ("", 62),
                    ] {
                        shows(&mut db, &t, filter, n);
                    }
                    let plain = table(&mut db, "plain");
                    shows(&mut db, &plain, "id > 50", 12);
                    assert!(walk(&mut db, &t, &Window { filter: Some("kilo > 5".into()), ..Window::default() }).unwrap_err().contains("kilo"));
                    for s in [
                        "delete from visits", "commit", "rollback", "drop table visits", "select sneaky()", "set @@global.max_connections = 7",
                        "select 1 into outfile '/tmp/was_here'", "select get_lock('orchard', 0)", "create table x (a int)", "start transaction read write",
                    ] {
                        for way in ways(s) {
                            let w = Window { filter: Some(way), limit: 5, ..Window::default() };
                            let _ = (db.rows(&t, &w), db.matching(&t, &w));
                        }
                    }
                    assert_eq!(db.rows(&t, &Window { limit: 5, ..Window::default() }).unwrap().rows.len(), 5, "{image} {user} still works");
                    assert_eq!(c.mysql_ask("orchard", "select is_free_lock('orchard')"), "1", "nothing is left in the session");
                }
                assert_eq!(truth(), before, "{image}");
                assert_eq!(c.run(&["sh", "-c", "ls /tmp/was_here 2>/dev/null | wc -l"]).trim(), "0");
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_filter_for_mongodb_reads_and_nothing_else() {
    let c = Container::mongo("mongo:8.0", false, &[], &[]);
    c.mongo_ask("orchard_dev", "db.trees.insertMany([...Array(60).keys()].map((n) => ({_id: n + 1, kind: ['Pear', 'PEAR', 'Apple'][n % 3], kilos: Double((n + 1) / 10), size: {height: n}, at: new Date(1e12)}))); db.trees.insertMany([{_id: 'x', odd: null}, {_id: ObjectId(), kind: \"It's\"}]); db.createView('seen', 'trees', [{$project: {_id: 0, kind: 1, kilos: 1}}])");
    let truth = || c.mongo_ask("orchard_dev", "EJSON.stringify([db.getCollectionNames().sort(), db.trees.find().toArray()])");
    let before = truth();
    let mut db = Mongo::connect(&Address::read(&format!("mongodb://localhost:{}/orchard_dev", c.port)).unwrap(), &Way::default()).unwrap();
    let t = table(&mut db, "trees");
    for (filter, n) in [
        ("{kilos: {$gt: 5}}", 10),
        ("kind: 'Apple', _id: {$lt: 31}", 10),
        ("{kind: /pear/i};", 40),
        ("{\"size.height\": {$in: [1, 2]}} // two of them", 2),
        ("{at: new Date(1000000000000), $or: [{_id: 1}, {_id: 2}]}", 2),
        ("{odd: null, kind: {$exists: false}}", 1),
        ("{$expr: {$gt: ['$kilos', 5.5]}}", 5),
        ("{$where: 'this._id > 58'}", 2),
        ("{}", 62),
    ] {
        shows(&mut db, &t, filter, n);
    }
    let seen = table(&mut db, "seen");
    shows(&mut db, &seen, "{kilos: {$gt: 5}}", 10);
    let both = Window {
        filter: Some("{_id: {$lt: 10}}".into()),
        find: Some("pear".into()),
        sort: Some(("kilos".into(), true)),
        ..Window::default()
    };
    assert_eq!((walk(&mut db, &t, &both).unwrap().len(), db.matching(&t, &both).unwrap()), (6, 6));
    // Whoever saves this has to know that something is missing.
    assert!(!db.rows(&t, &Window { limit: 100, ..Window::default() }).unwrap().cut);
    c.mongo_ask("orchard_dev", "db.trees.insertOne({_id: 'long', note: 'x'.repeat(30000)})");
    assert!(db.rows(&t, &Window { limit: 100, ..Window::default() }).unwrap().cut);
    c.mongo_ask("orchard_dev", "db.trees.deleteOne({_id: 'long'})");
    for bad in [
        "{kilos: {$gtt: 5}}",
        "[1]",
        "{kind: ",
        "kilos > 5",
        "{}).limit(1",
        "{$out: 'stolen'}",
        "{$where: 'db.trees.drop()'}",
        "{$where: function() { db.trees.deleteMany({}); return true }}",
    ] {
        let w = Window { filter: Some(bad.into()), limit: 5, ..Window::default() };
        assert!(db.rows(&t, &w).is_err() && db.matching(&t, &w).is_err(), "{bad}");
    }
    assert_eq!(truth(), before);
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_filter_for_redis_is_a_pattern() {
    let c = Container::redis("redis:8-alpine", &[]);
    c.redis_ask("0", &["EVAL", "for i = 1, 60 do redis.call('set', 'tree:' .. i, i) end; for _, k in ipairs({'pear', 'pEar', 'pier', 'p*ar', 'a[b', 'hello', 'hallo', 'hxllo', 'hllo', 'a-b', '^x'}) do redis.call('set', k, 1) end", "0"]);
    let mut db = Redis::connect(&Address::read(&format!("redis://localhost:{}/0", c.port)).unwrap(), &Way::default()).unwrap();
    let t = table(&mut db, "keys");
    // The server itself is the judge.
    for pattern in [
        "*",
        "tree:*",
        "tree:?",
        "tree:[1-3]?",
        "p*r",
        "p[eE]ar",
        "p\\*ar",
        "h[^e]llo",
        "h?llo",
        "h*llo",
        "*5",
        "*:*0",
        "a\\[b",
        "a[b",
        "[a-z]-b",
        "\\^x",
        "[^x",
        "",
        "nothing",
        "**r",
        "tree:[^1-5]*",
    ] {
        let want = if pattern.is_empty() { 71 } else { c.redis_ask("0", &["KEYS", pattern]).lines().filter(|l| !l.is_empty()).count() };
        shows(&mut db, &t, pattern, want);
    }
    let cut = |db: &mut Redis, name: &str| db.rows(&t, &Window { limit: 9, filter: Some(name.into()), ..Window::default() }).unwrap().cut;
    c.redis_ask("0", &["EVAL", "for i = 1, 300 do redis.call('rpush', 'long:list', i); redis.call('sadd', 'long:set', i); redis.call('zadd', 'long:zset', i, i); redis.call('hset', 'long:hash', i, string.rep('x', 100)); redis.call('xadd', 'long:stream', '*', 'a', i) end; redis.call('set', 'long:text', string.rep('x', 30000)); redis.call('rpush', 'short:list', 1)", "0"]);
    for name in ["long:list", "long:set", "long:zset", "long:hash", "long:stream", "long:text"] {
        assert!(cut(&mut db, name), "{name}");
    }
    assert!(!cut(&mut db, "short:*") && !cut(&mut db, "tree:1*"));
}
