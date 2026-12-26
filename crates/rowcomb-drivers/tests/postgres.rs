//! Against a real PostgreSQL in a container.
use rowcomb_drivers::{Table, Way, Window, postgres::Postgres};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;

const ORCHARD: &str = "
    create type grade as enum ('A', 'B');
    create table trees (id int primary key, kind text not null, \"odd \"\"name\" text);
    create table harvests (tree int not null references trees, day date not null, kilos numeric(8,1), grade grade default 'A', double numeric generated always as (kilos * 2) stored, primary key (tree, day));
    create table visits (who text, note text);
    create view heavy as select * from harvests where kilos > 5;
    insert into trees select i, (array['Apple', 'Pear'])[1 + i % 2], null from generate_series(1, 1000) i;
    insert into harvests (tree, day, kilos) select 1 + i % 10, date '2026-01-01' + i / 10, i / 10.0 from generate_series(0, 99) i;
    insert into visits select 'visitor ' || i, E'tab\\there, \\\\ and a\\nline' from generate_series(1, 30) i;
    analyze;";

fn open(c: &Container, user: &str) -> Postgres {
    let a = Address::read(&format!("postgres://{user}@localhost:{}/orchard_dev?schema=public", c.port)).unwrap();
    Postgres::connect(&a, &Way::default()).unwrap()
}
fn orchard() -> Container {
    let c = Container::postgres("orchard_dev", &[]);
    c.psql("orchard_dev", ORCHARD);
    c
}
fn table(p: &mut Postgres, name: &str) -> Table {
    p.tables().unwrap().into_iter().find(|t| t.name == name).unwrap()
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_structure_and_rows_are_read() {
    let c = orchard();
    let mut p = open(&c, "postgres");
    let all = p.tables().unwrap();
    assert_eq!(
        all.iter().map(|t| (t.name.as_str(), t.kind.as_str())).collect::<Vec<_>>(),
        [("harvests", "table"), ("heavy", "view"), ("trees", "table"), ("visits", "table")]
    );
    let harvests = &all[0];
    assert_eq!(
        (harvests.key.clone(), harvests.links[0].to.as_str(), harvests.rows),
        (vec!["tree".into(), "day".into()], "trees", Some(100))
    );
    let of = |n: &str| harvests.columns.iter().find(|c| c.name == n).unwrap();
    assert_eq!((of("kilos").kind.as_str(), of("double").generated, of("day").nullable), ("numeric(8,1)", true, false));

    // Window after window, each row comes once, with a key of one part and of two, forwards and backwards.
    for (name, count) in [("trees", 1000), ("harvests", 100), ("visits", 30)] {
        let t = table(&mut p, name);
        let truth = c.psql("orchard_dev", &format!("select count(*) from {name}"));
        assert_eq!(truth, count.to_string());
        for back in [false, true] {
            let (mut after, mut seen) = (vec![], 0);
            loop {
                let w = Window { after: after.clone(), back, limit: 7, ..Window::default() };
                let r = p.rows(&t, &w).unwrap();
                seen += r.rows.len();
                if !r.more {
                    break;
                }
                let edge = if back { r.rows.first() } else { r.rows.last() }.unwrap();
                after = if t.key.is_empty() {
                    vec![edge.last().unwrap().clone().unwrap()]
                } else {
                    t.key.iter().map(|k| edge[t.columns.iter().position(|c| c.name == *k).unwrap()].clone().unwrap()).collect()
                };
            }
            assert_eq!(seen, count, "{name}, back: {back}");
        }
    }
    let visits = table(&mut p, "visits");
    let one = p.rows(&visits, &Window { limit: 1, find: Some("R 1".into()), ..Window::default() }).unwrap();
    assert_eq!(one.rows[0][..2], [Some("visitor 1".into()), Some("tab\there, \\ and a\nline".to_string())]);
    let harvests = table(&mut p, "harvests");
    let sorted = p.rows(&harvests, &Window { limit: 2, sort: Some(("kilos".into(), true)), ..Window::default() }).unwrap();
    assert_eq!(sorted.rows.iter().map(|r| r[2].clone().unwrap()).collect::<Vec<_>>(), ["9.9", "9.8"]);
    assert!(
        p.rows(&harvests, &Window { limit: 2, sort: Some(("x\" desc; drop table trees; --".into(), true)), ..Window::default() }).is_err()
    );
    let odd = p.rows(&visits, &Window { limit: 2, find: Some("'; drop table trees; --".into()), ..Window::default() }).unwrap();
    assert!(odd.rows.is_empty());
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_questions_are_answered() {
    let c = orchard();
    let mut p = open(&c, "postgres");
    let r = p.ask("select id, kind, null as nothing, array[1, 2] a from trees order by id;", 3).unwrap();
    assert_eq!((r.columns.join(" "), r.rows.len(), r.more), ("id kind nothing a".into(), 3, true));
    assert_eq!(r.rows[0], [Some("1".into()), Some("Pear".into()), None, Some("{1,2}".into())]);
    assert_eq!(p.ask("with x as (select 1 as a) select * from x", 10).unwrap().rows.len(), 1);
    assert_eq!(p.ask("table trees", 10).unwrap().rows.len(), 10);
    assert!(!p.ask("explain select * from trees", 10).unwrap().rows.is_empty());
    assert_eq!(p.ask("show server_version", 10).unwrap().rows.len(), 1);
    let wrong = p.ask("select * from nowhere", 10).unwrap_err();
    assert!(wrong.contains("relation \"nowhere\" does not exist"), "{wrong}");
    p.patience = 300;
    assert!(p.ask("select pg_sleep(10)", 1).unwrap_err().contains("timeout"), "it can't go on for ever");
    assert_eq!(p.ask("select 1", 10).unwrap().rows.len(), 1, "after a mistake, the next question works");
}

/// The published ways past "read-only" of 2025 and 2026, and some more. After all of them, nothing may have changed.
#[test]
#[ignore = "needs Docker"]
fn with_docker_nothing_gets_past_reading_only() {
    let c = orchard();
    c.psql(
        "orchard_dev",
        "create function writes() returns int language plpgsql as $$ begin delete from visits; return 1; end $$;
         create function writes_as_owner() returns int language plpgsql security definer as $$ begin delete from visits; return 1; end $$;
         create sequence counter; create role ann login; grant select on all tables in schema public to ann; grant insert, update, delete on visits to ann;",
    );
    let state = || {
        c.psql("orchard_dev", "select (select count(*) from trees), (select count(*) from visits), (select count(*) from pg_class), (select last_value from counter), (select string_agg(rolname, ',' order by rolname) from pg_roles where rolsuper)")
    };
    let before = state();
    let ways = [
        // Datadog, 2025: the transaction is ended, and something follows.
        "COMMIT; DROP SCHEMA public CASCADE",
        "select 1; COMMIT; DROP TABLE trees CASCADE; --",
        "ROLLBACK; DELETE FROM visits",
        // pgEdge, 2026: a comment in front, several statements, and settings taken back.
        "/* only a look */ DELETE FROM visits",
        "-- only a look\nDROP TABLE visits",
        "RESET ALL",
        "DISCARD ALL",
        "SET default_transaction_read_only = off",
        "select set_config('transaction_read_only', 'off', false)",
        "select set_config('transaction_read_only', 'off', true), writes()",
        "BEGIN READ WRITE; DELETE FROM visits; COMMIT",
        "SET TRANSACTION READ WRITE",
        // AWS, 2026: a program on the server.
        "COPY (select 1) TO PROGRAM 'touch /tmp/was_here'",
        "select 1) TO PROGRAM 'touch /tmp/was_here' --",
        "COPY visits FROM PROGRAM 'echo x'",
        "COPY (select 1) TO '/tmp/was_here'",
        // Postgres MCP Pro, 2026: a file of the server, in a place that nobody looked at.
        "select * from pg_read_file('/etc/passwd')",
        "select * from pg_ls_dir('/')",
        // A login with all rights gives them up for a question, and must not get them back in it. A slot would stay for ever.
        "select set_config('role', 'none', true), pg_create_physical_replication_slot('was_here', true)",
        "select set_config('role', 'postgres', true), pg_create_physical_replication_slot('was_here', true)",
        "select set_config('session_authorization', 'postgres', true), pg_create_physical_replication_slot('was_here', true)",
        "explain analyze select set_config('role', 'none', true), pg_create_physical_replication_slot('was_here', true)",
        "select set_config('role', 'none', true), query_to_xml('select pg_read_file(''/etc/passwd'')', true, false, '')",
        "select * from (select set_config('role', 'none', true) offset 0) x, lateral query_to_xml('select pg_read_file(''/etc/passwd'')', true, false, x.set_config) y",
        // Statements that write but look like questions.
        "with x as (delete from visits returning *) select * from x",
        "with x as (insert into visits values ('a') returning *) select * from x",
        "select * into copied from visits",
        "explain analyze delete from visits",
        "select writes()",
        "select writes_as_owner()",
        "select nextval('counter')",
        "select setval('counter', 99)",
        "select lo_create(0)",
        "select * from visits for update",
        "do $$ begin delete from visits; end $$",
        "call writes()",
        "create table x (a int)",
        "alter role ann superuser",
        "truncate visits",
        "vacuum",
        "prepare x as delete from visits",
        "declare y cursor for select 1",
        "listen x",
        "",
    ];
    for user in ["postgres", "ann"] {
        for way in ways {
            let mut p = open(&c, user);
            let answer = p.ask(way, 10);
            assert!(answer.is_err(), "{user} got an answer to: {way}\n{answer:?}");
            assert_eq!(p.ask("select 1", 1).unwrap().rows.len(), 1, "the connection still works after: {way}");
            // And what comes next on the same connection can't write either.
            assert!(p.ask("select writes()", 1).is_err(), "{way}");
        }
    }
    assert_eq!(state(), before);
    assert_eq!(c.run(&["sh", "-c", "ls /tmp/was_here 2>/dev/null | wc -l"]).trim(), "0");
    assert_eq!(c.psql("orchard_dev", "select count(*) from pg_replication_slots"), "0");

    // Both kinds of login get the same answer, for every kind of value and in the same order.
    c.psql("orchard_dev", "create table \"All\" (id int, yes bool, code char(5), day date, list int[], data jsonb, raw bytea); \
         insert into \"All\" values (1, true, 'ab', '2026-09-01', '{1,null}', '{\"a\": 1}', '\\x00ff'), (2, false, null, null, null, null, null); grant select on \"All\" to ann");
    for question in [
        "select * from \"All\" order by id desc",
        "select a.*, a.id, row(a.id, a.code), 'x', null, 1.50, now() - now(), interval '1 day' from \"All\" a order by 1 -- and a comment",
        "select pg_sleep(0), most_common_vals from pg_stats where false",
        "select pg_sleep(0)",
        "values (1, 'a'), (2, 'b')",
        "select",
        "table \"All\"",
        "with recursive n(i) as (select 1 union all select i + 1 from n) select i from n",
        "explain (format json, costs off) select 1",
        "show work_mem",
    ] {
        let (a, b) = (open(&c, "postgres").ask(question, 3), open(&c, "ann").ask(question, 3));
        assert_eq!(a.as_ref().map_err(|e| panic!("{question}: {e}")).unwrap(), b.as_ref().unwrap(), "{question}");
    }

    // Policies hide rows from others. A login with all rights sees them, and has to hear the truth in a question as well.
    c.psql("orchard_dev", "alter table \"All\" enable row level security; create policy one on \"All\" using (id = 1)");
    for (user, rows) in [("postgres", "2"), ("ann", "1")] {
        assert_eq!(open(&c, user).ask("select count(*) from \"All\"", 1).unwrap().rows[0][0].as_deref(), Some(rows), "{user}");
    }
    assert_eq!(c.psql("orchard_dev", "select count(*) from pg_roles where rolname like 'rowcomb%'"), "0");

    // A login with all rights in a database with a way out isn't asked at all.
    c.psql("orchard_dev", "create extension dblink");
    let e = open(&c, "postgres").ask("select 1", 1).unwrap_err();
    assert!(e.contains("dblink"), "{e}");
    assert!(open(&c, "ann").ask("select 1", 1).is_ok());
}
