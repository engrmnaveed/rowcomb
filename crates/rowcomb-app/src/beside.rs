//! Adding Rowcomb's plugin to the coding agents on this computer.
//!
//! Rowcomb never writes into their settings. It runs their own command for plugins, only after a yes, and never inside a project, because
//! a project can have settings for them too. What there is to know about each agent stands in `plugins/agents.json`, and not here.
//! `agents.json` in this crate is a copy of it, because a package can't reach outside of its own folder.
use crate::{App, Places, Result};
use rowcomb_reach::text::Vars;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Where the plugins come from. `ROWCOMB_PLUGINS` is for a test, which takes them from a folder.
const SOURCE: &str = "engrmnaveed/rowcomb";
pub const GUIDE: &str = "https://github.com/engrmnaveed/rowcomb/blob/main/docs/beside-your-agent.md";
/// Why somebody would want the plugin.
pub const WHY: &str =
    "It stops commands that would destroy data in the wrong database, and remembers your local ones, so that you can roll back.";
/// Getting the plugin takes seconds. Whoever has a slow line gets a few minutes.
const PATIENCE: Duration = Duration::from_secs(180);

#[derive(Clone, Debug, Deserialize)]
struct Settings {
    var: String,
    folder: String,
}
/// How a file of the agent's settings shows something: by a name inside of an object, or by how a line begins.
#[derive(Clone, Debug, Deserialize)]
struct Sign {
    file: String,
    #[serde(default)]
    within: Option<String>,
    #[serde(default)]
    line: Option<String>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Agent {
    pub name: String,
    program: String,
    settings: Settings,
    /// Where its command can be besides the PATH, by system.
    programs: BTreeMap<String, Vec<String>>,
    /// Where an app keeps copies of the command, one for each version.
    #[serde(default)]
    newest_in: BTreeMap<String, String>,
    added: Sign,
    #[serde(default)]
    allowed: Option<Sign>,
    add: Vec<Vec<String>>,
    remove: Vec<String>,
    /// Takes away where the plugin came from.
    forget: Vec<String>,
    /// What to say if the user has switched it off.
    #[serde(default)]
    switch_on: Option<String>,
    /// What the user has to do once the plugin is there.
    pub next: String,
}

/// One of the agents, as it is on this computer.
#[derive(Clone, Debug)]
pub struct Found {
    pub agent: Agent,
    /// What its commands can be run with. Some people have only an app that keeps its commands to itself.
    program: Option<PathBuf>,
    /// The plugin is there already.
    pub added: bool,
    /// It may run: the user has allowed it, where that is a step of its own, and hasn't switched it off.
    pub allowed: bool,
}
impl Found {
    /// What is left to do for the user while it is there and may not run.
    pub fn missing(&self) -> Option<&str> {
        (self.added && !self.allowed).then(|| self.agent.switch_on.as_deref().unwrap_or(&self.agent.next))
    }
}

/// The user's computer: the home folder, and what the shell says.
pub struct Computer {
    home: PathBuf,
    /// Where the user is now. Nothing from in there is run.
    project: PathBuf,
    shell: Vars,
    system: &'static str,
}
impl Computer {
    pub fn new(app: &App) -> Result<Computer> {
        let shell = &app.shell;
        let home = shell.get(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|p| p.is_absolute());
        let system = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(windows) {
            "windows"
        } else {
            "linux"
        };
        let home = home.ok_or_else(|| format!("There is no home folder to look in. By hand: {GUIDE}"))?;
        Ok(Computer { home, project: rowcomb_reach::project::top_of(&app.folder), shell: shell.clone(), system })
    }

