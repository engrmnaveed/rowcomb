//! Finds the commands that destroy data in what an agent wants to run, and what each says about its target.
mod clients;
mod lands;
mod options;

use self::{
    clients::{CANT_SEE, UNSEEN, conninfo, is_client},
    options::{Options, skip_options},
};
use crate::{
    Own,
    rules::{HOST, RULES},
    shell::{Plain, split},
    sql,
};
use rowcomb_reach::{
    Reach,
    address::{Address, Kind},
    project::{is_sqlite, is_worth_a_look, top_of},
    text::{Vars, env_file, fill},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// What a command says about the database it works on.
#[derive(Clone, Debug)]
pub enum Aim {
    /// An address as it stands in the command, maybe with variables.
    Address(String),
    /// Single options of a database's own program. The host may be missing.
    Parts { kind: Kind, host: Option<String>, port: Option<String>, database: String },
    /// The settings that a tool reads. The file is named by the command, if at all.
    Tool { tool: &'static str, file: Option<String>, stage: Option<String> },
    /// Files and folders that go away or are overwritten. They can hold `*` and `?`.
    Files(Vec<PathBuf>),
    /// The volumes of the project's own containers.
    Volumes,
    /// The variable that holds the address.
    Named(String),
    /// A whole command that names something. Only what is production in it counts.
    Mentions(String),
    /// It names a target, but nobody can see here which one that is.
    Hidden(String),
    /// Nothing at all.
    Nothing(String),
}

/// The surroundings of a command, as far as the commands before it have changed them.
#[derive(Clone, Debug, Default)]
struct Around {
    dir: PathBuf,
    set: Vars,
    /// Files with settings that the command brings. The last one counts most.
    env_files: Vec<PathBuf>,
    /// The other computer that the command runs on. Nothing of this one counts there.
    elsewhere: Option<String>,
    /// Somebody who brings settings that can't be seen here, such as a store for secrets. What the command itself names still counts.
    unseen: Option<String>,
    /// The container that the command runs in.
    container: Option<String>,
    /// Ways to other computers that the line itself has opened: the ports, as far as they are known, and the program.
    tunnels: Vec<(Vec<String>, String)>,
    /// Files that the line itself has written, with their text if it is known.
    written: BTreeMap<PathBuf, Option<String>>,
}
impl Around {
    /// What a file holds when the command runs, which isn't always what it holds now.
    fn text_of(&self, path: &Path) -> Option<String> {
        match self.written.get(path) {
            Some(text) => Some(text.clone().unwrap_or(UNSEEN.into())),
            None => read_file(path),
        }
    }
    /// From here on, it runs on another computer.
    fn leave(&mut self, why: String) {
        *self = Around { dir: self.dir.clone(), elsewhere: Some(why), ..Around::default() };
    }
}

/// A command that destroys something.
#[derive(Clone, Debug)]
pub struct Hit {
    /// After "this command would".
    pub what: String,
    pub aim: Aim,
    around: Around,
}

#[derive(Default)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Why the command goes against Rowcomb's own controls.
    pub own: Option<String>,
}

const MOST_DEEP: usize = 6;
const MOST_BYTES: u64 = 2 << 20;

pub fn hits(command: &str, dir: &Path, own: &Own, outside: &Vars) -> Found {
    let mut w = Walk { found: Found::default(), own, outside };
    let mut around = Around { dir: dir.to_path_buf(), ..Around::default() };
    w.run(split(command), None, &mut around, 0);
    w.found
}

struct Walk<'a> {
    found: Found,
    own: &'a Own,
    /// What the shell has set where the command will run.
    outside: &'a Vars,
}

/// The last part of a program's path, without what Windows puts behind it.
fn plain_name(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    [".exe", ".cmd", ".bat", ".ps1"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(name).to_string()
}

fn read_file(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MOST_BYTES).then(|| fs::read(path).ok()).flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
}

