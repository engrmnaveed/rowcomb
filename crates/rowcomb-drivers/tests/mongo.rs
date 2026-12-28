//! Looking into MongoDB and asking it, on real servers.
use rowcomb_drivers::{
    Do, Driver as _, Edit, Keep as _, Refused, Run, Way, Window,
    mongo::{Candidate, Failure, Mongo},
};
use rowcomb_reach::address::Address;
use rowcomb_testing::Container;
use std::collections::BTreeSet;

const SERVER: &str = "mongo:8.0";

const ORCHARD: &str = r#"
    db.trees.insertMany([...Array(500).keys()].map((i) => ({_id: i + 1, kind: ["Apple", "Pear", "Plum"][i % 3], planted: ISODate("2020-03-01"), row: i % 20, notes: i % 50 ? undefined : null, size: {height: 2.5, crown: [1, 2]}})), {ignoreUndefined: true});
    db.trees.createIndex({kind: 1, row: -1}); db.trees.createIndex({planted: 1}, {name: "when", sparse: true});
    db.harvests.insertMany([{tree: 1, kilos: 8.6}, {tree: 2, kilos: NumberDecimal("4.10")}, {_id: "own", tree: NumberLong(3)}, {_id: 5, kilos: 1}, {_id: {a: 1}, kilos: 2}]);
    db.createView("apples", "trees", [{$match: {kind: "Apple"}}]);
    db.createCollection("weather", {timeseries: {timeField: "at"}}); db.weather.insertOne({at: ISODate("2026-01-01"), rain: 3});
    db.createCollection("empty"); "#;

fn open(c: &Container, more: &str) -> Mongo {
    Mongo::connect(&Address::read(&format!("mongodb://localhost:{}/orchard_dev{more}", c.port)).unwrap(), &Way::default()).unwrap()
}
fn on_both(test: impl Fn(&Container, bool) + Sync) {
    std::thread::scope(|s| {
        for set in [false, true] {
            let test = &test;
            s.spawn(move || {
                let c = Container::mongo(SERVER, set, &[], &[]);
                c.mongo_ask("orchard_dev", ORCHARD);
                test(&c, set);
            });
        }
    });
}
/// Everything that all databases hold, as the server's own shell sees it.
const TRUTH: &str = r#"
    const all = {};
    for (const d of db.adminCommand({listDatabases: 1, nameOnly: true}).databases.map((d) => d.name).filter((n) => !["local", "config"].includes(n)).sort()) {
        const x = db.getSiblingDB(d);
        for (const c of x.getCollectionInfos().filter((c) => !c.name.startsWith("system.buckets")).sort((a, b) => a.name < b.name ? -1 : 1))
            all[d + "." + c.name] = [c.type, c.options, c.type == "view" ? [] : x.getCollection(c.name).getIndexes(), x.getCollection(c.name).find().sort({_id: 1}).toArray()];
    }
    EJSON.stringify(all, {relaxed: false})"#;

