//! What people and agents meet when they call the program.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write as _,
    path::Path,
    process::{Command, Output, Stdio},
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
fn answer(out: &Output) -> Value {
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
    for args in [
        &["nonsense"][..],
        &["--nonsense"],
        &["--version", "list"],
        &["label", "orchard"],
        &["list", "all"],
        &["rows", "x"],
        &["page", "x", "--no"],
    ] {
        let out = rowcomb(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn rows_can_be_filtered_and_a_filter_only_reads() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let file = dir.path().join("orchard.db");
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch(
        "create table trees (id integer primary key, kind text); insert into trees values (1, 'Apple'), (2, 'Pear'), (3, 'Apple')",
    )
    .unwrap();
    drop(db);
    let before = fs::read(&file).unwrap();
    let rows = answer(&inside(dir.path(), &["rows", "orchard.db", "trees", "--where", "kind = 'Apple' and id > 1"]));
    assert_eq!(rows["rows"], serde_json::json!([["3", "Apple"]]));
    for wrong in ["kinds = 'Apple'", "1 = 1); delete from trees; --", "id in (delete from trees returning id)"] {
        let out = inside(dir.path(), &["rows", "orchard.db", "trees", "--where", wrong]);
        assert!(!out.status.success() && out.stdout.is_empty() && !out.stderr.is_empty(), "{wrong}");
    }
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn a_server_that_does_not_answer_is_explained_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    // Nothing listens on this port.
    let all = "A_URL=postgres://ann:s3cret@127.0.0.1:1/a\nB_URL=mysql://ann:s3cret@127.0.0.1:1/b\nC_URL=mongodb://127.0.0.1:1/c\nD_URL=redis://127.0.0.1:1/3\n";
    fs::write(dir.path().join(".env"), all).unwrap();
    let found = answer(&inside(dir.path(), &["list"]));
    let names: Vec<_> = found["databases"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names.len(), 4);
    for name in names {
        let out = inside(dir.path(), &["structure", &name]);
        let why = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success() && out.stdout.is_empty(), "{name}");
        assert!(why.contains("Nothing answers at 127.0.0.1:1. Is the server running?") && !why.contains("s3cret"), "{name}: {why}");
    }
}

#[test]
fn a_label_can_be_made_stricter_by_anyone_and_looser_only_by_a_person() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".env"), "A_URL=postgres://ann:s3cret@db.orchard.example/orchard\nB_URL=sqlite:///notes.db\n").unwrap();
    let label = |name: &str| {
        let all = answer(&inside(dir.path(), &["list"]));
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
    answer(&inside(dir.path(), &["label", "notes.db", "production"]));
    answer(&inside(dir.path(), &["label", "orchard", "production"]));
    assert_eq!((label("orchard"), label("notes.db")), ("production".into(), "production".into()));
    assert!(!inside(dir.path(), &["label", "notes.db", "none"]).status.success(), "forgetting would loosen it");

    // Labels that can't be read must never be taken for no labels.
    fs::write(dir.path().join("home/settings/labels.json"), "{").unwrap();
    let out = inside(dir.path(), &["list"]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("labels can't be read"));
}

