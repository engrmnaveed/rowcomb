//! What a table is made of, as each database writes it. The proof is the database itself: these statements make the same table again.
use rowcomb_drivers::{Driver, Object, Table, Way, mongo::Mongo, mysql::Mysql, postgres::Postgres, sqlite::Sqlite};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;

fn table(db: &mut dyn Driver, name: &str) -> Table {
    db.tables().unwrap().into_iter().find(|t| t.shown() == name).unwrap_or_else(|| panic!("no {name}"))
}
/// What there is, as its kind and its short name.
fn told(all: &[Object]) -> Vec<String> {
    let mut all: Vec<_> = all.iter().map(|o| format!("{} {}", o.kind, o.short())).collect();
    all.sort();
    all
}
fn address(kind: &str, c: &Container, rest: &str) -> Address {
    Address::read(&format!("{kind}@127.0.0.1:{}/{rest}", c.port)).unwrap()
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_postgresql_tells_what_a_table_is_made_of() {
    let c = Container::postgres("orchard", &[]);
    c.psql(
        "orchard",
        r#"create schema "Old Farm";
        create table rows (id int primary key);
        create table "Trees" (id int generated always as identity primary key, row_id int not null references rows on delete cascade, "Kind of" text not null, height numeric check (height > 0), unique (row_id, "Kind of"));
        create index "by ""kind""" on "Trees" (lower("Kind of")) where height > 2;
        create function grow() returns trigger language plpgsql as 'begin return new; end';
        create trigger grown before update on "Trees" for each row execute function grow();
        comment on column "Trees".height is 'In metres';
        create table "Old Farm"."Trees" (id int); create index elsewhere on "Old Farm"."Trees" (id);
        create view tall as select id from "Trees" where height > 9;
        create type fruit as enum ('apple', 'pear');"#,
    );
    let mut db = Postgres::connect(&address("postgres://postgres:s3cret", &c, "orchard"), &Way::default()).unwrap();
    // The values of an enum stand apart from the table, in the order that they were given.
    c.psql("orchard", "create domain sweet as fruit; create table \"Bas ket\" (id int primary key, \"w hat\" fruit, two sweet, name text)");
    let basket = db.tables().unwrap().into_iter().find(|t| t.name == "Bas ket").unwrap();
    let all = vec!["apple".to_string(), "pear".to_string()];
    let mut choices = db.choices(&basket).unwrap();
    choices.sort();
    assert_eq!(choices, [("two".to_string(), all.clone()), ("w hat".to_string(), all)]);
    c.psql("orchard", "drop table \"Bas ket\"; drop domain sweet");
    let trees = table(&mut db, "Trees");
    let was = db.parts(&trees).unwrap();
    let mut own = told(&was);
    own.retain(|o| !o.starts_with("owner"));
    assert_eq!(
        own,
        [
            "comment \"Trees\".height",
            "constraint Trees_height_check",
            "constraint Trees_pkey",
            "constraint Trees_row_id_Kind of_key",
            "index by \"kind\"",
            "link Trees_row_id_fkey",
            "table Trees",
            "trigger grown"
        ]
    );
    // A table with the same name in another schema has its own.
    let old = table(&mut db, "Old Farm.Trees");
    assert!(told(&db.parts(&old).unwrap()).iter().any(|o| o.contains("elsewhere")));
    c.psql("orchard", r#"drop table "Trees" cascade"#);
    for o in &was {
        c.psql("orchard", &o.sql);
    }
    let again = table(&mut db, "Trees");
    assert_eq!(db.parts(&again).unwrap(), was, "it is the same table again");
    c.psql("orchard", r#"create view tall as select id from "Trees" where height > 9"#);
    let tall = table(&mut db, "tall");
    let view = db.parts(&tall).unwrap();
    assert!(view.iter().any(|o| o.kind == "view" && o.sql.contains("height > ")), "{view:?}");
    assert!(told(&db.objects().unwrap()).contains(&"type fruit".to_string()));
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mysql_and_mariadb_tell_what_a_table_is_made_of() {
    std::thread::scope(|s| {
        for image in ["mysql:8.4", "mariadb:11.4"] {
            s.spawn(move || {
                let c = Container::mysql(image, "orchard", &[]);
                c.mysql_ask(
                    "orchard",
                    "create table `rows` (id int primary key); \
                     create table `tr``ees` (id int primary key auto_increment, row_id int not null, `kind, of` varchar(20) not null comment 'KEY `x` (`y`),', height decimal(4,1), \
                        unique key `by, kind` (`kind, of`(5), row_id), key `odd``name` (height), fulltext key words (`kind, of`), \
                        constraint tall check (height > 0), constraint in_row foreign key (row_id) references `rows` (id) on delete cascade); \
                     create trigger grown before insert on `tr``ees` for each row set new.height = 1; \
                     create table other (id int); create trigger elsewhere before insert on other for each row set new.id = 1; \
                     create view high as select id from `tr``ees` where height > 9",
                );
                let mut db = Mysql::connect(&address("mysql://root:s3cret", &c, "orchard"), &Way::default()).unwrap();
                let trees = table(&mut db, "tr`ees");
                let was = db.parts(&trees).unwrap();
                assert_eq!(
                    told(&was),
                    ["constraint tall", "index by, kind", "index in_row", "index odd`name", "index words", "link in_row", "table tr`ees", "trigger grown"],
                    "{image}"
                );
                // Each index and rule alone, and then the whole table with its trigger. The index that a link needs can't go before the link.
                let alone = |o: &&Object| ["index", "constraint", "link"].contains(&o.kind.as_str()) && o.name != "`in_row`" || o.kind == "link";
                for o in was.iter().filter(alone) {
                    let what = match o.kind.as_str() {
                        "index" => "index",
                        "link" => "foreign key",
                        _ => "constraint",
                    };
                    c.mysql_ask("orchard", &format!("alter table `tr``ees` drop {what} {}", o.name));
                    assert_ne!(told(&db.parts(&trees).unwrap()), told(&was), "{image}: {} is gone", o.name);
                    c.mysql_ask("orchard", &o.sql);
                    assert_eq!(told(&db.parts(&trees).unwrap()), told(&was), "{image}: {}", o.sql);
                }
                let was = db.parts(&trees).unwrap();
                c.mysql_ask("orchard", "drop table `tr``ees`");
                for o in was.iter().filter(|o| ["table", "trigger"].contains(&o.kind.as_str())) {
                    c.mysql_ask("orchard", &o.sql);
                }
                assert_eq!(db.parts(&trees).unwrap(), was, "{image}: it is the same table again");
                let high = table(&mut db, "high");
                let view = db.parts(&high).unwrap();
                assert!(matches!(&view[..], [v] if v.kind == "view" && v.sql.contains("> 9")), "{image}: {view:?}");
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mongodb_tells_what_a_collection_is_made_of() {
    let c = Container::mongo("mongo:8.0", false, &[], &[]);
    c.mongo_ask(
        "orchard",
        r#"db.createCollection("trees", {validator: {height: {$gt: 0}}}); db.trees.createIndex({kind: 1, height: -1}, {name: "by kind", unique: true, partialFilterExpression: {height: {$gt: 2}}});
           db.other.createIndex({a: 1}); db.createView("tall", "trees", [{$match: {height: {$gt: 9}}}])"#,
    );
    let mut db = Mongo::connect(&Address::read(&format!("mongodb://127.0.0.1:{}/orchard", c.port)).unwrap(), &Way::default()).unwrap();
    let trees = table(&mut db, "trees");
    let was = db.parts(&trees).unwrap();
    assert_eq!(told(&was), ["index by kind", "table trees"]);
    c.mongo_ask("orchard", "db.trees.drop()");
    for o in &was {
        c.mongo_ask("orchard", &o.sql);
    }
    assert_eq!(db.parts(&trees).unwrap(), was, "it is the same collection again");
    let tall = table(&mut db, "tall");
    assert!(matches!(&db.parts(&tall).unwrap()[..], [v] if v.kind == "view" && v.sql.contains("$match")));
}

#[test]
fn sqlite_tells_what_a_table_is_made_of() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    let c = rusqlite::Connection::open(&file).unwrap();
    c.execute_batch(
        r#"create table "Tr""ees" (id integer primary key, kind text not null unique, height real check (height > 0));
           create index "by, kind" on "Tr""ees" (lower(kind)) where height > 2;
           create trigger grown after insert on "Tr""ees" begin select 1; end;
           create table other (id int); create index elsewhere on other (id);
           create view tall as select id from "Tr""ees" where height > 9;"#,
    )
    .unwrap();
    let mut db = Sqlite::connect(&file, false).unwrap();
    let trees = table(&mut db, "Tr\"ees");
    let was = db.parts(&trees).unwrap();
    assert_eq!(told(&was), ["index by, kind", "table Tr\"ees", "trigger grown"]);
    c.execute_batch(r#"drop table "Tr""ees""#).unwrap();
    for o in &was {
        c.execute_batch(&o.sql).unwrap();
    }
    assert_eq!(db.parts(&trees).unwrap(), was, "it is the same table again");
    let tall = table(&mut db, "tall");
    assert!(matches!(&db.parts(&tall).unwrap()[..], [v] if v.kind == "view" && v.sql.contains("> 9")));
}
