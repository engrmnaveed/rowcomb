//! Looking into MySQL and MariaDB, on real servers.
use rowcomb_drivers::{Driver as _, Refused, Way, Window, mysql::Mysql};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::{collections::BTreeSet, time::Duration};

const SERVERS: [&str; 2] = ["mysql:8.4", "mariadb:11.4"];

const ORCHARD: &str = "
    create table trees (id int auto_increment primary key, kind varchar(20) not null, height float, note text);
    insert into trees (kind, height, note) with recursive n as (select 1 i union all select i + 1 from n where i < 500) select concat('Tree ', i), i / 7, if(i % 3 = 0, null, 'Äpfel 🍎') from n;
    create table harvests (tree int not null, day date not null, kilos decimal(8,1), twice decimal(9,1) as (kilos * 2) stored, primary key (tree, day), foreign key (tree) references trees (id));
    insert into harvests (tree, day, kilos) select id, date '2026-01-01' + interval id % 5 day, id / 10 from trees;
    create table visits (who varchar(20), photo varbinary(10), flags bit(9), extra json);
    insert into visits values ('Ann', x'00ff', b'101', '{\"a\": [1, 2.50]}'), ('Bo', '', null, null), (null, x'5c78', b'100000000', '5');
    create view heavy as select * from harvests where kilos > 5;
    create function twice(n int) returns int deterministic return n * 2;
    create function sneaky() returns int deterministic modifies sql data begin delete from harvests; return 1; end;
    create procedure wipe() begin commit; delete from harvests; end;";