impl Walk<'_> {
    /// `given` is what all of them get on their input, if they don't have one of their own.
    fn run(&mut self, commands: Vec<Plain>, given: Option<String>, around: &mut Around, deep: usize) {
        if deep > MOST_DEEP {
            return;
        }
        // What stands in brackets changes nothing outside of them.
        let mut kept: Vec<(usize, Around)> = vec![];
        let mut level = commands.first().map_or(0, |c| c.deep);
        // What each command prints, if it can be known.
        let mut printed: Vec<Option<String>> = vec![];
        for c in commands {
            if c.deep > level {
                kept.push((level, around.clone()));
            }
            while c.deep < level && kept.last().is_some_and(|k| k.0 >= c.deep) {
                *around = kept.pop().unwrap().1;
            }
            level = c.deep;
            let input = match (&c.input, &c.input_file) {
                (Some(t), _) => Some(t.clone()),
                (_, Some(f)) => Some(self.file(&self.path(f, around), around).unwrap_or(UNSEEN.into())),
                _ if c.piped => {
                    let all = &printed[printed.len().saturating_sub(c.from.max(1))..];
                    let all: Vec<String> = all.iter().map(|t| t.clone().unwrap_or(UNSEEN.into())).filter(|t| !t.is_empty()).collect();
                    Some(all.join("\n"))
                }
                _ => given.clone(),
            };
            let out = self.one(&c, input, around, deep);
            for f in &c.output_files {
                let path = self.path(f, around);
                let before = if c.added_to.contains(f) { self.file(&path, around).unwrap_or_default() } else { String::new() };
                self.write(path, out.as_ref().map(|t| format!("{before}{t}\n")), around);
            }
            printed.push(out);
        }
    }

    fn file(&self, path: &Path, around: &Around) -> Option<String> {
        around.text_of(path)
    }

    /// Remembers what a file will hold. Files with settings that everybody loads by themselves count from now on.
    fn write(&self, path: PathBuf, text: Option<String>, around: &mut Around) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if [".env", ".env.local", ".env.development", ".env.development.local"].contains(&name.as_str()) {
            around.env_files.push(path.clone());
        }
        around.written.insert(path, text);
    }

    /// Takes over the settings in a file, as `source .env` does. `false` if it can't be read.
    fn load(&self, file: &str, around: &mut Around) -> bool {
        let Some(text) = self.file(&self.path(file, around), around).filter(|t| !t.contains(UNSEEN)) else { return false };
        let vars = env_file(&text, &around.set);
        around.set.extend(vars.into_iter().map(|v| (v.name, v.value)));
        true
    }

    /// The words behind `export` and `env` that set something. `$(cat .env | xargs)` is one of them.
    fn take_settings(&self, word: &str, around: &mut Around) -> bool {
        if let Some(file) = word.strip_prefix("$(env ").and_then(|w| w.strip_suffix(')')) {
            if !self.load(file, around) {
                around.unseen = Some(format!("It takes its settings from {file}, which can't be read here"));
            }
        } else if word == UNSEEN {
            around.unseen = Some("It takes settings from another command, which can't be seen here".into());
        } else if let Some((k, v)) = word.split_once('=').filter(|(k, _)| k.chars().all(|c| c.is_alphanumeric() || c == '_')) {
            let v = self.word(v, around);
            around.set.insert(k.to_string(), v);
        } else {
            return false;
        }
        true
    }

    /// What a command changes for the ones behind it, beyond its own output.
    fn leaves_behind(&mut self, words: &[String], around: &mut Around) {
        let words =
            if ["sudo", "command", "nohup"].contains(&words[0].as_str()) { skip_options(&words[1..], &["-u"]) } else { words.to_vec() };
        let Some(first) = words.first() else { return };
        let (name, has) = (plain_name(first), |w: &str| words.iter().any(|x| x == w));
        let named: Vec<&str> = words[1..].iter().filter(|w| !w.starts_with('-')).map(String::as_str).collect();
        match (name.as_str(), named.as_slice()) {
            ("cp" | "mv" | "ln" | "install", [from, to]) => {
                let (from, mut to) = (self.path(from, around), self.path(to, around));
                if to.is_dir() {
                    to = to.join(from.file_name().unwrap_or_default());
                }
                let text = self.file(&from, around);
                self.write(to, text, around);
            }
            ("sed" | "perl", files) if words.iter().any(|w| w.starts_with("-i") || w == "--in-place") => {
                for f in files.iter().map(|f| self.path(f, around)).filter(|f| f.is_file()).collect::<Vec<_>>() {
                    self.write(f, None, around);
                }
            }
            ("docker", ["context", "use", to]) => drop(around.set.insert("DOCKER_CONTEXT".into(), to.to_string())),
            _ => {}
        }
        let opens = match name.as_str() {
            "ssh" | "autossh" => words.iter().any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('L')),
            "kubectl" | "oc" => has("port-forward"),
            "fly" | "flyctl" | "railway" | "pscale" => has("proxy") || has("connect"),
            "aws" => has("start-session"),
            "gcloud" => has("start-iap-tunnel") || has("connect"),
            "cloud-sql-proxy" | "cloud_sql_proxy" | "chisel" | "socat" | "boundary" | "teleport" | "tsh" => true,
            _ => false,
        };
        if opens {
            // `5433:db.internal:5432`, `127.0.0.1:5433:…`, `--port=5433`, `orchard?port=5433`
            let port = |w: &String| w.split([':', '=']).find(|p| p.len() > 1 && p.bytes().all(|b| b.is_ascii_digit())).map(String::from);
            around.tunnels.push((words.iter().filter_map(port).collect(), name));
        }
    }

    fn set(&self, name: &str, around: &Around) -> Option<String> {
        around.set.get(name).or_else(|| self.outside.get(name).filter(|_| around.elsewhere.is_none())).cloned()
    }

    /// A word with the variables filled in that the shell itself knows. `.env` files are not among them.
    fn word(&self, word: &str, around: &Around) -> String {
        let home = self.outside.get("HOME").or(self.outside.get("USERPROFILE")).cloned();
        let word = match (word.strip_prefix('~'), &home) {
            (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => format!("{h}{rest}"),
            _ => word.to_string(),
        };
        let word = fill(&windows_variables(&word), &|n| self.set(n, around).or_else(|| home.clone().filter(|_| n == "HOME")));
        // `$(cat file)` is the text of that file.
        let (mut out, mut rest) = (String::new(), word.as_str());
        while let Some((front, (kind, back))) = rest.split_once("$(").and_then(|(f, b)| Some((f, b.split_once(' ')?))) {
            let Some((file, more)) = back.split_once(')').filter(|_| kind == "cat" || kind == "env") else { break };
            out += front;
            out += self.file(&around.dir.join(file), around).as_deref().map_or(UNSEEN, |t| t.trim_end());
            rest = more;
        }
        out + rest
    }

    fn path(&self, word: &str, around: &Around) -> PathBuf {
        let joined = around.dir.join(self.word(word, around));
        without_dots(&joined)
    }

    fn hit(&mut self, what: impl Into<String>, aim: Aim, around: &Around) {
        self.found.hits.push(Hit { what: what.into(), aim, around: around.clone() });
    }

    /// The files that a program deletes or overwrites. A database can be a file, and then that is enough.
    fn files(&mut self, name: &str, rest: &[String], around: &Around) {
        let named: Vec<&str> = rest.iter().map(String::as_str).filter(|w| !w.starts_with('-')).collect();
        let short = |c: char| rest.iter().any(|w| w.starts_with('-') && !w.starts_with("--") && w.to_lowercase().contains(c));
        match name {
            "rm" | "unlink" | "shred" | "trash" | "rimraf" | "truncate" | "mv" => self.gone(&named, around),
            "cp" => self.gone(&named[named.len().saturating_sub(1)..], around),
            // With an x it also takes what Git ignores, and that is where databases are.
            // `find . -name '*.db' -delete`
            "find" if rest.iter().any(|w| w == "-delete") => {
                let name = rest.iter().position(|w| w == "-name" || w == "-iname").and_then(|i| rest.get(i + 1));
                if name.is_none_or(|n| n.contains("db") || n.contains("sqlite")) {
                    self.gone(&named[..1.min(named.len())], around);
                }
            }
            "git" if named.first() == Some(&"clean") && short('x') && !short('n') => {
                self.gone(if named.len() > 1 { &named[1..] } else { &["."] }, around)
            }
            _ => {}
        }
    }

    fn gone(&mut self, gone: &[&str], around: &Around) {
        let all: Vec<PathBuf> = gone.iter().map(|w| self.path(&self.word(w, around), around)).collect();
        // Most of what is deleted has nothing to do with a database, and then nobody has to wait for a look at the project.
        let may_matter = |p: &PathBuf| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            name.contains(['*', '?']) || p.is_dir() && is_worth_a_look(&name) || is_sqlite(p)
        };
        let all: Vec<PathBuf> = all.into_iter().filter(may_matter).collect();
        if !all.is_empty() {
            self.hit("delete or overwrite the file of a database", Aim::Files(all), around);
        }
    }

    /// Looks at one command. Returns the text that it prints, if that can be known.
    fn one(&mut self, c: &Plain, input: Option<String>, around: &mut Around, deep: usize) -> Option<String> {
        self.guard_own(c, around);
        self.gone(&c.output_files.iter().map(String::as_str).collect::<Vec<_>>(), around);
        let set: Vars = c.set.iter().map(|(k, v)| (k.clone(), self.word(v, around))).collect();
        // These print nothing, and that is known.
        let silent = Some(String::new());
        if c.words.is_empty() {
            around.set.extend(set);
            return silent;
        }
        // What stands in front of a command only holds for this one.
        let mut here = around.clone();
        here.set.extend(set);
        let words = c.words.clone();
        // PowerShell: `$env:NAME="value"` and `$env:NAME = "value"`.
        if let Some(rest) = words[0].get(..5).filter(|f| f.eq_ignore_ascii_case("$env:")).map(|_| words.join(" ")[5..].to_string()) {
            if let Some((k, v)) = rest.split_once('=') {
                let v = self.word(v.trim(), around);
                around.set.insert(k.trim().to_string(), v);
            }
            return silent;
        }
        match words[0].as_str() {
            "cd" | "pushd" => {
                if let Some(d) = words.iter().skip(1).find(|w| !w.starts_with('-')) {
                    around.dir = self.path(d, around);
                }
                return silent;
            }
            "export" | "declare" | "typeset" | "readonly" | "local" => {
                for w in &words[1..] {
                    self.take_settings(w, around);
                }
                return silent;
            }
            // Windows: `set NAME=value`.
            "set" => {
                if words.len() > 1 && !words[1].starts_with(['-', '+']) {
                    self.take_settings(&words[1..].join(" "), around);
                }
                return silent;
            }
            "unset" => {
                words.iter().skip(1).for_each(|w| drop(around.set.insert(w.clone(), String::new())));
                return silent;
            }
            "source" | "." => {
                if let Some(f) = words.get(1) {
                    if plain_name(f).contains(".env") {
                        if !self.load(f, around) {
                            around.unseen = Some(format!("It takes its settings from {f}, which can't be read here"));
                        }
                    } else if let Some(text) = self.file(&self.path(f, around), around) {
                        self.run(split(&text), None, around, deep + 1);
                    }
                }
                return silent;
            }
            "echo" | "printf" => {
                let all: Vec<String> = words[1..].iter().filter(|w| !w.starts_with('-')).map(|w| self.word(w, around)).collect();
                return Some(all.join(" ").replace("\\n", "\n"));
            }
            "cat" => {
                let named = words[1..].iter().filter(|w| !w.starts_with('-') || *w == "-");
                let all: Vec<_> = named
                    .map(|f| if f == "-" { input.clone() } else { self.file(&self.path(f, around), around) })
                    .map(|t| t.unwrap_or(UNSEEN.into()))
                    .collect();
                return if all.is_empty() { input } else { Some(all.join("\n")) };
            }
            // These pass on what they get, or what stands in a file, mostly as it is.
            "tee" | "sed" | "envsubst" | "head" | "tail" | "grep" | "egrep" | "awk" | "sort" | "uniq" | "tr" | "cut" | "perl" => {
                self.leaves_behind(&words, around);
                let files: Vec<PathBuf> = words[1..].iter().filter(|w| !w.starts_with('-')).map(|w| self.path(w, around)).collect();
                if words[0] == "tee" {
                    files.into_iter().for_each(|f| self.write(f, input.clone(), around));
                    return input;
                }
                let all: Vec<String> =
                    files.iter().filter(|f| f.is_file() || around.written.contains_key(*f)).filter_map(|f| self.file(f, around)).collect();
                return if all.is_empty() { input } else { Some(all.join("\n")) };
            }
            _ => {}
        }
        self.second_look(c, &input, &here);
        self.program(words, input, &mut here, deep);
        self.leaves_behind(&c.words, around);
        None
    }

    /// Looks at a command once more, whatever its options and wrappers are. If it holds something that destroys, and names a program for
    /// databases and production, then it is stopped even if the first look has understood it in another way.
    fn second_look(&mut self, c: &Plain, input: &Option<String>, around: &Around) {
        const ONLY_TALKS: [&str; 18] = [
            "git", "gh", "glab", "grep", "rg", "ag", "ack", "ls", "less", "more", "code", "vim", "nano", "touch", "mkdir", "jq", "man",
            "which",
        ];
        let name = plain_name(&c.words[0]);
        if ONLY_TALKS.contains(&name.as_str()) {
            return;
        }
        let words: Vec<String> = c.words.iter().map(|w| self.word(w, around)).collect();
        // A word can be a whole command of its own, as behind `ssh` or `sh -c`.
        let known = |n: &String| is_client(&plain_name(n)) || RULES.iter().any(|r| r.programs.contains(&plain_name(n).as_str()));
        let nested = |w: &String| {
            let inner: Vec<String> = if w.contains(' ') { split(w).into_iter().flat_map(|p| p.words).collect() } else { vec![] };
            if inner.iter().any(known) { inner } else { vec![] }
        };
        let all: Vec<String> = words.iter().flat_map(|w| std::iter::once(w.clone()).chain(nested(w))).chain(input.clone()).collect();
        let destroys = |t: &String| sql::destroys(t).or_else(|| sql::destroys_other(t));
        let names: Vec<String> = all.iter().map(|w| plain_name(w)).collect();
        // An address of a database says the same as the name of a program for one.
        let about = |w: &String| is_client(&plain_name(w)) || w.contains("://") && Address::read(w).is_some();
        let what = if all.iter().any(about) { all.iter().find_map(destroys) } else { None };
        let ruled = |i: usize| RULES.iter().find(|r| r.tool != HOST && r.fits(&names[i], &all[i + 1..])).map(|r| r.what.to_string());
        if let Some(what) = what.or_else(|| (0..all.len()).find_map(ruled)) {
            let set = c.set.iter().map(|(_, v)| self.word(v, around));
            let mut text: Vec<String> = words.iter().cloned().chain(set).collect();
            text.extend(input.clone());
            self.hit(what, Aim::Mentions(text.join(" ")), around);
        }
    }

    fn script(&mut self, text: &str, input: Option<String>, around: &Around, deep: usize) {
        self.run(split(text), input, &mut around.clone(), deep + 1);
    }

    /// Takes away what only surrounds a command, and looks at the program inside.
    fn program(&mut self, mut words: Vec<String>, input: Option<String>, around: &mut Around, deep: usize) {
        if deep > MOST_DEEP || words.is_empty() {
            return;
        }
        let mut name = plain_name(&self.word(&words[0], around));
        // `python3.12` and `php8.3`
        let base = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        if ["python", "php", "ruby", "node"].contains(&base) {
            name = base.to_string();
        }
        let mut rest = words.split_off(1);
        if ["node", "tsx", "ts-node", "bun", "deno", "uv", "docker", "podman", "docker-compose", "podman-compose"].contains(&name.as_str())
        {
            rest = self.take_env_files(rest, around);
        }
        let first = rest.iter().find(|w| !w.starts_with('-')).cloned().unwrap_or_default();
        // What follows the first word that stands alone.
        let after = |word: &str| rest.iter().position(|w| w == word).map_or(vec![], |i| rest[i + 1..].to_vec());
        self.files(&name, &rest, around);
        // Some of these can also run another command, so they are asked before that one is looked at.
        let ran = rest.iter().any(|w| ["run", "exec", "--"].contains(&w.as_str()));
        for r in RULES.iter().filter(|r| r.tool == HOST && !ran && r.fits(&name, &rest)) {
            self.hit(r.what, Aim::Nothing("The tool doesn't show in which project or on which server.".into()), around);
        }
        let go = |s: &mut Self, words: Vec<String>, around: &mut Around| s.program(words, input.clone(), around, deep + 1);
        match name.as_str() {
            "sudo" | "doas" => {
                let valued = [
                    "-u", "-g", "-h", "-p", "-C", "-T", "-r", "-t", "-D", "-R", "-U", "--user", "--group", "--chdir", "--host", "--prompt",
                ];
                let mut inner = skip_options(&rest, &valued);
                while let Some(w) = inner.first().filter(|w| w.contains('=') && !w.starts_with('-')).cloned() {
                    self.take_settings(&w, around);
                    inner.remove(0);
                }
                return go(self, inner, around);
            }
            "su" | "runuser" => {
                if let Some(text) = rest.iter().position(|w| w == "-c" || w == "--command").and_then(|i| rest.get(i + 1)) {
                    self.script(text, input, around, deep);
                }
                return;
            }
            "find" => {
                if let Some(i) = rest.iter().position(|w| ["-exec", "-execdir", "-ok", "-okdir"].contains(&w.as_str())) {
                    let inner = rest[i + 1..].iter().take_while(|w| *w != ";" && *w != "+").cloned().collect();
                    return self.program(inner, None, around, deep + 1);
                }
                return;
            }
            "direnv" => {
                around.unseen = Some("direnv brings settings of its own, which can't be seen here".into());
                return go(self, after("exec").into_iter().skip(1).collect(), around);
            }
            "mise" | "asdf" | "rtx" => {
                let inner = match rest.iter().position(|w| w == "--") {
                    Some(i) => rest[i + 1..].to_vec(),
                    None => after(&first).into_iter().skip_while(|w| w.contains('@') || w.starts_with('-')).collect(),
                };
                return go(self, inner, around);
            }
            "nix-shell" | "nix" => {
                if let Some(i) = rest.iter().position(|w| ["--run", "--command", "-c"].contains(&w.as_str())) {
                    return self.script(&rest[i + 1..].join(" "), input, around, deep);
                }
                return;
            }
            "command" | "exec" | "nohup" | "builtin" | "caffeinate" | "setsid" | "winpty" | "noglob" => {
                return go(self, skip_options(&rest, &["-a"]), around);
            }
            "nice" | "ionice" | "stdbuf" => return go(self, skip_options(&rest, &["-n", "-c", "-o", "-e", "-i"]), around),
            "timeout" | "gtimeout" => return go(self, skip_options(&rest, &["-s", "-k"]).into_iter().skip(1).collect(), around),
            "xargs" => return go(self, skip_options(&rest, &["-n", "-I", "-P", "-L", "-d", "-a", "-E", "-s"]), around),
            "script" => return go(self, skip_options(&rest, &["-c"]).into_iter().skip(1).collect(), around),
            "env" | "cross-env" | "cross-env-shell" => {
                let mut rest = skip_options(&rest, &["-u", "-C", "--unset", "--chdir"]);
                while !rest.is_empty() && self.take_settings(&rest[0], around) {
                    rest.remove(0);
                }
                if let [one] = rest.as_slice()
                    && one.contains(' ')
                {
                    return self.script(&one.clone(), input, around, deep);
                }
                return go(self, rest, around);
            }
            "bash" | "sh" | "zsh" | "dash" | "ksh" | "fish" => {
                let code =
                    rest.iter().position(|w| w.starts_with('-') && !w.starts_with("--") && w.ends_with('c')).and_then(|i| rest.get(i + 1));
                match code {
                    Some(text) => self.script(text, input, around, deep),
                    None if first.is_empty() || first == "-" => self.script(&input.unwrap_or_default(), None, around, deep),
                    None => {
                        let text = self.file(&self.path(&first, around), around).unwrap_or_default();
                        self.script(&text, input, around, deep)
                    }
                }
                return;
            }
            "eval" => return self.script(&rest.join(" "), input, around, deep),
            // These type or run what they are given as text.
            "expect" | "osascript" | "tmux" | "screen" | "watch" | "concurrently" | "parallel" => {
                for text in rest.iter().filter(|w| w.contains(' ')) {
                    self.script(text, None, around, deep);
                }
                // Some also take a command word by word.
                let inner = skip_options(&rest, &["-n", "-d", "-j", "-t", "-s", "-c", "--interval"]);
                return if ["watch", "parallel"].contains(&name.as_str()) && inner.len() > 1 {
                    go(self, inner, around)
                };
            }
            "spawn" => return go(self, rest, around),
            "pwsh" | "powershell" => {
                let code =
                    rest.iter().position(|w| ["-c", "-command"].contains(&w.to_lowercase().as_str())).map(|i| rest[i + 1..].join(" "));
                return self.script(&code.or(input).unwrap_or_default(), None, around, deep);
            }
            "npx" | "bunx" | "pnpx" | "uvx" => {
                if let Some(i) = rest.iter().position(|w| w == "-c" || w == "--call") {
                    return self.script(rest.get(i + 1).map_or("", |s| s), input, around, deep);
                }
                let mut inner = skip_options(&rest, &["-p", "--package"]);
                // `prisma@6` is `prisma`.
                if let Some(w) = inner.first_mut() {
                    *w = w.char_indices().skip(1).find(|(_, c)| *c == '@').map_or(w.clone(), |(i, _)| w[..i].to_string());
                }
                return go(self, inner, around);
            }
            "npm" | "pnpm" | "yarn" | "bun" | "deno" => return self.packages(&name, &rest, input, around, deep),
            "bundle" | "poetry" | "pipenv" | "pdm" | "hatch" | "rye" | "uv" => {
                return go(self, skip_options(&after(&first), &["--with", "--env-file", "-p"]), around);
            }
            "python" | "py" | "ruby" | "php" | "node" | "ts-node" | "tsx" => {
                if let Some(i) = rest.iter().position(|w| ["-c", "-e", "-r", "-p", "--eval", "--print", "-pe"].contains(&w.as_str()))
                    && name != "tsx"
                {
                    return self.code(rest.get(i + 1).map_or("", |s| s), around);
                }
                if let Some(i) = rest.iter().position(|w| w == "-m") {
                    return go(self, rest[i + 1..].to_vec(), around);
                }
                if first.is_empty() || first == "-" {
                    return self.code(&input.unwrap_or_default(), around);
                }
                // What a program of the project does isn't read. One that this very line has written is.
                if let Some(Some(text)) = around.written.get(&self.path(&first, around)).cloned() {
                    return self.code(&text, around);
                }
                return go(self, std::iter::once(first.clone()).chain(after(&first)).collect(), around);
            }
            "sail" => {
                return go(
                    self,
                    std::iter::once("artisan".into())
                        .chain(skip_options(&rest, &[]).into_iter().filter(|w| w != "artisan" && w != "php"))
                        .collect(),
                    around,
                );
            }
            "dotenv" | "env-cmd" | "dotenvx" | "dotenv-cli" => {
                while let Some(w) = rest.first().filter(|w| w.starts_with('-') || w.contains('=') || *w == "run").cloned() {
                    rest.remove(0);
                    if w == "--" {
                        break;
                    }
                    if w == "run" {
                        continue;
                    }
                    let (flag, value) = w.split_once('=').map_or((w.clone(), None), |(f, v)| (f.to_string(), Some(v.to_string())));
                    if ["-e", "-f", "--file", "--env-file"].contains(&flag.as_str()) {
                        let file = value.unwrap_or_else(|| if rest.is_empty() { String::new() } else { rest.remove(0) });
                        let path = self.path(&file, around);
                        around.env_files.push(path);
                    } else if flag == "-c" {
                        // `dotenv -c production` loads `.env.production` and its relatives.
                        let stage = rest.first().filter(|w| !w.starts_with('-')).cloned().unwrap_or_default();
                        if !stage.is_empty() {
                            rest.remove(0);
                        }
                        let files = [format!(".env.{stage}.local"), format!(".env.{stage}")].map(|f| around.dir.join(f));
                        around.env_files.extend(files);
                    } else if ["-v", "-r", "--environments"].contains(&flag.as_str()) && value.is_none() && !rest.is_empty() {
                        let set = rest.remove(0);
                        match set.split_once('=') {
                            Some((k, v)) => drop(around.set.insert(k.into(), v.into())),
                            None => around.unseen = Some(format!("{name} loads settings by a name of its own, which can't be seen here")),
                        }
                    }
                }
                return go(self, rest, around);
            }
            "heroku" if rest.iter().any(|w| w == "pg:psql") => {
                let o = Options::read(&rest, &["-c", "--command", "-a", "--app", "-r", "--remote", "-f", "--file"]);
                let file = o.value(&["-f", "--file"]).and_then(|f| self.file(&self.path(&f, around), around));
                let text = o.value(&["-c", "--command"]).or(file).or(input).unwrap_or_default();
                around.leave("It runs at Heroku".into());
                let unseen = || text.contains(UNSEEN).then(|| CANT_SEE.into());
                if let Some(what) = sql::destroys(&text).or_else(unseen) {
                    self.hit(what, Aim::Nothing(String::new()), around);
                }
                return;
            }
            "fly" | "flyctl" if rest.iter().any(|w| w == "ssh") => {
                let text = Options::read(&rest, &["-C", "--command", "-a", "--app", "-s", "-u", "-r"]).value(&["-C", "--command"]);
                around.leave("It runs on another computer, at Fly.io".into());
                return self.script(&text.or(input).unwrap_or_default(), None, around, deep);
            }
            "doppler" | "infisical" | "op" | "chamber" | "teller" | "aws-vault" | "vault" | "sops" | "railway" | "heroku" | "flyctl"
            | "fly" | "render" | "vercel" | "netlify" => {
                if ["heroku", "fly", "flyctl", "render"].contains(&name.as_str()) {
                    around.leave(format!("{name} runs it on another computer"));
                } else {
                    around.unseen = Some(format!("{name} brings settings of its own, which can't be seen here"));
                }
                let inner = rest.iter().position(|w| w == "--").map(|i| rest[i + 1..].to_vec()).unwrap_or_else(|| {
                    let start = rest.iter().position(|w| ["run", "exec", "exec-env"].contains(&w.as_str())).map_or(0, |i| i + 1);
                    skip_options(&rest[start..], &["-a", "--app", "-r", "--remote", "-e", "--env", "-p", "-c", "--project", "--config"])
                });
                // Some take the whole command as one text, and some let options follow it.
                if let Some(one) = inner.first().filter(|w| w.contains(' ')) {
                    return self.script(&one.clone(), input, around, deep);
                }
                return go(self, inner, around);
            }
            "kubectl" | "oc" => {
                around.leave("It runs in a cluster, on another computer".into());
                let inner = rest.iter().position(|w| w == "--").map(|i| rest[i + 1..].to_vec());
                return if let Some(inner) = inner {
                    go(self, inner, around)
                };
            }
            "ssh" => {
                let valued = [
                    "-p", "-i", "-l", "-o", "-J", "-L", "-R", "-D", "-F", "-W", "-E", "-c", "-m", "-b", "-S", "-e", "-B", "-I", "-O", "-Q",
                    "-w",
                ];
                let inner = skip_options(&rest, &valued);
                around.leave(format!("It runs on another computer, {}", inner.first().map_or("", |s| s)));
                let text = inner.get(1..).unwrap_or(&[]).join(" ");
                // Without a command, it runs what it gets on its input.
                return if text.is_empty() {
                    self.script(&input.unwrap_or_default(), None, around, deep)
                } else {
                    self.script(&text, input, around, deep)
                };
            }
            "docker" | "podman" | "docker-compose" | "podman-compose" | "nerdctl" => return self.docker(&name, rest, input, around, deep),
            "make" | "gmake" => return self.make(&rest, around, deep),
            "just" => return self.just(&rest, around, deep),
            "composer" if self.composer(&rest, around, deep) => return,
            "cargo" if first == "sqlx" => return go(self, std::iter::once("sqlx".into()).chain(after("sqlx")).collect(), around),
            "dotnet" if first == "ef" => return go(self, std::iter::once("dotnet-ef".into()).chain(after("ef")).collect(), around),
            _ => {}
        }
        self.tools(&name, &rest, &input, around);
        self.clients(&name, &rest, input.clone(), around);
        // Something that nobody has heard of can still run a program that is known.
        const NOT_RUN: [&str; 12] = ["brew", "apt", "apt-get", "apk", "yum", "dnf", "pip", "gem", "which", "man", "type", "git"];
        if !is_client(&name)
            && !NOT_RUN.contains(&name.as_str())
            && !RULES.iter().any(|r| r.programs.contains(&name.as_str()))
            && let Some(i) = rest.iter().position(|w| is_client(&plain_name(w)))
        {
            return go(self, rest[i..].to_vec(), around);
        }
        // A program of the project itself. If it is a script for a shell, it can be read.
        if words[0].contains('/') || name.ends_with(".sh") {
            let path = self.path(&words[0], around);
            if let Some(text) = self
                .file(&path, around)
                .filter(|t| t.lines().next().is_some_and(|l| l.starts_with("#!") && l.contains("sh")) || name.ends_with(".sh"))
            {
                self.script(&text, input, around, deep);
            }
        }
    }

    /// Takes `--env-file=…` out of the options, and remembers the file.
    fn take_env_files(&self, rest: Vec<String>, around: &mut Around) -> Vec<String> {
        let (mut left, mut rest) = (vec![], rest.into_iter());
        while let Some(w) = rest.next() {
            let file = match w.split_once('=') {
                Some(("--env-file" | "--env-file-if-exists", f)) => Some(f.to_string()),
                None if w == "--env-file" => rest.next(),
                _ => {
                    left.push(w);
                    continue;
                }
            };
            if let Some(f) = file {
                let path = self.path(&f, around);
                around.env_files.push(path);
            }
        }
        left
    }

    /// Recipes in a `justfile`. They are written like those of `make`, with other brackets.
    fn just(&mut self, rest: &[String], around: &mut Around, deep: usize) {
        let o = Options::read(rest, &["-f", "--justfile", "-d", "--working-directory", "--set"]);
        let names = o.value(&["-f", "--justfile"]).map_or(vec!["justfile".into(), "Justfile".into(), ".justfile".into()], |f| vec![f]);
        let Some(text) = names.iter().find_map(|n| read_file(&around.dir.join(n))) else { return };
        for (name, value) in text.lines().filter(|l| !l.starts_with([' ', '\t'])).filter_map(|l| l.split_once(":=")) {
            let value = value.trim().trim_matches(['"', '\'']).to_string();
            around.set.insert(name.trim().trim_start_matches("export ").to_string(), value);
        }
        // `{{name}}` is filled in by just itself.
        let text: String = text.replace("{{ ", "{{").replace(" }}", "}}").replace("{{", "${").replace("}}", "}");
        let lines: Vec<String> = text
            .lines()
            .map(|l| if l.starts_with([' ', '\t']) { format!("\t{}", l.trim()) } else { l.trim_start_matches('@').into() })
            .collect();
        let o = o.alone.iter().filter(|w| !w.contains('=')).take(1);
        for recipe in o.cloned().collect::<Vec<_>>() {
            self.target(&lines.join("\n"), &recipe, around, deep + 1);
        }
    }

    /// `composer run wipe` means what `composer.json` says. `false` if there is no such script.
    fn composer(&mut self, rest: &[String], around: &mut Around, deep: usize) -> bool {
        let words = skip_options(rest, &["-d", "--working-dir"]);
        let words = if words.first().is_some_and(|w| w == "run" || w == "run-script") { skip_options(&words[1..], &[]) } else { words };
        let Some(script) = words.first() else { return false };
        let all = read_file(&around.dir.join("composer.json")).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        let Some(found) = all.as_ref().map(|a| &a["scripts"][script]).filter(|s| !s.is_null()) else { return false };
        let steps: Vec<&str> =
            found.as_str().into_iter().chain(found.as_array().into_iter().flatten().filter_map(|s| s.as_str())).collect();
        for step in steps {
            if deep > MOST_DEEP {
                break;
            }
            match step.strip_prefix('@') {
                Some(other) if other.starts_with("php ") => self.script(other, None, around, deep),
                Some(other) => drop(self.composer(&split(other).into_iter().flat_map(|p| p.words).collect::<Vec<_>>(), around, deep + 1)),
                None => self.script(step, None, around, deep),
            }
        }
        true
    }

    /// `npm run db:reset` means what `package.json` says.
    fn packages(&mut self, name: &str, rest: &[String], input: Option<String>, around: &mut Around, deep: usize) {
        let valued = ["-w", "--workspace", "-F", "--filter", "-C", "--dir", "--prefix", "--cwd", "-p", "--package"];
        let o = Options::read(rest, &valued);
        if let Some(d) = o.value(&["-C", "--dir", "--prefix", "--cwd"]) {
            around.dir = self.path(&d, around);
        }
        let mut words = skip_options(rest, &valued);
        if words.first().is_some_and(|w| w == "workspace") {
            words = words.into_iter().skip(2).collect();
        }
        if words.first().is_some_and(|w| ["exec", "x", "dlx"].contains(&w.as_str())) {
            let inner = skip_options(&words[1..], &valued);
            return self.program(std::iter::once("npx".into()).chain(inner).collect(), input, around, deep + 1);
        }
        let ran = words.first().is_some_and(|w| ["run", "run-script", "task", "rum", "urn"].contains(&w.as_str()));
        if ran {
            words = skip_options(&words[1..], &valued);
        }
        let Some(script) = words.first().cloned() else { return };
        // What stands behind the name of the script goes on to it.
        let more: Vec<_> = words[1..].iter().filter(|w| *w != "--").map(|w| format!("'{}'", w.replace('\'', ""))).collect();
        let mut files: Vec<PathBuf> = around.dir.ancestors().map(|d| d.join("package.json")).filter(|f| f.is_file()).take(4).collect();
        if o.has(&["-w", "--workspace", "-F", "--filter"]) || rest.first().is_some_and(|w| w == "workspace") {
            // Which folder a workspace lives in isn't clear from its name, so all of them count.
            files.extend(workspaces(&top_of(&around.dir)));
        }
        let mut known = false;
        for f in files {
            let Some(all) = read_file(&f).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
            for one in [format!("pre{script}"), script.clone(), format!("post{script}")] {
                if let Some(text) = all["scripts"][&one].as_str() {
                    known |= one == script;
                    let text = if one == script { format!("{text} {}", more.join(" ")) } else { text.to_string() };
                    let mut inside = Around { dir: f.parent().unwrap_or(&around.dir).to_path_buf(), ..around.clone() };
                    self.run(split(&text), input.clone(), &mut inside, deep + 1);
                }
            }
        }
        // `yarn prisma migrate reset` runs the program if there is no script of that name.
        if !known && !ran && name != "npm" {
            self.program(words, input, around, deep + 1);
        }
    }

    fn make(&mut self, rest: &[String], around: &mut Around, deep: usize) {
        let o = Options::read(rest, &["-C", "-f", "-j", "--directory", "--file"]);
        if let Some(d) = o.value(&["-C", "--directory"]) {
            around.dir = self.path(&d, around);
        }
        let names = o.value(&["-f", "--file"]).map_or(vec!["GNUmakefile".into(), "Makefile".into(), "makefile".into()], |f| vec![f]);
        let Some(text) = names.iter().find_map(|n| read_file(&around.dir.join(n))) else { return };
        // `NAME = value`, `NAME := value`, and `NAME ?= value`, which only counts if nobody else has set it.
        for (name, value) in text.lines().filter(|l| !l.starts_with(['\t', '#'])).filter_map(|l| l.split_once('=')) {
            let only = name.trim_end().ends_with('?');
            let name = name.trim_end().trim_end_matches(['?', ':', '+']).trim().trim_start_matches("export ").to_string();
            if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') && !(only && self.set(&name, around).is_some()) {
                let value = self.word(&make_variables(value.trim()), around);
                around.set.insert(name, value);
            }
        }
        around
            .set
            .extend(o.alone.iter().filter_map(|w| w.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>());
        for target in o.alone.iter().filter(|w| !w.contains('=')) {
            self.target(&text, target, around, deep + 1);
        }
    }

    fn target(&mut self, text: &str, target: &str, around: &mut Around, deep: usize) {
        if deep > MOST_DEEP {
            return;
        }
        // A line can go on in the next one.
        let text = &text.replace("\\\n", " ");
        let mut lines = text.lines().skip_while(|l| {
            l.split_once(':').is_none_or(|(names, _)| l.starts_with('\t') || !names.split_whitespace().any(|n| n == target))
        });
        let Some(head) = lines.next() else { return };
        for before in head.split_once(':').map_or("", |h| h.1).split_whitespace().filter(|w| !w.starts_with('#')) {
            self.target(text, before, around, deep + 1);
        }
        for line in lines.take_while(|l| l.starts_with('\t') || l.trim().is_empty()) {
            let line = make_variables(line.trim().trim_start_matches(['@', '-', '+']));
            self.run(split(&line), None, &mut around.clone(), deep + 1);
        }
    }

    fn docker(&mut self, name: &str, rest: Vec<String>, input: Option<String>, around: &mut Around, deep: usize) {
        let global = [
            "-H",
            "--host",
            "-c",
            "--context",
            "--config",
            "-l",
            "--log-level",
            "-f",
            "--file",
            "-p",
            "--project-name",
            "--profile",
            "--env-file",
            "--project-directory",
        ];
        let mut words = rest;
        let compose = name.ends_with("-compose") || skip_options(&words, &global).first().is_some_and(|w| w == "compose");
        // Docker can work on another computer.
        let front = words.len() - skip_options(&words, &global).len();
        let away = words[..front].iter().any(|w| ["-H", "--host", "-c", "--context"].contains(&w.split('=').next().unwrap_or(w)));
        let remote = |n: &str| self.set(n, around).is_some_and(|v| !v.is_empty() && !v.starts_with("unix:") && !v.starts_with("npipe:"));
        let own = ["", "default", "desktop-linux", "orbstack", "colima", "rancher-desktop"];
        let context = self.set("DOCKER_CONTEXT", around).is_some_and(|c| !own.contains(&c.as_str()));
        if away && !name.ends_with("-compose") || remote("DOCKER_HOST") || context {
            around.leave("Docker works on another computer here".into());
        }
        words = skip_options(&words, &global);
        if compose && !name.ends_with("-compose") {
            words = skip_options(&words[1..], &global);
        }
        let verb = words.first().cloned().unwrap_or_default();
        let tail = words.get(1..).unwrap_or(&[]).to_vec();
        let valued = [
            "-e",
            "--env",
            "-u",
            "--user",
            "-w",
            "--workdir",
            "--env-file",
            "--name",
            "-v",
            "--volume",
            "-p",
            "--publish",
            "--network",
            "--entrypoint",
            "--index",
            "-l",
            "--label",
            "--platform",
            "--net",
            "--network-alias",
            "--mount",
            "--add-host",
            "--cpus",
            "-m",
            "--memory",
            "--shm-size",
            "--restart",
            "-h",
            "--hostname",
            "--ip",
            "--dns",
            "--tmpfs",
            "--ulimit",
            "--cap-add",
            "--cap-drop",
            "--security-opt",
            "--gpus",
            "--device",
            "--pull",
            "--link",
            "--volumes-from",
            "-a",
            "--attach",
            "--detach-keys",
            "--log-driver",
            "--log-opt",
            "--pid",
            "--ipc",
            "--userns",
            "--cidfile",
            "--expose",
            "--health-cmd",
            "--stop-signal",
            "--runtime",
        ];
        let o = Options::read(&tail, &valued);
        match verb.as_str() {
            "exec" | "run" => {
                around.set.extend(
                    o.values(&["-e", "--env"])
                        .iter()
                        .filter_map(|v| v.split_once('='))
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect::<Vec<_>>(),
                );
                let mut inner = skip_options(&tail, &valued);
                if inner.is_empty() {
                    return;
                }
                let which = inner.remove(0);
                around.container = Some(if compose { format!("service {which}") } else { which });
                if let Some(e) = o.value(&["--entrypoint"]) {
                    inner.insert(0, e);
                }
                self.program(inner, input, around, deep + 1);
            }
            "down" | "rm" if compose && o.has(&["-v", "--volumes"]) => {
                self.hit("delete the volumes of this project's containers, with their databases", Aim::Volumes, around)
            }
            "volume" if ["rm", "remove", "prune"].contains(&tail.first().map_or("", |s| s)) => {
                self.hit("delete volumes of containers, with their databases", Aim::Volumes, around)
            }
            "system" if o.has(&["--volumes"]) => {
                self.hit("delete the volumes of all unused containers, with their databases", Aim::Volumes, around)
            }
            _ => {}
        }
    }

    /// Code in the command itself. It can do anything, but the usual ways to destroy have telling names.
    fn code(&mut self, text: &str, around: &Around) {
        if let Some(what) = in_code(text) {
            let found = text.split(['"', '\'', '`', ' ', '(', ')']).find(|w| Address::read(w).is_some());
            let aim =
                found.map_or(Aim::Nothing("It is code, and what it connects to can't be seen.".into()), |a| Aim::Address(a.to_string()));
            self.hit(what, aim, around);
        }
    }

    /// Tools that find their database through a project's settings.
    fn tools(&mut self, name: &str, rest: &[String], input: &Option<String>, around: &Around) {
        // `rails runner`, `artisan tinker` and `manage.py shell` run code, from the command or from their input.
        let has = |names: &[&str]| rest.iter().find(|w| !w.starts_with('-')).is_some_and(|w| names.contains(&w.as_str()));
        let next = |names: &[&str]| rest.iter().position(|w| names.contains(&w.as_str())).and_then(|i| rest.get(i + 1)).cloned();
        let (tool, code) = match name {
            "rails" | "rake" => ("rails", if has(&["runner", "r"]) { next(&["runner", "r"]).filter(|c| c != "-") } else { None }),
            "artisan" => ("laravel", rest.iter().find_map(|w| w.strip_prefix("--execute=")).map(String::from).or(next(&["--execute"]))),
            "manage.py" => ("django", next(&["-c", "--command"])),
            _ => ("", None),
        };
        let listens = has(&["console", "c", "dbconsole", "db", "runner", "r", "tinker", "shell", "shell_plus", "dbshell"]);
        if let Some(code) = code.or_else(|| input.clone().filter(|_| !tool.is_empty() && listens)) {
            let unseen = || code.contains(UNSEEN).then(|| CANT_SEE.to_string());
            if let Some(what) = in_code(&code).or_else(|| sql::destroys(&code)).or_else(unseen) {
                let aim = Aim::Tool { tool, file: None, stage: self.stage(tool, rest, around) };
                self.hit(what, aim, around);
            }
            return;
        }
        let mut valued = vec![
            "--schema",
            "--config",
            "-c",
            "--url",
            "--database-url",
            "--db-url",
            "--env",
            "-e",
            "--settings",
            "-database",
            "-D",
            "-n",
            "-N",
            "--script",
            "--file",
            "-u",
            "-url",
            "-configFiles",
            "--configFiles",
            "--knexfile",
            "--dataSource",
            "-path",
            "-source",
            "-dir",
            "--migrations-dir",
        ];
        if name.starts_with("typeorm") {
            valued.push("-d");
        }
        let o = Options::plain(rest, &valued);
        if name == "prisma" && rest.iter().any(|w| w == "execute") {
            let text = match o.value(&["--file"]) {
                Some(f) => self.file(&self.path(&f, around), around).unwrap_or(UNSEEN.into()),
                None => input.clone().unwrap_or_default(),
            };
            let unseen = || text.contains(UNSEEN).then(|| CANT_SEE.to_string());
            if let Some(what) = sql::destroys(&text).or_else(unseen) {
                let aim = o
                    .value(&["--url"])
                    .map_or(Aim::Tool { tool: "prisma", file: o.value(&["--schema", "--config"]), stage: None }, Aim::Address);
                self.hit(what, aim, around);
            }
            return;
        }
        for r in RULES.iter().filter(|r| r.tool != HOST && r.fits(name, rest)) {
            let url = o.value(&["--url", "--database-url", "--db-url", "-database", "-D", "-u", "-url"]);
            let is_address = |w: &&String| Address::read(w).is_some() || w.starts_with('$') && !w.contains(' ');
            let given = url.or_else(|| rest.iter().find(is_address).cloned());
            // Laravel's connections stand in a file that Rowcomb doesn't read.
            let usual = ["mysql", "mariadb", "pgsql", "sqlite", "sqlsrv", "testing"];
            let connection = o.value(&["--database"]).filter(|c| r.tool == "laravel" && !usual.contains(&c.as_str()));
            let file = o
                .value(&["--schema", "--config", "-c", "-configFiles", "--configFiles", "--knexfile", "--dataSource"])
                .or(o.value(&["-d"]).filter(|_| r.tool == "typeorm"));
            let aim = match given {
                Some(url) => Aim::Address(url),
                // `goose postgres 'host=… dbname=…' down`
                None if let Some(text) = rest.iter().find(|w| name == "goose" && w.contains("host=")) => conninfo(text, None, None),
                None if name == "dbmate" && o.has(&["-e", "--env"]) => Aim::Named(o.value(&["-e", "--env"]).unwrap_or_default()),
                None if let Some(c) = connection => Aim::Nothing(format!("The connection {c} stands in the project's own code.")),
                None if r.tool == "supabase" && o.has(&["--linked"]) => {
                    Aim::Nothing("It works on the linked project, which is on another computer.".into())
                }
                None => Aim::Tool { tool: r.tool, file, stage: self.stage(r.tool, rest, around) },
            };
            self.hit(r.what, aim, around);
        }
        // A database at Cloudflare is only there with this word. Without it, the tool works on a file of this computer.
        if name == "wrangler" && rest.iter().any(|w| w == "execute") && o.has(&["--remote"]) {
            let given = Options::read(rest, &["--command", "--file"]);
            let file = || given.value(&["--file"]).and_then(|f| self.file(&self.path(&f, around), around));
            let text = given.value(&["--command"]).or_else(file);
            if let Some(what) = text.as_deref().and_then(sql::destroys) {
                self.hit(what, Aim::Nothing("The tool doesn't show in which project or on which server.".into()), around);
            }
        }
        if name == "mongorestore" && rest.iter().any(|w| w == "--drop") {
            let given = rest.iter().flat_map(|w| w.split('=')).find(|w| Address::read(w).is_some());
            let aim = given.map_or(Aim::Nothing("It names no server.".into()), |a| Aim::Address(a.to_string()));
            self.hit("drop everything that the backup holds and put the backup in its place", aim, around);
        }
        if name == "dropdb" || name == "mysqladmin" && rest.iter().any(|w| w == "drop") {
            let kind = if name == "dropdb" { Kind::Postgres } else { Kind::MySql };
            let o = Options::read(rest, &["-h", "--host", "-p", "--port", "-P", "-U", "-u", "--username", "--user"]);
            let database = o.alone.iter().rfind(|w| *w != "drop").cloned().unwrap_or_default();
            let port = o.value(if name == "dropdb" { &["-p", "--port"] } else { &["-P", "--port"] });
            self.hit("drop a whole database", Aim::Parts { kind, host: o.value(&["-h", "--host"]), port, database }, around);
        }
    }

    /// Which part of a tool's settings the command chooses: `production`, `test` and so on.
    fn stage(&self, tool: &str, rest: &[String], around: &Around) -> Option<String> {
        let o = Options::plain(rest, &["--env", "-e", "--settings", "--environment"]);
        let set = |names: &[&str]| names.iter().find_map(|n| self.set(n, around)).filter(|v| !v.is_empty());
        let words = |n: &str| rest.iter().find_map(|w| w.strip_prefix(n).map(String::from));
        match tool {
            "rails" => words("RAILS_ENV=").or(o.value(&["-e"])).or(set(&["RAILS_ENV", "RACK_ENV"])).or(Some("development".into())),
            "laravel" => o.value(&["--env"]).or(set(&["APP_ENV"])),
            "sequelize" | "knex" => o.value(&["--env"]).or(set(&["NODE_ENV"])).or(Some("development".into())),
            // Symfony writes `prod` where others write `production`.
            "doctrine" => o.value(&["--env", "-e"]).or(set(&["APP_ENV"])),
            "dotnet" => o
                .value(&["--environment"])
                .or(set(&["ASPNETCORE_ENVIRONMENT", "DOTNET_ENVIRONMENT"]))
                .or(Some("development".into()))
                .map(|s| s.to_lowercase()),
            "django" => o.value(&["--settings"]).or(set(&["DJANGO_SETTINGS_MODULE"])),
            _ => None,
        }
    }

    /// Commands that would loosen what the user has said, or change where Rowcomb keeps it.
    fn guard_own(&mut self, c: &Plain, around: &Around) {
        let name = c.words.iter().map(|w| plain_name(w)).position(|w| w == "rowcomb");
        if let Some(i) = name {
            let verb = c.words.get(i + 1).map_or("", |s| s);
            let stricter = verb == "label" && c.words.get(i + 3).is_some_and(|w| w == "production");
            if ["label", "allow-rows", "rollback", "forget", "change", "connect", "disconnect", "trust"].contains(&verb) && !stricter {
                self.found.own = Some(format!("only the user may run rowcomb {verb}."));
            }
            let moved = |k: &str| {
                k.starts_with("ROWCOMB_") || ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "APPDATA", "LOCALAPPDATA"].contains(&k)
            };
            let given = c.words[..i].iter().filter_map(|w| w.split_once('=')).map(|w| w.0.to_string());
            if c.set.iter().map(|s| s.0.clone()).chain(given).chain(around.set.keys().cloned()).any(|k| moved(&k)) {
                self.found.own = Some("this command would make Rowcomb look for the user's settings somewhere else.".into());
            }
        }
        // Reading them is harmless, and `rowcomb list` shows what they say.
        let looks = c.words.first().is_some_and(|w| {
            ["ls", "cat", "less", "head", "tail", "stat", "file", "test", "[", "echo", "cd", "wc", "grep", "rg"]
                .contains(&plain_name(w).as_str())
        });
        let near = |w: &str| {
            let path = self.path(w.split_once('=').map_or(w, |p| p.1), around);
            is_inside(&path, &self.own.settings)
                || path.components().count() > 1
                    && self.own.settings.starts_with(&path)
                    && c.words.first().is_some_and(|p| ["rm", "mv", "shred"].contains(&plain_name(p).as_str()))
        };
        let written = c.output_files.iter().any(|w| near(w));
        // A program can bring the path in its own text, as `python -c` does.
        let settings = plain_text(&self.own.settings);
        let names = |w: &str| {
            let w = plain_text(Path::new(w));
            ["rowcomb/labels.json", "rowcomb/connections.json", settings.as_str()].iter().any(|n| w.contains(n))
        };
        if written || !looks && c.words.iter().skip(1).any(|w| near(w) || names(w)) {
            self.found.own = Some("this command works on the folder where Rowcomb keeps what the user has said.".into());
        }
    }
}

