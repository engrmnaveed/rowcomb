//! Where code changes a place, works it out, or takes it from elsewhere, a command that destroys isn't let through. An independent review has
//! written these cases to get past the guard.
use rowcomb_guard::{Answer, Own, judge};
use rowcomb_reach::{
    Reach,
    labels::Labels,
    listening::{Listener, Listening},
    text::Vars,
};
use std::fs;

/// The usual ports all have a database of this computer, so that nothing is refused only because of who listens there.
struct Ports;
impl Listening for Ports {
    fn who(&self, port: u16) -> Listener {
        if [5432, 3306, 6379].contains(&port) { Listener::Database("a database".into()) } else { Listener::Nobody }
    }
}

#[test]
fn what_leaves_a_doubt_is_refused() {
    ask_all(&|_| None);
}

/// An `.env` that names a database of this computer proves nothing about tools that take their place from the project's code.
#[test]
fn an_env_file_does_not_take_the_doubt_away() {
    let env = "DATABASE_URL=postgres://ann@localhost:5432/orchard\nDB_HOST=localhost\n";
    ask_all(&|case| case.contains("\nalso beside an .env\n").then_some(env));
}

fn ask_all(more: &dyn Fn(&str) -> Option<&'static str>) {
    // Git on Windows can give the lines another end.
    let all = include_str!("doubts.txt").replace("\r\n", "\n");
    let (mut wrong, mut asked) = (vec![], 0);
    for case in all.split("\n=== ").skip(1) {
        let mut parts = case.split("\n--- ");
        let head = parts.next().unwrap();
        let name = head.lines().next().unwrap();
        let env = more(case);
        if env.is_none() && more("\nalso beside an .env\n").is_some() {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        for part in parts {
            let (file, text) = part.split_once('\n').unwrap_or((part, ""));
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("{text}\n")).unwrap();
        }
        if let Some(text) = env {
            fs::write(dir.path().join(".env"), text).unwrap();
        }
        let shell: Vars = [("HOME".to_string(), dir.path().join("home").to_string_lossy().into_owned())].into();
        let own = Own { settings: dir.path().join("home/.config/rowcomb"), state: dir.path().join("home/.local/state/rowcomb") };
        let look = |d: &std::path::Path| Ok(Reach::look(d, &shell, Labels::default(), &[], &[], &Ports));
        let shown: Vec<String> = look(dir.path()).unwrap().databases.iter().map(|d| d.address.shown()).collect();
        for want in head.lines().filter_map(|l| l.strip_prefix("shows ")) {
            if !shown.iter().any(|s| s.contains(want)) {
                wrong.push(format!("{name}: {want} isn't among {shown:?}"));
            }
        }
        for command in head.lines().filter_map(|l| l.strip_prefix("refuses ")) {
            asked += 1;
            if judge(command, dir.path(), &own, &shell, &look, &Ports).answer != Answer::Refuse {
                wrong.push(format!("{name}: {command} got through, with {shown:?}"));
            }
        }
    }
    assert!(asked > 80, "{asked}");
    assert!(wrong.is_empty(), "{} of {asked}:\n{}", wrong.len(), wrong.join("\n"));
}
