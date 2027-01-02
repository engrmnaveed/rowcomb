//! The rules from docs/architecture.md that a program can check.
//!
//! They look at every crate in the workspace by themselves, so a new crate can't be forgotten.
//! If one of them fails, the change is wrong, not the rule. Changing a rule is a decision, and goes into docs/decisions.md.
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// The systems Rowcomb is made for.
const SYSTEMS: [&str; 6] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
];

/// The crates that may know about the page and about HTTP: the one that serves it, and the command on top of everything.
const ABOVE: [&str; 2] = ["rowcomb-serve", "rowcomb"];

/// Libraries that speak HTTP or show something on a screen, and the crate that uses them.
const PAGE: [&str; 13] = [
    "actix-web",
    "axum",
    "crossterm",
    "http",
    "hyper",
    "ratatui",
    "reqwest",
    "rowcomb-serve",
    "tao",
    "tiny_http",
    "tungstenite",
    "ureq",
    "wry",
];

/// Agents have their own plugins. Only names that mean nothing else are listed: a cursor is also a thing in a database.
const AGENTS: [&str; 4] = ["claude", "codex", "copilot", "gemini"];

/// The files that may start another program, each with its reason. Opening a project must never run anything from it.
const STARTS_PROGRAMS: [(&str, &str); 8] = [
    // Only Docker and Podman know which image is behind a port. They are found through PATH, never in the project.
    ("crates/rowcomb-reach/src/listening.rs", "asks which container listens on a port"),
    // Only for a database that the user has added by hand, never for one that a project's file names.
    ("crates/rowcomb-app/src/tunnel.rs", "starts the user's own ssh"),
    // Only after a yes, or when the user calls it. It is found through PATH and in the usual places, and never in the project.
    ("crates/rowcomb-app/src/beside.rs", "runs an agent's own command for plugins"),
    ("crates/rowcomb-app/src/vault.rs", "asks the keychain of a Linux desktop"),
    ("crates/rowcomb/src/main.rs", "starts itself once more, for checkpoints in the background and for the page, and opens the browser"),
    ("crates/rowcomb-testing/src/lib.rs", "starts servers for tests, and is part of nothing that people get"),
    (
        "crates/rowcomb-app/src/addons.rs",
        "curl or wget and tar, to fetch an add-on after a person said yes, and the add-on once, to see that it runs",
    ),
    (
        "crates/rowcomb-drivers/src/duck.rs",
        "DuckDB's own program, whose sum was checked when it was fetched. And sh, which ends it when Rowcomb is gone",
    ),
];

const LICENCES: [&str; 11] = [
    "0BSD",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "CC0-1.0",
    "ISC",
    "MIT",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
];

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf()
}

fn crates() -> Vec<String> {
    let all: Vec<_> =
        fs::read_dir(top().join("crates")).unwrap().map(|d| d.unwrap()).filter(|d| d.path().join("Cargo.toml").exists()).collect();
    let all: Vec<String> = all.iter().map(|d| d.file_name().into_string().unwrap()).collect();
    assert!(all.contains(&"rowcomb".to_string()), "this check must be able to see the crates");
    all
}

/// Every package that a crate really uses on our systems, however deep, with its licence. Tools used only for tests don't count.
fn uses(name: &str) -> BTreeSet<(String, String)> {
    let args = ["tree", "--locked", "--all-features", "--edges", "normal,build", "--prefix", "none", "--format", "{p}|{l}", "-p", name];
    let out = Command::new(env!("CARGO")).args(args).args(SYSTEMS.map(|s| format!("--target={s}"))).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let all: BTreeSet<_> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once('|'))
        .map(|(p, l)| (p.split(' ').next().unwrap().to_string(), l.trim_end_matches(" (*)").to_string()))
        .collect();
    assert!(all.iter().any(|p| p.0 == name), "this check must be able to see dependencies");
    all
}