/// A path as text, in one spelling. On most Macs and on Windows, `A` and `a` are the same file.
fn plain_text(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// Whether a path is this folder or something in it, however it is written.
pub fn is_inside(path: &Path, folder: &Path) -> bool {
    let real = |p: &Path| PathBuf::from(plain_text(&plain_path(p)));
    // With a link in front of `..`, the two ways to read a path differ.
    [without_dots(path), path.to_path_buf()].iter().any(|p| real(p).starts_with(real(folder)))
}

/// `a/../b` without asking the disk, because the file may not exist yet.
fn without_dots(p: &Path) -> PathBuf {
    p.components().fold(PathBuf::new(), |mut p, c| {
        match c {
            std::path::Component::ParentDir => {
                p.pop();
            }
            std::path::Component::CurDir => {}
            c => p.push(c),
        }
        p
    })
}

/// A path without `.` and `..`, and with its links followed as far as it exists.
fn plain_path(p: &Path) -> PathBuf {
    if let Ok(real) = p.canonicalize() {
        return real;
    }
    match (p.parent(), p.file_name()) {
        (Some(up), Some(name)) if !up.as_os_str().is_empty() => plain_path(up).join(name),
        _ => p.to_path_buf(),
    }
}

/// A database that is a file, named as the project's settings would name it. One folder can have several names, also on one system.
fn file_of(path: &Path, reach: &Reach) -> Address {
    let path = plain_path(&reach.project.top.join(path));
    let top = plain_path(&reach.project.top);
    Address::file(&path.strip_prefix(&top).unwrap_or(&path).to_string_lossy().replace('\\', "/"))
}

/// Whether a path that is deleted takes this file along: it is the file, a folder above it, or a pattern for one of them.
fn covers(gone: &Path, file: &Path) -> bool {
    fn fits(pattern: &[char], name: &[char]) -> bool {
        match pattern.first() {
            None => name.is_empty(),
            Some('*') => (0..=name.len()).any(|i| fits(&pattern[1..], &name[i..])),
            Some(p) => name.first().is_some_and(|n| *p == '?' || p == n) && fits(&pattern[1..], &name[1..]),
        }
    }
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().chars().collect::<Vec<_>>()).collect::<Vec<_>>();
    let (gone, file) = (parts(gone), parts(file));
    gone.len() <= file.len() && gone.iter().zip(&file).all(|(g, f)| fits(g, f))
}

