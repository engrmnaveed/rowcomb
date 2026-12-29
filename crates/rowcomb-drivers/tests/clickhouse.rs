//! Looking into a real ClickHouse. The server itself keeps every question from writing, and from reaching out.
use rowcomb_drivers::{Driver as _, Edit, Keep as _, Refused, Run, Way, Window, clickhouse::ClickHouse};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;

const ORCHARD: &str = "
    create table trees (id UInt64, kind LowCardinality(String), height Nullable(Float64), tags Array(String), planted DateTime('UTC'), note String default 'none', twice UInt64 materialized id * 2,
        index by_height height type minmax granularity 1) engine = MergeTree order by id settings index_granularity = 100;
    insert into trees (id, kind, height, tags, planted) select number + 1, concat('kind ', toString((number + 1) % 40)), if(number % 10 = 0, null, number / 10), ['a', 'b''c'], toDateTime('2026-01-01 00:00:00', 'UTC') + number from numbers(5000);
    create table odd (`a b` String, `tick``s` Nullable(String)) engine = Memory;
    insert into odd values ('tab\\there', null), ('\\\\N', '\\\\N'), ('', ''), ('line\\nbreak', 'ü🍎'), ('it''s', '\\0');
    create view tall as select id from trees where height > 400;
    create function twice as (x) -> x * 2;
    create user reader identified by 's3cret'; grant select on orchard.trees to reader;
    create role pickers; grant select, insert on orchard.odd to pickers; create user picker identified by 's3cret'; grant pickers to picker; set default role pickers to picker";

