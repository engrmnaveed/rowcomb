//! Real Redis and Valkey servers are changed at random. A script on the server itself says what is true.
use rowcomb_drivers::{Way, redis::Redis};
use rowcomb_memory::{Changes, Copy, Kind, Store, What};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::collections::BTreeMap;

const SERVERS: [&str; 2] = ["redis:8-alpine", "valkey/valkey:8-alpine"];

const ORCHARD: &str = r"
    for i = 1, 300 do redis.call('SET', 'tree:' .. i, 'Apple ' .. i) end
    for i = 1, 40 do redis.call('HSET', 'row:' .. i, 'name', 'Row ' .. i, 'n\0x', i, 'odd', '\255\\x41') end
    for i = 1, 300 do redis.call('RPUSH', 'queue', 'job ' .. i % 7); redis.call('SADD', 'kinds', 'kind ' .. i); redis.call('ZADD', 'best', i / 3, 'Ann ' .. i) end
    redis.call('SET', 'odd\nkey\t\\', '\0\1\255'); redis.call('SET', '\\x41', '\\x42'); redis.call('SET', 'empty', '')
    redis.call('ZADD', 'ends', '-inf', 'a', '+inf', 'b', 0.1, 'c', 1e300, 'd')
    for i = 1, 5 do redis.call('XADD', 'visits', i .. '-1', 'who', 'Ann', 'n', i) end
    redis.call('XGROUP', 'CREATE', 'visits', 'readers', 2)
    redis.call('SET', 'session:1', 'x', 'PXAT', ARGV[1]); redis.call('HSET', 'session:2', 'a', 'b'); redis.call('PEXPIREAT', 'session:2', ARGV[1])
    return 1";

