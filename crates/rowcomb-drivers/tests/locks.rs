//! While Rowcomb writes to a SQLite file, nobody else may write in the middle of that, whatever else Rowcomb does with the file meanwhile.
use rowcomb_drivers::{Driver, Window, sqlite::Sqlite};
use rowcomb_reach::project::is_sqlite;
use std::{path::Path, process::Command, sync::mpsc};

/// The user's own program. Locks are held for a whole program, so it has to be another one than this.
#[test]
#[ignore = "started by the test below"]
fn somebody_else_writes() {
    let c = rusqlite::Connection::open(std::env::var("ORCHARD").unwrap()).unwrap();
    c.busy_timeout(std::time::Duration::ZERO).unwrap();
    c.execute("insert into trees (kind) values ('Fig')", []).unwrap();
}
fn others_can_write(file: &Path) -> bool {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "somebody_else_writes", "--ignored"]).env("ORCHARD", file).output().unwrap().status.success()
}

#[test]
fn looking_at_a_file_lets_nobody_in_while_it_is_written() {
    for mode in ["delete", "wal"] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("orchard.db");
        let c = rusqlite::Connection::open(&file).unwrap();
        c.pragma_update(None, "journal_mode", mode).unwrap();
        c.execute_batch("create table trees (id integer primary key, kind text)").unwrap();
        drop(c);
        assert!(others_can_write(&file), "nobody is writing yet");
        let trees = |db: &mut Sqlite| db.tables().unwrap().into_iter().find(|t| t.name == "trees").unwrap();
        let (begun, wait) = mpsc::channel();
        let (go, on) = mpsc::channel::<()>();
        std::thread::scope(|s| {
            let of = &file;
            let writes = s.spawn(move || {
                let mut db = Sqlite::connect(of, false).unwrap();
                let t = trees(&mut db);
                let mut n = 0;
                db.bring(&t, &["kind".into()], &mut || {
                    n += 1;
                    if n == 3 {
                        begun.send(()).unwrap();
                        // If the test fails meanwhile, this mustn't wait for ever.
                        on.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
                    }
                    Ok((n < 6).then(|| vec![Some("Pear".into())]))
                })
            });
            wait.recv().unwrap();
            assert!(!others_can_write(&file), "{mode}: it is being written to");
            for look in 0..3 {
                assert!(is_sqlite(&file));
                let mut db = Sqlite::connect(&file, false).unwrap();
                let t = trees(&mut db);
                db.rows(&t, &Window { limit: 5, ..Window::default() }).unwrap();
                assert!(db.rights(&[t]).unwrap().is_some_and(|r| r.changes == 1));
                drop(db);
                assert!(!others_can_write(&file), "{mode}, look {look}: the lock is still there");
            }
            go.send(()).unwrap();
            assert_eq!(writes.join().unwrap().unwrap(), 5);
        });
        assert!(others_can_write(&file));
        let n: i64 = rusqlite::Connection::open(&file).unwrap().query_row("select count(*) from trees", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 7, "{mode}: two of the others, and five of ours");
    }
}