    /// A place such as `~/.local/bin` or `%APPDATA%/Orchard`, if everything in it is known here.
    fn place(&self, text: &str) -> Option<PathBuf> {
        // Not every path on Windows can have a `/` in it.
        let on = |start: PathBuf, rest: &str| rest.split('/').filter(|p| !p.is_empty()).fold(start, |at, part| at.join(part));
        if let Some(rest) = text.strip_prefix("~/") {
            return Some(on(self.home.clone(), rest));
        }
        if let Some((var, rest)) = text.strip_prefix('%').and_then(|t| t.split_once('%')) {
            let start = self.shell.get(var).filter(|v| !v.is_empty())?;
            return Some(on(PathBuf::from(start), rest)).filter(|p| p.is_absolute());
        }
        Some(PathBuf::from(text))
    }
    fn settings(&self, a: &Agent) -> PathBuf {
        let set = self.shell.get(&a.settings.var).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
        set.or_else(|| self.place(&a.settings.folder)).unwrap_or_default()
    }
    /// Whether a file shows it, and whether it isn't switched off there.
    fn shows(&self, a: &Agent, s: &Sign) -> (bool, bool) {
        let text = fs::read_to_string(self.settings(a).join(&s.file)).unwrap_or_default();
        let by_line = s.line.as_ref().is_some_and(|start| text.lines().any(|l| l.trim_start().starts_with(start.as_str())));
        let all: Value = serde_json::from_str(&text).unwrap_or_default();
        let by_name =
            s.within.as_ref().and_then(|w| all[w].as_object()?.iter().find(|(k, _)| k.starts_with("rowcomb@")).map(|e| *e.1 != false));
        (by_line || by_name.is_some(), by_line || by_name == Some(true))
    }
    fn program(&self, a: &Agent) -> Option<PathBuf> {
        let ends: &[&str] = if cfg!(windows) { &[".exe", ".cmd"] } else { &[""] };
        let dirs: Vec<PathBuf> = self.shell.get("PATH").map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
        // A project can bring programs of the same name, as in `node_modules/.bin`.
        let from_project = |d: &Path| self.project != self.home && d.canonicalize().is_ok_and(|d| d.starts_with(&self.project));
        let on_path = dirs
            .iter()
            .filter(|d| d.is_absolute() && !from_project(d))
            .flat_map(|d| ends.iter().map(move |e| d.join(format!("{}{e}", a.program))))
            .find(|f| f.is_file());
        let usual = || a.programs.get(self.system).into_iter().flatten().filter_map(|p| self.place(p)).find(|f| f.is_file());
        let copies = || {
            let dir = self.place(a.newest_in.get(self.system)?)?;
            newest(&dir, &format!("{}{}", a.program, std::env::consts::EXE_SUFFIX))
        };
        on_path.or_else(usual).or_else(copies)
    }

    /// The agents that somebody uses here.
    pub fn agents(&self) -> Vec<Found> {
        known()
            .into_iter()
            .map(|agent| {
                let (added, on) = self.shows(&agent, &agent.added);
                let allowed = on && agent.allowed.as_ref().is_none_or(|s| self.shows(&agent, s).0);
                (Found { program: self.program(&agent), added, allowed, agent: agent.clone() }, self.settings(&agent))
            })
            .filter(|(f, settings)| f.program.is_some() || settings.is_dir())
            .map(|f| f.0)
            .collect()
    }
    /// Adds the plugin. The error is what the agent said, in one line.
    pub fn add(&self, f: &Found) -> Result<()> {
        // The source may be known already, and that is no reason to stop.
        let (mut first, mut last) = (None, Ok(()));
        for c in &f.agent.add {
            last = self.run(f, c);
            first = first.or(last.clone().err());
        }
        last.map_err(|e| first.unwrap_or(e))
    }
    /// Takes the plugin out again.
    pub fn remove(&self, f: &Found) -> Result<()> {
        self.run(f, &f.agent.remove)?;
        // If this is gone already, or something else came from there as well, that is no reason to complain.
        let _ = self.run(f, &f.agent.forget);
        Ok(())
    }
    /// Where the plugin comes from, for the user.
    pub fn source(&self) -> String {
        self.shell.get("ROWCOMB_PLUGINS").map_or("Rowcomb's page on GitHub".into(), |s| format!("{s}, as ROWCOMB_PLUGINS says"))
    }
    fn run(&self, f: &Found, args: &[String]) -> Result<()> {
        let program = f.program.as_ref().ok_or_else(|| format!("{}'s own command for plugins wasn't found", f.agent.name))?;
        let source = self.shell.get("ROWCOMB_PLUGINS").map_or(SOURCE, String::as_str);
        let mut c = Command::new(program);
        c.args(args.iter().map(|a| a.replace("{source}", source))).current_dir(&self.home);
        // Nothing may ask for a password behind the user's back. The plugin can be had without one.
        c.env("GIT_TERMINAL_PROMPT", "0");
        if !self.shell.contains_key("GIT_SSH_COMMAND") {
            c.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        let mut child = c
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{} can't be started: {e}", program.display()))?;
        // Both are read while it runs, so that it never waits for somebody to listen.
        fn listen(r: Option<impl Read + Send + 'static>) -> thread::JoinHandle<String> {
            thread::spawn(move || {
                let mut b = vec![];
                let _ = r.map(|r| r.take(1 << 20).read_to_end(&mut b));
                String::from_utf8_lossy(&b).into_owned()
            })
        }
        let (out, err) = (listen(child.stdout.take()), listen(child.stderr.take()));
        let end = Instant::now() + PATIENCE;
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if Instant::now() > end => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("It took too long".into());
                }
                Ok(None) => thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(e.to_string()),
            }
        };
        let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
        if status.success() {
            return Ok(());
        }
        let last = |t: &str| t.lines().map(str::trim).rfind(|l| !l.is_empty()).map(plain);
        Err(last(&err).or_else(|| last(&out)).unwrap_or_else(|| format!("It ended with {status}")))
    }
}

