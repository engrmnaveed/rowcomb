//! What goes out of a table and comes back is the same table, for each type of each family. The database itself says so. And if one row
//! doesn't fit, nothing is there afterwards that wasn't there before.
use rowcomb_app::{
    App,
    bring::Into,
    data::Who,
    save::{What, Wish},
};
use rowcomb_testing::Container;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Farm(tempfile::TempDir);
impl Farm {
    fn new(address: &str) -> Farm {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".env"), format!("DATABASE_URL={address}\n")).unwrap();
        Farm(dir)
    }
    fn app(&self) -> App {
        let shell = [
            ("ROWCOMB_HOME", self.0.path().join("home").to_string_lossy().into_owned()),
            ("PATH", std::env::var("PATH").unwrap_or_default()),
        ];
        App::new(self.0.path().to_path_buf(), shell.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).unwrap()
    }
    fn name(&self) -> String {
        self.app().list().unwrap().json["databases"][0]["name"].as_str().unwrap().into()
    }
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }
    fn save(&self, table: &str, file: &str) -> PathBuf {
        let path = self.0.path().join(file);
        self.app()
            .save_file(&self.name(), &What::Table(table, Wish::default()), &path, true, Who::Person, &mut |_| {})
            .unwrap_or_else(|e| panic!("{table} to {file}: {e}"));
        path
    }
    fn bring(&self, file: &Path, into: &Into) -> Result<Value, String> {
        self.app().bring(&self.name(), file, into, &[])
    }
}