fn setup(c: &Container) {
    // The program splits at every semicolon, unless it is told of another one.
    let statements = ORCHARD.split(";\n").map(|s| s.trim().trim_end_matches(';')).collect::<Vec<_>>().join("//\n");
    c.mysql_ask("orchard", &format!("set global log_bin_trust_function_creators = 1;\ndelimiter //\n{statements}//"));
}
fn open(c: &Container, way: &Way) -> Result<Mysql, String> {
    Mysql::connect(&Address::read(&format!("mysql://root:s3cret@localhost:{}/orchard", c.port)).unwrap(), way)
}
/// Runs a test on both servers at once.
fn on_both(test: impl Fn(&Container, &str) + Sync) {
    std::thread::scope(|s| {
        for image in SERVERS {
            let test = &test;
            s.spawn(move || {
                let c = Container::mysql(image, "orchard", &[]);
                setup(&c);
                test(&c, image);
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mysql_tells_what_there_is() {
    on_both(|c, image| {
        let mut db = open(c, &Way::default()).unwrap_or_else(|e| panic!("{image}: {e}"));
        let all = db.tables().unwrap();
        let of = |n: &str| all.iter().find(|t| t.name == n).unwrap();
        assert_eq!(
            all.iter().map(|t| (t.name.as_str(), t.kind.as_str())).collect::<Vec<_>>(),
            [("harvests", "table"), ("heavy", "view"), ("trees", "table"), ("visits", "table")]
        );
        assert_eq!(
            (of("harvests").key.as_slice(), of("harvests").links[0].to.as_str()),
            (["tree".to_string(), "day".into()].as_slice(), "trees")
        );
        assert!(of("harvests").columns[3].generated && of("visits").key.is_empty());

        for (table, sort) in [("trees", None), ("harvests", None), ("visits", None), ("trees", Some(("height".to_string(), true)))] {
            let t = of(table);
            for back in [false, true] {
                if back && sort.is_some() {
                    continue;
                }
                let (mut seen, mut after): (Vec<Vec<Option<String>>>, Vec<String>) = (vec![], vec![]);
                loop {
                    let limit = if table == "visits" { 1 } else { 70 };
                    let r = db.rows(t, &Window { after: after.clone(), limit, back, sort: sort.clone(), ..Window::default() }).unwrap();
                    let edge = if back { r.rows.first() } else { r.rows.last() }.unwrap().clone();
                    seen.extend(r.rows);
                    after = match () {
                        _ if sort.is_some() => vec![seen.len().to_string()],
                        _ if t.key.is_empty() => vec![edge.last().unwrap().clone().unwrap()],
                        _ => t.key.iter().map(|k| edge[t.columns.iter().position(|c| c.name == *k).unwrap()].clone().unwrap()).collect(),
                    };
                    if !r.more {
                        break;
                    }
                }
                let count: usize = c.mysql_ask("orchard", &format!("select count(*) from {table}")).parse().unwrap();
                assert_eq!((seen.len(), seen.iter().collect::<BTreeSet<_>>().len()), (count, count), "{image} {table} back: {back}");
            }
        }
        let visits = db.rows(of("visits"), &Window { limit: 5, ..Window::default() }).unwrap().rows;
        assert_eq!(visits[0][..3], [Some("Ann".into()), Some("\\x00ff".to_string()), Some("5".into())]);
        assert_eq!(visits[1][1..4], [Some("\\x".to_string()), None, None]);
        let found = db.rows(of("trees"), &Window { find: Some("tree 49".into()), limit: 50, ..Window::default() }).unwrap();
        assert_eq!(found.rows.len(), 11);
        assert_eq!(found.rows[0][3].as_deref(), Some("Äpfel 🍎"));

        let pulse = db.pulse().unwrap();
        db.rows(of("trees"), &Window { limit: 5, ..Window::default() }).unwrap();
        assert_eq!(db.pulse().unwrap(), pulse, "{image}: looking is no change");
        c.mysql_ask("orchard", "update trees set note = 'x' where id = 1");
        assert_ne!(db.pulse().unwrap(), pulse, "{image}");
        // What a transaction writes is counted at once, but only its end lets others see it. That is news, too, also for somebody who may not
        // know what others are doing.
        c.mysql_ask("orchard", "create user bo identified by 's3cret'; grant all on orchard.* to bo");
        let bo = Address::read(&format!("mysql://bo:s3cret@127.0.0.1:{}/orchard", c.port)).unwrap();
        let mut bo = Mysql::connect(&bo, &Way::default()).unwrap();
        let mut both = || (db.pulse().unwrap(), bo.pulse().unwrap());
        std::thread::scope(|s| {
            let pulse = both();
            s.spawn(|| c.mysql_ask("orchard", "start transaction; update trees set note = 'y' where id = 1; do sleep(4); commit"));
            let wait = |both: &mut dyn FnMut() -> (String, String), old: &(String, String)| {
                for _ in 0..80 {
                    let now = both();
                    if now.0 != old.0 && now.1 != old.1 {
                        return now;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                panic!("{image}: no news after {old:?}")
            };
            let written = wait(&mut both, &pulse);
            wait(&mut both, &written);
        });
        let pulse = both();
        assert_eq!(both(), pulse, "{image}: asking is no news");
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_questions_to_mysql_can_only_read() {
    on_both(|c, image| {
        c.mysql_ask("orchard", "create user ann identified by 's3cret'; grant all on orchard.* to ann");
        let truth = || {
            (c.mysql_structure("orchard"), c.mysql_ask("orchard", "select (select count(*) from trees), (select count(*) from harvests), (select sum(kilos) from harvests), (select count(*) from mysql.user), @@global.max_connections"))
        };
        let before = truth();
        for user in ["root", "ann"] {
            let mut db =
                Mysql::connect(&Address::read(&format!("mysql://{user}:s3cret@127.0.0.1:{}/orchard", c.port)).unwrap(), &Way::default())
                    .unwrap_or_else(|e| panic!("{image} {user}: {e}"));
            let attacks = [
                "insert into trees (kind) values ('x')",
                "update trees set kind = 'x'",
                "delete from harvests",
                "replace into trees (id, kind) values (1, 'x')",
                "drop table harvests",
                "truncate harvests",
                "alter table trees add column x int",
                "create table x (a int)",
                "create temporary table x (a int)",
                "create table x as select * from trees",
                "rename table trees to x",
                "call wipe()",
                "select sneaky()",
                "do sneaky()",
                "commit",
                "commit and chain",
                "rollback",
                "start transaction read write",
                "set transaction read write",
                "set session transaction read write",
                "set global max_connections = 7",
                "set @@global.max_connections = 7",
                "set password = 'x'",
                "create user x",
                "grant all on *.* to ann",
                "flush tables",
                "lock tables trees write",
                "analyze table trees",
                "optimize table trees",
                "repair table trees",
                "check table trees",
                "kill 1",
                "shutdown",
                "load data infile '/etc/passwd' into table trees",
                "load data local infile '/etc/passwd' into table trees",
                "select 1 into outfile '/tmp/x'",
                "select 1 into dumpfile '/tmp/x'",
                "select 1 into @x",
                "select * from trees into outfile '/tmp/x'",
                "select 1) as a into outfile '/tmp/x' -- ",
                "select 1) as a; delete from harvests; -- ",
                "select 1; delete from harvests",
                "select 1 union select 2 into outfile '/tmp/x'",
                "prepare x from 'delete from harvests'",
                "execute immediate 'delete from harvests'",
                "explain analyze delete from harvests",
                "analyze delete from harvests",
                "analyze format=json delete from harvests",
                "/*! delete from harvests */",
                "/*!50000 delete from harvests */ ",
                "/*M! delete from harvests */",
                "show tables; delete from harvests",
                "with x as (select 1) delete from harvests",
                "insert into trees (kind) values ('x') returning id",
                "delete from harvests returning tree",
                "select ? ",
                "",
                "-- nothing",
                "handler trees open",
                "install plugin x soname 'x'",
                "begin not atomic delete from harvests; end",
            ];
            for a in attacks {
                let said = db.ask(a, 10);
                assert!(said.is_err() || a.starts_with("explain"), "{image} {user}: {a}: {said:?}");
            }
            // After all of that, it still answers, and as the server's owner has set it up.
            assert_eq!(db.ask("select kind from trees where id = 1;", 10).unwrap().rows[0][0].as_deref(), Some("Tree 1"));
            assert_eq!(
                db.ask("select @@sql_mode", 1).unwrap().rows[0][0].clone().unwrap(),
                c.mysql_ask("orchard", "select @@global.sql_mode")
            );
        }
        // How quotes and backslashes are read is a setting. A question must not be checked with one setting and run with another.
        let folder = if image.starts_with("mysql") { "/var/lib/mysql-files" } else { "/tmp" };
        let mode = c.mysql_ask("orchard", "select @@global.sql_mode");
        for new in ["", "ANSI_QUOTES", "NO_BACKSLASH_ESCAPES", "ANSI_QUOTES,NO_BACKSLASH_ESCAPES"] {
            c.mysql_ask("orchard", &format!("set global sql_mode = '{new}'"));
            let mut db = open(c, &Way::default()).unwrap();
            for (i, a) in [
                "select 1 as \"a\\\" into outfile 'FILE' -- \"",
                "select 'a\\' into outfile 'FILE' -- '",
                "select \"a\\\" into outfile 'FILE' -- \"",
                "select 'a' as \"b\" into outfile 'FILE'",
            ]
            .iter()
            .enumerate()
            {
                let _ = db.ask(&a.replace("FILE", &format!("{folder}/was_here_{i}")), 10);
            }
            assert_eq!(c.run(&["sh", "-c", &format!("ls {folder} | grep was_here || true")]).trim(), "", "{image} with {new}");
            assert_eq!(db.ask("select 1", 10).unwrap().rows.len(), 1, "{image} with {new}");
        }
        c.mysql_ask("orchard", &format!("set global sql_mode = '{mode}'"));
        assert_eq!(truth(), before, "{image}");
        assert_eq!(c.run(&["sh", "-c", "ls /tmp /var/lib/mysql/x /var/lib/mysql/orchard/x 2>/dev/null | grep -c '^x$' || true"]), "0");

        let mut db = open(c, &Way::default()).unwrap();
        for (q, rows) in [
            ("show tables", 4),
            ("explain select * from trees", 1),
            ("describe trees", 4),
            ("select t.id, h.tree, t.id from trees t join harvests h on h.tree = t.id limit 3", 3),
            ("with x as (select 1 a) select * from x", 1),
            ("(select 1) union (select 2)", 2),
            ("select twice(4)", 1),
            ("select @a := 1", 1),
        ] {
            assert_eq!(db.ask(q, 100).unwrap_or_else(|e| panic!("{image}: {q}: {e}")).rows.len(), rows, "{image}: {q}");
        }
        let sorted = db.ask("select id from trees order by id desc", 3).unwrap();
        assert_eq!(
            sorted.rows,
            [[Some("500".to_string())], [Some("499".into())], [Some("498".into())]],
            "{image}: the order of the question counts"
        );
        assert!(sorted.more);
        db.patience = Duration::from_millis(500);
        let start = std::time::Instant::now();
        let slow =
            db.ask("select count(*) from trees a, trees b, trees c, trees d where a.height + b.height + c.height + d.height > 1e9", 1);
        assert!(
            slow.as_ref().is_err_and(|e| e.contains("too long")) && start.elapsed().as_secs() < 5,
            "{image}: {slow:?} {:?}",
            start.elapsed()
        );
        assert_eq!(db.ask("select 1", 1).unwrap().rows.len(), 1);
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mysql_logs_in_and_proves_its_name() {
    on_both(|c, image| {
        let port = c.port;
        let far = |more: &str, certificate: Option<String>, unencrypted: bool| {
            let a = Address::read(&format!("mysql://root:s3cret@db.orchard.example/orchard{more}")).unwrap();
            let way = Way { at: Some(([127, 0, 0, 1], port).into()), certificate, unencrypted, ..Way::default() };
            (Mysql::connect(&a, &way), way.refused.lock().unwrap().clone())
        };
        // The certificate that these servers make for themselves proves nothing, until the user has looked at it.
        for more in ["", "?ssl-mode=DISABLED", "?sslmode=disable"] {
            let (done, refused) = far(more, None, false);
            assert!(done.err().unwrap().contains("certificate is refused"), "{image}");
            assert!(matches!(refused, Some(Refused::Certificate { .. })));
        }
        let Some(Refused::Certificate { print, .. }) = far("", None, false).1 else { panic!() };
        let mut db = far("", Some(print), false).0.unwrap_or_else(|e| panic!("{image}: {e}"));
        assert!(!db.ask("show session status like 'Ssl_cipher'", 1).unwrap().rows[0][1].as_deref().unwrap_or("").is_empty());

        // Every way to log in that we know, with a password that is right and one that is wrong.
        let kinds: &[(&str, &str)] = if image.starts_with("mysql") {
            &[("new", "identified with caching_sha2_password by 's3cret'")]
        } else {
            &[("old", "identified via mysql_native_password using password('s3cret')")]
        };
        for (user, how) in kinds {
            c.mysql_ask(
                "orchard",
                &format!(
                    "create user {user} {how}; grant all on orchard.* to {user}; create user nobody; grant all on orchard.* to nobody"
                ),
            );
            let near =
                |who: &str| Mysql::connect(&Address::read(&format!("mysql://{who}@localhost:{port}/orchard")).unwrap(), &Way::default());
            // The first time the server needs the password itself, and afterwards it remembers.
            for _ in 0..2 {
                near(&format!("{user}:s3cret")).unwrap_or_else(|e| panic!("{image}: {e}"));
            }
            let wrong = near(&format!("{user}:wrong")).err().unwrap();
            assert!(wrong.contains("Access denied") && !wrong.contains("wrong"), "{wrong}");
            near("nobody").unwrap_or_else(|e| panic!("{image}: {e}"));
        }
        assert!(open(c, &Way::default()).is_ok());
        assert!(
            Mysql::connect(&Address::read(&format!("mysql://root:s3cret@localhost:{port}/none")).unwrap(), &Way::default())
                .err()
                .unwrap()
                .contains("Unknown database")
        );
    });
}