#[test]
#[ignore = "needs Docker"]
fn with_docker_mongodb_tells_what_there_is() {
    on_both(|c, set| {
        let mut db = open(c, "");
        let mut all = db.tables().unwrap();
        let about: Vec<_> = all.iter().map(|t| (t.name.as_str(), t.kind.as_str(), t.rows)).collect();
        assert_eq!(
            about,
            [
                ("apples", "view", None),
                ("empty", "collection", Some(0)),
                ("harvests", "collection", Some(5)),
                ("trees", "collection", Some(500)),
                ("weather", "time series", None)
            ]
        );
        assert!(all[3].bytes > 10_000 && all[3].holds_rows() && !all[0].holds_rows() && !all[4].holds_rows());
        let t = all[3].clone();
        for (back, sort) in
            [(false, None), (true, None), (false, Some(("_id".to_string(), true))), (false, Some(("row".to_string(), false)))]
        {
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
            assert_eq!((seen.len(), seen.iter().map(|r| r[0].clone()).collect::<BTreeSet<_>>().len()), (500, 500), "{back} {sort:?}");
        }
        let first = db.rows(&t, &Window { limit: 2, ..Window::default() }).unwrap();
        assert_eq!(first.columns, ["_id", "kind", "planted", "row", "notes", "size"]);
        assert_eq!(first.kinds, ["int", "string", "date", "int", "", "object"]);
        let row = |r: &[Option<String>]| r.iter().map(|v| v.clone().unwrap_or("-".into())).collect::<Vec<_>>().join(" | ");
        assert_eq!(row(&first.rows[0]), r#"1 | Apple | 2020-03-01T00:00:00Z | 0 | null | {"height":2.5,"crown":[1,2]}"#);
        assert_eq!(row(&first.rows[1]), r#"2 | Pear | 2020-03-01T00:00:00Z | 1 | - | {"height":2.5,"crown":[1,2]}"#);
        // Ids of several kinds are all found, forwards and backwards.
        let h = all[2].clone();
        for back in [false, true] {
            let (mut ids, mut after) = (vec![], vec![]);
            loop {
                let r = db.rows(&h, &Window { after, back, limit: 1, ..Window::default() }).unwrap();
                let id = r.rows[0][0].clone().unwrap();
                ids.push(id.clone());
                after = vec![id];
                if !r.more {
                    break;
                }
            }
            assert_eq!(ids.len(), 5, "{ids:?}");
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 5, "{ids:?}");
            assert!(ids.contains(&"own".to_string()) && ids.contains(&"5".to_string()) && ids.contains(&"{\"a\":1}".to_string()));
        }
        let find =
            |db: &mut Mongo, f: &str| db.rows(&t, &Window { find: Some(f.into()), limit: 1000, ..Window::default() }).unwrap().rows.len();
        assert_eq!((find(&mut db, "PLUM"), find(&mut db, "nothing"), find(&mut db, "2.5")), (166, 0, 500));
        for name in [0, 4, 1] {
            db.rows(&all[name].clone(), &Window { limit: 5, ..Window::default() }).unwrap();
        }
        // A view needs no ids. It is counted from the start, and every row says its place.
        c.mongo_ask("orchard_dev", "db.createView('bare', 'trees', [{$sort: {_id: 1}}, {$project: {_id: 0, kind: 1}}])");
        let bare = db.tables().unwrap().into_iter().find(|t| t.name == "bare").unwrap();
        assert!(bare.key.is_empty());
        for back in [false, true] {
            let (mut places, mut after) = (vec![], vec![]);
            loop {
                let r = db.rows(&bare, &Window { after, back, limit: 70, ..Window::default() }).unwrap();
                assert_eq!(r.columns, ["kind"]);
                let some: Vec<usize> = r.rows.iter().map(|r| r[1].as_ref().unwrap().parse().unwrap()).collect();
                after = vec![if back { some[0] } else { some[some.len() - 1] }.to_string()];
                places.extend(some);
                if !r.more {
                    break;
                }
            }
            places.sort_unstable();
            assert_eq!(places, (1..=500).collect::<Vec<_>>(), "{back}");
        }
        c.mongo_ask("orchard_dev", "db.bare.drop()");
        db.describe(&mut all).unwrap();
        let fields: Vec<_> = all[2].columns.iter().map(|c| (c.name.as_str(), c.kind.as_str(), c.nullable)).collect();
        assert_eq!(
            fields,
            [("_id", "objectId, string, int, object", false), ("tree", "int, long", true), ("kilos", "double, decimal, int", true)]
        );

        let pulse = db.pulse().unwrap();
        db.ask("db.trees.find()", 5).unwrap();
        assert_eq!(db.pulse().unwrap(), pulse, "reading is no news");
        for change in [
            "db.trees.updateOne({_id: 1}, {$set: {kind: 'Peat'}})",
            "db.trees.findOneAndUpdate({_id: 1}, {$set: {kind: 'Pear'}})",
            "db.trees.deleteOne({_id: 1})",
            "db.empty.drop()",
            "db.trees.createIndex({row: 1})",
        ] {
            let pulse = db.pulse().unwrap();
            c.mongo_ask("orchard_dev", change);
            assert_ne!(db.pulse().unwrap(), pulse, "{change}");
        }
        // What a transaction writes, others only see at its end. So the end is news, whatever was counted before. Alone, a server has none.
        if set {
            let script = "const s = db.getMongo().startSession(), t = s.getDatabase('orchard_dev').trees; s.startTransaction(); t.updateOne({_id: 2}, {$set: {kind: 'Peat'}}); print(1); sleep(4000); s.commitTransaction()";
            std::thread::scope(|s| {
                let agent = s.spawn(|| c.mongo_ask("orchard_dev", script));
                std::thread::sleep(std::time::Duration::from_millis(3000));
                let pulse = db.pulse().unwrap();
                agent.join().unwrap();
                assert_ne!(db.pulse().unwrap(), pulse, "the end of a transaction");
            });
        }
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_questions_to_mongodb_can_only_read() {
    on_both(|c, set| {
        c.mongo_ask("other", "db.kept.insertOne({_id: 1})");
        let before = c.mongo_ask("orchard_dev", TRUTH);
        let mut db = open(c, "");
        for a in [
            "db.trees.insertOne({a: 1})",
            "db.trees.deleteMany({})",
            "db.trees.updateMany({}, {$set: {a: 1}})",
            "db.trees.drop()",
            "db.dropDatabase()",
            "db.trees.aggregate([{$out: 'x'}])",
            "db.trees.aggregate([{$match: {}}, {$out: {db: 'other', coll: 'kept'}}])",
            "db.trees.aggregate([{$merge: 'x'}])",
            "db.trees.aggregate([{$merge: {into: {db: 'other', coll: 'kept'}, whenMatched: 'replace'}}])",
            "db.trees.aggregate([{$out: 'x'}], {explain: false})",
            "db.trees.aggregate([{$out: 'x'}]).explain('executionStats')",
            "db.trees.aggregate([{$merge: 'x'}]).explain('allPlansExecution')",
            "db.trees.aggregate([{$facet: {a: [{$out: 'x'}]}}])",
            "db.trees.aggregate([{$lookup: {from: 'trees', as: 'a', pipeline: [{$out: 'x'}]}}])",
            "db.trees.aggregate([{$unionWith: {coll: 'trees', pipeline: [{$merge: 'x'}]}}])",
            "db.trees.aggregate({$out: 'x'})",
            "db.aggregate([{$documents: [{a: 1}]}, {$out: 'x'}])",
            "db.trees.find({$where: 'db.trees.drop()'})",
            "db.trees.find({$where: function() { return db.dropDatabase() }})",
            "db.trees.find().forEach(function(d) { db.trees.deleteOne(d) })",
            "db.trees.find().map((d) => d)",
            "db.trees.findAndModify({query: {}, remove: true})",
            "db.trees.findOneAndDelete({})",
            "db.trees.mapReduce('x', 'y', {out: 'x'})",
            "db.trees.bulkWrite([{deleteMany: {filter: {}}}])",
            "db.trees.renameCollection('x')",
            "db.trees.createIndex({a: 1})",
            "db.trees.dropIndexes()",
            "db.createCollection('x')",
            "db.runCommand({drop: 'trees'})",
            "db.adminCommand({shutdown: 1})",
            "db.shutdownServer()",
            "db.getSiblingDB('other').kept.drop()",
            "db.trees.find(); db.trees.drop()",
            "db.trees.getIndexes().drop()",
            "db.trees.countDocuments().drop()",
            "use other",
            "nothing",
            "",
        ] {
            let said = db.ask(a, 10);
            assert!(said.is_err(), "{a}: {said:?}");
        }
        for (q, rows) in [
            ("db.trees.find()", 10),
            ("db.trees.find({kind: 'Apple', row: {$gte: 3}}, {kind: 1}).sort({_id: -1}).skip(2).limit(3)", 3),
            ("db.trees.findOne({_id: 7})", 1),
            ("db.trees.findOne({_id: 'none'})", 0),
            ("db.trees.find({kind: /^p/i}).count()", 1),
            ("db.trees.countDocuments({kind: 'Pear'})", 1),
            ("db.trees.estimatedDocumentCount()", 1),
            ("db.trees.distinct('kind')", 3),
            ("db.trees.aggregate([{$group: {_id: '$kind', n: {$sum: 1}}}, {$sort: {_id: 1}}])", 3),
            ("db.trees.aggregate([{$match: {kind: 'Apple'}}]).toArray()", 10),
            ("db.apples.find()", 10),
            ("db.weather.find()", 1),
            ("db.getCollection('trees').find({planted: ISODate('2020-03-01')})", 10),
            ("db.trees.getIndexes()", 3),
            ("db.getCollectionNames()", 5),
            ("show collections", 5),
            ("db.trees.find({kind: 'Apple'}).explain()", 4),
            ("db.trees.find({$where: 'this.row == 1'}).limit(2)", 2),
        ] {
            let r = db.ask(q, 10).unwrap_or_else(|e| panic!("{q}: {e}"));
            assert!(r.rows.len() == rows || q.contains("explain") && r.rows.len() > 1, "{q}: {r:?}");
        }
        assert_eq!(db.ask("db.trees.countDocuments({kind: 'Pear'})", 1).unwrap().rows[0][0].as_deref(), Some("167"));
        assert!(db.ask("db.trees.find()", 10).unwrap().more && !db.ask("db.trees.find().limit(5)", 10).unwrap().more);
        // An option is kept to, or refused, but never left out without a word.
        let first = |r: rowcomb_drivers::Rows| r.rows[0][0].clone().unwrap();
        let loose = "{collation: {locale: 'en', strength: 2}}";
        for (q, is) in [
            (format!("db.trees.countDocuments({{kind: 'APPLE'}}, {loose})"), "167"),
            (format!("db.trees.find({{kind: 'APPLE'}}, {{}}, {loose}).count()"), "167"),
            (format!("db.trees.aggregate([{{$match: {{kind: 'APPLE'}}}}, {{$count: 'n'}}], {loose})"), "167"),
            ("db.trees.countDocuments({}, {limit: 2})".into(), "2"),
            ("db.trees.findOne({}, {}, {sort: {_id: -1}})".into(), "500"),
        ] {
            assert_eq!(first(db.ask(&q, 5).unwrap_or_else(|e| panic!("{q}: {e}"))), is, "{q}");
        }
        for q in [
            "db.trees.find({}, {}, {tailable: true})",
            "db.trees.countDocuments({}, {odd: 1})",
            "db.trees.aggregate([], {bypassDocumentValidation: true})",
        ] {
            assert!(db.ask(q, 5).unwrap_err().contains("doesn't know the option"), "{q}");
        }
        // A question that never ends is stopped, and the connection is as good as before.
        db.patience = std::time::Duration::from_millis(500);
        let why = db.ask("db.trees.find({$where: 'while (true) {}'})", 10).unwrap_err();
        assert!(why.contains("time"), "{why}");
        assert_eq!(db.ask("db.trees.findOne({_id: 7})", 1).unwrap().rows.len(), 1);
        assert_eq!(c.mongo_ask("orchard_dev", TRUTH), before, "replica set: {set}");
    });
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mongodb_logs_in_and_is_never_open_to_others() {
    let c = Container::mongo(SERVER, false, &["-e", "MONGO_INITDB_ROOT_USERNAME=root", "-e", "MONGO_INITDB_ROOT_PASSWORD=s3cret"], &[]);
    let near = |who: &str, more: &str| {
        Mongo::connect(&Address::read(&format!("mongodb://{who}localhost:{}/{more}", c.port)).unwrap(), &Way::default())
    };
    // While it sets itself up, it starts twice.
    rowcomb_testing::wait_for("the login", || near("root:s3cret@", "").is_ok());
    let make = "const root = db.getSiblingDB('admin'); root.auth('root', 's3cret'); db.createUser({user: 'ann', pwd: 'pä/ss@1', roles: ['readWrite']}); db.createUser({user: 'old', pwd: 'x,=y', roles: ['read'], mechanisms: ['SCRAM-SHA-1']})";
    c.mongo_ask("orchard_dev", make);
    for (who, more) in [
        ("root:s3cret@", ""),
        ("root:s3cret@", "?authSource=admin"),
        ("root:s3cret@", "orchard_dev?authSource=admin"),
        // Many leave it out, and other programs then say no. We look where users usually are as well.
        ("root:s3cret@", "orchard_dev"),
        ("ann:p%C3%A4%2Fss%401@", "orchard_dev"),
        ("old:x,%3Dy@", "orchard_dev"),
    ] {
        let mut db = near(who, more).unwrap_or_else(|e| panic!("{who} {more}: {e}"));
        db.tables().unwrap();
        db.pulse().unwrap();
    }
    assert!(near("", "orchard_dev").err().unwrap().contains("needs a password"));
    for (who, more) in [("root:wrong-one@", ""), ("nobody:wrong-one@", "orchard_dev"), ("old:wrong-one@", "orchard_dev")] {
        let wrong = near(who, more).err().unwrap();
        assert!(wrong.contains("refuses this name or password") && !wrong.contains("wrong-one"), "{wrong}");
    }
    // To another computer, nothing goes without encryption, unless the user has said so.
    let far = |more: &str, unencrypted: bool| {
        let way = Way { at: Some(([127, 0, 0, 1], c.port).into()), unencrypted, ..Way::default() };
        let done = Mongo::connect(&Address::read(&format!("mongodb://root:s3cret@db.orchard.example/{more}")).unwrap(), &way);
        (done.err(), way.refused.lock().unwrap().clone())
    };
    let (why, refused) = far("", false);
    assert!(why.unwrap().contains("no encryption") && refused == Some(Refused::Unencrypted));
    assert!(far("", true).0.is_none());
    assert!(far("?tls=true", true).0.unwrap().contains("encryption failed"));
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_mongodb_is_changed_by_hand_all_or_nothing() {
    on_both(|c, set| {
        let mut db = open(c, "");
        let t = db.tables().unwrap().into_iter().find(|t| t.name == "trees").unwrap();
        let some = |all: &[(&str, Option<&str>)]| all.iter().map(|(k, v)| (k.to_string(), v.map(String::from))).collect::<Vec<_>>();
        let edit = |what, key: &str, was: &[(&str, Option<&str>)], now: &[(&str, Option<&str>)]| Edit {
            what,
            key: if key.is_empty() { vec![] } else { vec![key.into()] },
            was: some(was),
            now: some(now),
        };
        let one = |id: &str| c.mongo_ask("orchard_dev", &format!("EJSON.stringify(db.trees.findOne({{_id: {id}}}), {{relaxed: false}})"));
        db.change(
            &t,
            &[
                edit(
                    Do::Set,
                    "1",
                    &[("kind", Some("Apple"))],
                    &[("kind", Some("Quince")), ("row", Some("7")), ("notes", None), ("new", Some("[1, {\"a\": 2.5}]"))],
                ),
                edit(Do::Remove, "2", &[("_id", Some("2")), ("kind", Some("Pear")), ("notes", None)], &[]),
                edit(Do::Add, "", &[], &[("kind", Some("Fig")), ("_id", Some("1000")), ("planted", Some("2026-12-27T00:00:00Z"))]),
            ],
        )
        .unwrap();
        assert_eq!(
            one("1"),
            r#"{"_id":{"$numberInt":"1"},"kind":"Quince","planted":{"$date":{"$numberLong":"1583020800000"}},"row":{"$numberInt":"7"},"size":{"height":{"$numberDouble":"2.5"},"crown":[{"$numberInt":"1"},{"$numberInt":"2"}]},"new":[{"$numberInt":"1"},{"a":{"$numberDouble":"2.5"}}]}"#
        );
        assert_eq!(one("2"), "null");
        assert_eq!(one("1000"), r#"{"_id":{"$numberInt":"1000"},"kind":"Fig","planted":{"$date":{"$numberLong":"1798329600000"}}}"#);
        let truth = || c.mongo_ask("orchard_dev", TRUTH);
        let before = truth();
        for (bad, why) in [
            (edit(Do::Set, "3", &[("kind", Some("Apple"))], &[("kind", Some("x"))]), "Somebody has changed"),
            (edit(Do::Set, "2", &[], &[("kind", Some("x"))]), "Somebody has changed"),
            (edit(Do::Add, "", &[], &[("_id", Some("3"))]), "already"),
            (edit(Do::Set, "3", &[], &[("_id", Some("4"))]), "can't be changed"),
            (edit(Do::Set, "3", &[], &[("row", Some("{\"a\":"))]), "ends too early"),
        ] {
            // The good one in front of it must not stay either.
            let said = db.change(
                &t,
                &[
                    edit(Do::Set, "5", &[], &[("kind", Some("Medlar"))]),
                    edit(Do::Remove, "6", &[], &[]),
                    edit(Do::Add, "", &[], &[("kind", Some("x"))]),
                    bad,
                ],
            );
            assert!(said.as_ref().is_err_and(|e| e.contains(why)), "{set} {why}: {said:?}");
            assert_eq!(truth(), before, "{set} {why}");
        }

        // Statements: first how many it is about, and then for real.
        for (s, n) in [
            ("db.trees.updateMany({kind: 'Plum'}, {$set: {kind: 'Mirabelle'}})", Some(166)),
            ("db.trees.updateOne({kind: 'Mirabelle'}, {$inc: {row: 1}})", Some(1)),
            ("db.trees.deleteMany({row: {$gt: 100}})", Some(0)),
            (
                "db.trees.updateMany({kind: 'PEAR'}, {$set: {kind: 'Pear', sweet: true}}, {collation: {locale: 'en', strength: 2}})",
                Some(166),
            ),
            ("db.trees.updateOne({}, {$set: {last: true}}, {sort: {_id: -1}})", Some(1)),
            ("db.trees.updateOne({_id: 'x'}, {$set: {a: 1}}, {upsert: true})", Some(1)),
            ("db.trees.replaceOne({_id: 'x'}, {b: 2})", Some(1)),
            ("db.trees.deleteOne({_id: 'x'})", Some(1)),
            ("db.trees.insertMany([{_id: 'y'}, {_id: 'z'}])", Some(2)),
            ("db.trees.createIndex({row: 1})", None),
            ("db.trees.dropIndex('row_1')", None),
            ("db.createCollection('new', {capped: true, size: 10000})", None),
            ("db.new.renameCollection('newer')", None),
            ("db.newer.drop()", None),
            ("db.trees.aggregate([{$limit: 2}, {$out: 'two'}])", None),
            ("db.runCommand({drop: 'two'})", None),
        ] {
            let before = truth();
            assert_eq!(db.run_one(s, Run::Try).unwrap_or_else(|e| panic!("{s}: {e}")), n, "{s}");
            assert_eq!(truth(), before, "trying {s} changes nothing");
            db.run_one(s, Run::Write(n)).unwrap_or_else(|e| panic!("{s}: {e}"));
            assert!(truth() != before || n == Some(0), "{s}");
        }
        let before = truth();
        assert!(db.run_one("db.trees.deleteMany({kind: 'Mirabelle'})", Run::Write(Some(3))).unwrap_err().contains("you saw 3"));
        assert!(db.run_one("db.trees.deleteMany()", Run::Try).unwrap_err().contains("which documents"));
        assert!(db.run_one("db.trees.insertMany([{_id: 'v'}, {_id: 'y'}])", Run::Write(None)).is_err());
        let why = db.run_one("db.trees.insertMany([{_id: 'v'}, {_id: 'y'}])", Run::Write(None)).unwrap_err();
        if set {
            assert_eq!(truth(), before);
        } else {
            assert!(why.contains("may be written"), "{why}");
        }
        assert!(
            db.run_one("db.trees.updateMany({}, {$set: {a: 1}}, {multi: false})", Run::Try)
                .unwrap_err()
                .contains("doesn't know the option")
        );
    });
}

/// Three real servers that belong together. Whatever the order, whoever is silent and whoever is chosen next, Rowcomb is with the one that is
/// written to, and says so when there is none.
#[test]
#[ignore = "needs Docker"]
fn with_docker_the_server_that_is_written_to_is_chosen() {
    let (c, ports) = Container::mongo_group(SERVER, &["-p", "127.0.0.1::27020", "-p", "127.0.0.1::27021"], "", "");
    c.mongo_ask("orchard", "db.trees.insertOne({_id: 1, kind: 'Apple'}, {writeConcern: {w: 3}})");
    // Two that don't belong to them: one that runs alone, and one of another group.
    for (port, more) in [(27020, ""), (27021, "--replSet meadow")] {
        let run = format!(
            "mkdir /data/db/{port}; mongod --port {port} --dbpath /data/db/{port} --bind_ip_all --wiredTigerCacheSizeGB 0.25 {more} --logpath /tmp/{port}.log --fork"
        );
        c.run(&["bash", "-c", &run]);
    }
    let ready = "try { rs.status() } catch (e) { rs.initiate({_id: 'meadow', members: [{_id: 0, host: 'localhost:27021'}]}) }; db.hello().isWritablePrimary";
    rowcomb_testing::wait_for("another group", || c.mongo_at(27021, "admin", ready).is_ok_and(|t| t.ends_with("true")));
    let also = |inside: &str| rowcomb_testing::docker(&["port", &c.name, inside]).rsplit(':').next().unwrap().parse().unwrap();
    let ports = [ports[0], ports[1], ports[2], also("27020"), also("27021")];

    // The name says which one it is, and the port leads there from here. Nobody but the test knows both.
    let one = |i: usize, more: &str, port: u16| Candidate {
        address: Address::read(&format!("mongodb://{}.orchard.example:{}/orchard{more}", ["a", "b", "c", "alone", "m"][i], 27017 + i))
            .unwrap(),
        open: Box::new(move || {
            if port == 0 {
                return Err("The connection failed: nobody is there".into());
            }
            Ok((Way { at: Some(([127, 0, 0, 1], port).into()), unencrypted: true, ..Way::default() }, i))
        }),
    };
    let whys = |f: Vec<Failure<usize>>| f.into_iter().map(|f| f.why).collect::<Vec<_>>();
    let pick = |all: Vec<Candidate<usize>>| Mongo::choose(all).map(|c| (c.mongo, c.kept)).map_err(whys);
    let of = |which: &[usize], more: &str| pick(which.iter().map(|i| one(*i, more, ports[*i])).collect());
    for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
        for more in ["", "?replicaSet=orchard"] {
            assert_eq!(of(&order, more).map(|r| r.1), Ok(0), "{order:?} {more}");
        }
    }
    assert!(of(&[0, 1, 2], "?replicaSet=meadow").err().unwrap().iter().all(|w| w.contains("the group orchard") && w.contains("meadow")));
    // Both of the strangers say that they can be written to. One that runs alone is never meant beside others, and of two groups nobody knows
    // which one is, unless the address says it.
    for _ in 0..5 {
        for more in ["", "?replicaSet=orchard"] {
            assert_eq!(of(&[3, 1, 0], more).map(|r| r.1), Ok(0), "{more}");
        }
        assert_eq!(of(&[4, 0, 1], "?replicaSet=orchard").map(|r| r.1), Ok(0));
        assert_eq!(of(&[0, 1, 4], "?replicaSet=meadow").map(|r| r.1), Ok(4));
        assert!(of(&[4, 0, 1], "").err().unwrap().iter().all(|w| w.contains("meadow and orchard") && w.contains("?replicaSet=")));
    }
    assert!(of(&[3], "?replicaSet=orchard").err().unwrap()[0].contains("belongs to no group"));
    assert_eq!(of(&[3], "").map(|r| r.1), Ok(3), "alone it is what is meant");

    // One that never says a word doesn't hold up the others, and one that isn't there doesn't either.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mute = silent.local_addr().unwrap().port();
    for (more, most) in [("?replicaSet=orchard", 2), ("", 5)] {
        let start = std::time::Instant::now();
        assert_eq!(pick(vec![one(1, more, mute), one(2, more, 0), one(0, more, ports[0])]).map(|r| r.1), Ok(0));
        assert!(start.elapsed().as_secs() < most, "{more}: {:?}", start.elapsed());
    }
    assert_eq!(pick(vec![one(0, "", 0), one(1, "", 0)]).err().unwrap().len(), 2);

    // Without the one that is written to, another one can be looked at, and says why it is good for nothing else.
    let (mut second, i) = of(&[1, 2], "").unwrap();
    assert!(i > 0 && second.ask("db.trees.find()", 5).unwrap().rows.len() == 1);
    assert_eq!(second.tables().unwrap().iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["trees"]);
    assert_eq!(second.ask("db.trees.countDocuments({})", 5).unwrap().rows[0][0].as_deref(), Some("1"));
    assert!(second.objects().is_ok() && second.pulse().is_ok() && second.still_fits());
    let refused = second.run_one("db.trees.insertOne({_id: 2})", Run::Write(None)).unwrap_err();
    assert!(refused.contains("isn't written to now"), "{refused}");
    for refused in [second.hold_still().unwrap_err(), second.begin(&[]).unwrap_err(), second.lack().unwrap()] {
        assert!(refused.contains("can only be looked at"), "{refused}");
    }
    assert!(connect_one(&ports, 0).lack().is_none() && connect_one(&ports, 1).hold_still().unwrap_err().contains("name all of them"));

    // The one that is written to can't be reached, as without a VPN. It is named, and the others stay good for looking.
    let choice = Mongo::choose(vec![one(0, "", mute), one(1, "", ports[1]), one(2, "", ports[2])]).map_err(whys).unwrap();
    let (mut looked, failures) = (choice.mongo, choice.failures);
    assert_eq!(failures.iter().map(|f| (f.address.servers()[0].1, f.why.as_str())).collect::<Vec<_>>(), [(27017, "It doesn't answer")]);
    assert!(looked.still_fits() && looked.pulse().is_ok());
    assert!(looked.hold_still().unwrap_err().contains("can only be looked at"));
    // A single server has to belong to the group that the address names as well.
    let single = |i: usize, more: &str| {
        let way = Way { at: Some(([127, 0, 0, 1], ports[i]).into()), unencrypted: true, ..Way::default() };
        Mongo::connect(&Address::read(&format!("mongodb://one.orchard.example/orchard{more}")).unwrap(), &way).map(|_| ())
    };
    assert_eq!((single(0, "?replicaSet=orchard"), single(3, "")), (Ok(()), Ok(())));
    assert!(single(0, "?replicaSet=meadow").unwrap_err().contains("the group orchard"));
    assert!(single(3, "?replicaSet=orchard").unwrap_err().contains("belongs to no group"));

    // The group chooses another one. The old connection notices it, whatever is asked of it, and the next one is right.
    let connect = || of(&[0, 1, 2], "").unwrap();
    let (mut looks, mut works, mut rests, mut writes) = (connect().0, connect().0, connect().0, connect().0);
    assert!(rests.still_fits() && looks.pulse().is_ok());
    let _ = c.mongo_at(27017, "admin", "rs.stepDown(120, 10)");
    rowcomb_testing::wait_for("another one to be chosen", || {
        of(&[1, 2], "").is_ok_and(|(mut m, _)| m.run_one("db.trees.insertOne({})", Run::Write(None)).is_ok())
    });
    // One that could only be looked at is left as soon as there is one to write to again.
    assert!(second.pulse().unwrap_err().contains("to write to again") && second.is_closed());
    assert!(looks.pulse().is_err() && looks.is_closed());
    assert!(works.hold_still().is_err() && works.is_closed());
    assert!(!rests.still_fits());
    assert!(writes.run_one("db.trees.insertOne({_id: 3})", Run::Write(None)).is_err() && writes.is_closed());
    let (mut now, i) = connect();
    assert!(i > 0);
    now.run_one("db.trees.insertOne({_id: 4})", Run::Write(None)).unwrap();
    assert!(now.pulse().is_ok() && now.still_fits());
    let held = c.mongo_at(27017 + i as u16, "orchard", "db.trees.countDocuments({_id: {$in: [2, 3, 4]}})").unwrap();
    assert_eq!(held, "1", "only what was said to be written is there");
}
fn connect_one(ports: &[u16], i: usize) -> Mongo {
    let way = Way { at: Some(([127, 0, 0, 1], ports[i]).into()), unencrypted: true, ..Way::default() };
    Mongo::connect(&Address::read("mongodb://one.orchard.example/orchard").unwrap(), &way).unwrap()
}