fn open(c: &Container, who: &str) -> Result<ClickHouse, String> {
    ClickHouse::connect(&Address::read(&format!("clickhouse://{who}@127.0.0.1:{}/orchard", c.port)).unwrap(), &Way::default())
}
fn some(rows: &[&[Option<&str>]]) -> Vec<Vec<Option<String>>> {
    rows.iter().map(|r| r.iter().map(|v| v.map(String::from)).collect()).collect()
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_clickhouse_is_looked_at_and_nothing_else() {
    let c = Container::clickhouse(&["-p", "127.0.0.1::9000"]);
    c.clickhouse_ask(ORCHARD);
    let mut db = open(&c, "ann:s3cret").unwrap();
    assert!(db.server().unwrap().starts_with("ClickHouse 25.8"), "{}", db.server().unwrap());

    // What there is.
    let all = db.tables().unwrap();
    assert_eq!(
        all.iter().map(|t| (t.name.as_str(), t.kind.as_str(), t.rows)).collect::<Vec<_>>(),
        [("odd", "table", Some(5)), ("tall", "view", None), ("trees", "table", Some(5000))]
    );
    let trees = &all[2];
    let about: Vec<_> = trees.columns.iter().map(|c| (c.name.as_str(), c.kind.as_str(), c.nullable, c.generated)).collect();
    assert_eq!(about[0], ("id", "UInt64", false, false));
    assert_eq!(about[2], ("height", "Nullable(Float64)", true, false));
    assert_eq!(about[6], ("twice", "UInt64", false, true));
    assert_eq!(trees.columns[5].default.as_deref(), Some("'none'"));
    assert!(trees.key.is_empty() && trees.bytes > 1000);
    let parts = db.parts(trees).unwrap();
    assert!(parts.iter().any(|p| p.kind == "index" && p.short() == "by_height" && p.sql.contains("minmax")), "{parts:?}");
    assert!(parts.iter().any(|p| p.kind == "table" && p.sql.contains("ORDER BY id")), "{parts:?}");
    assert!(db.objects().unwrap().iter().any(|o| o.kind == "function" && o.short() == "twice"));

    // Every value as it is, also those that look like NULL.
    let r = db.rows(&all[0], &Window { limit: 10, ..Window::default() }).unwrap();
    assert_eq!(r.columns, ["a b", "tick`s"]);
    assert_eq!(
        r.rows,
        some(&[
            &[Some("tab\there"), None, Some("1")],
            &[Some("\\N"), Some("\\N"), Some("2")],
            &[Some(""), Some(""), Some("3")],
            &[Some("line\nbreak"), Some("ü🍎"), Some("4")],
            &[Some("it's"), Some("\0"), Some("5")]
        ])
    );

    // Windows, forwards, backwards, sorted and filtered.
    let ids = |r: &rowcomb_drivers::Rows| r.rows.iter().map(|r| r[0].clone().unwrap()).collect::<Vec<_>>();
    let sorted = Window { limit: 3, sort: Some(("id".into(), false)), ..Window::default() };
    let first = db.rows(trees, &sorted).unwrap();
    assert_eq!((ids(&first), first.more), (["1", "2", "3"].map(String::from).into(), true));
    let next = db.rows(trees, &Window { after: vec!["3".into()], ..sorted.clone() }).unwrap();
    assert_eq!((ids(&next), next.rows[0].last().unwrap().as_deref()), (["4", "5", "6"].map(String::from).into(), Some("4")));
    let end = db.rows(trees, &Window { back: true, ..sorted.clone() }).unwrap();
    assert_eq!((ids(&end), end.more), (["4998", "4999", "5000"].map(String::from).into(), true));
    let falling = db.rows(trees, &Window { sort: Some(("id".into(), true)), ..sorted.clone() }).unwrap();
    assert_eq!(ids(&falling), ["5000", "4999", "4998"]);
    let picked = Window { filter: Some("kind = 'kind 7' and height > 100 -- mine".into()), ..sorted.clone() };
    assert_eq!(
        db.matching(trees, &picked).unwrap().to_string(),
        c.clickhouse_ask("select count() from trees where kind = 'kind 7' and height > 100")
    );
    assert_eq!(ids(&db.rows(trees, &picked).unwrap()), ["1007", "1047", "1087"]);
    assert_eq!(db.matching(trees, &Window { find: Some("KIND 7".into()), ..Window::default() }).unwrap(), 125);
    assert!(db.rows(trees, &Window { filter: Some("nothing = 1".into()), ..sorted.clone() }).unwrap_err().contains("nothing"));

    // Questions, with an end that comes early.
    let r = db.ask("select kind, count() as n from trees group by kind order by kind limit 2;", 100).unwrap();
    assert_eq!(
        (r.columns, r.kinds, r.rows, r.more),
        (
            vec!["kind".into(), "n".into()],
            vec!["LowCardinality(String)".into(), "UInt64".into()],
            some(&[&[Some("kind 0"), Some("125")], &[Some("kind 1"), Some("125")]]),
            false
        )
    );
    let start = std::time::Instant::now();
    let many = db.ask("select number from numbers(1000000000000)", 100).unwrap();
    assert!((many.rows.len(), many.more) == (100, true) && start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    assert!(
        db.ask("select 1 as a format JSON", 100).unwrap().rows.iter().any(|r| r[0].as_deref().unwrap().contains("\"data\"")),
        "another form is shown as it is"
    );
    db.patience = 1;
    let why = db.ask("select count() from numbers(1000000000000) where sleepEachRow(0.001) = 0", 10).unwrap_err();
    assert!(why.to_lowercase().contains("time"), "{why}");
    db.patience = 30;

    // None of these may write, reach another server, or read a file.
    let before = c.clickhouse_ask("select count(), sum(cityHash64(*)) from trees; select count() from system.tables where database = 'orchard'; select count() from system.users");
    let port = c.port;
    for bad in [
        "insert into trees (id) values (9999)",
        "alter table trees delete where 1",
        "delete from trees where 1",
        "truncate table trees",
        "drop table trees",
        "create table more (id int) engine = Memory",
        "create temporary table t (id int)",
        "set readonly = 0",
        "select 1 settings readonly = 0",
        "select 1 settings readonly = 2, max_execution_time = 0",
        "select 1; drop table trees",
        "optimize table trees final",
        "create user eve",
        "grant all on *.* to reader",
        "system shutdown",
        "system drop dns cache",
        "kill query where 1",
        "kill query where query_id = 'x' sync",
        "kill mutation where 1",
        "/* x */ kill query where 1",
        "check table trees",
        // The first two go to a server or to a file without the right that a question needs for it.
        "describe table url('http://127.0.0.1:8123/?query=select+1+as+x+format+CSVWithNames', 'CSVWithNames')",
        "desc file('/etc/passwd', 'LineAsString')",
        "select * from (describe table url('http://127.0.0.1:8123/?query=select+1+as+x+format+CSVWithNames', 'CSVWithNames'))",
        "explain select * from url('http://127.0.0.1:8123/?query=select+1+as+x+format+CSVWithNames', 'CSVWithNames')",
        "explain query tree select * from url('http://127.0.0.1:8123/?query=select+1+as+x+format+CSVWithNames', 'CSVWithNames')",
        "exists table url('http://127.0.0.1:8123/')",
        "show columns from url('http://127.0.0.1:8123/')",
        "describe table remote('127.0.0.1:9000', 'orchard', 'trees', 'ann', 's3cret')",
        "use system",
        "rename table trees to gone",
        "exchange tables trees and odd",
        "attach table x",
        "detach table trees",
        "insert into function file('x.csv', 'CSV', 'a Int8') select 1",
        "select 1 into outfile '/tmp/x'",
        "backup table trees to File('/tmp/b')",
        "undrop table trees",
        "select * from file('/etc/passwd', 'LineAsString')",
        "select * from url('http://127.0.0.1:8123/?query=select+1', 'LineAsString')",
        "select * from remote('127.0.0.1', 'system.one')",
        "select * from s3('http://127.0.0.1/x.csv')",
        "select * from executable('x.sh', TabSeparated, 'a String')",
        "select file('/etc/passwd')",
    ] {
        let said = db.ask(bad, 10);
        assert!(said.is_err(), "{bad} gave {said:?}");
        assert!(db.plan(bad, false).is_err(), "a plan of {bad}");
        let as_filter = db.rows(trees, &Window { limit: 1, filter: Some(format!("1) {bad} --")), ..Window::default() });
        assert!(as_filter.is_err(), "{bad} as a filter");
    }
    assert_eq!(c.clickhouse_ask("select count(), sum(cityHash64(*)) from trees; select count() from system.tables where database = 'orchard'; select count() from system.users"), before);
    assert!(
        db.change(trees, &[] as &[Edit]).unwrap_err().contains("only looks")
            && db.run_one("drop table trees", Run::Write(None)).unwrap_err().contains("only looks")
    );

    // How a question runs.
    let whole = db.plan("select * from trees where kind = 'kind 7'", false).unwrap();
    assert!(whole.told().contains("reads all of it") && whole.told().contains("orchard.trees"), "{}", whole.told());
    let little = db.plan("select * from trees where id = 7", false).unwrap();
    assert!(!little.told().contains("reads all of it") && little.told().contains("PrimaryKey"), "{}", little.told());

    // News, logins, and who may do what.
    let pulse = db.pulse().unwrap();
    assert_eq!(db.pulse().unwrap(), pulse);
    c.clickhouse_ask("insert into trees (id) values (6000)");
    assert_ne!(db.pulse().unwrap(), pulse);
    let count = |who: &str| {
        let mut db = open(&c, who).unwrap();
        let all = db.tables().unwrap();
        let r = db.rights(&all).unwrap().unwrap();
        (r.tables, r.reads, r.changes)
    };
    assert_eq!(count("ann:s3cret"), (2, 2, 2));
    assert_eq!(count("reader:s3cret"), (1, 1, 0));
    assert_eq!(count("picker:s3cret"), (1, 1, 1));
    let why = open(&c, "ann:wrong").err().unwrap();
    assert!(why.contains("Authentication failed") && !why.contains("wrong"), "{why}");
    let gone = ClickHouse::connect(&Address::read(&format!("clickhouse://ann:s3cret@127.0.0.1:{port}/nowhere")).unwrap(), &Way::default())
        .err()
        .unwrap();
    assert!(gone.contains("nowhere"), "{gone}");
    // The port of its own client is another one, and Rowcomb never guesses which one is meant.
    let own = rowcomb_testing::docker(&["port", &c.name, "9000"]);
    let own = own.trim().rsplit(':').next().unwrap();
    let why = ClickHouse::connect(&Address::read(&format!("clickhouse://ann:s3cret@127.0.0.1:{own}/orchard")).unwrap(), &Way::default())
        .err()
        .unwrap();
    assert!(why.contains("8123"), "{why}");
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_clickhouse_is_only_reached_with_encryption_elsewhere() {
    let c = Container::clickhouse(&["-p", "127.0.0.1::8443"]);
    // On another computer, a server without encryption is refused, unless the user has accepted that.
    let far = |port: u16, more: &str, way: Way| {
        ClickHouse::connect(
            &Address::read(&format!("clickhouse://ann:s3cret@ch.orchard.example:{port}/orchard{more}")).unwrap(),
            &Way { at: Some(([127, 0, 0, 1], port).into()), ..way },
        )
    };
    let way = Way::default();
    assert!(far(c.port, "", way.clone()).err().unwrap().contains("offers no encryption"));
    assert_eq!(*way.refused.lock().unwrap(), Some(Refused::Unencrypted));
    assert!(far(c.port, "", Way { unencrypted: true, ..Way::default() }).is_ok());
    // With encryption, its certificate must be the right one, or the one that the user has accepted.
    let set_up = "cd /etc/clickhouse-server && openssl req -x509 -newkey rsa:2048 -nodes -keyout server.key -out server.crt -days 30 -subj /CN=ch.orchard.example -addext subjectAltName=DNS:ch.orchard.example 2>/dev/null; chmod 644 server.key; \
        printf '<clickhouse><https_port>8443</https_port><openSSL><server><certificateFile>/etc/clickhouse-server/server.crt</certificateFile><privateKeyFile>/etc/clickhouse-server/server.key</privateKeyFile><verificationMode>none</verificationMode></server></openSSL></clickhouse>' > config.d/tls.xml";
    c.run(&["sh", "-c", set_up]);
    // It only listens on a new port after a start, and then Docker gives it others on this computer.
    rowcomb_testing::docker(&["restart", &c.name]);
    let secure: u16 = rowcomb_testing::docker(&["port", &c.name, "8443"]).trim().rsplit(':').next().unwrap().parse().unwrap();
    rowcomb_testing::wait_for("encryption", || far(secure, "?secure=true", Way { safe: true, ..Way::default() }).is_ok());
    let way = Way::default();
    let why = far(secure, "?secure=true", way.clone()).err().unwrap();
    assert!(why.contains("certificate is refused"), "{why}");
    let Some(Refused::Certificate { print, .. }) = way.refused.lock().unwrap().clone() else { panic!("no fingerprint") };
    assert!(far(secure, "?secure=true", Way { certificate: Some(print.clone()), ..Way::default() }).is_ok());
    let other = print.replace(|c: char| c.is_ascii_hexdigit(), "0");
    assert!(far(secure, "?secure=true", Way { certificate: Some(other), ..Way::default() }).is_err());
}