fn known() -> Vec<Agent> {
    serde_json::from_str(include_str!("../agents.json")).expect("a test reads this file")
}
/// The agent that somebody means, or why there is none.
pub fn named(name: &str) -> Result<String> {
    let all: Vec<String> = known().into_iter().map(|a| a.name).collect();
    all.iter()
        .find(|a| a.eq_ignore_ascii_case(name))
        .cloned()
        .ok_or_else(|| format!("Rowcomb has a plugin for {}, and not for {name}", all.join(" and ")))
}
/// "One", or "One and Another".
pub fn names(all: &[Found]) -> String {
    all.iter().map(|f| f.agent.name.as_str()).collect::<Vec<_>>().join(" and ")
}
/// What another program says must not steer the terminal.
fn plain(text: &str) -> String {
    let (mut said, mut inside) = (String::new(), false);
    for c in text.chars() {
        match c {
            '\x1b' => inside = true,
            _ if inside => inside = !c.is_ascii_alphabetic(),
            _ if !c.is_control() => said.push(c),
            _ => {}
        }
    }
    said
}
/// The newest copy of a program in a folder with one folder for each version.
fn newest(dir: &Path, file: &str) -> Option<PathBuf> {
    fn within(d: &Path, file: &str, deep: usize) -> Option<PathBuf> {
        let all: Vec<PathBuf> = fs::read_dir(d).ok()?.flatten().map(|e| e.path()).collect();
        let here = all.iter().find(|p| p.is_file() && p.file_name().is_some_and(|n| n == file)).cloned();
        here.or_else(|| all.iter().filter(|p| deep > 0 && p.is_dir()).find_map(|p| within(p, file, deep - 1)))
    }
    let version = |p: &Path| -> Option<Vec<u32>> { p.file_name()?.to_str()?.split('.').map(|n| n.parse().ok()).collect() };
    let mut all: Vec<(Vec<u32>, PathBuf)> =
        fs::read_dir(dir).ok()?.flatten().filter_map(|e| Some((version(&e.path())?, e.path()))).collect();
    all.sort();
    all.iter().rev().find_map(|(_, d)| within(d, file, 5))
}

