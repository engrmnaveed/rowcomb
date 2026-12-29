//! Which databases may be compared, how far, and what is said about it. That the differences are the right ones is tested in rowcomb-memory.
use rowcomb_app::{
    App,
    labels::{Nobody, Person},
};
use rowcomb_memory::What;
use std::fs;

/// Types the name that it is asked for, and remembers the question.
struct Yes(&'static str, String);
impl Person for Yes {
    fn ask(&mut self, question: &str) -> Option<String> {
        self.1 += question;
        Some(self.0.into())
    }
}

#[test]
fn two_files_are_compared_and_made_alike() {
    let dir = tempfile::tempdir().unwrap();
    let at = |n: &str| dir.path().join(n);
    fs::create_dir(at(".git")).unwrap();
    let sql = |n: &str, sql: &str| rusqlite::Connection::open(at(n)).unwrap().execute_batch(sql).unwrap();
    let ask = |n: &str, sql: &str| rusqlite::Connection::open(at(n)).unwrap().query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
    let orchard = "create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple'), (2, 'Pear')";
    for n in ["early.db", "late.db", "live.db"] {
        sql(n, orchard);
    }
    sql(
        "late.db",
        "insert into trees values (3, 'Fig'); update trees set kind = 'Quince' where id = 2; create table rows (id int); create index by_kind on trees (kind)",
    );
    let app =
        || App::new(dir.path().to_path_buf(), [("ROWCOMB_HOME".to_string(), at("home").to_string_lossy().into_owned())].into()).unwrap();

    let said = app().compare("early.db", "late.db", None).unwrap();
    for want in ["early.db, compared with late.db", "~1", "−1", "the table is only in late.db", "The index by_kind is only in late.db"] {
        assert!(said.text.contains(want), "{want} isn't in {}", said.text);
    }
    let table = app().compare("early.db", "late.db", Some("trees")).unwrap().text;
    assert!(table.contains("kind: Quince → Pear") && !table.contains("rows"), "{table}");
    // It is no change of the other one, and what is shown there since its last checkpoint stays what it was.
    assert!(
        app().changes(Some("late.db"), None, None).is_err()
            || app().checkpoints("late.db").unwrap().text.contains("To compare early.db with it")
    );
    assert!(app().compare("early.db", "early.db", None).unwrap_err().contains("same database"));

    // Of production, only how it is made, and it can't be made like anything.
    app().label("live.db", "production", &mut Yes("live.db", String::new())).unwrap();
    let live = app().compare("early.db", "live.db", None).unwrap();
    assert!(live.text.contains("are made alike") && live.text.contains("no rows") && live.json["rows_compared"] == false, "{}", live.text);
    let live = app().compare("live.db", "late.db", None).unwrap();
    assert!(live.text.contains("The index by_kind is only in late.db") && !live.text.contains("Quince"), "{}", live.text);
    assert!(app().make_like_by_hand("live.db", "late.db", None, &mut Yes("live.db", String::new())).unwrap_err().contains("production"));
    assert!(
        app()
            .make_like_by_hand("early.db", "live.db", None, &mut Yes("early.db", String::new()))
            .unwrap_err()
            .contains("Only databases whose rows can be compared")
    );
    assert!(app().make_like("live.db", "late.db", &What::Everything, "x", "y").unwrap_err().contains("production"));

    // What came since both were compared isn't written over.
    let page = app().compare_for_page("early.db", "late.db", None, 500).unwrap();
    let (since, seen) = (page["since"]["id"].as_str().unwrap(), page["seen"].as_str().unwrap());
    sql("early.db", "insert into trees values (9, 'New')");
    let why = app().make_like("early.db", "late.db", &What::Everything, since, seen).unwrap_err();
    assert!(why.contains("nothing was changed") && why.contains("Compare them again"), "{why}");
    // A single row, a table, and everything.
    let page = app().compare_for_page("early.db", "late.db", None, 500).unwrap();
    let trees = page["tables"].as_array().unwrap().iter().find(|t| t["table"] == "trees").unwrap().clone();
    let one = What::Rows("trees".into(), vec![vec![Some("3".into())]]);
    app().make_like("early.db", "late.db", &one, page["since"]["id"].as_str().unwrap(), trees["seen"].as_str().unwrap()).unwrap();
    assert_eq!(ask("early.db", "select group_concat(id || kind) from (select * from trees order by id)"), "1Apple,2Pear,3Fig,9New");
    let mut person = Yes("early.db", String::new());
    let done = app().make_like_by_hand("early.db", "late.db", None, &mut person).unwrap();
    assert!(person.1.contains("becomes as it is in late.db"), "{}", person.1);
    let all = "select group_concat(sql, ';') || (select group_concat(id || kind) from (select * from trees order by id)) from (select sql from sqlite_master order by name)";
    assert_eq!(ask("early.db", all), ask("late.db", all));
    assert!(app().compare("early.db", "late.db", None).unwrap().text.contains("are alike"));
    // And back.
    let d = app().fresh("early.db").unwrap();
    let c = app().store(&d).find(done.json["before"]["id"].as_str().unwrap()).unwrap();
    app().roll_back(&d, &c, &What::Everything, None).unwrap();
    assert_eq!(ask("early.db", "select group_concat(id || kind) from (select * from trees order by id)"), "1Apple,2Pear,3Fig,9New");
}

/// An agent can keep a checkpoint, and never take a name away from one, or put another state under it.
#[test]
fn a_name_is_only_changed_by_a_person() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let c = rusqlite::Connection::open(dir.path().join("orchard.db")).unwrap();
    c.execute_batch("create table trees (id integer primary key)").unwrap();
    let home = dir.path().join("home").to_string_lossy().into_owned();
    let app = App::new(dir.path().to_path_buf(), [("ROWCOMB_HOME".to_string(), home)].into()).unwrap();
    let take = |app: &App| {
        app.checkpoint("orchard.db", false, &mut Nobody, &mut |_, _, _| {}).unwrap().json["checkpoint"]["id"].as_str().unwrap().to_string()
    };
    let first = take(&app);
    app.keep("orchard.db", &first, "before the move", &mut Nobody).unwrap();
    app.keep("orchard.db", &first, "before the move", &mut Nobody).unwrap();
    assert!(app.keep("orchard.db", &first, "old", &mut Nobody).unwrap_err().contains("Only a person"));
    std::thread::sleep(std::time::Duration::from_millis(5));
    let second = take(&app);
    assert!(app.keep("orchard.db", &second, "before the move", &mut Nobody).unwrap_err().contains("already"));
    app.keep("orchard.db", &first, "old", &mut Yes("orchard.db", String::new())).unwrap();
    assert_eq!(app.store(&app.fresh("orchard.db").unwrap()).find("old").unwrap().id, first);
}
