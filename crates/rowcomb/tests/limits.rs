//! The limits from docs/architecture.md. They need an optimised program:
//! `cargo test --release -p rowcomb --test limits -- --ignored`

use std::{
    io::Write as _,
    process::{Command, Stdio},
    time::Instant,
};

#[test]
#[ignore = "needs an optimised program"]
fn the_program_stays_small() {
    const MOST: f64 = 30.0;
    if cfg!(debug_assertions) {
        panic!("run this with --release, or it measures the wrong program");
    }
    let size = std::fs::metadata(env!("CARGO_BIN_EXE_rowcomb")).unwrap().len() as f64 / 1_000_000.0;
    println!("The program takes {size:.1} MB of at most {MOST} MB");
    assert!(size <= MOST, "{size:.1} MB is more than the {MOST} MB we promise");
}

/// It runs before every command of an agent. More than this would be felt.
#[test]
#[ignore = "needs an optimised program"]
fn the_guard_answers_at_once() {
    const MOST: u128 = 50;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    // A project of a common size, with folders that are worth a look and some that aren't.
    for i in 0..300 {
        let folder = dir.path().join(format!("packages/p{}/src/f{i}", i % 20));
        std::fs::create_dir_all(&folder).unwrap();
        (0..10).for_each(|f| std::fs::write(folder.join(format!("{f}.ts")), "export {}").unwrap());
    }
    std::fs::write(dir.path().join(".env"), "DATABASE_URL=postgres://db.orchard.example/orchard\n").unwrap();
    let time = |command: &str| {
        let event = serde_json::json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": dir.path(), "tool_input": {"command": command}});
        let once = || {
            let start = Instant::now();
            let mut c = Command::new(env!("CARGO_BIN_EXE_rowcomb"));
            c.args(["guard", "--event"]).env("ROWCOMB_HOME", dir.path().join("home")).stdin(Stdio::piped()).stdout(Stdio::piped());
            let mut child = c.spawn().unwrap();
            child.stdin.take().unwrap().write_all(event.to_string().as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            (start.elapsed().as_millis(), !out.stdout.is_empty())
        };
        let mut all: Vec<_> = (0..15).map(|_| once()).collect();
        all.sort();
        // Half of the answers. A machine that is busy with other things says nothing about the guard.
        all[all.len() / 2]
    };
    let (usual, _) = time("npm run build && git status");
    let (blocked, said) = time("psql -h db.orchard.example orchard -c 'drop table trees'");
    println!("The guard answers after {usual} ms, and after {blocked} ms when it has to look at the project, of at most {MOST} ms");
    assert!(said, "it has to refuse the second one");
    assert!(usual <= MOST && blocked <= MOST);
}
