//! From an agent's command to the roll back, on a real PostgreSQL.
use rowcomb_app::{
    App, Window,
    data::Who,
    labels::{Nobody, Person},
};
use rowcomb_testing::Container;
use serde_json::{Value, json};
use std::fs;

/// A person who types the same answer to every question.
struct Types(&'static str, String);
impl Person for Types {
    fn ask(&mut self, question: &str) -> Option<String> {
        self.1 = question.into();
        Some(format!("{}\n", self.0))
    }
}

/// A person who types one answer after the other.
struct Answers(Vec<&'static str>);
impl Person for Answers {
    fn ask(&mut self, _: &str) -> Option<String> {
        if self.0.is_empty() { None } else { Some(format!("{}\n", self.0.remove(0))) }
    }
}

struct Orchard {
    dir: tempfile::TempDir,
    c: Container,
}
impl Orchard {
    fn new() -> Orchard {
        let c = Container::postgres("orchard_dev", &[]);
        c.psql(
            "orchard_dev",
            "create table trees (id int primary key, kind text); insert into trees select i, 'Apple' from generate_series(1, 100) i;
             create table harvests (tree int references trees on delete cascade, kilos numeric); insert into harvests select i, i from generate_series(1, 100) i; analyze",
        );
        c.psql("orchard_dev", "create database orchard");
        c.psql("orchard", "create table people (name text); insert into people values ('Somebody real')");
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".env"), format!("DATABASE_URL=postgres://postgres:s3cret@localhost:{0}/orchard_dev\nLIVE_URL=postgres://postgres:s3cret@localhost:{0}/orchard\n", c.port)).unwrap();
        Orchard { dir, c }
    }
    fn app(&self) -> App {
        let shell = [
            ("ROWCOMB_HOME", self.dir.path().join("home").to_string_lossy().into_owned()),
            ("PATH", std::env::var("PATH").unwrap_or_default()),
        ];
        App::new(self.dir.path().to_path_buf(), shell.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).unwrap()
    }
    fn agent(&self, command: &str) -> Option<Value> {
        let event =
            json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": self.dir.path(), "tool_input": {"command": command}});
        self.app().guard_event(&event.to_string(), true).unwrap()
    }
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_what_an_agent_destroys_comes_back() {
    let o = Orchard::new();
    let app = o.app();
    let command = format!("psql postgres://postgres:s3cret@localhost:{}/orchard_dev -c 'drop table trees cascade'", o.c.port);
    let said = o.agent(&command).expect("the agent hears about the checkpoint");
    let said = &said["hookSpecificOutput"];
    assert!(
        said["additionalContext"].as_str().unwrap().contains("took a checkpoint of \"orchard_dev\" first (2 tables, 200 rows"),
        "{said}"
    );
    assert!(said.get("permissionDecision").is_none(), "whether the command may run is still for the agent's own rules to say");

    // The guard only looks. The command runs now.
    o.c.psql("orchard_dev", "drop table trees cascade; update harvests set kilos = 0 where tree < 11; create table wrong (id int)");
    let changes = app.changes(None, None, None).unwrap();
    let of = |name: &str| changes.json["changes"][0]["tables"].as_array().unwrap().iter().find(|t| t["table"] == name).unwrap().clone();
    assert_eq!(
        (of("trees")["dropped"].clone(), of("trees")["gone"].clone(), of("wrong")["made"].clone()),
        (true.into(), 100.into(), true.into())
    );
    assert!(
        changes.text.contains("trees")
            && changes.text.contains("the table is gone")
            && changes.text.contains("The link harvests_tree_fkey is gone"),
        "{}",
        changes.text
    );
    let status = app.status().unwrap();
    assert_eq!(status.json["changes"][0]["database"], "orchard_dev", "{}", status.text);

    // An agent can't roll back, and a person has to mean it.
    assert!(app.rollback("orchard_dev", None, None, &mut Nobody).unwrap_err().contains("Only a person"));
    assert!(app.rollback("orchard_dev", None, None, &mut Types("yes", String::new())).unwrap_err().contains("nothing was changed"));
    let mut person = Types("orchard_dev", String::new());
    let done = app.rollback("orchard_dev", None, None, &mut person).unwrap();
    assert!(person.1.contains("the table is gone") && done.text.contains("--since"), "{} {}", person.1, done.text);
    assert_eq!(o.c.psql("orchard_dev", "select count(*), sum(kilos), to_regclass('wrong') is null, (select count(*) from pg_constraint where contype = 'f') from trees join harvests on tree = id"), "100|5050|t|1");
    assert!(app.changes(Some("orchard_dev"), None, None).unwrap().text.contains("Nothing has changed"));

    // Everything is written down, and no password is.
    let record = app.record(50).unwrap();
    let what: Vec<_> = record.iter().map(|r| r["what"].as_str().unwrap()).collect();
    assert!(["let through", "checkpoint", "rolled back"].iter().all(|w| what.contains(w)), "{what:?}");
    fn all_text(dir: &std::path::Path) -> String {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .map(|p| if p.is_dir() { all_text(&p) } else { String::from_utf8_lossy(&fs::read(p).unwrap()).into_owned() })
            .collect()
    }
    assert!(!all_text(&o.dir.path().join("home")).contains("s3cret"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &str| fs::metadata(o.dir.path().join("home/state").join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("checkpoints"), mode("record.jsonl")), (0o700, 0o600));
    }

    // The whole database can go as well. Then somebody has to make an empty one first.
    o.c.psql("orchard", "drop database orchard_dev with (force)");
    let why = o.app().changes(Some("orchard_dev"), None, None).unwrap_err();
    assert!(why.contains("rowcomb rollback orchard_dev"), "{why}");
    o.c.psql("orchard", "create database orchard_dev");
    o.app().rollback("orchard_dev", None, None, &mut Types("orchard_dev", String::new())).unwrap();
    assert_eq!(o.c.psql("orchard_dev", "select count(*), sum(kilos) from harvests"), "100|5050");

    let app = o.app();
    app.forget("orchard_dev", None, &mut Types("orchard_dev", String::new())).unwrap();
    assert!(app.changes(Some("orchard_dev"), None, None).unwrap_err().contains("no checkpoint"));
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_production_shows_agents_no_rows() {
    let o = Orchard::new();
    let app = o.app();
    app.label("orchard", "production", &mut Nobody).unwrap();
    let window = Window { limit: 5, ..Window::default() };
    assert_eq!(app.rows("orchard_dev", "trees", &window, Who::Somebody).unwrap().json["rows"].as_array().unwrap().len(), 5);
    assert_eq!(app.structure("orchard", Some("people")).unwrap().json["tables"][0]["columns"][0]["name"], "name");
    for refused in [app.rows("orchard", "people", &window, Who::Somebody), app.ask("orchard", "select * from people", 5, Who::Somebody)] {
        let why = refused.unwrap_err();
        assert!(why.contains("labelled production") && !why.contains("Somebody real"), "{why}");
    }
    assert!(app.rows("orchard", "people", &window, Who::Person).unwrap().text.contains("Somebody real"));
    for refused in [
        app.checkpoint("orchard", false, &mut Nobody, &mut |_, _, _| {}).err(),
        app.rollback("orchard", None, None, &mut Types("orchard", String::new())).err(),
    ] {
        assert!(refused.unwrap().contains("labelled production"));
    }
    // The user's word opens it, and closes it again.
    assert!(app.allow_rows("orchard", true, &mut Nobody).is_err());
    app.allow_rows("orchard", true, &mut Types("orchard", String::new())).unwrap();
    assert!(app.ask("orchard", "select * from people", 5, Who::Somebody).is_ok());
    app.allow_rows("orchard", false, &mut Nobody).unwrap();
    assert!(app.ask("orchard", "select * from people", 5, Who::Somebody).is_err());
    // Changing it is for a person who has read what it is about. An agent can't even ask.
    let delete = "delete from people";
    assert!(app.sitting("orchard", Some(delete), &mut Nobody, &mut |_| {}).unwrap_err().contains("Only a person"));
    assert!(app.change("orchard", delete, None).unwrap_err().contains("in your own terminal"));
    let mut said = String::new();
    let mut tell = |t: &str| said += t;
    app.sitting(
        "orchard",
        None,
        &mut Answers(vec!["orchard", "select name from people;", "delete from\n", "people;", "no", ""]),
        &mut tell,
    )
    .unwrap();
    assert!(said.contains("Somebody real") && said.contains("Nothing was written"), "{said}");
    assert!(app.sitting("orchard", Some(delete), &mut Answers(vec!["yes"]), &mut |_| {}).is_err());
    assert_eq!(o.c.psql("orchard", "select count(*) from people"), "1");
    app.sitting("orchard", Some(delete), &mut Answers(vec!["orchard", "1"]), &mut |_| {}).unwrap();
    assert_eq!(o.c.psql("orchard", "select count(*) from people"), "0");
    assert!(app.record(9).unwrap().iter().any(|r| r["what"] == "changed by hand" && r["command"] == delete));
    let stopped = o.agent(&format!("psql -h localhost -p {} -U postgres orchard -c 'truncate people'", o.c.port)).unwrap();
    assert_eq!(stopped["hookSpecificOutput"]["permissionDecision"], "deny");
}

/// The classic: an agent deletes the database, because a fresh one is the simplest way out of an error. No server is needed for this one.
#[test]
fn a_deleted_sqlite_file_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::create_dir(dir.path().join("prisma")).unwrap();
    fs::write(dir.path().join(".env"), "DATABASE_URL=file:./prisma/dev.db\n").unwrap();
    let file = dir.path().join("prisma/dev.db");
    let sql = |sql: &str| rusqlite::Connection::open(&file).unwrap().execute_batch(sql).unwrap();
    sql("create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple'), (2, 'Pear')");
    let shell = [("ROWCOMB_HOME".to_string(), dir.path().join("home").to_string_lossy().into_owned())];
    let app = App::new(dir.path().to_path_buf(), shell.into_iter().collect()).unwrap();
    let before = fs::read(&file).unwrap();
    for command in ["rm prisma/dev.db", "sqlite3 prisma/dev.db 'drop table trees'", "npx prisma migrate reset --force"] {
        let event = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": dir.path(), "tool_input": {"command": command}});
        let said = app.guard_event(&event.to_string(), true).unwrap().unwrap_or_default();
        let said = said["hookSpecificOutput"]["additionalContext"].as_str().unwrap_or("nothing");
        assert!(said.contains("took a checkpoint of \"dev.db\""), "{command}: {said}");
    }
    assert_eq!(fs::read(&file).unwrap(), before, "a checkpoint changes nothing");
    fs::remove_file(&file).unwrap();
    // Also when no setting names it any more, and only the file itself had told about it.
    fs::remove_file(dir.path().join(".env")).unwrap();
    assert!(app.list().unwrap().text.contains("a checkpoint"));
    let changes = app.changes(None, None, None).unwrap();
    assert!(changes.text.contains("the table is gone"), "{}", changes.text);
    app.rollback("dev.db", None, None, &mut Types("dev.db", String::new())).unwrap();
    let rows = app.rows("dev.db", "trees", &Window { limit: 5, ..Window::default() }, Who::Somebody).unwrap();
    assert_eq!(rows.json["rows"], json!([["1", "Apple"], ["2", "Pear"]]));
}

#[test]
fn two_projects_never_share_a_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home").to_string_lossy().into_owned();
    let project = |name: &str| {
        let folder = dir.path().join(name);
        fs::create_dir_all(folder.join(".git")).unwrap();
        fs::write(folder.join(".env"), "DATABASE_URL=file:./dev.db\n").unwrap();
        rusqlite::Connection::open(folder.join("dev.db"))
            .unwrap()
            .execute_batch(&format!("create table t (a); insert into t values ('{name}')"))
            .unwrap();
        App::new(folder, [("ROWCOMB_HOME".to_string(), home.clone())].into_iter().collect()).unwrap()
    };
    let (one, two) = (project("one"), project("two"));
    one.checkpoint("dev.db", false, &mut Nobody, &mut |_, _, _| {}).unwrap();
    assert!(two.changes(Some("dev.db"), None, None).unwrap_err().contains("There is no checkpoint"));
    one.label("dev.db", "production", &mut Nobody).unwrap();
    assert!(one.database("dev.db").unwrap().is_production() && !two.database("dev.db").unwrap().is_production());

    // The same address on the same computer, which another project uses today.
    for app in [&one, &two] {
        fs::write(app.folder.join(".env"), "DATABASE_URL=postgres://localhost:5432/dev\n").unwrap();
    }
    let (a, b) = (one.database("dev").unwrap(), two.database("dev").unwrap());
    assert_eq!(a.identity, b.identity);
    let state = dir.path().join("home/state/checkpoints");
    let place = |app: &App, d| format!("{:?}", app.store(d).folder().strip_prefix(&state));
    assert_ne!(place(&one, &a), place(&two, &b));
}