/// Saves `odd`, brings it into `again`, and asks the database whether both are the same. `sum` sums up a whole table with its types, and
/// `empty` empties `again`.
fn there_and_back(name: &str, f: &Farm, files: &[&str], sum: &dyn Fn(&str) -> String, empty: &dyn Fn()) {
    for file in files {
        let path = f.save("odd", file);
        empty();
        assert_ne!(sum("odd"), sum("again"), "{name}: they differ before");
        let said =
            f.bring(&path, &Into::Table("again")).unwrap_or_else(|e| panic!("{name} {file}: {e}\n{}", fs::read_to_string(&path).unwrap()));
        let (was, is) = (sum("odd"), sum("again"));
        let other: Vec<_> = was.lines().zip(is.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(was, is, "{name} {file}: {said}, {other:?}");
    }
}
/// A file whose last row doesn't fit, into a table that is there and into a new one. `count` says how many rows and tables there are.
fn all_or_nothing(name: &str, f: &Farm, count: &dyn Fn() -> String) {
    let mut text = "id,kind\n".to_string();
    (10_000..11_200).for_each(|i| text += &format!("{i},Pear\n"));
    let before = count();
    let why = f.bring(&f.file("bad.csv", &format!("{text}10007,Twice\n")), &Into::Table("trees")).unwrap_err();
    assert!(why.contains("nothing was written"), "{name}: {why}");
    assert!(why.contains("Row 1201") || name == "MongoDB", "{name}: {why}");
    assert_eq!(count(), before, "{name}: nothing is there");
    let why = f.bring(&f.file("bad2.csv", &format!("{text}10007,Twice\n")), &Into::New("fresh", None));
    assert!(why.is_err(), "{name}: {why:?}");
    assert_eq!(count(), before, "{name}: not even the new table");
    let why = f.bring(&f.file("bad3.csv", "id,kind\n1,\"never"), &Into::New("fresh", None)).unwrap_err();
    assert!(why.contains("never ends"), "{name}: {why}");
    assert_eq!(count(), before, "{name}");
    // And one that fits, which can be rolled back.
    let done = f.bring(&f.file("good.csv", &text), &Into::New("fresh", None)).unwrap();
    assert_eq!((done["rows"].as_u64(), done["table"].as_str()), (Some(1200), Some("fresh")), "{name}");
    assert_ne!(count(), before, "{name}");
    let app = f.app();
    let d = app.fresh(&f.name()).unwrap();
    let c = app.store(&d).find(done["before"]["id"].as_str().unwrap()).unwrap();
    let changes = app.changes_for_page(&f.name(), None, Some(&c.id), 5).unwrap();
    assert!(changes["tables"].as_array().unwrap().iter().any(|t| t["table"] == "fresh"), "{name}: {changes}");
    let seen = changes["seen"].as_str().unwrap().to_string();
    app.roll_back(&d, &c, &rowcomb_memory::What::Everything, Some(&seen)).unwrap();
    assert_eq!(count(), before, "{name}: rolled back");
}

const TEXTS: [&str; 21] = [
    "",
    " ",
    "Apple",
    "It's",
    "a \"b\"",
    "back\\slash",
    "\\x41",
    "\\t5",
    "\\N",
    "5",
    "05",
    "1e3",
    "null",
    "NULL",
    "true",
    ",;",
    "two\nlines",
    "\r\n",
    "Äpfel 🍎",
    "$1",
    "{x}",
];
fn one(t: &str) -> String {
    format!("'{}'", t.replace('\'', "''"))
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_rows_of_postgresql_go_out_and_come_back() {
    let c = Container::postgres("orchard_dev", &[]);
    let shape = "(id int primary key, t text, r real, d double precision, n numeric, b bool, raw bytea, j json, jb jsonb, code char(5), day date, at timestamptz, plain timestamp, list text[], nums int[], ip inet, span interval, dots point, u uuid, big bigint, \"Odd \"\"Name\" text, twice int generated always as (id * 2) stored)";
    let texts = TEXTS.iter().enumerate().map(|(i, t)| format!("({}, {})", i + 1, one(t))).collect::<Vec<_>>().join(", ");
    c.psql("orchard_dev", &format!("create table odd {shape}; create table again {shape}; insert into odd (id, t) values {texts};
        insert into odd (id, r, d, n, b, raw, j, jb, code, day, at, plain, list, nums, ip, span, dots, u, big, \"Odd \"\"Name\") values
        (101, 0.1, 0.1, 0.10, true, '\\x00ff5c27', '{{\"a\": [1, \"it''s\"]}}', '{{\"a\": 12345678901234567890}}', 'ab', '2026-10-01', '2026-10-01 08:00:00.123456+02', '2026-10-01 08:00', '{{a,\"b c\",null}}', '{{1,2}}', '10.0.0.1', '1 day 02:03:04', '(1,2.5)', 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', 9223372036854775807, 'x'),
        (102, 1e20, 1e300, 12345678901234567890.123, false, '', '[]', '\"5\"', '', '0044-03-15 BC', '1999-12-31', 'infinity', '{{}}', '{{}}', '10.0.0.0/8', '-1 mon', '(0,0)', null, -5, ''),
        (103, 'NaN', 'Infinity', 'NaN', null, null, 'null', 'null', null, 'infinity', '-infinity', null, null, null, '::1', '0', null, null, 0, null);
        create table trees (id serial primary key, kind text unique); insert into trees (kind) values ('Apple'); analyze"));
    let f = Farm::new(&format!("postgres://postgres:s3cret@localhost:{}/orchard_dev", c.port));
    // Text of the whole row, because some types can't be compared.
    let sum = |t: &str| c.psql("orchard_dev", &format!("select count(*), md5(string_agg(x::text, '|' order by id)) from {t} x"));
    // The computed column can't be written, so it has to be left out.
    let path = f.save("odd", "whole.csv");
    let why = f.bring(&path, &Into::Table("again")).unwrap_err();
    assert!(why.contains("twice") && why.contains("Leave it out"), "{why}");
    for file in ["odd.csv", "odd.json"] {
        let path = f.save("odd", file);
        c.psql("orchard_dev", "truncate again");
        f.app()
            .bring(&f.name(), &path, &Into::Table("again"), &["twice".into()])
            .unwrap_or_else(|e| panic!("{file}: {e}\n{}", fs::read_to_string(&path).unwrap()));
        assert_eq!(sum("odd"), sum("again"), "{file}\n{}", fs::read_to_string(&path).unwrap());
    }
    c.psql("orchard_dev", "drop table odd, again; alter table trees drop constraint trees_kind_key");
    all_or_nothing("PostgreSQL", &f, &|| {
        c.psql("orchard_dev", "select (select count(*) from trees), (select count(*) from pg_class where relkind = 'r' and relnamespace = 'public'::regnamespace)")
    });
    // Rows that come with their numbers don't get in the way of the next one.
    f.bring(&f.file("more.json", "[{\"id\": 500, \"kind\": \"Fig\"}]"), &Into::Table("trees")).unwrap();
    assert_eq!(c.psql("orchard_dev", "insert into trees (kind) values ('Plum') returning id"), "501");
    // A new table gets types that hold every value, and the person can choose others.
    let odd = f.file(
        "types.csv",
        "id,day,at,yes,part,code,long number,note\n1,2026-10-01,2026-10-01 08:00:00,true,1.50,007,12345678901234567890,\n2,,,,,x,1,\"\"\n",
    );
    let look = f.app().look_at_file(&f.name(), &odd, &Into::New("types", None), &[]).unwrap();
    assert_eq!(
        (look["rows"].as_u64(), look["first"][0][5].as_str(), look["first"][1][7].as_str(), look["first"][0][7].is_null()),
        (Some(2), Some("007"), Some(""), true),
        "{look}"
    );
    let made = look["statement"].as_str().unwrap();
    for want in [
        "\"id\" bigint primary key",
        "\"day\" date",
        "\"at\" timestamp",
        "\"yes\" boolean",
        "\"part\" numeric",
        "\"code\" text not null",
        "\"long number\" numeric not null",
    ] {
        assert!(made.contains(want), "{want} isn't in {made}");
    }
    f.bring(
        &odd,
        &Into::New(
            "types",
            Some("create table types (id int, day text, at text, yes text, part text, code text, \"long number\" text, note text)"),
        ),
    )
    .unwrap();
    assert_eq!(c.psql("orchard_dev", "select note is null, part from types where id = 1"), "t|1.50");
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_rows_of_mysql_and_mariadb_go_out_and_come_back() {
    std::thread::scope(|s| {
        for image in ["mysql:8.4", "mariadb:11.4"] {
            s.spawn(move || {
                let c = Container::mysql(image, "orchard_dev", &[]);
                let text = |t: &str| one(&t.replace('\\', "\\\\"));
                let shape = "(id int primary key, t varchar(40) character set utf8mb4 collate utf8mb4_bin, f float, d double, n decimal(30,3), yes tinyint(1), raw varbinary(9), blobs blob, bits bit(8), j json, day date, at datetime(6), y year, e enum('int','b c'), some set('a','b'), big bigint unsigned, `Odd ``Name` text)";
                let texts = TEXTS.iter().enumerate().map(|(i, t)| format!("({}, {})", i + 1, text(t))).collect::<Vec<_>>().join(", ");
                c.mysql_ask("orchard_dev", &format!("create table odd {shape}; create table again {shape}; insert into odd (id, t) values {texts};
                    insert into odd (id, f, d, n, yes, raw, blobs, bits, j, day, at, y, e, some, big, `Odd ``Name`) values
                    (101, 0.1, 0.1, 0.1, 1, x'00ff5c27', x'00', 5, '{{\"a\": [1, \"it''s\"]}}', '2026-10-01', '2026-10-01 08:00:00.123456', 2026, 'int', 'a,b', 18446744073709551615, 'x'),
                    (102, 1e20, 1e300, 12345678901234567890.123, 0, '', '', 0, '[]', '1000-01-01', '1999-12-31', 1901, 'b c', '', 5, '');
                    create table trees (id int primary key auto_increment, kind varchar(20)); insert into trees (kind) values ('Apple')"));
                let f = Farm::new(&format!("mysql://root:s3cret@localhost:{}/orchard_dev", c.port));
                let sum = |t: &str| c.mysql_ask("orchard_dev", &format!("checksum table {t}")).split_whitespace().last().unwrap().to_string();
                there_and_back(image, &f, &["odd.csv", "odd.json"], &sum, &|| drop(c.mysql_ask("orchard_dev", "truncate again")));
                c.mysql_ask("orchard_dev", "drop table odd, again");
                all_or_nothing(image, &f, &|| c.mysql_ask("orchard_dev", "select (select count(*) from trees), (select count(*) from information_schema.tables where table_schema = 'orchard_dev')"));
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_documents_of_mongodb_go_out_and_come_back() {
    for set in [false, true] {
        let c = Container::mongo("mongo:8.0", set, &[], &[]);
        let texts = serde_json::to_string(&TEXTS).unwrap();
        c.mongo_ask("orchard_dev", &format!("const more = [5, 0.1, -5, true, false, null, new Date('2026-10-01T08:00:00.123Z'), ObjectId('65a1b2c3d4e5f60718293a4b'), '65a1b2c3d4e5f60718293a4b', '2026-10-01T08:00:00Z', Long('5'), Long('9223372036854775807'), Decimal128('1.10'), BinData(0, 'AP9c'), /a.b/i, [], {{}}, [1, 'x', {{a: Long('1')}}], NaN, Infinity, Timestamp(5, 1), MinKey()];
            db.odd.insertMany([...{texts}, ...more].map((v, i) => ({{_id: i + 1, v, 'odd name': v}})).concat([{{_id: 'a'}}, {{_id: ObjectId(), only: {{here: 1}}}}]));
            db.createCollection('again'); db.trees.insertOne({{_id: 1, kind: 'Apple'}})"));
        let f = Farm::new(&format!("mongodb://localhost:{}/orchard_dev", c.port));
        let sum = |t: &str| {
            c.mongo_ask("orchard_dev", &format!("db.getCollection('{t}').find().sort({{_id: 1}}).toArray().map((d) => EJSON.stringify(d, {{relaxed: false}})).join('\\n')"))
        };
        there_and_back("MongoDB", &f, &["odd.json", "odd.csv"], &sum, &|| drop(c.mongo_ask("orchard_dev", "db.again.deleteMany({})")));
        c.mongo_ask("orchard_dev", "db.odd.drop(); db.again.drop()");
        // A field with this name is its key here.
        let mut text = "_id,kind\n".to_string();
        (10_000..11_200).for_each(|i| text += &format!("{i},Pear\n"));
        let count = || c.mongo_ask("orchard_dev", "db.trees.countDocuments() + ' ' + db.getCollectionNames().sort()");
        for (bad, what) in [("10007,Twice", "in the file"), ("1,Mine", "there before")] {
            let why = f.bring(&f.file("bad.csv", &format!("{text}{bad}\n")), &Into::Table("trees")).unwrap_err();
            assert!(why.contains("nothing was written"), "{what}: {why}");
            assert_eq!(count(), "1 trees", "set: {set}, {what}");
            assert_eq!(c.mongo_ask("orchard_dev", "db.trees.findOne().kind"), "Apple");
        }
        f.bring(&f.file("good.csv", &text), &Into::New("fresh", None)).unwrap();
        assert_eq!(c.mongo_ask("orchard_dev", "db.fresh.countDocuments({_id: {$type: 'int'}, kind: 'Pear'})"), "1200");
    }
}

/// The rows of a table that nobody could tell apart, saved while somebody changes them. Each of them has to be there exactly once.
fn once_each(name: &str, f: &Farm, table: &str, n: usize, sort: Option<(&str, bool)>, meanwhile: &dyn Fn()) {
    let path = f.0.path().join("busy.csv");
    let mut once = Some(meanwhile);
    let wish = Wish { sort: sort.map(|s| (s.0.to_string(), s.1)), ..Wish::default() };
    f.app()
        .save_file(&f.name(), &What::Table(table, wish), &path, true, Who::Person, &mut |_| {
            if let Some(m) = once.take() {
                m()
            }
        })
        .unwrap();
    assert!(once.is_none(), "{name}: nobody wrote meanwhile");
    let text = fs::read_to_string(&path).unwrap();
    let ids: std::collections::BTreeSet<&str> = text.lines().skip(1).filter_map(|l| l.split(',').next()).collect();
    assert_eq!((text.lines().count() - 1, ids.len()), (n, n), "{name}, sorted by {sort:?}");
}

/// A fault in the middle of a file, after enough rows for several statements.
fn nothing_after_a_break(name: &str, f: &Farm, count: &dyn Fn() -> String) {
    let (app, before) = (f.app(), count());
    let d = app.fresh(&f.name()).unwrap();
    let mut db = app.open(&d).unwrap();
    let t = rowcomb_drivers::Keep::tables(&mut *db).unwrap().into_iter().find(|t| t.name == "trees").unwrap();
    let mut n = 20_000;
    let id = if t.key == ["_id"] { "_id" } else { "id" };
    let why = db.bring(&t, &[id.into(), "kind".into()], &mut || {
        n += 1;
        if n > 21_300 {
            Err("The file breaks off".into())
        } else {
            Ok(Some(vec![Some(n.to_string()), Some(if id == "_id" { "\"Pear\"" } else { "Pear" }.into())]))
        }
    });
    assert!(why.unwrap_err().contains("breaks off"), "{name}");
    assert_eq!(count(), before, "{name}: nothing is there");
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_postgresql_loses_and_repeats_nothing() {
    let c = Container::postgres("orchard_dev", &[]);
    c.psql(
        "orchard_dev",
        "create table loose (id int, kind text); insert into loose select i, 'Apple' from generate_series(1, 30000) i;
        create view seen as select * from loose; create table trees (id int primary key, kind text); insert into trees values (1, 'Apple');
        create function skip() returns trigger language plpgsql as 'begin if new.id % 3 = 0 then return null; end if; return new; end';
        create table picky (id int primary key, kind text); create trigger skips before insert on picky for each row execute function skip();
        create schema app; create table app.fresh (id int); alter database orchard_dev set search_path = app, public",
    );
    let f = Farm::new(&format!("postgres://postgres:s3cret@localhost:{}/orchard_dev", c.port));
    let moves = || {
        drop(c.psql("orchard_dev", "update public.loose set kind = 'Pear' where id % 2 = 0; delete from public.loose where id between 29000 and 29500; insert into public.loose select i, 'New' from generate_series(40000, 40500) i"))
    };
    let again = || {
        drop(c.psql("orchard_dev", "truncate public.loose; insert into public.loose select i, 'Apple' from generate_series(1, 30000) i"))
    };
    once_each("PostgreSQL", &f, "loose", 30_000, None, &moves);
    again();
    once_each("PostgreSQL", &f, "loose", 30_000, Some(("kind", true)), &moves);
    again();
    once_each("PostgreSQL, a view", &f, "seen", 30_000, Some(("kind", false)), &moves);
    nothing_after_a_break("PostgreSQL", &f, &|| c.psql("orchard_dev", "select count(*) from trees"));
    // A trigger that leaves rows out is told.
    let done = f.bring(&f.file("p.csv", "id,kind\n1,a\n2,b\n3,c\n"), &Into::Table("picky")).unwrap();
    assert_eq!((done["rows"].as_u64(), done["left_out"].as_u64()), (Some(2), Some(1)), "{done}");
    // The new table goes again, and not one of the same name that this login sees first.
    let own = Some("create table public.fresh (id int primary key)");
    assert!(f.bring(&f.file("t.csv", "id\n1\n1\n"), &Into::New("public.fresh", own)).is_err());
    assert_eq!(c.psql("orchard_dev", "select to_regclass('app.fresh') is not null, to_regclass('public.fresh') is null"), "t|t");
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mysql_loses_and_repeats_nothing() {
    std::thread::scope(|s| {
        for image in ["mysql:8.4", "mariadb:11.4"] {
            s.spawn(move || {
                let c = Container::mysql(image, "orchard_dev", &[]);
                let fill = "insert into loose with recursive n as (select 1 i union all select i + 1 from n where i < 900) select i, 'Apple' from n; insert into loose select id + 900, kind from loose; insert into loose select id + 1800, kind from loose; insert into loose select id + 3600, kind from loose; insert into loose select id + 7200, kind from loose; ";
                c.mysql_ask("orchard_dev", &format!("create table loose (id int, kind varchar(20)); {fill}
                    create table trees (id int primary key, kind varchar(20)); insert into trees values (1, 'Apple');
                    create table sizes (size enum('small','large','a'), n int, flags set('x','a','b') not null, primary key (size, n, flags));
                    insert into sizes values ('small', 1, 'x'), ('small', 2, 'a'), ('small', 2, 'b'), ('large', 1, 'x,b'), ('large', 1, 'x,a'), ('a', 1, ''), ('a', 1, 'a,b'), ('a', 3, 'x')"));
                let f = Farm::new(&format!("mysql://root:s3cret@localhost:{}/orchard_dev", c.port));
                let moves = || drop(c.mysql_ask("orchard_dev", "update loose set kind = 'Pear' where id % 2 = 0; delete from loose where id between 14000 and 14200; insert into loose values (40000, 'New')"));
                once_each(image, &f, "loose", 14_400, None, &moves);
                c.mysql_ask("orchard_dev", &format!("truncate loose; {fill}"));
                once_each(image, &f, "loose", 14_400, Some(("kind", true)), &moves);
                nothing_after_a_break(image, &f, &|| c.mysql_ask("orchard_dev", "select count(*) from trees"));
                // Lists are sorted by their place and not by their letters, and no window may leave a row out because of that.
                let app = f.app();
                for limit in 1..4 {
                    let (mut all, mut after): (Vec<Value>, Vec<String>) = (vec![], vec![]);
                    loop {
                        let w = rowcomb_drivers::Window { after: after.clone(), limit, ..Default::default() };
                        let r = app.rows(&f.name(), "sizes", &w, Who::Person).unwrap().json;
                        let rows = r["rows"].as_array().unwrap().clone();
                        after = rows.last().map(|l| l.as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()).unwrap_or_default();
                        all.extend(rows);
                        if r["more"] != true {
                            break;
                        }
                    }
                    assert_eq!(all.len(), 8, "{image}, {limit} at once: {all:?}");
                }
                // Two that wait for each other. The server gives up all of ours, because the other one has written more. Then nothing of it may be
                // written, also not by trying its rows one by one.
                std::thread::scope(|s| {
                    let c = &c;
                    let theirs = "start transaction; insert into trees with recursive n as (select 1 i union all select i + 1 from n where i < 1000) select i + 50000, 'Theirs' from n; insert into trees with recursive n as (select 1 i union all select i + 1 from n where i < 1000) select i + 60000, 'Theirs' from n; insert into trees values (10900, 'Theirs'); select sleep(2); insert into trees values (10001, 'Theirs'); rollback";
                    s.spawn(move || c.mysql_ask("orchard_dev", theirs));
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let d = app.fresh(&f.name()).unwrap();
                    let mut db = app.open(&d).unwrap();
                    let t = rowcomb_drivers::Keep::tables(&mut *db).unwrap().into_iter().find(|t| t.name == "trees").unwrap();
                    let mut n = 9_999;
                    let why = db.bring(&t, &["id".into(), "kind".into()], &mut || {
                        n += 1;
                        if n == 10_501 {
                            std::thread::sleep(std::time::Duration::from_secs(3));
                        }
                        Ok((n < 11_200).then(|| vec![Some(n.to_string()), Some("Pear".into())]))
                    });
                    assert!(why.as_ref().is_err_and(|w| w.contains("given up all of it")), "{image}: {why:?}");
                });
                assert_eq!(c.mysql_ask("orchard_dev", "select count(*) from trees"), "1", "{image}");
            });
        }
    });
}

#[test]
fn rows_of_sqlite_go_out_and_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    let c = rusqlite::Connection::open(&file).unwrap();
    let shape = "(id integer primary key, t text, n numeric, i integer, r real, none, raw blob, \"Odd \"\"Name\" text)";
    let texts = TEXTS.iter().enumerate().map(|(i, t)| format!("({}, {}, {})", i + 1, one(t), one(t))).collect::<Vec<_>>().join(", ");
    c.execute_batch(&format!("create table odd {shape}; create table again {shape}; insert into odd (id, t, none) values {texts};
        insert into odd (id, n, i, r, none, raw) values (101, 5, 5, 5, 5, x'00ff'), (102, 0.1, 9223372036854775807, 1e300, 0.1, x''), (103, 'abc', 'abc', 'abc', 5.0, 'text'), (104, 12345678901234567890, -5, -0.5, x'35', 5);
        create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple')")).unwrap();
    let f = Farm::new(&format!("sqlite:///{}", file.display()));
    let sum = |t: &str| -> String {
        let columns = ["id", "t", "n", "i", "r", "none", "raw", "\"Odd \"\"Name\""].map(|c| format!("quote({c})")).join(" || ' ' || ");
        let mut s = c.prepare(&format!("select {columns} from {t} order by id")).unwrap();
        s.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect::<Vec<_>>().join("\n")
    };
    // Only JSON says of which type a value is in a column that has none.
    there_and_back("SQLite", &f, &["odd.json"], &sum, &|| c.execute_batch("delete from again").unwrap());
    c.execute_batch("update odd set none = null, raw = null").unwrap();
    there_and_back("SQLite", &f, &["odd.csv"], &sum, &|| c.execute_batch("delete from again").unwrap());
    c.execute_batch("drop table odd; drop table again").unwrap();
    all_or_nothing("SQLite", &f, &|| {
        c.query_row("select (select count(*) from trees) || ' ' || (select count(*) from sqlite_master)", [], |r| r.get::<_, String>(0))
            .unwrap()
    });

    // Texts of other programs that look like a mark, and what SQLite would keep less exactly.
    c.execute_batch("create table notes (id integer primary key, path text, n numeric)").unwrap();
    f.bring(&f.file("w.csv", "id,path,n\n1,\\temp\\apples,1.5\n2,\\textbf{Pear},2\n3,\\u0041,3\n"), &Into::Table("notes")).unwrap();
    f.bring(&f.file("w.json", r#"[{"id": 4, "path": "\\i5", "n": 4}]"#), &Into::Table("notes")).unwrap();
    let paths =
        c.query_row("select group_concat(path, ' ') from (select * from notes order by id)", [], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(paths, r"\temp\apples \textbf{Pear} \u0041 \i5");
    let why = f.bring(&f.file("w.csv", "id,path,n\n9,x,12345678901234567891\n"), &Into::Table("notes")).unwrap_err();
    assert!(why.contains("Nothing was written. Line 2") && why.contains("more digits"), "{why}");
    // A line that is too short is a text whose quotes are missing.
    let why = f.bring(&f.file("w.csv", "id,path,n\n7,two\nlines,5\n"), &Into::Table("notes")).unwrap_err();
    assert!(why.contains("Line 2") && why.contains("needs quotes"), "{why}");
    nothing_after_a_break("SQLite", &f, &|| c.query_row("select count(*) from trees", [], |r| r.get::<_, i64>(0)).unwrap().to_string());
    // A trigger that leaves rows out is told.
    c.execute_batch("create trigger some before insert on notes when new.id % 2 = 0 begin select raise(ignore); end").unwrap();
    let done = f.bring(&f.file("w.csv", "id,path,n\n11,a,1\n12,b,1\n13,c,1\n"), &Into::Table("notes")).unwrap();
    assert_eq!((done["rows"].as_u64(), done["left_out"].as_u64()), (Some(2), Some(1)));
    // Nobody's table is filled or dropped because it has another name now.
    let why = f.bring(&f.file("w.csv", "id\nx\n"), &Into::New("y", Some("alter table notes rename to y"))).unwrap_err();
    assert!(why.contains("something else than making one table"), "{why}");
    assert_eq!(c.query_row("select count(*) from y", [], |r| r.get::<_, i64>(0)).unwrap(), 6);
    assert!(f.app().record(9).unwrap().iter().any(|e| serde_json::to_string(e).unwrap().contains("rename to y")));
    // One without a key whose places can't be asked for under their usual name.
    c.execute_batch("drop table y; create table odd (rowid text, n int); with recursive n(i) as (select 1 union all select i + 1 from n where i < 60000) insert into odd select 'same', i from n").unwrap();
    let path = f.save("odd", "odd.csv");
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 60_001);
    let r = f.app().rows(&f.name(), "odd", &rowcomb_drivers::Window { limit: 5, ..Default::default() }, Who::Person).unwrap().json;
    assert_eq!((r["rows"].as_array().unwrap().len(), r["more"].as_bool()), (5, Some(true)));
    c.execute_batch("drop table odd").unwrap();

    // What is saved is only there once it is whole, and nothing is written over by accident.
    let app = f.app();
    let path = f.0.path().join("trees.csv");
    app.save_file(
        &f.name(),
        &What::Table("trees", Wish { filter: Some("id = 1".into()), ..Wish::default() }),
        &path,
        false,
        Who::Person,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "id,kind\r\n1,Apple\r\n");
    assert!(
        app.save_file(&f.name(), &What::Table("trees", Wish::default()), &path, false, Who::Person, &mut |_| {})
            .unwrap_err()
            .contains("--over")
    );
    let gone = f.0.path().join("none.csv");
    assert!(app.save_file(&f.name(), &What::Question("select * from nowhere"), &gone, false, Who::Person, &mut |_| {}).is_err());
    assert!(!gone.exists() && fs::read_dir(f.0.path()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains(".rowcomb-")));
    // Other names, other columns, and nothing in it.
    let why = f.bring(&f.file("x.csv", "id,colour\n9,red\n"), &Into::Table("trees")).unwrap_err();
    assert!(why.contains("no column colour") && why.contains("id, kind"), "{why}");
    assert!(app.bring(&f.name(), &f.file("x.csv", "ID,Colour\n9,red\n"), &Into::Table("trees"), &["Colour".into()]).unwrap()["rows"] == 1);
    for bad in ["", "id,kind\n", "[]", "id,id\n1,2\n"] {
        assert!(f.bring(&f.file("x.csv", bad), &Into::Table("trees")).is_err(), "{bad:?}");
    }
}
