//! Where code changes a place, works it out, or takes it from elsewhere, a command that destroys isn't let through. An independent review has
//! written these cases to get past the guard.
use rowcomb_guard::{Answer, Own, judge};
use rowcomb_reach::{
    Reach,
    labels::{Label, Labels, Said},
    listening::{Listener, Listening},
    text::Vars,
};
use std::fs;

/// The usual ports all have a database of this computer, so that nothing is refused only because of who listens there.
struct Ports(Vec<String>);
impl Listening for Ports {
    fn who(&self, port: u16) -> Listener {
        if self.0.contains(&port.to_string()) {
            return Listener::Tunnel("ssh".into());
        }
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
        let lines = |word: &str| head.lines().skip(1).filter_map(|l| l.strip_prefix(word)).collect::<Vec<_>>();
        let mut shell: Vars = [("HOME".to_string(), dir.path().join("home").to_string_lossy().into_owned())].into();
        shell.extend(lines("env ").iter().filter_map(|l| l.split_once('=')).map(|(a, b)| (a.to_string(), b.to_string())));
        let ports = Ports(lines("tunnel ").iter().map(|p| p.to_string()).collect());
        let mut labels = Labels::default();
        for (word, id) in lines("label ").iter().filter_map(|l| l.split_once(' ')) {
            labels.0.insert(id.into(), Said { label: Label::from_word(word).unwrap(), rows: false, copies: false, behind: None });
        }
        let own = Own { settings: dir.path().join("home/.config/rowcomb"), state: dir.path().join("home/.local/state/rowcomb") };
        let look = |d: &std::path::Path| Ok(Reach::look(d, &shell, labels.clone(), &[], &[], &ports));
        let shown: Vec<String> = look(dir.path()).unwrap().databases.iter().map(|d| d.address.shown()).collect();
        for want in lines("shows ") {
            if !shown.iter().any(|s| s.contains(want)) {
                wrong.push(format!("{name}: {want} isn't among {shown:?}"));
            }
        }
        for command in lines("refuses ") {
            asked += 1;
            if judge(command, dir.path(), &own, &shell, &look, &ports).answer != Answer::Refuse {
                wrong.push(format!("{name}: {command} got through, with {shown:?}"));
            }
        }
        for (word, want) in [("allows ", Answer::Allow), ("asks ", Answer::Ask)] {
            for command in lines(word) {
                let verdict = judge(command, dir.path(), &own, &shell, &look, &ports);
                if verdict.answer != want {
                    wrong.push(format!("{name}: {command} isn't what it {word}, with {shown:?}: {}", verdict.reason));
                }
            }
        }
    }
    assert!(asked > 80, "{asked}");
    assert!(wrong.is_empty(), "{} of {asked}:\n{}", wrong.len(), wrong.join("\n"));
}

/// Somebody writes a file while an agent works. Wherever it ends at that moment, there is an answer.
#[test]
fn a_file_that_ends_anywhere_gets_an_answer() {
    let all = include_str!("doubts.txt").replace("\r\n", "\n");
    let step: usize = std::env::var("ROWCOMB_CUT").ok().and_then(|s| s.parse().ok()).unwrap_or(97);
    let cases: Vec<&str> = all.split("\n=== ").skip(1).collect();
    std::thread::scope(|s| {
        for part in cases.chunks(cases.len().div_ceil(4)) {
            s.spawn(move || part.iter().for_each(|case| cut_off(case, step)));
        }
    });
}

fn cut_off(case: &str, step: usize) {
    let (dir, shell) = (tempfile::tempdir().unwrap(), Vars::default());
    fs::create_dir(dir.path().join(".git")).unwrap();
    let files: Vec<(&str, &str)> = case.split("\n--- ").skip(1).map(|p| p.split_once('\n').unwrap_or((p, ""))).collect();
    let write = |file: &str, text: &str| {
        let path = dir.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    files.iter().for_each(|(file, text)| write(file, text));
    let command = case.lines().find_map(|l| l.strip_prefix("refuses ").or(l.strip_prefix("allows "))).unwrap_or("dropdb orchard");
    let own = Own { settings: dir.path().join("home/.config/rowcomb"), state: dir.path().join("home/.local/state/rowcomb") };
    let ports = Ports(vec![]);
    let look = |d: &std::path::Path| Ok(Reach::look(d, &shell, Labels::default(), &[], &[], &ports));
    for (file, text) in &files {
        // Each place where a word or a bracket begins is a different end, and the letter behind it takes two bytes.
        for (i, _) in text.char_indices().skip(1).step_by(step) {
            for end in ["", "\u{f6}"] {
                write(file, &format!("{}{end}", &text[..i]));
                judge(command, dir.path(), &own, &shell, &look, &ports);
            }
        }
        write(file, text);
    }
}