/// Runs the guard as an agent's hook does.
fn event(dir: &Path, event: &Value, more: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rowcomb"));
    c.args(["guard", "--event"]).args(more).current_dir(dir).env_clear().env("ROWCOMB_HOME", dir.join("home")).env("PATH", "");
    c.envs(std::env::vars().filter(|v| v.0.eq_ignore_ascii_case("SystemRoot")));
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(event.to_string().as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn an_agents_hook_gets_a_clear_answer() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".env"), "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n").unwrap();
    let ask = |tool: &str, input: Value| {
        let e = json!({"hook_event_name": "PreToolUse", "tool_name": tool, "cwd": dir.path(), "tool_input": input});
        let out = event(dir.path(), &e, &["--can-ask"]);
        assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(!text.contains("s3cret"));
        if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str::<Value>(&text).unwrap()["hookSpecificOutput"]["permissionDecision"].clone()
        }
    };
    assert_eq!(ask("Bash", json!({"command": "ls"})), Value::Null);
    assert_eq!(ask("Bash", json!({"command": "psql -h db.orchard.example orchard -c 'drop table trees'"})), "deny");
    assert_eq!(ask("PowerShell", json!({"command": "npx prisma migrate reset --url postgres://db.orchard.example/orchard"})), "deny");
    assert_eq!(ask("mcp__postgres__query", json!({"sql": "select 1"})), Value::Null);
    assert_eq!(ask("mcp__postgres__query", json!({"sql": "truncate trees"})), "deny");
    assert_eq!(ask("Write", json!({"file_path": dir.path().join("a.sql"), "content": "drop table trees"})), Value::Null);
    assert_eq!(ask("Write", json!({"file_path": dir.path().join("home/settings/labels.json"), "content": "{}"})), "deny");
    // The same file, however an agent writes its name.
    for path in
        ["home/settings/labels.json", "home/settings/connections.json", "p/../home/settings/labels.json", "./home//settings/new.json"]
    {
        assert_eq!(ask("Write", json!({"file_path": path, "content": "{}"})), "deny", "{path}");
        let patch = format!("*** Begin Patch\n*** Update File: {path}\n@@\n-a\n+b\n*** End Patch");
        assert_eq!(ask("apply_patch", json!({"command": patch})), "deny", "{path}");
    }
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(ask("Edit", json!({"file_path": dir.path().join("HOME/Settings/Labels.JSON")})), "deny");
    }
    #[cfg(unix)]
    {
        fs::create_dir_all(dir.path().join("home/settings")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("home"), dir.path().join("link")).unwrap();
        assert_eq!(ask("Write", json!({"file_path": "link/settings/labels.json"})), "deny");
    }
    assert_eq!(ask("Write", json!({"file_path": "home/other.json"})), Value::Null);

    let out = event(dir.path(), &json!({"hook_event_name": "SessionStart", "cwd": dir.path()}), &[]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("no label, treated as production") && !text.contains("s3cret"), "{text}");

    // What it can't read, it can't judge.
    let out = event(dir.path(), &json!("x"), &[]);
    assert_eq!((out.status.code(), out.stdout.len()), (Some(0), 0), "an event that is nothing to do with commands");
    fs::create_dir_all(dir.path().join("home/settings")).unwrap();
    fs::write(dir.path().join("home/settings/labels.json"), "{").unwrap();
    assert_eq!(ask("Bash", json!({"command": "psql -h db.orchard.example orchard -c 'drop table trees'"})), "deny");
}

/// The page's server goes on in the background, and whoever asked for the link must not have to wait for it.
#[test]
fn the_page_gives_a_link_and_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("project/.git")).unwrap();
    let start = std::time::Instant::now();
    let ask = || {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_rowcomb"));
        c.args(["page", "--link"])
            .current_dir(dir.path().join("project"))
            .env("ROWCOMB_HOME", dir.path().join("home"))
            .env("ROWCOMB_IDLE", "60");
        // This reads until everybody has closed the other end.
        let out = c.output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["url"].as_str().unwrap().to_string()
    };
    let (one, two) = (ask(), ask());
    assert!(start.elapsed().as_secs() < 40, "it took {:?}", start.elapsed());
    // The second one comes from the same server, and every link works only once.
    let base = |u: &str| u.split("/open/").next().unwrap().to_string();
    assert!(one != two && base(&one) == base(&two) && one.starts_with("http://127.0.0.1:"), "{one} {two}");
    // It doesn't hold the project's folder either. On Windows, renaming it would fail.
    let project = dir.path().join("project");
    std::fs::rename(&project, dir.path().join("renamed")).unwrap();
}

#[test]
fn the_plugin_is_added_and_taken_out_only_where_somebody_uses_an_agent() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rowcomb"));
        // An empty home, so that nothing of this computer is found or changed.
        c.args(args)
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", "")
            .envs(["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"].map(|v| (v, dir.path())));
        c.envs(std::env::vars().filter(|v| v.0.eq_ignore_ascii_case("SystemRoot"))).output().unwrap()
    };
    assert_eq!(answer(&run(&["plugin", "remove"]))["removed"], serde_json::json!([]));
    let out = run(&["plugin", "add", "nobody"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("and not for nobody"));
    // Nobody is there who could answer, so nobody is asked, and nothing is kept.
    assert!(run(&["plugin", "offer"]).status.success());
    assert_eq!(run(&["plugin"]).status.code(), Some(2));
    assert_eq!(answer(&run(&["stop"]))["ended"], 0);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "no trace is left");
}

/// The plugins and the program come from one place, and people compare their numbers.
#[test]
fn everything_has_the_same_version() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for f in ["plugins/claude-code/.claude-plugin/plugin.json", "plugins/codex/plugin.json"] {
        let plugin: Value = serde_json::from_str(&fs::read_to_string(top.join(f)).unwrap()).unwrap();
        assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"), "{f}");
    }
}
