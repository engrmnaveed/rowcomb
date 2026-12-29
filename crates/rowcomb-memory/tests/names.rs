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

/// However few checkpoints there are, together they only take so much of the disk, besides those that always stay.
#[test]
fn checkpoints_of_a_large_database_make_room_earlier() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orchard.db");
    let c = Connection::open(&file).unwrap();
    c.execute_batch("create table trees (id integer primary key, noise blob)").unwrap();
    let mut store = Store::new(&dir.path().join("state"), "orchard");
    let take = |store: &Store, kind: Kind, new: bool| {
        // Nothing that could be written shorter, and another one each time. Without a change, the files are shared.
        if new {
            c.execute_batch("delete from trees; insert into trees (noise) values (randomblob(50000))").unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(3));
        store.take(&mut Sqlite::connect(&file, false).unwrap(), kind, "Test", Copy::Usual, &mut |_, _, _| {}).unwrap().id
    };
    let ids = |store: &Store| store.all().into_iter().map(|c| c.id).collect::<Vec<_>>();
    let first = take(&store, Kind::Start, true);
    store.call(&first, "before the harvest").unwrap();
    let one = store.space();
    let command = take(&store, Kind::Command, true);
    // Room for one more than those that always stay, and a half.
    store.most_space = one * 3 / 2;
    let all: Vec<String> = (0..4).map(|_| take(&store, Kind::Start, true)).collect();
    assert_eq!(ids(&store), [&all[3], &all[2], &command, &first].map(String::clone));
    // What was left behind by a program that ended in the middle takes no room from others.
    let broken = store.folder().join(".broken");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(broken.join("0"), vec![1u8; 500_000]).unwrap();
    let last = take(&store, Kind::Start, true);
    assert_eq!(ids(&store), [&last, &all[3], &command, &first].map(String::clone));
    // Two that hold the same rows only take the room of one, where a file can have two names.
    #[cfg(unix)]
    {
        let same = take(&store, Kind::Start, false);
        assert_eq!(ids(&store), [&same, &last, &all[3], &command, &first].map(String::clone));
    }
    // The last one of each kind stays, whatever it takes.
    store.most_space = 1;
    let last = take(&store, Kind::Start, true);
    assert_eq!(ids(&store), [&last, &command, &first].map(String::clone));
}
