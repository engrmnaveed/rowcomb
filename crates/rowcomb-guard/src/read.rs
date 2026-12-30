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
    address::{Address, At, Kind},
    project::{is_worth_a_look, kind_of, top_of},
    text::{Vars, env_file, fill},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// Words with which a command asks for production or staging.
#[derive(Clone, Debug)]
pub struct Asks {
    word: String,
    /// It is only a variable such as `NODE_ENV`, and many tools don't care about that.
    only_around: bool,
}

/// What a command says about the database it works on.
#[derive(Clone, Debug)]
pub enum Aim {
    /// An address as it stands in the command, maybe with variables.
    Address(String),
    /// Single options of a database's own program. The host may be missing.
    Parts { kind: Kind, host: Option<String>, port: Option<String>, database: String },
    /// The settings that a tool reads. The file is named by the command, if at all.
    Tool { tool: &'static str, file: Option<String>, stage: Option<String>, asks: Option<Asks> },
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
    /// The service of the project's compose files that the container belongs to.
    service: Option<String>,
    dir: PathBuf,
    /// Where it was before, for `cd -`, and what `pushd` has put aside.
    before: Option<PathBuf>,
    aside: Vec<PathBuf>,
    /// What a script was given, for `$@`.
    args: Option<Vec<String>>,
    /// Variables of `for … in …`, with every value that they take.
    loops: Vec<(String, Vec<String>)>,
    set: Vars,
    /// Files with settings that the command brings. The last one counts most.
    env_files: Vec<PathBuf>,
    /// The other computer that the command runs on. Nothing of this one counts there.
    elsewhere: Option<String>,
    /// Somebody who brings settings that can't be seen here, such as a store for secrets. What the command itself names still counts.
    unseen: Option<String>,
    /// The container that the command runs in.
    container: Option<String>,
    /// The variables that it is given, and those that are set inside of it. What was set in front of it stays outside.
    given: Vars,
    /// Files with variables that it is given.
    handed: Vec<PathBuf>,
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
    /// Sets a variable, from here on. Every place that does so goes through here, because a container knows only its own.
    fn put(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let (name, value) = (name.into(), value.into());
        if self.container.is_some() {
            self.given.insert(name.clone(), value.clone());
        }
        self.set.insert(name, value);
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
    let kept = [&own.settings, &own.state].map(|f| plain_text(&plain_path(f)));
    let mut w = Walk { found: Found::default(), own, kept, outside, names_us: false };
    let mut around = Around { dir: dir.to_path_buf(), ..Around::default() };
    w.run(split(command), None, &mut around, 0);
    w.found
}

struct Walk<'a> {
    found: Found,
    /// A command before this one was about Rowcomb, as in `curl …/rowcomb | sh`.
    names_us: bool,
    own: &'a Own,
    /// The folders that are Rowcomb's own in their real spelling. Asking the disk for it once is enough.
    kept: [String; 2],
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
        for mut c in commands {
            if let Some(args) = around.args.as_ref().filter(|_| c.words.iter().any(|w| w == "$@" || w == "$*")) {
                c.words = c.words.into_iter().flat_map(|w| if w == "$@" || w == "$*" { args.clone() } else { vec![w] }).collect();
            }
            if c.deep > level {
                kept.push((level, around.clone()));
            }
            while c.deep < level && kept.last().is_some_and(|k| k.0 >= c.deep) {
                *around = kept.pop().unwrap().1;
            }
            level = c.deep;
            let input = match (&c.input, &c.input_file) {
                (Some(t), _) if c.as_it_is => Some(t.clone()),
                (Some(t), _) => Some(self.word(t, around)),
                (_, Some(f)) => Some(self.file(&self.path(f, around), around).unwrap_or(UNSEEN.into())),
                _ if c.piped => {
                    let all = &printed[printed.len().saturating_sub(c.from.max(1))..];
                    let all: Vec<String> = all.iter().map(|t| t.clone().unwrap_or(UNSEEN.into())).filter(|t| !t.is_empty()).collect();
                    Some(all.join("\n"))
                }
                _ => given.clone(),
            };
            if let [first, name, within, values @ ..] = c.words.as_slice()
                && first == "for"
                && within == "in"
            {
                // The words that a command prints are single ones, and what stands in quotes is one.
                let one = |v: &String| match v.starts_with("$(") {
                    true => self.word(v, around).split_whitespace().map(String::from).collect(),
                    false => vec![self.word(v, around)],
                };
                let values: Vec<String> = values.iter().flat_map(one).take(200).collect();
                around.loops.push((name.clone(), values));
                printed.push(Some(String::new()));
                continue;
            }
            let uses = |name: &str| {
                let all = c.words.iter().chain(c.set.iter().map(|s| &s.1)).chain(&c.input).chain(&c.input_file);
                all.into_iter().any(|w| w.contains(&format!("${name}")) || w.contains(&format!("${{{name}")))
            };
            let unsaid = |name: &str| lands::UNSAID.contains(&name);
            let looped = around.loops.iter().rev().find(|l| uses(&l.0) || unsaid(&l.0)).cloned();
            let out = match looped {
                None => self.one(&c, input, around, deep),
                Some((name, values)) => {
                    let mut all = vec![];
                    for v in values {
                        around.put(name.clone(), v);
                        let input = c.input.as_ref().map(|t| self.word(t, around)).or(input.clone());
                        all.push(self.one(&c, input, around, deep));
                    }
                    around.set.remove(&name);
                    around.given.remove(&name);
                    all.into_iter().collect::<Option<Vec<_>>>().map(|a| a.join("\n"))
                }
            };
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
        vars.into_iter().for_each(|v| around.put(v.name, v.value));
        true
    }

    /// The words behind `export` and `env` that set something. `$(cat .env | xargs)` is one of them.
    fn take_settings(&self, word: &str, around: &mut Around) -> bool {
        if let Some(file) = word.strip_prefix("$(env ").and_then(|w| w.strip_suffix(')')) {
            let file = file.split(' ').next().unwrap_or(file);
            if !self.load(file, around) {
                around.unseen = Some(format!("It takes its settings from {file}, which can't be read here"));
            }
            return true;
        }
        let word = self.word(word, around);
        let name = |k: &str| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_');
        if let Some((k, v)) = word.split_once('=').filter(|(k, _)| name(k)) {
            around.put(k, v);
        } else if word.starts_with('$') {
            around.unseen = Some("It takes settings from somewhere that can't be seen here".into());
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
            ("vercel", ["env", "pull", more @ ..]) => {
                let to = self.path(more.first().unwrap_or(&".env.local"), around);
                self.write(to, None, around);
            }
            ("docker", ["context", "use", to]) => around.put("DOCKER_CONTEXT", *to),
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
        let known = around.set.get(name).or_else(|| self.outside.get(name).filter(|_| around.elsewhere.is_none())).cloned();
        // What `dotenv -e` and others load is there as well.
        known.or_else(|| around.env_files.iter().rev().find_map(|f| from_file(&around.text_of(f)?, name)))
    }

    /// A word with the variables filled in that the shell itself knows. `.env` files are not among them.
    fn word(&self, word: &str, around: &Around) -> String {
        let home = self.outside.get("HOME").or(self.outside.get("USERPROFILE")).cloned();
        let word = match (word.strip_prefix('~'), &home) {
            (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => format!("{h}{rest}"),
            _ => word.to_string(),
        };
        let word = fill(&windows_variables(&word), &|n| self.set(n, around).or_else(|| home.clone().filter(|_| n == "HOME")));
        // `$(cat file)` is the text of that file, and `$(env file NAME)` one of its settings.
        let (mut out, mut rest) = (String::new(), word.as_str());
        while let Some(i) = rest.find("$(") {
            let (front, back) = (&rest[..i], &rest[i + 2..]);
            let parts: Vec<&str> = back.split_once(')').map_or("", |b| b.0).split(' ').collect();
            let text = |f: &str| self.file(&around.dir.join(f), around);
            let known = match parts.as_slice() {
                ["top"] => Some(top_of(&around.dir).to_string_lossy().into_owned()),
                ["cat" | "env", file] => text(file).map(|t| t.trim_end().to_string()),
                ["env", file, name] => text(file).and_then(|t| from_file(&t, name)),
                _ => {
                    out += &rest[..i + 2];
                    rest = back;
                    continue;
                }
            };
            out += front;
            out += known.as_deref().unwrap_or(UNSEEN);
            rest = back.split_once(')').map_or("", |b| b.1);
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
            name.contains(['*', '?']) || p.is_dir() && is_worth_a_look(&name) || kind_of(p).is_some()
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
        // `NAME+=more`
        let add = |around: &mut Around, set: Vars| {
            for (k, v) in set {
                match k.strip_suffix('+') {
                    Some(k) => around.put(k, around.set.get(k).cloned().unwrap_or_default() + &v),
                    None => around.put(k, v),
                }
            }
        };
        if c.words.is_empty() {
            add(around, set);
            return silent;
        }
        // What stands in front of a command only holds for this one.
        let mut here = around.clone();
        add(&mut here, set);
        let words = c.words.clone();
        // PowerShell: `$env:NAME="value"` and `$env:NAME = "value"`.
        if let Some(rest) = words[0].get(..5).filter(|f| f.eq_ignore_ascii_case("$env:")).map(|_| words.join(" ")[5..].to_string()) {
            if let Some((k, v)) = rest.split_once('=') {
                let v = self.word(v.trim(), around);
                around.put(k.trim(), v);
            }
            return silent;
        }
        match words[0].as_str() {
            "cd" | "pushd" => {
                let to = match words.get(1..).unwrap_or(&[]).iter().find(|w| *w == "-" || !w.starts_with('-')) {
                    Some(d) if d == "-" => around.before.clone().unwrap_or(around.dir.clone()),
                    Some(d) => self.path(d, around),
                    None => self.path("~", around),
                };
                if words[0] == "pushd" {
                    around.aside.push(around.dir.clone());
                }
                around.before = Some(std::mem::replace(&mut around.dir, to));
                return silent;
            }
            "popd" => {
                if let Some(d) = around.aside.pop() {
                    around.dir = d;
                }
                return silent;
            }
            // `read -r -d '' SQL <<EOF`
            "read" => {
                let o = Options::read(&words[1..], &["-d", "-p", "-t", "-n", "-N", "-u", "-a", "-i"]);
                if let (Some(name), Some(text)) = (o.alone.last(), input) {
                    around.put(name.clone(), text);
                }
                return silent;
            }
            "eval" => {
                let text: Vec<String> = words[1..].iter().map(|w| self.word(w, around)).collect();
                self.run(split(&text.join(" ")), input, around, deep + 1);
                return None;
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
                words.iter().skip(1).for_each(|w| around.put(w.clone(), ""));
                return silent;
            }
            "source" | "." => {
                if let Some(f) = words.get(1) {
                    if f.starts_with("$(") {
                        self.take_settings(f, around);
                    } else if plain_name(f).contains(".env") {
                        if !self.load(f, around) {
                            around.unseen = Some(format!("It takes its settings from {f}, which can't be read here"));
                        }
                    } else if let Some(text) = self.file(&self.path(f, around), around) {
                        self.run(split(&text), None, around, deep + 1);
                    } else {
                        around.unseen = Some(format!("It takes its settings from {f}, which can't be read here"));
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
            let text = text.iter().map(|t| sql::without_what_it_reads(t)).collect::<Vec<_>>().join(" ");
            self.hit(what, Aim::Mentions(text), around);
        }
    }

    fn script(&mut self, text: &str, input: Option<String>, around: &Around, deep: usize) {
        self.run(split(text), input, &mut around.clone(), deep + 1);
    }

    /// The same for a script that gets words of its own, which it knows as `$1` and `$@`.
    fn script_with(&mut self, text: &str, args: &[String], input: Option<String>, around: &Around, deep: usize) {
        let mut inside = around.clone();
        let args: Vec<String> = args.iter().map(|w| self.word(w, around)).collect();
        inside.set.extend(args.iter().enumerate().map(|(i, w)| ((i + 1).to_string(), w.clone())));
        inside.args = Some(args);
        self.run(split(text), input, &mut inside, deep + 1);
    }

    /// Takes away what only surrounds a command, and looks at the program inside.
    fn program(&mut self, mut words: Vec<String>, input: Option<String>, around: &mut Around, deep: usize) {
        if deep > MOST_DEEP || words.is_empty() {
            return;
        }
        // The whole command as one word, as in `gcloud compute ssh web -- "psql …"`.
        if let [one] = words.as_slice()
            && one.contains(' ')
            && !one.starts_with(['/', '.', '$'])
        {
            return self.script(&one.clone(), input, around, deep);
        }
        // `$SSH "psql …"`, where the variable holds a program with its options.
        if words[0].starts_with('$') {
            let filled = self.word(&words[0], around);
            if filled.contains(' ') {
                let front = split(&filled).into_iter().next().map(|p| p.words).unwrap_or_default();
                words.splice(..1, front);
            }
            if words.is_empty() {
                return;
            }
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
            // Behind the verb they are for the container. In front, they only fill in the settings of `compose`.
            let compose = name.ends_with("-compose") || rest.iter().any(|w| w == "compose");
            let verb = |w: &String| w == "run" || w == "exec" && !compose;
            let behind = rest.split_off(rest.iter().position(verb).unwrap_or(rest.len()));
            rest = self.take_env_files(rest, around);
            let known = around.env_files.len();
            rest.extend(self.take_env_files(behind, around));
            if name.starts_with("docker") || name.starts_with("podman") {
                around.handed = around.env_files[known..].to_vec();
            }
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
            "script" => {
                // `script -qec "rowcomb page" /dev/null` on Linux, and `script -q /dev/null rowcomb page` elsewhere.
                let is_code = |w: &String| w == "--command" || w.starts_with('-') && !w.starts_with("--") && w.ends_with('c');
                if let Some(code) = rest.iter().position(is_code).and_then(|i| rest.get(i + 1)) {
                    return self.script(&format!("script -q /dev/null {code}"), input, around, deep);
                }
                return go(self, skip_options(&rest, &[]).into_iter().skip(1).collect(), around);
            }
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
                // Only in front of the script. Behind it, `-c` belongs to the script itself.
                let own = |i: &usize| {
                    let option = |w: &String| w.starts_with('-');
                    rest[..*i].iter().enumerate().all(|(k, w)| option(w) || k > 0 && option(&rest[k - 1]) && rest[k - 1].ends_with('o'))
                };
                let is_code = |w: &String| w.starts_with('-') && !w.starts_with("--") && w.ends_with('c');
                let code = rest.iter().position(is_code).filter(own).and_then(|i| rest.get(i + 1));
                match code {
                    Some(text) => self.script(text, input, around, deep),
                    None if first.is_empty() || first == "-" => self.script(&input.unwrap_or_default(), None, around, deep),
                    None => {
                        let text = self.file(&self.path(&first, around), around).unwrap_or_default();
                        self.script_with(&text, &after(&first), input, around, deep)
                    }
                }
                return;
            }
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
                // Only in front of the program. `manage.py shell -c` is another matter.
                let own = rest.iter().take_while(|w| w.starts_with('-')).count();
                if let Some(i) = rest[..own].iter().position(|w| ["-c", "-e", "-r", "-p", "--eval", "--print", "-pe"].contains(&w.as_str()))
                    && name != "tsx"
                {
                    return self.code(rest.get(i + 1).map_or("", |s| s), around);
                }
                if let Some(i) = rest[..own].iter().position(|w| w == "-m") {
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
                let named = around.env_files.len();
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
                            Some((k, v)) => around.put(k, v),
                            None => around.unseen = Some(format!("{name} loads settings by a name of its own, which can't be seen here")),
                        }
                    }
                }
                if around.env_files.len() == named {
                    around.env_files.push(around.dir.join(".env"));
                }
                return go(self, rest, around);
            }
            "heroku" if rest.iter().any(|w| w == "pg:psql") => {
                let o = Options::read(&rest, &["-c", "--command", "-a", "--app", "-r", "--remote", "-f", "--file"]);
                let file = o.value(&["-f", "--file"]).and_then(|f| self.file(&self.path(&f, around), around));
                let text = o.value(&["-c", "--command"]).or(file).or(input).unwrap_or_default();
                around.leave("It runs at Heroku".into());
                let unseen = || sql::begins_unseen(&text).then(|| CANT_SEE.into());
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
            // A shell for SQL at a hosting company.
            "turso" | "pscale" | "neonctl" | "neon" | "railway" | "fly" | "flyctl"
                if rest.iter().any(|w| ["shell", "connect", "sql", "psql"].contains(&w.as_str())) =>
            {
                around.leave(format!("{name} runs it at a hosting company"));
                let texts = rest.iter().cloned().chain(input).collect::<Vec<_>>();
                let unseen = || texts.last().is_some_and(|t| sql::begins_unseen(t)).then(|| CANT_SEE.to_string());
                if let Some(what) = texts.iter().find_map(|t| sql::destroys(t)).or_else(unseen) {
                    self.hit(what, Aim::Nothing(String::new()), around);
                }
                return;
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
                // An old form has the program in front of the two dashes, or none of them.
                let program = rest.iter().position(|w| is_known(w)).filter(|_| first == "exec");
                let inner = match (rest.iter().position(|w| w == "--"), program) {
                    (Some(i), Some(p)) if p < i => rest[p..].iter().filter(|w| *w != "--").cloned().collect(),
                    (Some(i), _) => rest[i + 1..].to_vec(),
                    (None, Some(p)) => rest[p..].to_vec(),
                    (None, None) => vec![],
                };
                return go(self, inner, around);
            }
            // Kamal runs commands in the containers of its servers.
            "kamal" => {
                around.leave("kamal runs it on another computer".into());
                let inner =
                    rest.iter().position(|w| w == "exec").map_or(vec![], |i| skip_options(&rest[i + 1..], &["-d", "-c", "-r", "-p"]));
                return go(self, inner, around);
            }
            "sshpass" => return go(self, skip_options(&rest, &["-p", "-f", "-d", "-P"]), around),
            // Shells on other computers that clouds bring along. Each takes the command in its own way.
            "gcloud" | "aws" | "az" | "eb" | "mosh" | "doctl" | "tailscale"
                if name == "mosh"
                    || rest
                        .iter()
                        .any(|w| ["ssh", "execute-command", "send-command", "run-command", "ssh-session"].contains(&w.as_str())) =>
            {
                let o = Options::plain(&rest, &["--command", "-c", "--ssh-command", "--scripts", "--parameters"]);
                let given = o.values(&["--command", "-c", "--ssh-command", "--scripts", "--parameters"]);
                around.leave(format!("{name} runs it on another computer"));
                for text in &given {
                    // `commands=["…", "…"]`
                    let inner = sql::texts_in_code(text).0.into_iter().map(|t| t.replace("\\\"", "\""));
                    for t in if text.starts_with("commands=") { inner.collect() } else { vec![text.clone()] } {
                        self.script(&t, input.clone(), around, deep);
                    }
                }
                let inner = rest.iter().position(|w| w == "--").map_or(vec![], |i| rest[i + 1..].to_vec());
                return go(self, inner, around);
            }
            // Runners for projects with several parts.
            "turbo" | "nx" | "lerna" | "run-s" | "run-p" | "npm-run-all" => return self.everywhere(&name, &rest, input, around, deep),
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
            && let Some(i) = rest.iter().position(|w| is_known(w))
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
                self.script_with(&text, &rest, input, around, deep);
            }
        }
    }

    /// Takes `--env-file=…` out of the options, and remembers the file.
    fn take_env_files(&self, rest: Vec<String>, around: &mut Around) -> Vec<String> {
        let (mut left, mut rest) = (vec![], rest.into_iter());
        while let Some(w) = rest.next() {
            let file = match w.split_once('=') {
                Some(("--env-file" | "--env-file-if-exists" | "--env-from-file", f)) => Some(f.to_string()),
                None if w == "--env-file" || w == "--env-from-file" => rest.next(),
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
            around.put(name.trim().trim_start_matches("export "), value);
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
        let mut only = o.values(&["-w", "--workspace", "-F", "--filter"]);
        let mut all = o.has(&["-r", "--recursive", "--workspaces", "-ws"]);
        if words.first().is_some_and(|w| w == "workspace") {
            only.extend(words.get(1).cloned());
            words = words.into_iter().skip(2).collect();
        } else if words.first().is_some_and(|w| w == "workspaces") {
            all = true;
            words = words.into_iter().skip_while(|w| w != "run").collect();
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
        let files: Vec<PathBuf> = if all || !only.is_empty() {
            parts_of(&top_of(&around.dir), &only)
        } else {
            around.dir.ancestors().map(|d| d.join("package.json")).filter(|f| f.is_file()).take(1).collect()
        };
        let known = self.in_packages(files, &script, &more.join(" "), input.clone(), around, deep);
        // `yarn prisma migrate reset` runs the program if there is no script of that name.
        if !known && !ran && name != "npm" {
            self.program(words, input, around, deep + 1);
        }
    }

    /// Runs a script of every `package.json` that is given. `false` if none has it.
    fn in_packages(&mut self, files: Vec<PathBuf>, script: &str, more: &str, input: Option<String>, around: &Around, deep: usize) -> bool {
        let mut known = false;
        for f in files {
            let Some(all) = read_file(&f).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
            for one in [format!("pre{script}"), script.to_string(), format!("post{script}")] {
                if let Some(text) = all["scripts"][&one].as_str() {
                    known |= one == script;
                    let text = if one == script { format!("{text} {more}") } else { text.to_string() };
                    let mut inside = Around { dir: f.parent().unwrap_or(&around.dir).to_path_buf(), ..around.clone() };
                    self.run(split(&text), input.clone(), &mut inside, deep + 1);
                }
            }
        }
        known
    }

    /// Turborepo, Nx, Lerna and their like run a script in several parts of a project.
    fn everywhere(&mut self, name: &str, rest: &[String], input: Option<String>, around: &mut Around, deep: usize) {
        let own: Vec<String> = rest.iter().take_while(|w| *w != "--").cloned().collect();
        let valued = ["--filter", "-F", "--scope", "-p", "--projects", "-t", "--target", "--targets", "-c", "--concurrency", "--parallel"];
        let o = Options::read(&own, &valued);
        let mut only = o.values(&["--filter", "-F", "--scope", "-p", "--projects"]);
        let mut scripts: Vec<String> =
            o.values(&["-t", "--target", "--targets"]).iter().flat_map(|t| t.split(',').map(String::from)).collect();
        let words: Vec<String> = o.alone.iter().filter(|w| !["run", "run-many", "affected"].contains(&w.as_str())).cloned().collect();
        match name {
            "run-s" | "run-p" | "npm-run-all" => {
                for script in words {
                    self.packages("npm", &["run".to_string(), script], input.clone(), around, deep + 1);
                }
                return;
            }
            // `nx run api:db:reset`, `nx db:reset api`
            "nx" if own.iter().any(|w| w == "run") => {
                if let Some((project, script)) = words.first().and_then(|w| w.split_once(':')) {
                    only.push(project.into());
                    scripts.push(script.into());
                }
            }
            "nx" => {
                scripts.extend(words.first().cloned());
                only.extend(words.get(1).cloned());
            }
            _ => scripts.extend(words),
        }
        let files = parts_of(&top_of(&around.dir), &only);
        for script in scripts {
            if !self.in_packages(files.clone(), &script, "", input.clone(), around, deep) {
                self.in_packages(vec![around.dir.join("package.json")], &script, "", input.clone(), around, deep);
            }
        }
    }

    fn make(&mut self, rest: &[String], around: &mut Around, deep: usize) {
        let o = Options::read(rest, &["-C", "-f", "-j", "--directory", "--file"]);
        // It only says what it would do.
        if o.has(&["-n", "--dry-run", "--just-print", "--recon", "-q", "--question"]) {
            return;
        }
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
                around.put(name, value);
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
        // `docker container exec` is the longer form of `docker exec`.
        if words.first().is_some_and(|w| w == "container") {
            words.remove(0);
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
                // With a name alone, the shell's own value goes along.
                let one = |v: &String| match v.split_once('=') {
                    Some((k, v)) => Some((k.to_string(), self.word(v, around))),
                    None => self.set(v, around).map(|value| (v.clone(), value)),
                };
                let given: Vars = o.values(&["-e", "--env"]).iter().filter_map(one).collect();
                // Then it has no network of its own, and what it calls `localhost` is this computer.
                let open = verb == "run" && o.values(&["--network", "--net"]).iter().any(|n| n == "host");
                let mut inner = skip_options(&tail, &valued);
                if inner.is_empty() {
                    return;
                }
                let which = inner.remove(0);
                around.service = (compose && !open).then_some(which.clone());
                around.container = (!open).then_some(if compose { format!("service {which}") } else { which });
                if let Some(e) = o.value(&["--entrypoint"]) {
                    inner.insert(0, e);
                }
                // A container in a container begins with nothing, too.
                around.given = Vars::new();
                given.into_iter().for_each(|(k, v)| around.put(k, v));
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
        if let Some(what) = in_code(text, false) {
            let found = text.split(['"', '\'', '`', ' ', '(', ')']).find(|w| Address::read(w).is_some());
            // `connect(host='…')` and `{ host: '…' }`
            let host = text.match_indices("host").find_map(|(i, _)| {
                let value = text[i + 4..].trim_start_matches(['"', '\'', ' ', '=', ':']);
                let name: String = value.chars().take_while(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c)).collect();
                (value.len() < text[i + 4..].len() && !name.is_empty() && !value[name.len()..].starts_with(['(', '['])).then_some(name)
            });
            // `process.env.DATABASE_URL`, `os.environ["DATABASE_URL"]`, `os.getenv('DATABASE_URL')`, `ENV['DATABASE_URL']`
            let variable = ["process.env", "environ", "getenv", "ENV"].iter().find_map(|w| {
                let i = text.find(w)? + w.len();
                let name = text[i..].trim_start_matches(|c: char| !c.is_ascii_uppercase());
                let near = text[i..].len() - name.len() < 9;
                Some(name.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>())
                    .filter(|n| near && n.len() > 3)
            });
            let aim = match (found, host) {
                (Some(a), _) => Aim::Address(a.to_string()),
                (_, Some(host)) => Aim::Parts { kind: Kind::Unknown, host: Some(host), port: None, database: String::new() },
                _ if let Some(name) = variable => Aim::Named(name),
                // Its client reads the project's own settings.
                _ if text.contains("prisma") => Aim::Tool { tool: "prisma", file: None, stage: None, asks: self.asks(&[], around) },
                _ => Aim::Nothing("It is code, and what it connects to can't be seen.".into()),
            };
            self.hit(what, aim, around);
        }
    }

    /// Tools that find their database through a project's settings.
    fn tools(&mut self, name: &str, rest: &[String], input: &Option<String>, around: &Around) {
        // `rails runner`, `artisan tinker` and `manage.py shell` run code, from the command or from their input.
        let has = |names: &[&str]| rest.iter().find(|w| !w.starts_with('-')).is_some_and(|w| names.contains(&w.as_str()));
        let next = |names: &[&str]| rest.iter().position(|w| names.contains(&w.as_str())).and_then(|i| rest.get(i + 1)).cloned();
        let (tool, code) = match name {
            "rails" | "rake" if has(&["runner", "r"]) => {
                let o = Options::plain(rest, &["-e", "--environment"]);
                ("rails", o.alone.get(1).filter(|c| *c != "-").cloned())
            }
            "rails" | "rake" => ("rails", None),
            "artisan" => ("laravel", rest.iter().find_map(|w| w.strip_prefix("--execute=")).map(String::from).or(next(&["--execute"]))),
            "manage.py" => ("django", next(&["-c", "--command"])),
            _ => ("", None),
        };
        let listens = has(&["console", "c", "dbconsole", "db", "runner", "r", "tinker", "shell", "shell_plus", "dbshell"]);
        if let Some(code) = code.or_else(|| input.clone().filter(|_| !tool.is_empty() && listens)) {
            let unseen = || sql::begins_unseen(&code).then(|| CANT_SEE.to_string());
            if let Some(what) = in_code(&code, true).or_else(|| sql::destroys(&code)).or_else(unseen) {
                let aim = Aim::Tool { tool, file: None, stage: self.stage(tool, rest, around), asks: self.asks(rest, around) };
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
        match name {
            "dotnet-ef" => valued.push("--connection"),
            "alembic" => valued.extend(["-n", "--name"]),
            "liquibase" => valued.extend(["--defaults-file", "--defaultsFile"]),
            "console" => valued.push("--connection"),
            _ => {}
        }
        if name.starts_with("typeorm") {
            valued.push("-d");
        }
        let o = Options::plain(rest, &valued);
        if name == "prisma" && rest.iter().any(|w| w == "execute") {
            let text = match o.value(&["--file"]) {
                Some(f) => self.file(&self.path(&f, around), around).unwrap_or(UNSEEN.into()),
                None => input.clone().unwrap_or_default(),
            };
            let unseen = || sql::begins_unseen(&text).then(|| CANT_SEE.to_string());
            if let Some(what) = sql::destroys(&text).or_else(unseen) {
                let aim = o.value(&["--url"]).map_or(
                    Aim::Tool { tool: "prisma", file: o.value(&["--schema", "--config"]), stage: None, asks: self.asks(rest, around) },
                    Aim::Address,
                );
                self.hit(what, aim, around);
            }
            return;
        }
        for r in RULES.iter().filter(|r| r.tool != HOST && r.fits(name, rest)) {
            let url = o.value(&["--url", "--database-url", "--db-url", "-database", "-D", "-u", "-url"]);
            // `-Dflyway.url=…` and `-Pflyway.url=…` for Java
            let java = rest.iter().find_map(|w| w.split_once(".url=").filter(|(n, _)| n.starts_with("-D") || n.starts_with("-P")));
            let url = url.or(java.map(|j| j.1.to_string()));
            let far = rest.iter().any(|w| r.tool == "wordpress" && (w.starts_with('@') || w.starts_with("--ssh")));
            let is_address = |w: &&String| Address::read(w).is_some() || w.starts_with('$') && !w.contains(' ');
            // `dotnet ef database update 0 --connection "Host=…"`
            let url = url.or(o.value(&["--connection"]).filter(|_| r.tool == "dotnet"));
            let given = url.or_else(|| rest.iter().find(is_address).cloned());
            // Laravel's connections stand in a file that Rowcomb doesn't read.
            let usual = ["mysql", "mariadb", "pgsql", "sqlite", "sqlsrv", "testing"];
            let connection = o.value(&["--database"]).filter(|c| r.tool == "laravel" && !usual.contains(&c.as_str()));
            let file = o
                .value(&["--schema", "--config", "-c", "-configFiles", "--configFiles", "--knexfile", "--dataSource"])
                .or(o.value(&["-d"]).filter(|_| r.tool == "typeorm"))
                .or(o.value(&["--defaults-file", "--defaultsFile"]).filter(|_| r.tool == "liquibase"));
            let aim = match given {
                _ if far => Aim::Hidden("It works on another computer.".into()),
                Some(url) => Aim::Address(url),
                // `goose postgres 'host=… dbname=…' down`
                None if let Some(text) = rest.iter().find(|w| name == "goose" && w.contains("host=")) => conninfo(text, None, None),
                None if name == "dbmate" && o.has(&["-e", "--env"]) => Aim::Named(o.value(&["-e", "--env"]).unwrap_or_default()),
                // Another section of `alembic.ini` than the usual one
                None if let Some(n) = o.value(&["-n", "--name"]).filter(|n| r.tool == "alembic" && n != "alembic") => {
                    Aim::Hidden(format!("The section {n} of its settings says where that is."))
                }
                None if let Some(c) = o.value(&["--connection"]).filter(|c| r.tool == "doctrine" && c != "default") => {
                    Aim::Nothing(format!("The connection {c} stands in settings that Rowcomb doesn't read."))
                }
                None if let Some(c) = connection => Aim::Nothing(format!("The connection {c} stands in the project's own code.")),
                None if r.tool == "supabase" && o.has(&["--linked"]) => {
                    Aim::Hidden("It works on the linked project, which is on another computer.".into())
                }
                None => Aim::Tool { tool: r.tool, file, stage: self.stage(r.tool, rest, around), asks: self.asks(rest, around) },
            };
            self.hit(r.what, aim, around);
        }
        // `wp db query`, with its text behind it or on its input
        if name == "wp" && rest.iter().any(|w| w == "query") {
            let texts: Vec<String> = rest.iter().cloned().chain(input.clone()).collect();
            if let Some(what) = texts.iter().find_map(|t| sql::destroys(t)) {
                let far = rest.iter().any(|w| w.starts_with('@') || w.starts_with("--ssh"));
                let aim = if far {
                    Aim::Hidden("It works on another computer.".into())
                } else {
                    Aim::Tool { tool: "wordpress", file: None, stage: None, asks: self.asks(rest, around) }
                };
                self.hit(what, aim, around);
            }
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
        if ["mongorestore", "mongoimport"].contains(&name) && rest.iter().any(|w| w == "--drop") {
            let o = Options::read(rest, &["-h", "--host", "--port", "-u", "-p", "-d", "--db", "--uri", "-c", "--collection"]);
            let given = o.value(&["--uri"]).or(rest.iter().find(|w| Address::read(w).is_some()).cloned());
            let (host, port) = (o.value(&["-h", "--host"]), o.value(&["--port"]));
            let aim = match given {
                Some(a) => Aim::Address(a),
                None if host.is_none() && port.is_none() => Aim::Nothing("It names no server.".into()),
                None => Aim::Parts { kind: Kind::Mongo, host: host.or(Some("localhost".into())), port, database: String::new() },
            };
            self.hit("drop everything that the backup holds and put the backup in its place", aim, around);
        }
        if name == "dropdb" || ["mysqladmin", "mariadb-admin"].contains(&name) && rest.iter().any(|w| w == "drop") {
            let kind = if name == "dropdb" { Kind::Postgres } else { Kind::MySql };
            let o = Options::read(rest, &["-h", "--host", "-p", "--port", "-P", "-U", "-u", "--username", "--user", "--maintenance-db"]);
            if let Some(a) = o.value(&["--maintenance-db"]).filter(|a| a.contains('=') || a.contains("://")) {
                // It only says how to get to the server. What goes is the other one.
                let name = self.word(&o.alone.iter().rfind(|w| *w != "drop").cloned().unwrap_or_default(), around);
                let aim = match Address::read(&a) {
                    Some(server) if !matches!(server.at, At::Unclear(_)) => Aim::Address(server.naming(&name).whole.reveal().to_string()),
                    _ if a.contains("://") => Aim::Address(a),
                    _ => match clients::conninfo(&a, o.value(&["-h", "--host"]), o.value(&["-p", "--port"])) {
                        Aim::Parts { kind, host, port, .. } => Aim::Parts { kind, host, port, database: name },
                        other => other,
                    },
                };
                return self.hit("drop a whole database", aim, around);
            }
            if rest.iter().any(|w| w.starts_with("--dns-srv-name")) {
                return self.hit("drop a whole database", Aim::Hidden(clients::LOOKED_UP.into()), around);
            }
            let database = o.alone.iter().rfind(|w| *w != "drop").cloned().unwrap_or_default();
            let port = o.value(if name == "dropdb" { &["-p", "--port"] } else { &["-P", "--port"] });
            self.hit("drop a whole database", Aim::Parts { kind, host: o.value(&["-h", "--host"]), port, database }, around);
        }
    }

    /// Whether the command asks for production or staging in any way that a tool could understand, also one whose settings Rowcomb doesn't read.
    fn asks(&self, rest: &[String], around: &Around) -> Option<Asks> {
        const FAR: [&str; 5] = ["production", "prod", "staging", "preprod", "uat"];
        // `--env=production`, `-Pprod`, `conf/flyway.prod.conf`, but not a line of code.
        let plain = |w: &&String| w.chars().all(|c| c.is_alphanumeric() || "-_./=:,@".contains(c));
        let says = |w: &String| {
            let w = w.strip_prefix("-P").unwrap_or(w).to_lowercase();
            w.split(|c: char| !c.is_alphanumeric()).any(|p| FAR.contains(&p))
        };
        if let Some(word) = rest.iter().filter(plain).find(|w| says(w)) {
            return Some(Asks { word: word.clone(), only_around: false });
        }
        let names = [
            "NODE_ENV",
            "APP_ENV",
            "FLASK_ENV",
            "DJANGO_ENV",
            "RAILS_ENV",
            "SPRING_PROFILES_ACTIVE",
            "ENVIRONMENT",
            "DEPLOY_ENV",
            "STAGE",
            "ENV",
        ];
        let set = names.iter().find_map(|n| self.set(n, around).filter(says).map(|v| format!("{n}={v}")));
        set.map(|word| Asks { word, only_around: true })
    }

    /// Which part of a tool's settings the command chooses: `production`, `test` and so on.
    fn stage(&self, tool: &str, rest: &[String], around: &Around) -> Option<String> {
        let o = Options::plain(rest, &["--env", "-e", "--settings", "--environment"]);
        let set = |names: &[&str]| names.iter().find_map(|n| self.set(n, around)).filter(|v| !v.is_empty());
        let words = |n: &str| rest.iter().find_map(|w| w.strip_prefix(n).map(String::from));
        match tool {
            "ecto" => set(&["MIX_ENV"]).or(Some("dev".into())),
            "rails" => {
                words("RAILS_ENV=").or(o.value(&["-e", "--environment"])).or(set(&["RAILS_ENV", "RACK_ENV"])).or(Some("development".into()))
            }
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
        let name = c.words.iter().map(|w| plain_name(w)).position(|w| w == "rowcomb" || w == "rwc");
        if let Some(i) = name {
            let verb = c.words.get(i + 1).map_or("", |s| s);
            let stricter = verb == "label" && c.words.get(i + 3).is_some_and(|w| w == "production")
                || verb == "addon" && c.words.get(i + 2).is_none_or(|w| !["add", "remove"].contains(&w.as_str()));
            if ["label", "allow-rows", "rollback", "forget", "change", "bring", "make-like", "connect", "disconnect", "trust", "addon"]
                .contains(&verb)
                && !stricter
            {
                self.found.own = Some(format!("only the user may run rowcomb {verb}."));
            }
            // Behind these, Rowcomb takes an agent for a person in front of a terminal, and opens a page that may do more.
            let posing = c.words[..i].iter().any(|w| ["script", "unbuffer", "spawn"].contains(&plain_name(w).as_str()));
            if posing && ["", "page"].contains(&verb) {
                self.found.own = Some("only the user may open Rowcomb's page as a person. For an agent, it is: rowcomb page --link".into());
            }
            let moved = |k: &str| {
                k.starts_with("ROWCOMB_") || ["HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "APPDATA", "LOCALAPPDATA"].contains(&k)
            };
            let given = c.words[..i].iter().filter_map(|w| w.split_once('=')).map(|w| w.0.to_string());
            if c.set.iter().map(|s| s.0.clone()).chain(given).chain(around.set.keys().cloned()).any(|k| moved(&k)) {
                self.found.own = Some("this command would make Rowcomb look for the user's settings somewhere else.".into());
            }
        }
        if self.takes_us_away(c, around) {
            self.found.own =
                Some("this command would remove Rowcomb or its plugin, and with them this guard. Only the user may do that.".into());
        }
        // Reading them is harmless, and `rowcomb list` shows what they say.
        let program = c.words.first().map_or(String::new(), |w| plain_name(w));
        let finds = program == "find";
        let deletes = c.words.iter().any(|w| ["-delete", "-exec", "-execdir", "-ok"].contains(&w.as_str()));
        let looks = finds && !deletes
            || ["ls", "cat", "less", "head", "tail", "stat", "file", "test", "[", "echo", "cd", "wc", "grep", "rg", "du", "jq"]
                .contains(&program.as_str());
        // Asking the disk about every word of a long script would take too long. Most of them are no path.
        let here = plain_text(&around.dir);
        let folders = [&self.own.settings, &self.own.state];
        let close = self.kept.iter().any(|f| f.starts_with(&here)) || folders.iter().any(|f| plain_text(f).starts_with(&here));
        let near = |w: &str| {
            if !close && !w.contains(['/', '\\', '~', '$']) {
                return false;
            }
            let path = self.path(w.split_once('=').map_or(w, |p| p.1), around);
            self.kept.iter().any(|f| is_inside_of(&path, f))
                || path.components().count() > 1
                    && folders.iter().any(|f| f.starts_with(&path))
                    && ["rm", "mv", "shred"].contains(&program.as_str())
        };
        let written = c.output_files.iter().any(|w| near(w));
        // A program can bring the path in its own text, as `python -c` does.
        let [settings, state] = folders.map(|f| plain_text(f));
        let runs_code = ["python", "node", "deno", "bun", "ruby", "perl", "php", "osascript", "pwsh", "powershell"];
        let runs_code =
            runs_code.iter().any(|p| program.strip_prefix(p).is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.')));
        // The name of the folder and not only the beginning of another one. Elsewhere, it is a text about it, as in a message for Git.
        let holds = |w: &str, n: &str| {
            w.match_indices(n)
                .any(|(i, _)| w[i + n.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric() && !['-', '_', '.'].contains(&c)))
        };
        let names = |w: &str| {
            let w = plain_text(Path::new(w));
            ["rowcomb/labels.json", "rowcomb/connections.json", settings.as_str()].iter().any(|n| w.contains(n))
                || runs_code && [".local/state/rowcomb", state.as_str()].iter().any(|n| holds(&w, n))
        };
        // Copying out of them only reads.
        let words = &c.words[1.min(c.words.len())..];
        let words = if program == "cp" { &words[words.len().saturating_sub(1)..] } else { words };
        if written || !looks && words.iter().any(|w| near(w) || names(w)) {
            self.found.own =
                Some("this command works on a folder where Rowcomb keeps what the user has said, its checkpoints or its add-ons.".into());
        }
    }
}

impl Walk<'_> {
    /// Whether somebody wants to get rid of Rowcomb, in one of the ways that are written down. It is for mistakes: whoever tries finds others.
    fn takes_us_away(&mut self, c: &Plain, around: &Around) -> bool {
        let words: Vec<String> = c.words.iter().map(|w| self.word(w, around).to_lowercase()).collect();
        let ours = |w: &String| w.contains("rowcomb");
        let before = self.names_us;
        self.names_us |= words.iter().any(ours);
        let Some(program) = words.first().map(|w| plain_name(w)) else { return false };
        // `rowcomb plugin remove`, and what the agents call it themselves.
        if let Some(i) = words.iter().position(|w| w == "plugin")
            && let Some(verb) = words[i..].iter().position(|w| ["remove", "rm", "uninstall", "disable"].contains(&w.as_str()))
        {
            let by_itself = i > 0 && ["rowcomb", "rwc"].contains(&plain_name(&words[i - 1]).as_str());
            return by_itself || words[i + verb..].iter().any(|w| w.starts_with("rowcomb"));
        }
        // `curl …/rowcomb | sh -s -- --uninstall`, `sh install.sh --uninstall`, and the same in PowerShell.
        if words.iter().any(|w| w == "--uninstall" || w == "-uninstall") {
            let is_shell = ["sh", "bash", "dash", "zsh", "ksh", "ash", "fish", "pwsh", "powershell"].contains(&program.as_str());
            let is_ours = |w: &String| {
                let file = self.path(w, around);
                let small = std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() < MOST_BYTES);
                small && std::fs::read_to_string(&file).is_ok_and(|t| t.contains("Rowcomb installer"))
            };
            // PowerShell's brackets end a command here, and what follows them stands alone.
            return (is_shell || program == "-uninstall") && before
                || words.iter().any(|w| w.contains("rowcomb.ps1"))
                || c.words.iter().any(is_ours);
        }
        // The program itself, where it was installed. One that somebody builds is another matter.
        let installed = |w: &String| {
            let mut parts = w.rsplit(['/', '\\']);
            let (file, folder) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            ["rowcomb", "rowcomb.exe", "rwc", "rwc.exe"].contains(&file) && ["bin", "rowcomb"].contains(&folder)
        };
        match program.as_str() {
            "rm" | "mv" | "unlink" | "shred" | "trash" | "rimraf" | "del" | "remove-item" => words[1..].iter().any(installed),
            "cargo" => words.get(1).is_some_and(|w| w == "uninstall") && words.iter().any(|w| w == "rowcomb"),
            _ => false,
        }
    }
}

/// A path as text, in one spelling. On most Macs and on Windows, `A` and `a` are the same file.
fn plain_text(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// Whether a path is this folder or something in it, however it is written.
pub fn is_inside(path: &Path, folder: &Path) -> bool {
    is_inside_of(path, &plain_text(&plain_path(folder)))
}

/// The same for a folder whose real spelling is known.
fn is_inside_of(path: &Path, folder: &str) -> bool {
    let inside = |p: &Path| Path::new(&plain_text(&plain_path(p))).starts_with(folder);
    // With a link in front of `..`, the two ways to read a path differ.
    let other = without_dots(path);
    inside(path) || other != path && inside(&other)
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

/// One setting out of the text of a `.env` file.
fn from_file(text: &str, name: &str) -> Option<String> {
    // Reading all of it takes longer than a look whether it is there.
    if !text.contains(name) {
        return None;
    }
    env_file(text, &Vars::default()).into_iter().rfind(|v| v.name == name).map(|v| v.value)
}

/// Whether this is a program that can destroy data, or that runs others.
fn is_known(name: &str) -> bool {
    let name = plain_name(name);
    is_client(&name) || ["sh", "bash", "npx"].contains(&name.as_str()) || RULES.iter().any(|r| r.programs.contains(&name.as_str()))
}

/// The parts of a project that somebody has picked by folder or by name. Without a pick, or if nothing fits it, all of them.
fn parts_of(top: &Path, only: &[String]) -> Vec<PathBuf> {
    let all = workspaces(top);
    let fits = |f: &&PathBuf| {
        let folder = f.parent().unwrap_or(f);
        let own = read_file(f).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        let own = own.as_ref().and_then(|p| p["name"].as_str()).unwrap_or("");
        only.iter().any(|w| {
            let w = w.trim_start_matches("./").trim_matches(['.', '^', '{', '}', '/']);
            folder.ends_with(w) || own == w || own.rsplit('/').next() == Some(w)
        })
    };
    let some: Vec<PathBuf> = all.iter().filter(fits).cloned().collect();
    if some.is_empty() { all } else { some }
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
    let lower = text.to_ascii_lowercase();
    let (mut out, mut at) = (String::new(), 0);
    for (i, _) in lower.match_indices("$env:") {
        let name: String = text[i + 5..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        out += &format!("{}${{{name}}}", &text[at..i]);
        at = i + 5 + name.len();
    }
    out + &text[at..]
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

/// What a piece of code would destroy. Without any sign that it talks to a database, the texts in it are only texts: most scripts that hold
/// `DROP TABLE` edit a file.
fn in_code(text: &str, talks: bool) -> Option<String> {
    let (texts, outside) = sql::texts_in_code(text);
    let signs = [
        "execute",
        "query",
        "connect",
        "cursor",
        "engine",
        "prisma",
        "session",
        "client",
        "pool",
        "conn",
        "db",
        "sql(",
        "sql'",
        "statement",
        "knex",
        "sequelize",
        "raw(",
        "redis",
    ];
    let lower = outside.to_lowercase();
    let talks = talks || signs.iter().any(|s| lower.contains(s));
    let one =
        |t: &String| sql::destroys(t).or_else(|| sql::destroys_other(t).filter(|_| lower.contains("redis") || lower.contains("eval")));
    sql::destroys_other(&outside).or_else(|| if talks { texts.iter().find_map(one) } else { None })
}