/// Every key with its kind, its end and its content, as bytes. The order in sets and hashes is nobody's business.
const TRUTH: &str = r"
    local function hex(s) return (s:gsub('.', function(c) return string.format('%02x', c:byte()) end)) end
    local all = {}
    for _, k in ipairs(redis.call('KEYS', '*')) do
        local kind, ends, v = redis.call('TYPE', k).ok, redis.call('PEXPIRETIME', k), {}
        if kind == 'string' then v = {hex(redis.call('GET', k))}
        elseif kind == 'list' then for i, x in ipairs(redis.call('LRANGE', k, 0, -1)) do v[i] = hex(x) end
        elseif kind == 'set' then for i, x in ipairs(redis.call('SMEMBERS', k)) do v[i] = hex(x) end; table.sort(v)
        elseif kind == 'hash' then local h = redis.call('HGETALL', k); for i = 1, #h, 2 do v[#v + 1] = hex(h[i]) .. '=' .. hex(h[i + 1]) end; table.sort(v)
        elseif kind == 'zset' then for i, x in ipairs(redis.call('ZRANGE', k, 0, -1, 'WITHSCORES')) do v[i] = hex(x) end
        elseif kind == 'stream' then
            for i, x in ipairs(redis.call('XRANGE', k, '-', '+')) do v[i] = x[1] .. ':' .. hex(table.concat(x[2], '|')) end
            for _, g in ipairs(redis.call('XINFO', 'GROUPS', k)) do v[#v + 1] = g[2] .. g[8] end
        end
        all[#all + 1] = hex(k) .. ' ' .. kind .. ' ' .. ends .. ' ' .. table.concat(v, ',')
    end
    table.sort(all)
    return table.concat(all, '\n')";

struct Orchard<'a> {
    c: &'a Container,
    db: String,
    store: Store,
    _dir: tempfile::TempDir,
}
impl Orchard<'_> {
    fn new(c: &Container, n: u64, ends: u128) -> Orchard<'_> {
        c.redis_ask(&n.to_string(), &["EVAL", ORCHARD, "0", &ends.to_string()]);
        let dir = tempfile::tempdir().unwrap();
        Orchard { c, db: n.to_string(), store: Store::new(dir.path(), "orchard"), _dir: dir }
    }
    fn open(&self) -> Redis {
        Redis::connect(&Address::read(&format!("redis://localhost:{}/{}", self.c.port, self.db)).unwrap(), &Way::default()).unwrap()
    }
    fn truth(&self) -> BTreeMap<String, String> {
        let text = self.c.redis_ask(&self.db, &["--raw", "EVAL", TRUTH, "0"]);
        text.lines().filter_map(|l| l.split_once(' ')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    fn run(&self, words: &[&str]) {
        self.c.redis_ask(&self.db, words);
    }
    fn take(&self) {
        self.store.take(&mut self.open(), Kind::Start, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap();
    }
    fn changes(&self) -> Changes {
        self.store.changes(&mut self.open(), &self.store.start().unwrap(), None, 1000).unwrap()
    }
    fn back(&self, what: &What) -> Result<(), String> {
        let seen = self.changes().seen;
        let seen = if *what == What::Everything { Some(seen.as_str()) } else { None };
        self.store.roll_back(&mut self.open(), &self.store.start().unwrap(), what, seen).map(|_| ())
    }
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self, most: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % most
    }
}
fn step(d: &mut Dice) -> Vec<String> {
    let n = 1 + d.roll(300);
    let all = |t: &[&str]| t.iter().map(|w| w.replace('@', &n.to_string())).collect::<Vec<_>>();
    match d.roll(20) {
        0 => all(&["SET", "tree:@", "Pear"]),
        1 => all(&["DEL", "tree:@"]),
        2 => all(&["SET", "new:@", "\\x41"]),
        3 => all(&["HSET", "row:3", "name", "@"]),
        4 => all(&["HDEL", "row:4", "name"]),
        5 => all(&["LPUSH", "queue", "@"]),
        6 => all(&["LTRIM", "queue", "0", "@"]),
        7 => all(&["SREM", "kinds", "kind @"]),
        8 => all(&["ZINCRBY", "best", "0.1", "Ann @"]),
        9 => all(&["ZADD", "ends", "0.30000000000000004", "@"]),
        10 => all(&["XADD", "visits", "*", "who", "Bo"]),
        11 => all(&["XTRIM", "visits", "MAXLEN", "2"]),
        12 => all(&["EXPIRE", "tree:@", "5000"]),
        13 => all(&["PERSIST", "session:1"]),
        14 => all(&["RENAME", "tree:@", "tree:7"]),
        // Another kind under the same name.
        15 => all(&["EVAL", "redis.call('DEL', 'tree:@'); redis.call('SADD', 'tree:@', 'x')", "0"]),
        16 => all(&["FLUSHDB"]),
        17 => all(&["DEL", "queue", "kinds", "best", "visits"]),
        18 => all(&["EVAL", "for i = 1, 9000 do redis.call('SET', 'many:' .. i, i) end", "0"]),
        _ => all(&["XGROUP", "DESTROY", "visits", "readers"]),
    }
}

fn now() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_whatever_happened_to_redis_comes_back() {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    std::thread::scope(|s| {
        for image in SERVERS {
            s.spawn(move || {
                let c = Container::redis(image, &[]);
                std::thread::scope(|s| {
                    for n in 0..4u64 {
                        let c = &c;
                        s.spawn(move || {
                            let mut d = Dice(given * 1000 + n);
                            let o = Orchard::new(c, n, now() + 3_600_000);
                            for round in 0..6 {
                                let before = o.truth();
                                o.take();
                                assert!(o.changes().tables.is_empty(), "{image}");
                                let steps: Vec<Vec<String>> = (0..1 + d.roll(5)).map(|_| step(&mut d)).collect();
                                let what = format!("{image}, run {n}, round {round}: {steps:?}");
                                steps.iter().for_each(|s| o.run(&s.iter().map(String::as_str).collect::<Vec<_>>()));
                                let after = o.truth();
                                let changes = o.changes();
                                let said = changes.tables.first().map_or((0, 0, 0), |t| (t.new, t.changed, t.gone));
                                let new = after.keys().filter(|k| !before.contains_key(*k)).count() as u64;
                                let gone = before.keys().filter(|k| !after.contains_key(*k)).count() as u64;
                                let changed = before.iter().filter(|(k, v)| after.get(*k).is_some_and(|w| w != *v)).count() as u64;
                                assert_eq!(said, (new, changed, gone), "{what}");
                                o.back(&What::Everything).unwrap_or_else(|e| panic!("{what}: {e}"));
                                assert_eq!(o.truth(), before, "after {what}");
                            }
                        });
                    }
                });
            });
        }
    });
}

/// Two databases that began alike and went different ways.
#[test]
#[ignore = "needs Docker"]
fn with_docker_what_differs_between_two_databases_of_redis_is_found_and_made_alike() {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    std::thread::scope(|s| {
        for image in SERVERS {
            s.spawn(move || {
                let c = Container::redis(image, &[]);
                let ends = now() + 3_600_000;
                std::thread::scope(|s| {
                    for n in 0..4u64 {
                        let c = &c;
                        s.spawn(move || {
                            let mut d = Dice(given * 1000 + 500 + n);
                            let (a, b) = (Orchard::new(c, n, ends), Orchard::new(c, 8 + n, ends));
                            for round in 0..4 {
                                let mut some = |o: &Orchard| {
                                    let all: Vec<Vec<String>> = (0..d.roll(4)).map(|_| step(&mut d)).collect();
                                    all.iter().for_each(|s| o.run(&s.iter().map(String::as_str).collect::<Vec<_>>()));
                                    format!("{all:?}")
                                };
                                let what = format!("{image}, run {n}, round {round}: {} // {}", some(&a), some(&b));
                                let (there, here) = (a.truth(), b.truth());
                                let p = a
                                    .store
                                    .take(&mut a.open(), Kind::Compare, "Test", Copy::Usual, &mut |_, _, _| {})
                                    .unwrap()
                                    .against("A", "B");
                                let found = a.store.changes(&mut b.open(), &p, None, 1000).unwrap();
                                let said = found.tables.first().map_or((0, 0, 0), |t| (t.new, t.changed, t.gone));
                                let new = here.keys().filter(|k| !there.contains_key(*k)).count() as u64;
                                let gone = there.keys().filter(|k| !here.contains_key(*k)).count() as u64;
                                let changed = there.iter().filter(|(k, v)| here.get(*k).is_some_and(|w| w != *v)).count() as u64;
                                assert_eq!(said, (new, changed, gone), "{what}");
                                let done = a
                                    .store
                                    .make_like(&b.store, &mut b.open(), &p, &What::Everything, Some(&found.seen))
                                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                                assert_eq!(b.truth(), there, "after {what}");
                                b.store
                                    .roll_back(&mut b.open(), &done.before, &What::Everything, None)
                                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                                assert_eq!((a.truth(), b.truth()), (there, here), "back after {what}");
                            }
                        });
                    }
                });
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_keys_that_end_by_themselves_are_not_missing() {
    let c = Container::redis(SERVERS[0], &[]);
    // It ends twelve seconds from now. Ten seconds before that it counts as gone.
    let o = Orchard::new(&c, 0, now() + 13_000);
    o.take();
    assert!(o.changes().tables.is_empty());
    std::thread::sleep(std::time::Duration::from_secs(4));
    assert!(o.changes().tables.is_empty(), "it ends soon, and that is no change");
    std::thread::sleep(std::time::Duration::from_secs(10));
    assert_eq!(c.redis_ask("0", &["EXISTS", "session:1", "session:2"]), "0");
    assert!(o.changes().tables.is_empty(), "it has ended, and that is no change");
    // A roll back of the rest works, whether few or many keys are different.
    for damage in [vec!["DEL", "tree:1"], vec!["FLUSHALL"]] {
        o.run(&damage);
        o.back(&What::Everything).unwrap_or_else(|e| panic!("{damage:?}: {e}"));
        assert_eq!(c.redis_ask("0", &["DBSIZE"]), "348", "{damage:?}");
        assert!(o.changes().tables.is_empty());
    }
    // Single keys.
    o.run(&["MSET", "tree:1", "x", "tree:2", "x", "tree:900", "x"]);
    let key = |k: &str| vec![Some(k.to_string())];
    o.back(&What::Rows("keys".into(), vec![key("tree:1"), key("tree:900")])).unwrap();
    assert_eq!(c.redis_ask("0", &["--raw", "MGET", "tree:1", "tree:2", "tree:900"]).trim_end(), "Apple 1\nx");
}
