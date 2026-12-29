//! Adding a database from the page: only by a person, and only if it can be opened, unless they want it anyway.
use rowcomb_app::{App, data::Who, labels::Nobody};
use std::{fs, path::Path};

fn app(dir: &Path) -> App {
    let shell = [("ROWCOMB_HOME", dir.join("home").to_string_lossy().into_owned()), ("PATH", String::new())];
    App::new(dir.join("orchard"), shell.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).unwrap()
}
fn names(a: &App) -> Vec<String> {
    let list = a.list().unwrap().json;
    list["databases"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect()
}
/// Everything that Rowcomb has written, as one text.
fn written(dir: &Path) -> String {
    let mut all = String::new();
    let mut to_do = vec![dir.join("home")];
    while let Some(d) = to_do.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() { to_do.push(e.path()) } else { all += &String::from_utf8_lossy(&fs::read(e.path()).unwrap()) }
        }
    }
    all
}

#[test]
fn only_a_person_adds_a_database_on_the_page() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("orchard/.git")).unwrap();
    // Outside of the project, so that it isn't found by itself.
    let other = tempfile::tempdir().unwrap();
    let file = other.path().join("orchard.db");
    rusqlite::Connection::open(&file).unwrap().execute_batch("create table trees (id integer primary key)").unwrap();
    let (a, address) = (app(dir.path()), format!("sqlite:///{}", file.display()));

    let why = a.connect_on_page("orchard", &address, None, "", false, Who::Somebody).unwrap_err();
    assert!(why.contains("Only a person"), "{why}");
    let why = a.connect_on_page("orchard", &address, None, "", true, Who::Somebody).unwrap_err();
    assert!(why.contains("Only a person"), "{why}");
    assert!(a.connect("orchard", &address, None, &mut Nobody).unwrap_err().contains("Only a person"));
    assert_eq!(names(&a), [""; 0]);

    let said = a.connect_on_page("orchard", &address, None, "", false, Who::Person).unwrap();
    assert_eq!(said["added"], true, "{said}");
    assert_eq!(names(&a), ["orchard"]);
    assert!(a.connect_on_page("orchard", &address, None, "", false, Who::Person).unwrap_err().contains("another database"));
    for bad in ["", "../x", "-x", "a b"] {
        assert!(a.connect_on_page(bad, &address, None, "", false, Who::Person).is_err(), "{bad:?}");
    }

    // Nothing listens on this port. Then nothing is left behind, and above all not the password.
    let closed = "postgres://ann@127.0.0.1:1/orchard_dev";
    let said = a.connect_on_page("closed", closed, None, "s3cret-pears", false, Who::Person).unwrap();
    assert_eq!(said["added"], false);
    assert!(said["text"].as_str().unwrap().contains("Nothing answers"), "{said}");
    assert_eq!(names(&a), ["orchard"]);
    let all = written(dir.path());
    assert!(!all.contains("s3cret-pears") && !all.contains("closed"), "{all}");
    let said = a.connect_on_page("closed", closed, None, "s3cret-pears", true, Who::Person).unwrap();
    assert_eq!(said["added"], true);
    assert_eq!(names(&a), ["orchard", "closed"]);
    // On another computer it has no label, whatever its name says.
    let said = a.connect_on_page("orchard_dev", "postgres://ann@db.orchard.invalid/orchard_dev", None, "x", true, Who::Person).unwrap();
    assert_eq!((&said["database"]["label"], &said["database"]["treated_as_production"]), (&serde_json::Value::Null, &true.into()));
}
