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
