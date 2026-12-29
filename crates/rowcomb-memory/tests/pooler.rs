//! Many addresses of PostgreSQL lead to a pooler, which gives one connection to many programs in turn, for one transaction each. Whatever
//! Rowcomb would leave on a connection, the user's own program would go on with. Here there is only a single one, so both have the same.
use rowcomb_drivers::{Do, Driver, Edit, Run, Way, Window, postgres::Postgres};
use rowcomb_memory::{Copy, Kind, Store, What};
use rowcomb_reach::address::Address;
use rowcomb_testing::{Container, docker, wait_for};

const ORCHARD: &str = "
    create role ann login; create schema farm; grant all on database orchard_dev to ann; grant all on schema public, farm to ann;
    set role ann;
    create type grade as enum ('A', 'B');
    create table trees (id int generated always as identity primary key, kind text, grade grade default 'A', planted date);
    insert into trees (kind, grade, planted) select 'Apple ' || i, 'B', date '2026-01-01' + i from generate_series(1, 500) i;
    create table farm.barns (id int primary key, roof text); insert into farm.barns values (1, 'red');
    create view tall as select id, grade from trees where id > 9";

/// Everything about a session that can outlive a transaction.
const LEFT: &str = "select 'pid ' || pg_backend_pid() union all select 'path ' || current_setting('search_path')
    union all select 'locks ' || count(*) from pg_locks where locktype = 'advisory' and pid = pg_backend_pid()
    union all select 'named ' || count(*) from pg_prepared_statements where name !~ '^PGBOUNCER_'
    union all select 'temporary ' || count(*) from pg_class where relnamespace = pg_my_temp_schema()
    union all (select name || ' ' || setting from pg_settings where source = 'session' order by name)";

fn pooled(named: u32, login: &str) {
    let server = Container::postgres("orchard_dev", &[]);
    server.psql("orchard_dev", ORCHARD);
    let at = docker(&["inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", &server.name]).trim().to_string();
    let settings = format!(
        "[databases]\n* = host={at} port=5432 user={login}\n[pgbouncer]\nlisten_addr = 0.0.0.0\nlisten_port = 6432\nauth_type = any\npool_mode = transaction\ndefault_pool_size = 1\nmax_prepared_statements = {named}\n"
    );
    let begin = format!("printf '%s' '{settings}' > /tmp/pool.ini && exec pgbouncer /tmp/pool.ini");
    let pooler = Container::start("pooler", "edoburu/pgbouncer:v1.24.1-p1", 6432, &["--entrypoint", "sh"], &["-c", &begin]);
    let here = docker(&["inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", &pooler.name]).trim().to_string();
    let app = |sql: &str| {
        let ask = [
            "exec",
            &server.name,
            "psql",
            "-h",
            &here,
            "-p",
            "6432",
            "-U",
            login,
            "-d",
            "orchard_dev",
            "-qAtX",
            "-v",
            "ON_ERROR_STOP=1",
            "-c",
            sql,
        ];
        let out = std::process::Command::new("docker").args(ask).output().unwrap();
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    wait_for("the pooler", || app("select 1").is_some());
    let before = app(LEFT).unwrap();
    let same = |what: &str| assert_eq!(app(LEFT).unwrap(), before, "{what}, with {named} named statements, as {login}");

    let address = Address::read(&format!("postgres://{login}@localhost:{}/orchard_dev", pooler.port)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path(), "orchard_dev");
    let connect = || Postgres::connect(&address, &Way::default()).unwrap();
    // Twice, because what the first round left behind would meet the second one.
    for _ in 0..2 {
        let mut db = connect();
        same("connecting");
        let tables = db.tables().unwrap();
        let trees = tables.iter().find(|t| t.name == "trees").unwrap().clone();
        assert!(tables.iter().any(|t| t.name == "barns"));
        same("the tables");
        assert!(db.objects().unwrap().iter().any(|o| o.name == "public.trees"));
        same("everything that can be made again");
        db.server().unwrap();
        db.rights(&tables).unwrap();
        db.pulse().unwrap();
        same("about it");
        for w in [
            Window { limit: 5, ..Window::default() },
            Window { limit: 5, filter: Some("grade = 'B' and id > 7".into()), ..Window::default() },
        ] {
            assert_eq!(db.rows(&trees, &w).unwrap().rows.len(), 5);
            same("rows");
        }
        // Types of the user's own are looked up by name, and once more in another transaction.
        for _ in 0..2 {
            assert_eq!(db.ask("select grade, id from trees where id < 4", 10).unwrap().rows.len(), 3);
        }
        assert!(db.ask("select nothing from nowhere", 10).is_err());
        assert!(db.ask("select 1; select 2", 10).is_err());
        let _ = db.ask("select pg_advisory_lock(7), set_config('search_path', 'farm', false)", 10);
        same("questions");
        assert!(db.plan("select * from trees where kind = 'Apple 3'", true).is_ok());
        same("a plan");

        let c = store.take(&mut db, Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
        same("a checkpoint");
        let edit = Edit {
            what: Do::Set,
            key: vec!["3".into()],
            was: vec![("kind".into(), Some("Apple 3".into()))],
            now: vec![("kind".into(), Some("Pear".into()))],
        };
        db.change(&trees, &[edit]).unwrap();
        same("a change by hand");
        assert_eq!(db.run_one("delete from trees where id > 490", Run::Write(Some(10))).unwrap(), Some(10));
        same("a statement");
        let mut two = vec![vec![Some("Fig".into())], vec![Some("Plum".into())]].into_iter();
        assert_eq!(db.bring(&trees, &["kind".into()], &mut || Ok(two.next())).unwrap(), 2);
        same("rows of a file");
        let found = store.changes(&mut db, &c, None, 10).unwrap();
        assert_eq!((found.tables[0].new, found.tables[0].changed, found.tables[0].gone), (2, 1, 10));
        same("comparing");
        store.roll_back(&mut db, &c, &What::Everything, Some(&found.seen)).unwrap();
        same("rolling back");
        assert_eq!(app("select count(*), min(kind) from trees").unwrap(), "500|Apple 1");
        drop(db);
        same("leaving");
    }
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_nothing_is_left_on_a_connection_that_others_share() {
    std::thread::scope(|s| {
        // As poolers were until some years ago, and as they are now. And a login that may do everything takes another way.
        for (named, login) in [(0, "ann"), (200, "ann"), (200, "postgres")] {
            s.spawn(move || pooled(named, login));
        }
    });
}