/// The agents that the user has been asked about already.
pub fn asked(places: &Places) -> Vec<String> {
    let all: Value = fs::read(places.asked()).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
    all["asked"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect()
}
pub fn remember(places: &Places, name: &str) {
    let mut all = asked(places);
    all.push(name.into());
    all.sort();
    all.dedup();
    // If it can't be kept, the question comes once more. That is no reason to stop.
    let _ = fs::create_dir_all(&places.settings).and_then(|()| fs::write(places.asked(), json!({"asked": all}).to_string()));
}
/// After the plugin was taken out, whoever installs Rowcomb again may be asked again.
pub fn forget(places: &Places) {
    let _ = fs::remove_file(places.asked());
    // Folders that hold nothing are of no use to anybody. This leaves alone what isn't empty.
    for d in [&places.settings, &places.state.join("serve"), &places.state] {
        let _ = fs::remove_dir(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk() -> (tempfile::TempDir, Computer) {
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap();
        let shell =
            Vars::from([("PATH".to_string(), String::new()), ("APPDATA".to_string(), home.join("data").to_string_lossy().into_owned())]);
        (dir, Computer { project: home.join("orchard"), home, shell, system: "linux" })
    }
    fn put(p: PathBuf, text: &str) -> PathBuf {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn everything_about_the_agents_can_be_read() {
        for a in known() {
            for system in ["macos", "linux", "windows"] {
                assert!(!a.programs[system].is_empty(), "{} on {system}", a.name);
            }
            assert!(
                a.add.iter().flatten().any(|w| w == "{source}") && !a.remove.is_empty() && a.next.contains("open it again"),
                "{}",
                a.name
            );
            assert_eq!(named(&a.name.to_uppercase()).unwrap(), a.name);
        }
        assert!(named("nobody").unwrap_err().contains(" and not for nobody"));
    }

    #[test]
    fn only_what_somebody_uses_is_found() {
        let (_dir, c) = desk();
        // The usual places outside of a home folder belong to the computer that runs this test.
        let seen = |c: &Computer| -> Vec<Found> { c.agents().into_iter().filter(|f| c.settings(&f.agent).is_dir()).collect() };
        assert!(seen(&c).is_empty());
        for a in known() {
            fs::create_dir_all(c.settings(&a)).unwrap();
            let one = || c.agents().into_iter().find(|f| f.agent.name == a.name).unwrap();
            assert!(!one().added && !one().allowed, "{}", a.name);
            let sign = c.settings(&a).join(&a.added.file);
            if let Some(line) = &a.added.line {
                put(sign.clone(), &format!("model = \"x\"\n\n{line}rowcomb\"]\nenabled = true\n"));
                assert!(one().added && !one().allowed, "{} doesn't run it yet", a.name);
                put(sign, &format!("{line}rowcomb\"]\n\n{}rowcomb:hooks\"]\n", a.allowed.as_ref().unwrap().line.as_ref().unwrap()));
                assert!(one().allowed);
            }
            if let Some(within) = &a.added.within {
                let sign = c.settings(&a).join(&a.added.file);
                for (text, there) in [
                    (format!("{{\"{within}\": {{\"rowcomb@rowcomb\": true}}}}"), (true, true)),
                    (format!("{{\"{within}\": {{\"rowcomb@rowcomb\": false, \"other@rowcomb\": true}}}}"), (true, false)),
                    (format!("{{\"{within}\": {{\"other@rowcomb\": true}}}}"), (false, false)),
                    ("not JSON".into(), (false, false)),
                ] {
                    put(sign.clone(), &text);
                    assert_eq!((one().added, one().allowed), there, "{text}");
                    assert_eq!(one().missing().is_some(), there == (true, false), "{text}");
                }
            }
        }
        // 2.1.10 is newer than 2.1.9, and other files beside them don't matter.
        let file = "tool";
        put(c.home.join("copies/2.1.9/ab/x.app/MacOS").join(file), "");
        let new = put(c.home.join("copies/2.1.10/cd/x.app/MacOS").join(file), "");
        put(c.home.join("copies/predownload-version"), "2.1.11");
        assert_eq!(newest(&c.home.join("copies"), file), Some(new));
        assert_eq!(c.place("%APPDATA%/x"), Some(c.home.join("data").join("x")));
        assert_eq!(c.place("%NOT_SET%/x"), None);
    }

    #[cfg(unix)]
    #[test]
    fn their_own_commands_add_it_away_from_every_project() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, mut c) = desk();
        let bin = c.home.join("bin");
        c.shell.insert("PATH".into(), bin.to_string_lossy().into_owned());
        let log = c.home.join("log");
        for a in known() {
            let f = put(bin.join(&a.program), &format!("#!/bin/sh\necho \"$PWD|$*|$GIT_TERMINAL_PROMPT\" >> '{}'\n", log.display()));
            fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let all = c.agents();
        assert_eq!(all.len(), known().len());
        for f in &all {
            let _ = fs::remove_file(&log);
            assert_eq!(c.add(f), Ok(()));
            assert_eq!(c.remove(f), Ok(()));
            let said = fs::read_to_string(&log).unwrap();
            assert!(said.lines().all(|l| l.starts_with(&format!("{}|plugin ", c.home.display())) && l.ends_with("|0")), "{said}");
            assert!(said.contains("marketplace add engrmnaveed/rowcomb|") && said.matches("rowcomb@rowcomb").count() == 2, "{said}");
            assert!(said.ends_with("|plugin marketplace remove rowcomb|0\n"), "{said}");
        }
        // What the project brings is never run, wherever the PATH leads.
        let theirs = put(c.project.join("node_modules/.bin").join(&all[0].agent.program), "#!/bin/sh\n");
        fs::set_permissions(&theirs, fs::Permissions::from_mode(0o755)).unwrap();
        c.shell.insert("PATH".into(), format!("{}:{}", theirs.parent().unwrap().display(), bin.display()));
        assert_eq!(c.agents()[0].program, Some(bin.join(&all[0].agent.program)));
        // The first reason counts, without anything that would steer the terminal.
        put(bin.join(&all[0].agent.program), "#!/bin/sh\necho; printf 'No network \\033[31mhere\\n' >&2; exit 3\n");
        assert_eq!(c.add(&all[0]).unwrap_err(), "No network here");
        assert!(c.add(&Found { program: None, ..all[0].clone() }).unwrap_err().contains("wasn't found"));
    }

    #[test]
    fn nobody_is_asked_twice() {
        let dir = tempfile::tempdir().unwrap();
        let places = Places { settings: dir.path().join("a/settings"), state: dir.path().join("a/state"), trial: true };
        assert!(asked(&places).is_empty());
        for n in ["Two", "One", "Two"] {
            remember(&places, n);
        }
        assert_eq!(asked(&places), ["One", "Two"]);
        put(places.state.join("record.jsonl"), "{}");
        forget(&places);
        assert!(asked(&places).is_empty() && !places.settings.exists(), "an empty folder goes");
        assert!(places.state.join("record.jsonl").exists(), "what the user has stays");
    }
}
