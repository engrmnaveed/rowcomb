//! Real MongoDB servers are changed at random. The server's own tools say what is true, byte by byte.
use rowcomb_drivers::{Way, mongo::Mongo};
use rowcomb_memory::{Changes, Copy, Kind, Store, What};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::{
    collections::BTreeMap,
    io::{Read as _, Write as _},
};

const SERVER: &str = "mongo:8.0";

const ORCHARD: &str = r#"
    db.createCollection("trees", {validator: {kind: {$type: "string"}}, validationLevel: "moderate"});
    db.trees.insertMany([...Array(400).keys()].map((i) => ({_id: i + 1, kind: ["Apple", "Pear", "Plum"][i % 3], tag: "t" + i, n: i % 7, planted: ISODate("2020-03-01")})));
    db.trees.createIndex({tag: 1}, {unique: true}); db.trees.createIndex({kind: 1, n: -1}, {partialFilterExpression: {n: {$gt: 2}}});
    db.harvests.insertMany([...Array(200).keys()].map((i) => ({tree: i, kilos: i / 8, picker: {name: "Ann", since: NumberLong(i)}})));
    db.harvests.createIndex({picker: "text"}, {default_language: "german"}); db.harvests.createIndex({at: "2dsphere"});
    db.getCollection('odd names.and "quotes"').insertMany([
        {_id: 1.5, a: 1, b: NumberLong(1), c: 1.0000001, d: NumberDecimal("1.00"), e: Double(1)}, {_id: "x", z: 1, a: 2}, {_id: null, v: null}, {_id: {b: 1, a: 2}, "": 1, "a.b": {"$c": 1}},
        {_id: UUID("0123456789abcdef0123456789abcdef".replace(/(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-")), v: BinData(0, "AAEC"), w: BinData(5, "AAECAwQFBgcICQoLDA0ODw==")},
        {_id: ISODate("1969-01-01T00:00:00.123Z"), r: /a\/b/im, t: Timestamp(5, 6), m: MinKey(), x: MaxKey(), c: Code("x", {y: 1}), f: [[], {}, [[1]]], u: "\u0000Äpfel 🍎\n\t"},
        {_id: "65a1b2c3d4e5f60718293a4b", v: "2026-12-22T00:00:00Z"}, {_id: ObjectId("65a1b2c3d4e5f60718293a4b"), v: ISODate("2026-12-22")}, {_id: "", v: Infinity, w: -0.0, x: NaN}]);
    db.createCollection("log", {capped: true, size: 100000}); db.log.insertMany([{n: 1}, {n: 2}, {n: 3}]);
    db.createCollection("names", {collation: {locale: "de", strength: 2}, clusteredIndex: undefined}); db.names.insertMany([{_id: "Ann"}, {_id: "Bo"}]);
    db.createCollection("own", {clusteredIndex: {key: {_id: 1}, unique: true}}); db.own.insertMany([{_id: 1}, {_id: 2}]);
    db.createView("apples", "trees", [{$match: {kind: "Apple"}}, {$project: {tag: 1}}]); db.createView("late", "apples", []);"#;

struct Orchard<'a> {
    c: &'a Container,
    db: String,
    store: Store,
    _dir: tempfile::TempDir,
}
impl Orchard<'_> {
    fn new(c: &Container, n: u64) -> Orchard<'_> {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchard { c, db: format!("orchard_{n}"), store: Store::new(dir.path(), "orchard"), _dir: dir };
        o.run(ORCHARD);
        o
    }
    fn open(&self) -> Mongo {
        Mongo::connect(&Address::read(&format!("mongodb://localhost:{}/{}", self.c.port, self.db)).unwrap(), &Way::default()).unwrap()
    }
    /// Every document, index and option, as MongoDB's own tools write them for a backup.
    fn truth(&self) -> BTreeMap<String, String> {
        let script = r#"d=$(mktemp -d); mongodump --quiet --db "$1" --out "$d" && cd "$d/$1" && for f in *.bson; do [ -s "$f" ] && bsondump --quiet "$f" | sed "s/^/$f /"; done
            mongosh --quiet --norc "$1" --eval 'for (const c of db.getCollectionInfos()) print("made " + c.name + "=" + EJSON.stringify([c.type, c.options, c.type == "view" ? [] : db.getCollection(c.name).getIndexes().sort((a, b) => a.name < b.name ? -1 : 1)], {relaxed: false}))'; rm -r "$d""#;
        let text = self.c.run(&["bash", "-c", script, "bash", &self.db]);
        let mut all = BTreeMap::new();
        for l in text.lines() {
            let (k, v) = if l.starts_with("made ") { l.split_once('=').unwrap() } else { (l, "") };
            all.insert(k.to_string(), v.to_string());
        }
        all
    }
    fn run(&self, script: &str) {
        self.c.mongo_ask(&self.db, script);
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
fn step(d: &mut Dice) -> String {
    let n = 1 + d.roll(400);
    let all = [
        "db.trees.updateOne({_id: @}, {$set: {kind: 'Quince'}})",
        "db.trees.deleteOne({_id: @})",
        "db.trees.updateMany({n: 3}, {$inc: {n: 1.5}})",
        "db.trees.insertOne({_id: 'new @', kind: 'Fig', tag: 'new @'})",
        // Two of them change places, where a value may be there only once.
        "const a = db.trees.findOne({_id: 5}), b = db.trees.findOne({_id: 6}); if (a && b) { db.trees.updateOne({_id: 5}, {$set: {tag: 'x'}}); db.trees.updateOne({_id: 6}, {$set: {tag: a.tag}}); db.trees.updateOne({_id: 5}, {$set: {tag: b.tag}}) }",
        "db.trees.deleteMany({})",
        "db.trees.drop()",
        "db.trees.dropIndexes()",
        "db.trees.createIndex({n: 1}, {name: 'by n', expireAfterSeconds: 1e9})",
        "db.runCommand({collMod: 'trees', validator: {}})",
        "db.harvests.updateMany({tree: {$lt: @}}, [{$set: {picker: {name: '$picker.name', since: {$toInt: '$picker.since'}}}}])",
        "db.harvests.updateMany({tree: @}, {$unset: {kilos: 1}, $set: {weight: 5}})",
        "db.harvests.renameCollection('older', true)",
        "db.harvests.drop(); db.createCollection('harvests'); db.harvests.insertOne({_id: 1})",
        "db.getCollection('odd names.and \"quotes\"').updateMany({}, {$set: {a: NumberLong(1)}})",
        "db.getCollection('odd names.and \"quotes\"').deleteMany({_id: {$type: 'string'}})",
        "db.log.insertOne({n: @})",
        "db.names.insertOne({_id: 'Cem @'})",
        "db.own.deleteOne({_id: 1}); db.own.insertOne({_id: 1, now: 'other'})",
        "db.apples.drop()",
        "db.late.drop(); db.createCollection('late'); db.late.insertOne({a: 1})",
        "db.trees.drop(); db.createView('trees', 'harvests', [])",
        "db.fresh.insertMany([...Array(3000).keys()].map((i) => ({i}))); db.fresh.createIndex({i: 1})",
        "db.dropDatabase(); db.trees.insertOne({_id: 1})",
        "db.trees.updateOne({_id: 7}, [{$replaceWith: {_id: '$_id', planted: '$planted', n: '$n', tag: '$tag', kind: '$kind'}}])",
    ];
    all[d.roll(all.len() as u64) as usize].replace('@', &n.to_string())
}

fn whatever(set: bool, part: u64) {
    let given: u64 = std::env::var("ROWCOMB_DICE").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
    let c = Container::mongo(SERVER, set, &[], &[]);
    std::thread::scope(|s| {
        for n in 0..4u64 {
            let c = &c;
            s.spawn(move || {
                let mut d = Dice(given * 1000 + n + part * 100);
                let o = Orchard::new(c, n);
                for round in 0..6 {
                    let before = o.truth();
                    assert!(before.len() > 600, "{before:?}");
                    o.take();
                    let none = o.changes();
                    assert!(none.tables.is_empty() && none.others.is_empty(), "{none:?}");
                    let steps: Vec<String> = (0..1 + d.roll(4)).map(|_| step(&mut d)).collect();
                    let what = format!("replica set {set}, run {n}, round {round}: {steps:?}");
                    o.run(&steps.iter().map(|s| format!("try {{ {s} }} catch (e) {{}}")).collect::<Vec<_>>().join(";\n"));
                    let after = o.truth();
                    let changes = o.changes();
                    assert_eq!(changes.tables.is_empty() && changes.others.is_empty(), after == before, "{what}: {changes:?}");
                    o.back(&What::Everything).unwrap_or_else(|e| panic!("{what}: {e}"));
                    let now = o.truth();
                    for k in before.keys().chain(now.keys()) {
                        assert_eq!(now.get(k), before.get(k), "{k} after {what}");
                    }
                }
            });
        }
    });
}
#[test]
#[ignore = "needs Docker"]
fn with_docker_whatever_happened_to_a_lone_mongodb_comes_back() {
    whatever(false, 0);
}
#[test]
#[ignore = "needs Docker"]
fn with_docker_whatever_happened_to_a_replica_set_comes_back() {
    whatever(true, 1);
}

fn on_both(test: impl Fn(&Container, bool) + Sync) {
    std::thread::scope(|s| {
        for set in [false, true] {
            let test = &test;
            s.spawn(move || test(&Container::mongo(SERVER, set, &[], &[]), set));
        }
    });
}
fn keys(all: &[&str]) -> Vec<Vec<Option<String>>> {
    all.iter().map(|k| vec![Some(k.to_string())]).collect()
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_part_of_mongodb_comes_back_and_nothing_else() {
    on_both(|c, set| {
        let o = Orchard::new(c, 0);
        o.take();
        let before = o.truth();
        o.run("db.trees.updateMany({_id: {$lte: 3}}, {$set: {kind: 'Fig'}}); db.trees.deleteOne({_id: 4}); db.trees.insertOne({_id: 'new', kind: 'Fig', tag: 'q'}); db.trees.createIndex({planted: 1}); db.harvests.deleteMany({tree: 5}); db.other.insertOne({_id: 1})");
        let after = o.truth();
        // Two rows of five.
        o.back(&What::Rows("trees".into(), keys(&["1", "4"]))).unwrap();
        let now = o.truth();
        let trees =
            |all: &BTreeMap<String, String>, id: &str| all.keys().find(|k| k.starts_with(&format!("trees.bson {{\"_id\":{id},"))).cloned();
        for id in [1, 4] {
            let id = format!("{{\"$numberInt\":\"{id}\"}}");
            assert!(trees(&now, &id).is_some() && trees(&now, &id) == trees(&before, &id), "{set} {id}");
        }
        for id in ["{\"$numberInt\":\"2\"}", "\"new\""] {
            assert_eq!(trees(&now, id), trees(&after, id), "{set} {id}");
        }
        assert!(o.back(&What::Rows("trees".into(), keys(&["1"]))).unwrap_err().contains("aren't different any more"));
        // A new one goes, and an id that would be in the way of nothing.
        o.back(&What::Rows("trees".into(), keys(&["new"]))).unwrap();
        // One collection with everything that belongs to it.
        o.back(&What::Table("trees".into())).unwrap();
        let now = o.truth();
        for (k, v) in &before {
            if k.starts_with("trees") || k == "made trees" {
                assert_eq!(now.get(k), Some(v), "{set} {k}");
            }
        }
        assert!(now.contains_key("made other") && now.len() < before.len() + 3, "the others are as they were");
        o.back(&What::Everything).unwrap();
        assert_eq!(o.truth(), before);
        // And the way back from the roll back.
        let last = o.store.all().into_iter().max_by_key(|c| c.id.clone()).unwrap();
        o.store.roll_back(&mut o.open(), &last, &What::Everything, None).unwrap();
        assert!(o.truth().contains_key("made other"));
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_whoever_writes_to_mongodb_meanwhile_is_not_written_over() {
    use rowcomb_drivers::{Back, How, Keep as _, Scope};
    on_both(|c, set| {
        let o = Orchard::new(c, 0);
        o.take();
        let point = o.store.start().unwrap();
        for (damage, meanwhile, how) in [
            ("db.trees.updateOne({_id: 1}, {$set: {n: 100}})", "db.trees.updateOne({_id: 1}, {$set: {n: 200}})", "one that changed"),
            (
                "db.trees.insertOne({_id: 'x', kind: 'Fig', tag: 'x'})",
                "db.trees.updateOne({_id: 'x'}, {$set: {n: 200}})",
                "one that is new",
            ),
            ("db.trees.updateOne({_id: 1}, {$set: {n: 100}})", "db.trees.deleteOne({_id: 1})", "one that is gone by now"),
            ("db.trees.deleteOne({_id: 1})", "db.trees.insertOne({_id: 1, kind: 'Fig', tag: 'back'})", "one that is back by now"),
            ("db.trees.dropIndex('tag_1')", "db.trees.insertOne({_id: 'y', kind: 'Fig', tag: 'y'})", "a whole collection"),
            ("db.trees.drop()", "db.trees.insertOne({_id: 'z', kind: 'Fig', tag: 'z'})", "a whole collection that was gone"),
        ] {
            o.run(damage);
            let mut db = o.open();
            let tables = db.tables().unwrap();
            let t = point.tables.iter().find(|k| k.table.name == "trees").unwrap().table.clone();
            let whole = how.starts_with("a whole collection");
            db.begin(&tables).unwrap();
            let mut now = BTreeMap::new();
            // The comparison doesn't read what isn't there.
            if tables.iter().any(|x| x.name == t.name) {
                db.lines(&t, &["_id", "document"], None, &mut |l| {
                    now.insert(l[..l.iter().position(|b| *b == b'\t').unwrap()].to_vec(), l.to_vec());
                    Ok(())
                })
                .unwrap();
            }
            let mut was = BTreeMap::new();
            let kept = point.tables.iter().find(|k| k.table.name == "trees").unwrap();
            o.store
                .read(&point, kept, &mut |l| {
                    was.insert(l[..l.iter().position(|b| *b == b'\t').unwrap()].to_vec(), l.to_vec());
                    Ok(())
                })
                .unwrap();
            // Somebody is quicker, between the comparison and the first write.
            o.run(meanwhile);
            let truth = o.truth();
            let rows = How::Rows {
                remove: now.keys().filter(|k| !was.contains_key(*k)).cloned().collect(),
                change: was.iter().filter(|(k, l)| now.get(*k).is_some_and(|n| n != *l)).map(|(_, l)| l.clone()).collect(),
                add: was.iter().filter(|(k, _)| !now.contains_key(*k)).map(|(_, l)| l.clone()).collect(),
            };
            let plan = [Back { table: t.clone(), how: if whole { How::Whole { again: false } } else { rows } }];
            let mut feed = |_: &rowcomb_drivers::Table, take: rowcomb_drivers::Take| was.values().try_for_each(|l| take(l));
            let scope = if whole { Scope::Table } else { Scope::Rows };
            let said = db.put_back(&plan, std::slice::from_ref(&t), &point.objects, scope, &mut feed).and_then(|_| db.finish());
            assert!(said.is_err(), "{set} {how}: {said:?}");
            assert!(!db.is_half_done(), "{set} {how}: nothing was written yet");
            db.rest().unwrap();
            assert_eq!(o.truth(), truth, "{set} {how}");
            o.back(&What::Everything).unwrap();
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_roll_back_of_mongodb_that_fails_says_what_is_left() {
    on_both(|c, set| {
        let o = Orchard::new(c, 0);
        o.take();
        // The document that comes back needs a value that another one has by now, and that one wasn't chosen.
        o.run("db.trees.deleteOne({_id: 1}); db.trees.insertOne({_id: 'thief', kind: 'Fig', tag: 't0'}); db.trees.updateOne({_id: 2}, {$set: {n: 100}})");
        let before = o.truth();
        let why = o.back(&What::Rows("trees".into(), keys(&["1", "2"]))).unwrap_err();
        assert!(why.contains("E11000"), "{why}");
        if set {
            assert_eq!(o.truth(), before, "one step, so nothing is different");
        } else {
            assert!(why.contains("half done") && why.contains("the checkpoint"), "{why}");
            let last = o.store.all().into_iter().max_by_key(|c| c.id.clone()).unwrap();
            o.store.roll_back(&mut o.open(), &last, &What::Everything, None).unwrap();
            assert_eq!(o.truth(), before, "the way back that it names");
        }
        let careful = o.changes().careful;
        assert_eq!(careful.is_some(), !set, "{careful:?}");
        o.run("db.trees.createIndex({n: 1})");
        assert!(o.changes().careful.unwrap().contains("structure"));
        o.back(&What::Everything).unwrap();
        // Nothing of what was built on the way is left over.
        assert!(!o.truth().keys().any(|k| k.contains("rowcomb_back")));
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_bytes_that_no_program_should_write_come_back_from_mongodb() {
    on_both(|c, _| {
        let o = Orchard::new(c, 0);
        // Text that isn't text, a list whose places are out of order, a name that is there twice, and a number that nobody writes so.
        let one = |id: u8, more: &[u8]| {
            let mut d = vec![0, 0, 0, 0, 0x10, b'_', b'i', b'd', 0, id, 0, 0, 0];
            d.extend_from_slice(more);
            d.push(0);
            let long = d.len() as u8;
            d[0] = long;
            d
        };
        let bytes = [
            one(101, b"\x02a\0\x04\0\0\0\xff\xfe\xfd\0"),
            one(102, b"\x04l\0\x13\0\0\0\x107\0\x01\0\0\0\x103\0\x02\0\0\0\0"),
            one(103, b"\x10a\0\x01\0\0\0\x10a\0\x02\0\0\0"),
            one(104, b"\x13d\0\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\x77"),
            one(105, b"\x03d\0\x0c\0\0\0\x10\xff\0\x01\0\0\0\0"),
        ]
        .concat();
        // Past every tool that would refuse them, straight to the server.
        let mut body = b"\0\0\0\0\x02insert\0\x04\0\0\0bad\0\x02$db\0\x0a\0\0\0orchard_0\0\0".to_vec();
        body[0] = body.len() as u8;
        let mut m = vec![0; 16];
        m.extend_from_slice(&[0; 5]);
        m.extend_from_slice(&body);
        m.push(1);
        m.extend_from_slice(&(bytes.len() as i32 + 14).to_le_bytes());
        m.extend_from_slice(b"documents\0");
        m.extend_from_slice(&bytes);
        let long = m.len() as i32;
        m[..4].copy_from_slice(&long.to_le_bytes());
        m[12..16].copy_from_slice(&2013i32.to_le_bytes());
        let mut line = std::net::TcpStream::connect(("127.0.0.1", c.port)).unwrap();
        line.write_all(&m).unwrap();
        let mut said = [0; 200];
        let n = line.read(&mut said).unwrap();
        assert!(!String::from_utf8_lossy(&said[..n]).contains("err"), "{}", String::from_utf8_lossy(&said[..n]));
        let raw = || c.run(&["bash", "-c", &format!("mongodump --quiet --db {} --collection bad --out - | od -An -v -tx1", o.db)]);
        let before = raw();
        assert!(before.len() > 300, "{before}");
        o.take();
        assert!(o.changes().tables.is_empty());
        for damage in ["db.bad.deleteMany({})", "db.bad.drop()", "db.bad.updateMany({}, [{$set: {more: 1}}])"] {
            o.run(damage);
            assert_ne!(raw(), before, "{damage}");
            o.back(&What::Everything).unwrap_or_else(|e| panic!("{damage}: {e}"));
            assert_eq!(raw(), before, "{damage}");
        }
    });
}

/// Stands between Rowcomb and the server, and cuts the line as soon as a command with this word comes by, before or after it has arrived.
fn cutting(port: u16, word: &'static str, arrives: bool) -> u16 {
    use std::net::{Shutdown, TcpListener, TcpStream};
    let here = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = here.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for client in here.incoming() {
            let (mut client, mut server) = (client.unwrap(), TcpStream::connect(("127.0.0.1", port)).unwrap());
            let (mut answers, mut back) = (server.try_clone().unwrap(), client.try_clone().unwrap());
            std::thread::spawn(move || std::io::copy(&mut answers, &mut back));
            let mut some = vec![0; 1 << 20];
            while let Ok(n @ 1..) = client.read(&mut some) {
                let found = some[..n].windows(word.len()).any(|w| w == word.as_bytes());
                if found {
                    let _ = client.shutdown(Shutdown::Both);
                }
                if !found || arrives {
                    server.write_all(&some[..n]).unwrap();
                }
                if found {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    break;
                }
            }
            let _ = server.shutdown(Shutdown::Both);
        }
    });
    at
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_a_line_to_mongodb_that_breaks_is_no_false_answer() {
    on_both(|c, set| {
        let o = Orchard::new(c, 0);
        o.take();
        let before = o.truth();
        let word = if set { "commitTransaction" } else { "replaceWith" };
        for arrives in [false, true] {
            o.run("db.trees.updateOne({_id: 1}, {$set: {n: 100}}); db.trees.deleteOne({_id: 2})");
            let damaged = o.truth();
            let port = cutting(c.port, word, arrives);
            let mut db = Mongo::connect(&Address::read(&format!("mongodb://localhost:{port}/{}", o.db)).unwrap(), &Way::default()).unwrap();
            let why = o.store.roll_back(&mut db, &o.store.start().unwrap(), &What::Everything, None).map(|_| ()).unwrap_err();
            assert!(why.contains("broke"), "{why}");
            assert!(!why.contains("nothing was"), "it must not promise what it can't know: {why}");
            if set {
                assert!(why.contains("nobody knows"), "{why}");
                assert_eq!(o.truth(), if arrives { before.clone() } else { damaged }, "all of it or nothing");
                // The server holds what was begun for a minute, in case that we come back.
                o.run("db.adminCommand({killAllSessions: []})");
            }
            o.back(&What::Everything).unwrap();
            assert_eq!(o.truth(), before, "{set} {arrives}");
        }
    });
}
