//! What Rowcomb says that a login may do, against what the server lets it do when it tries.
use rowcomb_drivers::{Driver, Rights, Way, mongo::Mongo, mysql::Mysql, postgres::Postgres, redis::Redis, sqlite::Sqlite};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;

fn told(db: &mut dyn Driver) -> Option<Rights> {
    let all = db.tables().unwrap();
    db.rights(&all).unwrap()
}
fn counts(db: &mut dyn Driver) -> (bool, usize, usize, usize) {
    told(db).map(|r| (r.all, r.tables, r.reads, r.changes)).unwrap()
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_postgresql_logins_are_told_apart() {
    let c = Container::postgres("orchard", &[]);
    c.psql(
        "orchard",
        "create table trees (id int); create table harvests (id int); create schema farm; create table farm.barns (id int);
         create role pickers; grant insert on harvests to pickers;
         create user reader password 's3cret'; grant select on trees to reader; grant select, insert on farm.barns to reader;
         create user picker password 's3cret' in role pickers; grant select on all tables in schema public to picker;
         create user nobody password 's3cret'",
    );
    let open = |who: &str| {
        Postgres::connect(&Address::read(&format!("postgres://{who}:s3cret@127.0.0.1:{}/orchard", c.port)).unwrap(), &Way::default())
            .unwrap()
    };
    // Without the right to use its schema, the rights to a table are worth nothing.
    for (who, want) in
        [("postgres", (true, 3, 3, 3)), ("reader", (false, 3, 1, 0)), ("picker", (false, 3, 2, 1)), ("nobody", (false, 3, 0, 0))]
    {
        let mut db = open(who);
        assert_eq!(counts(&mut db), want, "{who}");
        assert_eq!(told(&mut db).unwrap().login.as_deref(), Some(who));
        let may = |sql: &str| {
            c.run(&[
                "sh",
                "-c",
                &format!("PGPASSWORD=s3cret psql -h 127.0.0.1 -U {who} orchard -tAc \"{sql}\" >/dev/null 2>&1 && echo yes || echo no"),
            ])
        };
        let tries = |f: fn(&str) -> String| ["trees", "harvests", "farm.barns"].iter().filter(|t| may(&f(t)).trim() == "yes").count();
        assert_eq!(tries(|t| format!("select count(*) from {t}")), want.2, "{who} reads");
        assert_eq!(tries(|t| format!("insert into {t} values (1)")), want.3, "{who} writes");
    }
    assert!(open("postgres").server().unwrap().starts_with("PostgreSQL 1"), "{}", open("postgres").server().unwrap());
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mysql_and_mariadb_logins_are_told_apart() {
    std::thread::scope(|s| {
        for (image, name) in [("mysql:8.4", "MySQL 8.4"), ("mariadb:11.4", "MariaDB 11.4")] {
            s.spawn(move || {
                let c = Container::mysql(image, "orchard_dev", &[]);
                let maria = image.starts_with("mariadb");
                let role = if maria { "set default role pickers for picker" } else { "alter user picker default role pickers" };
                c.mysql_ask(
                    "orchard_dev",
                    &format!(
                        "create table trees (id int); create table harvests (id int); create view v as select 1 a; \
                         create user reader identified by 's3cret'; grant select on `orchard\\_dev`.* to reader; \
                         create role pickers; grant insert, select on orchard_dev.harvests to pickers; \
                         create user picker identified by 's3cret'; grant pickers to picker; {role}; \
                         create user columns identified by 's3cret'; grant select (id), update (id) on orchard_dev.trees to columns"
                    ),
                );
                let open = |who: &str| {
                    Mysql::connect(
                        &Address::read(&format!("mysql://{who}:s3cret@127.0.0.1:{}/orchard_dev", c.port)).unwrap(),
                        &Way::default(),
                    )
                    .unwrap()
                };
                assert_eq!(counts(&mut open("root")), (true, 2, 2, 2), "{image}");
                assert_eq!(counts(&mut open("reader")), (false, 2, 2, 0), "{image}");
                // A login only sees the tables for which it has some right.
                assert_eq!(counts(&mut open("picker")), (false, 1, 1, 1), "{image}: {:?}", told(&mut open("picker")));
                assert_eq!(counts(&mut open("columns")), (false, 1, 1, 1), "{image}");
                assert!(open("root").server().unwrap().starts_with(name), "{}", open("root").server().unwrap());
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mongodb_and_redis_logins_are_told_apart() {
    std::thread::scope(|s| {
        s.spawn(|| {
            let c = Container::mongo("mongo:8.0", false, &["-e", "MONGO_INITDB_ROOT_USERNAME=root", "-e", "MONGO_INITDB_ROOT_PASSWORD=s3cret"], &[]);
            let ask = |script: &str| c.run(&["mongosh", "-u", "root", "-p", "s3cret", "--authenticationDatabase", "admin", "--quiet", "orchard", "--eval", script]);
            // While it sets itself up, it starts twice.
            let root = Address::read(&format!("mongodb://root:s3cret@127.0.0.1:{}/orchard?authSource=admin", c.port)).unwrap();
            rowcomb_testing::wait_for("the login", || Mongo::connect(&root, &Way::default()).is_ok());
            ask("db.trees.insertOne({}); db.harvests.insertOne({}); \
                 db.createUser({user: 'reader', pwd: 's3cret', roles: ['read']}); db.createUser({user: 'writer', pwd: 's3cret', roles: ['readWrite']}); \
                 db.createRole({role: 'picks', privileges: [{resource: {db: 'orchard', collection: 'harvests'}, actions: ['insert', 'find']}, {resource: {db: 'orchard', collection: ''}, actions: ['listCollections']}], roles: []}); \
                 db.createUser({user: 'picker', pwd: 's3cret', roles: ['picks']})");
            let open = |who: &str, from: &str| {
                Mongo::connect(&Address::read(&format!("mongodb://{who}:s3cret@127.0.0.1:{}/orchard?authSource={from}", c.port)).unwrap(), &Way::default()).unwrap()
            };
            assert_eq!(counts(&mut open("root", "admin")), (false, 2, 2, 2));
            assert_eq!(counts(&mut open("reader", "orchard")), (false, 2, 2, 0));
            assert_eq!(counts(&mut open("writer", "orchard")), (false, 2, 2, 2));
            assert_eq!(counts(&mut open("picker", "orchard")), (false, 2, 1, 1));
            assert!(open("root", "admin").server().unwrap().starts_with("MongoDB 8.0"));
        });
        s.spawn(|| {
            let c = Container::redis("redis:8-alpine", &[]);
            c.redis_ask("0", &["set", "tree", "1"]);
            c.redis_ask("0", &["acl", "setuser", "looks", "on", ">s3cret", "~*", "+@read", "+@connection", "+info", "+scan"]);
            c.redis_ask("0", &["acl", "setuser", "knows", "on", ">s3cret", "~*", "+@read", "+@connection", "+info", "+acl"]);
            let open = |who: &str| {
                Redis::connect(&Address::read(&format!("redis://{who}127.0.0.1:{}/0", c.port)).unwrap(), &Way::default()).unwrap()
            };
            assert_eq!(counts(&mut open("")), (false, 1, 1, 1));
            assert_eq!(counts(&mut open("knows:s3cret@")), (false, 1, 1, 0));
            assert_eq!(told(&mut open("looks:s3cret@")), None, "it may not ask, so nothing is claimed");
            assert!(open("").server().unwrap().starts_with("Redis 8"));
        });
    });
}

#[test]
fn a_file_that_is_locked_can_only_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    rusqlite::Connection::open(&file).unwrap().execute_batch("create table trees (id int); create view v as select 1").unwrap();
    let mut db = Sqlite::connect(&file, false).unwrap();
    assert_eq!(counts(&mut db), (false, 1, 1, 1));
    let mut lock = std::fs::metadata(&file).unwrap().permissions();
    lock.set_readonly(true);
    std::fs::set_permissions(&file, lock.clone()).unwrap();
    // Who may do everything on a computer can write into it all the same.
    let anyway = std::fs::OpenOptions::new().append(true).open(&file).is_ok();
    assert_eq!(counts(&mut db), (false, 1, 1, anyway as usize));
    #[allow(clippy::permissions_set_readonly_false)]
    lock.set_readonly(false);
    std::fs::set_permissions(&file, lock).unwrap();
}
