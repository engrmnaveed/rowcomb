//! What people and agents meet when they call the program.
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn rowcomb(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rowcomb")).args(args).output().unwrap()
}

/// In a made-up project, with a home of its own, so that nobody's real labels are read or changed.
fn inside(dir: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rowcomb"));
    c.args(args).current_dir(dir).env_clear().env("ROWCOMB_HOME", dir.join("home")).env("PATH", "");
    // Windows can't open a connection without this one.
    c.envs(std::env::vars().filter(|v| v.0.eq_ignore_ascii_case("SystemRoot"))).output().unwrap()
}
fn json(out: &Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn it_says_what_it_is() {
    for args in [&[][..], &["-h"], &["--help"]] {
        let out = rowcomb(args);
        assert!(out.status.success());
        assert!(String::from_utf8(out.stdout).unwrap().contains("Usage: rowcomb"));
    }
    for args in [["-V"], ["--version"]] {
        let out = rowcomb(&args);
        assert!(out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), concat!("rowcomb ", env!("CARGO_PKG_VERSION")));
    }
}

/// An agent takes silence, or a success, for a yes. So what isn't known must fail loudly, and say nothing on the standard output.
#[test]
fn what_it_does_not_know_is_an_error() {
    for args in [&["nonsense"][..], &["--nonsense"], &["--version", "list"], &["label", "orchard"], &["list", "all"]] {
        let out = rowcomb(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn a_label_can_be_made_stricter_by_anyone_and_looser_only_by_a_person() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".env"), "A_URL=postgres://ann:s3cret@db.orchard.example/orchard\nB_URL=sqlite:///notes.db\n").unwrap();
    let label = |name: &str| {
        let all = json(&inside(dir.path(), &["list"]));
        assert_eq!(all["version"], 1);
        assert!(!all.to_string().contains("s3cret"));
        all["databases"].as_array().unwrap().iter().find(|d| d["name"] == name).unwrap()["label"].clone()
    };
    assert_eq!((label("orchard"), label("notes.db")), (Value::Null, "local".into()));

    // This test is no person at a terminal, just as an agent isn't.
    for (name, looser) in [("orchard", "development"), ("orchard", "staging"), ("orchard", "none"), ("orchard", "local")] {
        let out = inside(dir.path(), &["label", name, looser]);
        assert!(!out.status.success() && out.stdout.is_empty(), "{name} {looser}");
    }
    assert_eq!(label("orchard"), Value::Null);
    json(&inside(dir.path(), &["label", "notes.db", "production"]));
    json(&inside(dir.path(), &["label", "orchard", "production"]));
    assert_eq!((label("orchard"), label("notes.db")), ("production".into(), "production".into()));
    assert!(!inside(dir.path(), &["label", "notes.db", "none"]).status.success(), "forgetting would loosen it");

    // Labels that can't be read must never be taken for no labels.
    fs::write(dir.path().join("home/settings/labels.json"), "{").unwrap();
    let out = inside(dir.path(), &["list"]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("labels can't be read"));
}