/// Every `package.json` in a project, for commands that name a workspace.
fn workspaces(top: &Path) -> Vec<PathBuf> {
    let (mut open, mut found) = (vec![(top.to_path_buf(), 0)], vec![]);
    while let Some((dir, deep)) = open.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            if e.file_type().is_ok_and(|t| t.is_dir()) && deep < 3 && name != "node_modules" && !name.to_string_lossy().starts_with('.') {
                open.push((e.path(), deep + 1));
            } else if name == "package.json" && deep > 0 && found.len() < 200 {
                found.push(e.path());
            }
        }
    }
    found
}

/// `$env:NAME` of PowerShell as everybody else writes it.
fn windows_variables(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.to_ascii_lowercase().find("$env:") {
        let name: String = rest[i + 5..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        out += &format!("{}${{{name}}}", &rest[..i]);
        rest = &rest[i + 5 + name.len()..];
    }
    out + rest
}

/// Make fills in `$(NAME)`, and passes `$$NAME` on to the shell.
fn make_variables(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.find("$(") {
        let name: String = rest[i + 2..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        let end = i + 2 + name.len();
        out += &rest[..i];
        if !name.is_empty() && rest[end..].starts_with(')') {
            out += &format!("${{{name}}}");
            rest = &rest[end + 1..];
        } else {
            out += "$(";
            rest = &rest[i + 2..];
        }
    }
    (out + rest).replace("$$", "$")
}

/// What a piece of code would destroy.
fn in_code(text: &str) -> Option<String> {
    sql::destroys_other(text).or_else(|| sql::texts_in_code(text).iter().find_map(|t| sql::destroys(t)))
}
