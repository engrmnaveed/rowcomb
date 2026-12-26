//! Looking into Redis and Valkey, on real servers.
use rowcomb_drivers::{Driver as _, Keep as _, Refused, Way, Window, redis::Redis};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::collections::BTreeSet;

const SERVERS: [&str; 2] = ["redis:8-alpine", "valkey/valkey:8-alpine"];

const ORCHARD: &str = r"
    for i = 1, 500 do redis.call('SET', 'tree:' .. string.format('%03d', i), 'Apple ' .. i) end
    redis.call('HSET', 'rows', 'one', '1', 'two', '\255')
    redis.call('RPUSH', 'queue', 'a', 'b', 'a')
    redis.call('SADD', 'kinds', 'Pear', 'Apple')
    redis.call('ZADD', 'best', 1.5, 'Ann', 3, 'Bo')
    redis.call('XADD', 'visits', '1-1', 'who', 'Ann')
    redis.call('SET', 'session', 'x', 'EX', 10000)
    return 1";

fn open(c: &Container, more: &str) -> Redis {
    Redis::connect(&Address::read(&format!("redis://localhost:{}/2{more}", c.port)).unwrap(), &Way::default()).unwrap()
}
fn on_both(test: impl Fn(&Container, &str) + Sync) {
    std::thread::scope(|s| {
        for image in SERVERS {
            let test = &test;
            s.spawn(move || {
                let c = Container::redis(image, &[]);
                c.redis_ask("2", &["EVAL", ORCHARD, "0"]);
                test(&c, image);
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_redis_tells_what_there_is() {
    on_both(|c, image| {
        let mut db = open(c, "");
        let t = db.tables().unwrap().remove(0);
        assert_eq!((t.name.as_str(), t.kind.as_str(), t.rows), ("keys", "keys", Some(506)));
        for (back, sort) in [(false, None), (true, None), (false, Some(("key".to_string(), true)))] {
            let (mut seen, mut after) = (vec![], vec![]);
            loop {
                let r = db.rows(&t, &Window { after: after.clone(), back, limit: 70, sort: sort.clone(), ..Window::default() }).unwrap();
                let edge = if back { r.rows.first() } else { r.rows.last() }.unwrap()[0].clone().unwrap();
                seen.extend(r.rows);
                after = vec![if sort.is_some() { seen.len().to_string() } else { edge }];
                if !r.more {
                    break;
                }
            }
            assert_eq!((seen.len(), seen.iter().collect::<BTreeSet<_>>().len()), (506, 506), "{image} {back}");
        }
        let mut find = |f: &str| db.rows(&t, &Window { find: Some(f.into()), limit: 50, ..Window::default() }).unwrap().rows;
        let value = |r: Vec<Vec<Option<String>>>| r[0][3].clone().unwrap();
        assert_eq!(value(find("ROWS")), r#"{"one":"1","two":"\\xff"}"#);
        assert_eq!(value(find("queue")), r#"["a","b","a"]"#);
        assert_eq!(value(find("kinds")), r#"["Apple","Pear"]"#);
        assert_eq!(value(find("best")), r#"[["Ann","1.5"],["Bo","3"]]"#);
        assert_eq!(value(find("visits")), r#"[["1-1",["who","Ann"]]]"#);
        assert!(find("session")[0][2].as_deref().unwrap().starts_with("20"), "the time when it ends");
        assert_eq!(find("tree:49").len(), 10);

        let pulse = db.pulse().unwrap();
        db.ask("GET queue2", 1).unwrap();
        assert_eq!(db.pulse().unwrap(), pulse);
        c.redis_ask("2", &["SET", "new", "x"]);
        assert_ne!(db.pulse().unwrap(), pulse);
        assert_eq!(db.rows(&t, &Window { find: Some("new".into()), limit: 5, ..Window::default() }).unwrap().rows.len(), 1);
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_questions_to_redis_can_only_read() {
    on_both(|c, image| {
        c.redis_ask("0", &["SET", "other", "x"]);
        let truth = || {
            [
                c.redis_ask("2", &["DBSIZE"]),
                c.redis_ask("0", &["DBSIZE"]),
                c.redis_ask("2", &["GET", "tree:001"]),
                c.redis_ask("2", &["CONFIG", "GET", "maxmemory"]),
                c.redis_ask("2", &["ACL", "LIST"]),
            ]
        };
        let before = truth();
        let mut db = open(c, "");
        for a in [
            "SET x y",
            "DEL tree:001",
            "UNLINK tree:001",
            "GETDEL tree:001",
            "GETEX tree:001 EX 1",
            "GETSET tree:001 x",
            "APPEND tree:001 x",
            "EXPIRE tree:001 1",
            "PERSIST session",
            "RENAME tree:001 x",
            "COPY tree:001 x",
            "MOVE tree:001 3",
            "SORT queue STORE x",
            "SORT queue",
            "SUNIONSTORE x kinds",
            "GEORADIUS x 1 1 1 m STORE y",
            "BITFIELD tree:001 SET u8 0 1",
            "FLUSHDB",
            "FLUSHALL",
            "flushall async",
            "SWAPDB 0 2",
            "SELECT 0",
            "MULTI",
            "EXEC",
            "WATCH x",
            "EVAL \"return redis.call('DEL','tree:001')\" 0",
            "EVAL_RO \"while true do end\" 0",
            "EVALSHA x 0",
            "FCALL x 0",
            "FCALL_RO x 0",
            "SCRIPT FLUSH",
            "FUNCTION FLUSH",
            "CONFIG SET maxmemory 1",
            "CONFIG GET *",
            "CONFIG REWRITE",
            "ACL SETUSER x on",
            "ACL LIST",
            "SHUTDOWN",
            "SHUTDOWN NOSAVE",
            "SAVE",
            "BGSAVE",
            "DEBUG SLEEP 5",
            "REPLICAOF localhost 1",
            "MIGRATE x 1 \"\" 0 1",
            "CLIENT KILL ID 1",
            "CLIENT PAUSE 1000",
            "MODULE LOAD x",
            "MONITOR",
            "SUBSCRIBE x",
            "PUBLISH x y",
            "BLPOP queue 0",
            "XREAD BLOCK 0 STREAMS visits $",
            "XADD visits * a b",
            "XGROUP CREATE visits g 0",
            "RESTORE x 0 y",
            "HELLO 2",
            "RESET",
            "QUIT",
            "AUTH x",
            "OBJECT FREEZE x",
            "nothing",
            "",
            "GET 'x",
        ] {
            let said = db.ask(a, 10);
            assert!(said.is_err(), "{image}: {a}: {said:?}");
        }
        for (q, rows) in [
            ("GET tree:001", 1),
            ("hgetall rows", 2),
            ("LRANGE queue 0 -1", 3),
            ("SCAN 0", 2),
            ("type rows", 1),
            ("TTL session", 1),
            ("object encoding queue", 1),
            ("ZRANGE best 0 -1 WITHSCORES", 2),
            ("XRANGE visits - +", 1),
            ("INFO server", 10),
            ("GET none", 1),
            ("KEYS tree:00*", 9),
            ("SORT_RO kinds ALPHA", 2),
        ] {
            let r = db.ask(q, 10).unwrap_or_else(|e| panic!("{image}: {q}: {e}"));
            assert_eq!(r.rows.len(), rows, "{image}: {q}: {r:?}");
        }
        assert!(db.ask("KEYS *", 10).unwrap().more);
        // It is still in the right database, and everything is as it was.
        assert_eq!(db.ask("GET tree:001", 1).unwrap().rows[0][0].as_deref(), Some("Apple 1"));
        assert_eq!(truth(), before, "{image}");
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_redis_logs_in_and_is_never_open_to_others() {
    let c = Container::redis(SERVERS[0], &[]);
    c.redis_ask("0", &["ACL", "SETUSER", "ann", "on", ">s3cret", "~*", "+@all"]);
    c.redis_ask("0", &["CONFIG", "SET", "requirepass", "s3cret"]);
    let near = |who: &str| Redis::connect(&Address::read(&format!("redis://{who}localhost:{}/0", c.port)).unwrap(), &Way::default());
    for who in ["ann:s3cret@", ":s3cret@", "default:s3cret@"] {
        near(who).unwrap_or_else(|e| panic!("{who}: {e}"));
    }
    assert!(near("").err().unwrap().contains("needs a password"));
    let wrong = near("ann:wrong-one@").err().unwrap();
    assert!(wrong.contains("WRONGPASS") && !wrong.contains("wrong-one"), "{wrong}");
    // To another computer, nothing goes without encryption, unless the user has said so.
    let far = |scheme: &str, unencrypted: bool| {
        let way = Way { at: Some(([127, 0, 0, 1], c.port).into()), unencrypted, ..Way::default() };
        let done = Redis::connect(&Address::read(&format!("{scheme}://:s3cret@cache.orchard.example/0")).unwrap(), &way);
        (done.err(), way.refused.lock().unwrap().clone())
    };
    let (why, refused) = far("redis", false);
    assert!(why.unwrap().contains("rediss://") && refused == Some(Refused::Unencrypted));
    assert!(far("redis", true).0.is_none());
    assert!(far("rediss", false).0.unwrap().contains("encryption failed"));
}
