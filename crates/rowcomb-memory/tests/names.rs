//! A checkpoint with a name stays, while others make room for newer ones.
use rowcomb_drivers::sqlite::Sqlite;
use rowcomb_memory::{Copy, Kind, Store};
use rusqlite::Connection;

#[test]
fn one_with_a_name_is_never_cleaned_away() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    let c = Connection::open(&file).unwrap();
    c.execute_batch("create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple')").unwrap();
    let mut db = Sqlite::connect(&file, false).unwrap();
    let store = Store::new(&dir.path().join("state"), "orchard");
    let mut take = |why: &str| {
        std::thread::sleep(std::time::Duration::from_millis(3));
        store.take(&mut db, Kind::Start, why, Copy::Usual, &mut |_, _, _| {}).unwrap().id
    };
    let first = take("the first");
    store.call(&first, "  before the harvest ").unwrap();
    let second = take("the second");
    for n in 0..9 {
        take(&n.to_string());
    }
    let all = store.all();
    assert_eq!(all.len(), 6, "five without a name, and the one with it");
    assert!(all.iter().all(|c| c.id != second), "one without a name makes room");
    assert_eq!(store.find("before the harvest").unwrap().id, first);
    assert_eq!(store.find(&first).unwrap().name.as_deref(), Some("before the harvest"));
    assert_eq!(store.start().unwrap().why, "8", "changes are still shown since the newest");

    // What can't be a name, and what can't be taken twice.
    let newest = all[0].id.clone();
    for bad in ["", "   ", "two\nlines", "2026-12-29", "000000000001-001", &"x".repeat(61)] {
        assert!(store.call(&newest, bad).is_err(), "{bad:?}");
    }
    assert!(store.call(&newest, "before the harvest").unwrap_err().contains("already"));
    assert!(store.call("../..", "elsewhere").is_err());
    store.call(&first, "before the picking").unwrap();
    assert!(store.find("before the harvest").is_none(), "it has one name");
    store.call(&first, "before the picking").unwrap();

    store.forget(&first).unwrap();
    assert!(store.find("before the picking").is_none());
    assert_eq!(store.all().len(), 5);
    // Names don't fill the disk without an end.
    for n in 0..20 {
        let id = take("more");
        store.call(&id, &format!("name {n}")).unwrap();
    }
    let id = take("one too many");
    assert!(store.call(&id, "name 20").unwrap_err().contains("20 checkpoints"));
}

/// However few checkpoints there are, together they only take so much of the disk.
#[test]
fn checkpoints_of_a_large_database_make_room_earlier() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    let c = Connection::open(&file).unwrap();
    c.execute_batch("create table trees (id integer primary key, noise blob)").unwrap();
    let mut store = Store::new(&dir.path().join("state"), "orchard");
    store.most_space = 350_000;
    let take = |store: &Store, kind: Kind| {
        // Nothing that could be written shorter, and another one each time.
        c.execute_batch("delete from trees; insert into trees (noise) values (randomblob(50000))").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        store.take(&mut Sqlite::connect(&file, false).unwrap(), kind, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap().id
    };
    let first = take(&store, Kind::Start);
    store.call(&first, "before the harvest").unwrap();
    let command = take(&store, Kind::Command);
    let all: Vec<String> = (0..5).map(|_| take(&store, Kind::Start)).collect();
    let left: Vec<String> = store.all().into_iter().map(|c| c.id).collect();
    assert!(store.space() <= 350_000, "{}", store.space());
    assert!(left.len() < 7 && left.contains(&first) && left.contains(&command) && left.contains(&all[4]), "{left:?}");
    // The last one of each kind stays, whatever it takes.
    store.most_space = 1;
    let last = take(&store, Kind::Start);
    let left: Vec<String> = store.all().into_iter().map(|c| c.id).collect();
    assert_eq!(left, [last, command, first]);
}