/// The source of every crate, without its tests, as a path with forward slashes and its text.
fn sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap().path()) {
            if entry.is_dir() { walk(&entry, found) } else { found.push(entry) }
        }
    }
    let mut found = vec![];
    for c in crates() {
        walk(&top().join("crates").join(&c).join("src"), &mut found);
        found.extend(Some(top().join("crates").join(&c).join("build.rs")).filter(|p| p.exists()));
    }
    let name = |p: &Path| p.strip_prefix(top()).unwrap().to_string_lossy().replace('\\', "/");
    let all: Vec<_> = found.iter().map(|p| (name(p), String::from_utf8_lossy(&fs::read(p).unwrap()).into_owned())).collect();
    assert!(all.iter().any(|s| s.0 == "crates/rowcomb/src/main.rs"), "this check must be able to see the source");
    all
}

/// One choice is enough where a licence offers several, and all parts are needed where it joins them.
fn can_ship(licence: &str) -> bool {
    let plain = |s: &str| s.replace(['(', ')'], "").trim().to_string();
    licence.replace('/', " OR ").split(" OR ").any(|one| one.split(" AND ").all(|part| LICENCES.contains(&plain(part).as_str())))
}

#[test]
fn nothing_below_serve_knows_about_the_page() {
    for c in crates().iter().filter(|c| !ABOVE.contains(&c.as_str())) {
        let bad: Vec<_> = uses(c).into_iter().map(|p| p.0).filter(|p| PAGE.contains(&p.as_str())).collect();
        assert!(bad.is_empty(), "{c} must not depend on {bad:?}");
    }
}

#[test]
fn nothing_in_the_core_knows_an_agent() {
    for (file, text) in sources() {
        let text = text.to_lowercase();
        let bad: Vec<_> = AGENTS.iter().filter(|a| text.contains(*a)).collect();
        assert!(bad.is_empty(), "{file} names {bad:?}. That belongs in the agent's plugin");
    }
}

/// A package on crates.io has only its own folder. So the core carries a copy of what the plugins know, and nobody may change only one.
#[test]
fn what_is_known_about_agents_comes_from_the_plugins() {
    let read = |p: &str| fs::read_to_string(top().join(p)).unwrap().replace("\r\n", "\n");
    let same = read("plugins/agents.json") == read("crates/rowcomb-app/agents.json");
    assert!(same, "change plugins/agents.json, then: cp plugins/agents.json crates/rowcomb-app/agents.json");
}

/// Otherwise it builds here, and for nobody who gets it from crates.io. A version there can never be replaced.
#[test]
fn no_part_reads_a_file_outside_of_its_own_folder() {
    let reads = |line: &str| line.contains("include") && line.contains("!(") && line.contains("../../");
    assert!(reads(r#"include_str!("../../../plugins/agents.json")"#), "this check must recognise such a line");
    for (file, text) in sources() {
        // One step leads out of `src`, and a second one out of the crate. What is for tests only isn't in any package.
        let bad = text.lines().find(|l| reads(l));
        assert!(bad.is_none(), "{file} can't be packaged: {}", bad.unwrap_or_default().trim());
    }
}

#[test]
fn no_part_starts_another_program_unless_it_is_listed() {
    let starts = |text: &str| text.contains("process::Command") || text.contains("Command::new") || text.contains("CommandExt");
    for (file, text) in sources() {
        let known = STARTS_PROGRAMS.iter().any(|(f, _)| *f == file);
        assert!(known || !starts(&text), "{file} starts a program. If it must, list it here with the reason");
    }
}

#[test]
fn every_dependency_has_a_licence_we_can_ship() {
    for (licence, fine) in [
        ("MIT", true),
        ("MIT/Apache-2.0", true),
        ("GPL-3.0 OR MIT", true),
        ("(MIT OR Apache-2.0) AND Unicode-3.0", true),
        ("GPL-3.0", false),
        ("MIT AND GPL-3.0", false),
        ("SSPL-1.0", false),
        ("", false),
    ] {
        assert_eq!(can_ship(licence), fine, "this check must judge {licence:?} correctly");
    }
    let bad: BTreeSet<_> = crates().iter().flat_map(|c| uses(c)).filter(|p| !can_ship(&p.1)).collect();
    assert!(bad.is_empty(), "look at these licences first: {bad:#?}");
}