/// Whoever copies a suggestion must not make a production database less protected by it. So no looser label is ever suggested alone.
#[test]
fn a_suggestion_never_loosens_a_label() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".env"), "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n").unwrap();
    let shell = [("ROWCOMB_HOME".to_string(), dir.path().join("home").to_string_lossy().into_owned())];
    let app = App::new(dir.path().to_path_buf(), shell.into_iter().collect()).unwrap();
    let mut person = Types("s3cret", String::new());
    let added = app.connect("far", "postgres://ann@far.orchard.example/orchard", None, &mut person).unwrap().text;
    for said in [app.list().unwrap().text, added] {
        assert!(said.contains("treated as production") && said.contains("<production, staging or development>"), "{said}");
        assert!(!said.contains(" staging\n") && !said.ends_with(" staging") && !said.ends_with(" development"), "{said}");
    }
}

#[test]
#[ignore = "needs Docker"]
fn with_docker_what_an_agent_does_to_mongodb_is_seen_by_field_and_comes_back() {
    use rowcomb_app::change::edits;
    let c = Container::mongo("mongo:8.0", false, &[], &[]);
    c.mongo_ask(
        "orchard_dev",
        "db.trees.insertMany([{_id: 1, kind: 'Apple', size: {height: 2.5}}, {_id: 2, kind: 'Pear', notes: null}, {_id: 3, kind: 'Plum'}])",
    );
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("orchard");
    fs::create_dir_all(project.join(".git")).unwrap();
    // As many programs have it: the name of the database stands apart.
    fs::write(project.join(".env"), format!("MONGODB_URI=mongodb://localhost:{}\nMONGODB_DB=orchard_dev\n", c.port)).unwrap();
    let home = dir.path().join("home").to_string_lossy().into_owned();
    let app = App::new(project.clone(), [("ROWCOMB_HOME".to_string(), home)].into_iter().collect()).unwrap();

    let command = format!("mongosh mongodb://localhost:{}/orchard_dev --eval 'db.trees.drop()'", c.port);
    let event = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": project, "tool_input": {"command": command}});
    let said = app.guard_event(&event.to_string(), true).unwrap().unwrap().to_string();
    assert!(said.contains("took a checkpoint of \\\"orchard_dev\\\" first (1 tables, 3 rows"), "{said}");

    c.mongo_ask("orchard_dev", "db.trees.updateOne({_id: 1}, {$set: {'size.height': 3, old: true}}); db.trees.deleteOne({_id: 2}); db.trees.insertOne({_id: 4, kind: 'Fig'})");
    let changes = app.changes(Some("orchard_dev"), Some("trees"), None).unwrap();
    for line in ["~ 1  size: {\"height\":2.5} → {\"height\":3}; old: · → true", "+ 4, Fig, ·, ·, ·", "− 2, Pear, ·, ·, null"] {
        assert!(changes.text.contains(line), "{line}: {}", changes.text);
    }
    assert_eq!(changes.json["changes"][0]["tables"][0]["columns"], json!(["_id", "kind", "size", "old", "notes"]));
    // Agents hear which fields there are, and that a question can only read.
    let fields = app.structure("orchard_dev", Some("trees")).unwrap();
    assert!(fields.json["tables"][0]["columns"].as_array().unwrap().iter().any(|c| c["name"] == "size" && c["kind"] == "object"));
    assert_eq!(app.ask("orchard_dev", "db.trees.countDocuments({kind: 'Fig'})", 10, Who::Somebody).unwrap().json["rows"], json!([["1"]]));
    assert!(app.ask("orchard_dev", "db.trees.drop()", 10, Who::Somebody).is_err());

    // The page: the same fields, a mark that stays while nothing changes, a change by hand, and the way back from it.
    let page = app.changes_for_page("orchard_dev", Some("trees"), None, 100).unwrap();
    let row = page["tables"][0]["rows"].as_array().unwrap().iter().find(|r| r["key"] == json!(["1"])).unwrap().clone();
    assert_eq!(row["before"], json!(["1", "Apple", "{\"height\":2.5}", null, null]));
    app.review("orchard_dev", &[row["id"].as_str().unwrap().to_string()], true).unwrap();
    c.mongo_ask("orchard_dev", "db.trees.insertOne({_id: 5, another: 1})");
    let page = app.changes_for_page("orchard_dev", Some("trees"), None, 100).unwrap();
    let row = page["tables"][0]["rows"].as_array().unwrap().iter().find(|r| r["key"] == json!(["1"])).unwrap().clone();
    assert_eq!(row["reviewed"], json!(true), "a new field in another document changes nothing here");

    let edit = json!([{"what": "set", "key": ["3"], "was": {"kind": "Plum", "notes": null}, "now": {"kind": "Quince", "notes": "dry"}}]);
    let done = app.edit("orchard_dev", "trees", &edits(&edit).unwrap()).unwrap();
    assert_eq!(c.mongo_ask("orchard_dev", "JSON.stringify(db.trees.findOne({_id: 3}))"), r#"{"_id":3,"kind":"Quince","notes":"dry"}"#);
    let since = done["before"]["id"].as_str().unwrap();
    app.take_back("orchard_dev", "trees", since, vec![vec![Some("3".into())]], &done["written"]).unwrap();
    assert_eq!(c.mongo_ask("orchard_dev", "JSON.stringify(db.trees.findOne({_id: 3}))"), r#"{"_id":3,"kind":"Plum"}"#);

    // Only the order of the fields is different, and that has to be visible.
    c.mongo_ask("orchard_dev", "db.trees.updateOne({_id: 1}, [{$replaceWith: {_id: 1, size: {height: 2.5}, kind: 'Apple'}}])");
    let changes = app.changes(Some("orchard_dev"), Some("trees"), None).unwrap();
    assert!(changes.text.contains("~ 1  order of the fields: kind, size → size, kind"), "{}", changes.text);

    let mut person = Types("orchard_dev", String::new());
    app.rollback("orchard_dev", None, None, &mut person).unwrap();
    assert!(person.1.contains("runs alone and not as a replica set"), "{}", person.1);
    assert_eq!(
        c.mongo_ask("orchard_dev", "JSON.stringify(db.trees.find().sort({_id: 1}).toArray())"),
        r#"[{"_id":1,"kind":"Apple","size":{"height":2.5}},{"_id":2,"kind":"Pear","notes":null},{"_id":3,"kind":"Plum"}]"#
    );

    // What isn't kept is said, to the user, to the agent, and when it is gone.
    c.mongo_ask(
        "orchard_dev",
        "db.createCollection('weather', {timeseries: {timeField: 'at'}}); db.weather.insertOne({at: new Date(), rain: 1})",
    );
    assert!(
        app.checkpoint("orchard_dev", false, &mut Nobody, &mut |_, _, _| {}).unwrap().text.contains("doesn't keep time series: weather")
    );
    let command = format!("mongosh mongodb://localhost:{}/orchard_dev --eval 'db.weather.drop()'", c.port);
    let event = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": project, "tool_input": {"command": command}});
    let said = app.guard_event(&event.to_string(), true).unwrap().unwrap().to_string();
    assert!(said.contains("doesn't hold what is in time series") && said.contains("weather"), "{said}");
    assert!(app.changes(Some("orchard_dev"), Some("weather"), None).unwrap_err().contains("can't say what changed"));
    c.mongo_ask("orchard_dev", "db.weather.drop()");
    assert!(app.changes(Some("orchard_dev"), None, None).unwrap().text.contains("The time series weather is gone"));
}
