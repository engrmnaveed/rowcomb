//! Finds the commands that destroy data in what an agent wants to run, and what each says about its target.
use crate::{
    Landing, Own,
    rules::{HOST, RULES},
    shell::{Plain, split},
    sql,
};
use rowcomb_reach::{
    Reach,
    address::{Address, At, Kind},
    listening::Listening,
    project::{Tool, databases_in, is_sqlite, is_worth_a_look, top_of},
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
    /// Nothing at all.
    Nothing(String),
}

/// The surroundings of a command, as far as the commands before it have changed them.
#[derive(Clone, Debug, Default)]
struct Around {
    dir: PathBuf,
    set: Vars,
    /// `.env` files that a helper such as `dotenv -e` loads.
    env_files: Vec<PathBuf>,
    /// Somebody who brings settings that can't be seen here, such as a store for secrets or another computer.
    elsewhere: Option<String>,
    /// The container that the command runs in.
    container: Option<String>,
}

/// The value of a variable, for a folder and a part of the settings such as `production`.
type Lookup<'a> = dyn Fn(&str, &str, Option<&str>) -> Option<String> + 'a;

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
    w.run(split(command), &mut around, 0);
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

/// Options with their values, and the words that stand alone. `valued` are the options that take the next word.
struct Options {
    flags: Vec<(String, Option<String>)>,
    alone: Vec<String>,
}
impl Options {
    fn read(words: &[String], valued: &[&str]) -> Options {
        let (mut flags, mut alone, mut i) = (vec![], vec![], 0);
        while i < words.len() {
            let w = &words[i];
            i += 1;
            if w == "--" {
                alone.extend(words[i..].iter().cloned());
                break;
            }
            if let Some((name, value)) = w.split_once('=').filter(|_| w.starts_with("--")) {
                flags.push((name.to_string(), Some(value.to_string())));
            } else if valued.contains(&w.as_str()) {
                flags.push((w.clone(), words.get(i).cloned()));
                i += 1;
            } else if w.starts_with('-') && w.len() > 2 && !w.starts_with("--") {
                // `-hlocalhost`, or several short ones together such as `-Atc`, of which the last may take a value.
                let short: String = w.chars().take(2).collect();
                let last = format!("-{}", w.chars().last().unwrap());
                if valued.contains(&short.as_str()) {
                    flags.push((short, Some(w.chars().skip(2).collect())));
                } else if valued.contains(&last.as_str()) {
                    flags.push((last, words.get(i).cloned()));
                    i += 1;
                } else {
                    w.chars().skip(1).for_each(|c| flags.push((format!("-{c}"), None)));
                }
            } else if w.starts_with('-') && w.len() > 1 {
                flags.push((w.clone(), None));
            } else {
                alone.push(w.clone());
            }
        }
        Options { flags, alone }
    }
    fn value(&self, names: &[&str]) -> Option<String> {
        self.flags.iter().rev().find(|(n, _)| names.contains(&n.as_str())).and_then(|(_, v)| v.clone())
    }
    fn values(&self, names: &[&str]) -> Vec<String> {
        self.flags.iter().filter(|(n, _)| names.contains(&n.as_str())).filter_map(|(_, v)| v.clone()).collect()
    }
    fn has(&self, names: &[&str]) -> bool {
        self.flags.iter().any(|(n, _)| names.contains(&n.as_str()))
    }
}

/// Drops options at the front, together with the values of those that take one.
fn skip_options(words: &[String], valued: &[&str]) -> Vec<String> {
    let mut i = 0;
    while let Some(w) = words.get(i).filter(|w| w.starts_with('-') && w.len() > 1) {
        i += 1;
        if w == "--" {
            break;
        }
        if valued.contains(&w.as_str()) {
            i += 1;
        }
    }
    words[i.min(words.len())..].to_vec()
}

impl Walk<'_> {
    fn run(&mut self, commands: Vec<Plain>, around: &mut Around, deep: usize) {
        if deep > MOST_DEEP {
            return;
        }
        // What stands in brackets changes nothing outside of them.
        let mut kept: Vec<(usize, Around)> = vec![];
        let mut level = commands.first().map_or(0, |c| c.deep);
        // The text that the command before sends on, if it can be known.
        let mut sent: Option<String> = None;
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
                (_, Some(f)) => Some(read_file(&self.path(f, around)).unwrap_or_else(|| "$(…)".into())),
                _ if c.piped => sent.take().or(Some("$(…)".into())),
                _ => None,
            };
            sent = self.one(&c, input, around, deep);
        }
    }

    fn set(&self, name: &str, around: &Around) -> Option<String> {
        around.set.get(name).or_else(|| self.outside.get(name)).cloned()
    }

    /// A word with the variables filled in that the shell itself knows. `.env` files are not among them.
    fn word(&self, word: &str, around: &Around) -> String {
        let home = self.outside.get("HOME").or(self.outside.get("USERPROFILE")).cloned();
        let word = match (word.strip_prefix('~'), &home) {
            (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => format!("{h}{rest}"),
            _ => word.to_string(),
        };
        fill(&word, &|n| self.set(n, around).or_else(|| home.clone().filter(|_| n == "HOME")))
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
        if c.words.is_empty() {
            around.set.extend(set);
            return None;
        }
        // What stands in front of a command only holds for this one.
        let mut here = around.clone();
        here.set.extend(set);
        let words = c.words.clone();
        match words[0].as_str() {
            "cd" | "pushd" => {
                if let Some(d) = words.iter().skip(1).find(|w| !w.starts_with('-')) {
                    around.dir = self.path(d, around);
                }
                return None;
            }
            "export" | "declare" | "typeset" | "readonly" | "local" => {
                for (k, v) in words.iter().filter_map(|w| w.split_once('=')) {
                    let v = self.word(v, around);
                    around.set.insert(k.to_string(), v);
                }
                return None;
            }
            "unset" => {
                words.iter().skip(1).for_each(|w| drop(around.set.insert(w.clone(), String::new())));
                return None;
            }
            "source" | "." => {
                if let Some(f) = words.get(1) {
                    let path = self.path(f, around);
                    if plain_name(f).contains(".env") {
                        let vars = read_file(&path).map(|t| env_file(&t, &around.set)).unwrap_or_default();
                        around.set.extend(vars.into_iter().map(|v| (v.name, v.value)));
                    } else if let Some(text) = read_file(&path) {
                        self.run(split(&text), around, deep + 1);
                    }
                }
                return None;
            }
            "echo" | "printf" => {
                return Some(words[1..].iter().filter(|w| !w.starts_with('-')).cloned().collect::<Vec<_>>().join(" ").replace("\\n", "\n"));
            }
            "cat" => {
                let all: Vec<_> = words[1..]
                    .iter()
                    .filter(|w| !w.starts_with('-'))
                    .map(|f| read_file(&self.path(f, around)).unwrap_or("$(…)".into()))
                    .collect();
                return if all.is_empty() { input } else { Some(all.join("\n")) };
            }
            // These pass on what they get.
            "tee" | "sed" | "envsubst" | "head" | "tail" | "grep" => return input,
            _ => {}
        }
        self.program(words, input, &mut here, deep);
        None
    }

    fn script(&mut self, text: &str, around: &Around, deep: usize) {
        self.run(split(text), &mut around.clone(), deep + 1);
    }

    /// Takes away what only surrounds a command, and looks at the program inside.
    fn program(&mut self, mut words: Vec<String>, input: Option<String>, around: &mut Around, deep: usize) {
        if deep > MOST_DEEP || words.is_empty() {
            return;
        }
        let name = plain_name(&self.word(&words[0], around));
        let rest = words.split_off(1);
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
            "sudo" | "doas" => return go(self, skip_options(&rest, &["-u", "-g", "-h", "-p", "-C", "-T"]), around),
            "command" | "exec" | "nohup" | "builtin" | "caffeinate" | "setsid" | "winpty" | "noglob" => {
                return go(self, skip_options(&rest, &["-a"]), around);
            }
            "nice" | "ionice" | "stdbuf" => return go(self, skip_options(&rest, &["-n", "-c", "-o", "-e", "-i"]), around),
            "timeout" | "gtimeout" => return go(self, skip_options(&rest, &["-s", "-k"]).into_iter().skip(1).collect(), around),
            "xargs" => return go(self, skip_options(&rest, &["-n", "-I", "-P", "-L", "-d", "-a", "-E", "-s"]), around),
            "script" => return go(self, skip_options(&rest, &["-c"]).into_iter().skip(1).collect(), around),
            "env" => {
                let mut rest = skip_options(&rest, &["-u", "-C", "--unset", "--chdir"]);
                while let Some((k, v)) = rest.first().and_then(|w| w.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())) {
                    let v = self.word(&v, around);
                    around.set.insert(k, v);
                    rest.remove(0);
                }
                return go(self, rest, around);
            }
            "bash" | "sh" | "zsh" | "dash" | "ksh" | "fish" => {
                let code =
                    rest.iter().position(|w| w.starts_with('-') && !w.starts_with("--") && w.ends_with('c')).and_then(|i| rest.get(i + 1));
                match code {
                    Some(text) => self.script(text, around, deep),
                    None if first.is_empty() => self.script(&input.unwrap_or_default(), around, deep),
                    None => {
                        let text = read_file(&self.path(&first, around)).unwrap_or_default();
                        self.script(&text, around, deep)
                    }
                }
                return;
            }
            "eval" => return self.script(&rest.join(" "), around, deep),
            // These type or run what they are given as text.
            "expect" | "osascript" | "tmux" | "screen" | "watch" | "concurrently" | "parallel" => {
                for text in rest.iter().filter(|w| w.contains(' ')) {
                    self.script(text, around, deep);
                }
                return;
            }
            "spawn" => return go(self, rest, around),
            "pwsh" | "powershell" => {
                let code =
                    rest.iter().position(|w| ["-c", "-command"].contains(&w.to_lowercase().as_str())).map(|i| rest[i + 1..].join(" "));
                return self.script(&code.unwrap_or_default(), around, deep);
            }
            "npx" | "bunx" | "pnpx" | "uvx" => {
                if let Some(i) = rest.iter().position(|w| w == "-c" || w == "--call") {
                    return self.script(rest.get(i + 1).map_or("", |s| s), around, deep);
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
            "python" | "python3" | "py" | "ruby" | "php" | "node" | "ts-node" | "tsx" => {
                if let Some(i) = rest.iter().position(|w| ["-c", "-e", "-r", "-p", "--eval", "--print", "-pe"].contains(&w.as_str()))
                    && name != "tsx"
                {
                    return self.code(rest.get(i + 1).map_or("", |s| s), around);
                }
                if let Some(i) = rest.iter().position(|w| w == "-m") {
                    return go(self, rest[i + 1..].to_vec(), around);
                }
                if first.is_empty() {
                    return self.code(&input.unwrap_or_default(), around);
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
                let mut rest = if first == "run" { after("run") } else { rest };
                while let Some(w) = rest.first().filter(|w| w.starts_with('-') || w.contains('=')).cloned() {
                    rest.remove(0);
                    if w == "--" {
                        break;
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
                            None => around.elsewhere = Some(format!("{name} loads settings by a name of its own")),
                        }
                    }
                }
                return go(self, rest, around);
            }
            "doppler" | "infisical" | "op" | "chamber" | "teller" | "aws-vault" | "vault" | "sops" | "railway" | "heroku" | "flyctl"
            | "fly" | "render" | "vercel" | "netlify" => {
                around.elsewhere = Some(format!("{name} brings settings of its own, which can't be seen here"));
                let inner = rest.iter().position(|w| w == "--").map(|i| rest[i + 1..].to_vec()).unwrap_or_else(|| {
                    let start = rest.iter().position(|w| ["run", "exec", "exec-env"].contains(&w.as_str())).map_or(0, |i| i + 1);
                    skip_options(&rest[start..], &["-a", "--app", "-r", "--remote", "-e", "--env", "-p", "-c", "--project", "--config"])
                });
                // Some take the whole command as one text.
                if let [one] = inner.as_slice()
                    && one.contains(' ')
                {
                    return self.script(&one.clone(), around, deep);
                }
                return go(self, inner, around);
            }
            "kubectl" | "oc" => {
                around.elsewhere = Some("It runs in a cluster, on another computer".into());
                let inner = rest.iter().position(|w| w == "--").map(|i| rest[i + 1..].to_vec());
                return if let Some(inner) = inner {
                    go(self, inner, around)
                };
            }
            "ssh" => {
                around.elsewhere = Some(format!("It runs on another computer, {first}"));
                let inner =
                    skip_options(&rest, &["-p", "-i", "-l", "-o", "-J", "-L", "-R", "-D", "-F", "-W", "-E", "-c", "-m", "-b", "-S"]);
                return self.script(&inner.get(1..).unwrap_or(&[]).join(" "), around, deep);
            }
            "docker" | "podman" | "docker-compose" | "podman-compose" | "nerdctl" => return self.docker(&name, rest, input, around, deep),
            "make" | "gmake" => return self.make(&rest, around, deep),
            "cargo" if first == "sqlx" => return go(self, std::iter::once("sqlx".into()).chain(after("sqlx")).collect(), around),
            "dotnet" if first == "ef" => return go(self, std::iter::once("dotnet-ef".into()).chain(after("ef")).collect(), around),
            _ => {}
        }
        self.tools(&name, &rest, around);
        self.clients(&name, &rest, input, around);
        // A program of the project itself. If it is a script for a shell, it can be read.
        if words[0].contains('/') || name.ends_with(".sh") {
            let path = self.path(&words[0], around);
            if let Some(text) = read_file(&path)
                .filter(|t| t.lines().next().is_some_and(|l| l.starts_with("#!") && l.contains("sh")) || name.ends_with(".sh"))
            {
                self.script(&text, around, deep);
            }
        }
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
                    self.run(split(&text), &mut inside, deep + 1);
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
        around
            .set
            .extend(o.alone.iter().filter_map(|w| w.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>());
        let names = o.value(&["-f", "--file"]).map_or(vec!["GNUmakefile".into(), "Makefile".into(), "makefile".into()], |f| vec![f]);
        let Some(text) = names.iter().find_map(|n| read_file(&around.dir.join(n))) else { return };
        for target in o.alone.iter().filter(|w| !w.contains('=')) {
            self.target(&text, target, around, deep + 1);
        }
    }

    fn target(&mut self, text: &str, target: &str, around: &mut Around, deep: usize) {
        if deep > MOST_DEEP {
            return;
        }
        let mut lines = text.lines().skip_while(|l| {
            l.split_once(':').is_none_or(|(names, _)| l.starts_with('\t') || !names.split_whitespace().any(|n| n == target))
        });
        let Some(head) = lines.next() else { return };
        for before in head.split_once(':').map_or("", |h| h.1).split_whitespace().filter(|w| !w.starts_with('#')) {
            self.target(text, before, around, deep + 1);
        }
        for line in lines.take_while(|l| l.starts_with('\t') || l.trim().is_empty()) {
            // Make fills in `$(NAME)`, and passes `$$NAME` on to the shell.
            let line = line.trim().trim_start_matches(['@', '-', '+']).replace("$(", "${").replace("$$", "$");
            let line: String = if line.contains("${") { line.replace(')', "}") } else { line };
            self.run(split(&line), &mut around.clone(), deep + 1);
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
        if away && !name.ends_with("-compose") || remote("DOCKER_HOST") {
            around.elsewhere = Some("Docker works on another computer here".into());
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
        // In code, questions stand in quotes. So the quotes go, and what is left is read as a question.
        let bare = text.replace(['"', '\'', '`', '(', ')', ','], ";");
        if let Some(what) = sql::destroys_other(text).or_else(|| sql::destroys(&bare)) {
            let found = text.split(['"', '\'', '`', ' ', '(', ')']).find(|w| Address::read(w).is_some());
            let aim =
                found.map_or(Aim::Nothing("It is code, and what it connects to can't be seen.".into()), |a| Aim::Address(a.to_string()));
            self.hit(what, aim, around);
        }
    }

    /// Tools that find their database through a project's settings.
    fn tools(&mut self, name: &str, rest: &[String], around: &Around) {
        // `rails runner`, `artisan tinker` and `manage.py shell` run code.
        let code = match name {
            "rails" => rest.iter().position(|w| w == "runner" || w == "r").and_then(|i| rest.get(i + 1)),
            "artisan" => rest.iter().find_map(|w| w.strip_prefix("--execute=")).map(String::from).as_ref().map(|_| rest.last().unwrap()),
            "manage.py" => rest.iter().position(|w| w == "-c" || w == "--command").and_then(|i| rest.get(i + 1)),
            _ => None,
        };
        let tool = match name {
            "rails" | "rake" => "rails",
            "artisan" => "laravel",
            "manage.py" => "django",
            _ => "",
        };
        if let Some(code) = code
            && let Some(what) = sql::destroys_other(code).or_else(|| sql::destroys(&code.replace(['"', '\'', '('], ";")))
        {
            let aim = Aim::Tool { tool, file: None, stage: self.stage(tool, rest, around) };
            return self.hit(what, aim, around);
        }
        let o = Options::read(
            rest,
            &[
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
            ],
        );
        if name == "prisma" && rest.iter().any(|w| w == "execute") {
            let text = o.value(&["--file"]).and_then(|f| read_file(&self.path(&f, around)));
            if let Some(what) = text.as_deref().and_then(sql::destroys) {
                let aim = o
                    .value(&["--url"])
                    .map_or(Aim::Tool { tool: "prisma", file: o.value(&["--schema", "--config"]), stage: None }, Aim::Address);
                self.hit(what, aim, around);
            }
            return;
        }
        for r in RULES.iter().filter(|r| r.tool != HOST && r.fits(name, rest)) {
            let url = o.value(&["--url", "--database-url", "--db-url", "-database", "-D", "-u"]);
            let given = url.or_else(|| rest.iter().find(|w| Address::read(w).is_some()).cloned());
            let aim = match given {
                Some(url) => Aim::Address(url),
                None if r.tool == "supabase" && o.has(&["--linked"]) => {
                    Aim::Nothing("It works on the linked project, which is on another computer.".into())
                }
                None => Aim::Tool { tool: r.tool, file: o.value(&["--schema", "--config", "-c"]), stage: self.stage(r.tool, rest, around) },
            };
            self.hit(r.what, aim, around);
        }
        // A database at Cloudflare is only there with this word. Without it, the tool works on a file of this computer.
        if name == "wrangler" && rest.iter().any(|w| w == "execute") && o.has(&["--remote"]) {
            let given = Options::read(rest, &["--command", "--file"]);
            let text = given.value(&["--command"]).or_else(|| given.value(&["--file"]).and_then(|f| read_file(&self.path(&f, around))));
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
        let o = Options::read(rest, &["--env", "-e", "--settings"]);
        let set = |names: &[&str]| names.iter().find_map(|n| self.set(n, around)).filter(|v| !v.is_empty());
        let words = |n: &str| rest.iter().find_map(|w| w.strip_prefix(n).map(String::from));
        match tool {
            "rails" => words("RAILS_ENV=").or(o.value(&["-e"])).or(set(&["RAILS_ENV", "RACK_ENV"])).or(Some("development".into())),
            "laravel" => o.value(&["--env"]).or(set(&["APP_ENV"])),
            "sequelize" | "knex" => o.value(&["--env"]).or(set(&["NODE_ENV"])).or(Some("development".into())),
            "django" => o.value(&["--settings"]).or(set(&["DJANGO_SETTINGS_MODULE"])),
            _ => None,
        }
    }

    /// The databases' own programs.
    fn clients(&mut self, name: &str, rest: &[String], input: Option<String>, around: &Around) {
        let long = [
            "--host",
            "--port",
            "--username",
            "--user",
            "--dbname",
            "--database",
            "--command",
            "--execute",
            "--file",
            "--eval",
            "--password",
            "--set",
            "--socket",
            "--url",
        ];
        let with = |more: &[&'static str]| [more, &long].concat();
        let all: Vec<String> = rest.iter().map(|w| self.word(w, around)).collect();
        let (kind, o) = match name {
            "psql" | "pgcli" | "pg_restore" => (
                Kind::Postgres,
                Options::read(
                    &all,
                    &with(&["-h", "-p", "-U", "-d", "-c", "-f", "-v", "-o", "-L", "-F", "-P", "-R", "-T", "-j", "-n", "-t"]),
                ),
            ),
            "cockroach" => (Kind::Postgres, Options::read(&all, &with(&["-e", "-d", "-u"]))),
            "usql" => (Kind::Unknown, Options::read(&all, &with(&["-c", "-f"]))),
            "mysql" | "mariadb" | "mycli" => (Kind::MySql, Options::read(&all, &with(&["-h", "-P", "-u", "-D", "-e", "-S"]))),
            "sqlite3" | "litecli" => (Kind::Sqlite, Options::read(&all, &["-cmd", "-init", "-separator"])),
            "redis-cli" | "valkey-cli" => (Kind::Redis, Options::read(&all, &with(&["-h", "-p", "-u", "-n", "-a"]))),
            "mongosh" | "mongo" => (Kind::Mongo, Options::read(&all, &with(&["-u", "-p", "-f"]))),
            "sqlcmd" => (Kind::SqlServer, Options::read(&all, &["-S", "-d", "-U", "-P", "-Q", "-q", "-i"])),
            "clickhouse-client" | "clickhouse" => (Kind::ClickHouse, Options::read(&all, &with(&["-q", "--query", "-u"]))),
            _ => return,
        };
        // What it is asked to do: in the command, in files, or on its input.
        let mut texts = o.values(&["-c", "--command", "-e", "--execute", "--eval", "-Q", "-q", "--query", "-cmd"]);
        for f in o.values(&["-f", "--file", "-i", "-init"]) {
            texts.push(if f == "-" {
                input.clone().unwrap_or_default()
            } else {
                read_file(&self.path(&f, around)).unwrap_or("$(…)".into())
            });
        }
        let mut alone = o.alone.clone();
        match kind {
            Kind::Sqlite if !alone.is_empty() => texts.extend(alone.drain(1..)),
            Kind::Redis => texts.push(std::mem::take(&mut alone).join(" ")),
            Kind::Mongo => {
                let (files, others): (Vec<_>, Vec<_>) = alone.into_iter().partition(|w| w.ends_with(".js"));
                texts.extend(files.iter().map(|f| read_file(&self.path(f, around)).unwrap_or("$(…)".into())));
                alone = others;
            }
            _ => {}
        }
        if texts.iter().all(|t| t.trim().is_empty()) {
            texts.extend(input);
        }
        // `\i file` reads another file.
        for t in texts.clone() {
            let more = t
                .lines()
                .filter_map(|l| l.trim().strip_prefix("\\i ").or(l.trim().strip_prefix(".read ")))
                .map(|f| read_file(&self.path(f.trim(), around)).unwrap_or("$(…)".into()));
            texts.extend(more);
        }
        let other = matches!(kind, Kind::Redis | Kind::Mongo);
        let mut what = texts.iter().find_map(|t| if other { sql::destroys_other(t) } else { sql::destroys(t) });
        if name == "pg_restore" {
            what = o.has(&["-c", "--clean"]).then(|| "drop everything that the backup holds and put the backup in its place".into());
        }
        // The names of the keys come from somewhere else, usually from a list of all of them.
        if kind == Kind::Redis
            && what.is_none()
            && texts.last().is_some_and(|t| ["del", "unlink"].contains(&t.trim().to_lowercase().as_str()))
        {
            what = Some("delete many keys".into());
        }
        // `destroys` finds nothing in a text that nobody can see. Then the target decides whether that is fine.
        let unseen = what.is_none() && texts.iter().any(|t| t.contains("$(…)"));
        if unseen {
            what = Some("run something that can't be seen here".into());
        }
        let Some(what) = what else { return };
        let given = o
            .value(&["-d", "--dbname", "--database", "-D", "--url"])
            .filter(|_| kind != Kind::Mongo)
            .or(alone.first().cloned())
            .or(o.value(&["-u"]).filter(|_| kind == Kind::Redis));
        let host = o.value(&["-h", "--host", "-S", "--socket"]);
        let port = o.value(if kind == Kind::MySql { &["-P", "--port"] } else { &["-p", "--port"] });
        let aim = match given {
            _ if texts.iter().any(|t| sql::moves_on(t) || kind == Kind::Redis && sql::selects(t)) => {
                Aim::Nothing("It moves on to another database.".into())
            }
            Some(a) if a.contains("://") => Aim::Address(a),
            // `host=… dbname=…`, as PostgreSQL's own programs take it.
            Some(a) if kind == Kind::Postgres && a.contains('=') => {
                let parts: BTreeMap<_, _> = a.split_whitespace().filter_map(|p| p.split_once('=')).collect();
                let of = |n: &str| parts.get(n).map(|v| v.trim_matches('\'').to_string());
                if parts.contains_key("service") {
                    Aim::Nothing("It uses a service that is defined somewhere else.".into())
                } else {
                    Aim::Parts {
                        kind,
                        host: of("hostaddr").or(of("host")).or(host),
                        port: of("port").or(port),
                        database: of("dbname").unwrap_or_default(),
                    }
                }
            }
            Some(a) if kind == Kind::Sqlite => {
                Aim::Parts { kind, host: None, port: None, database: self.path(&a, around).to_string_lossy().into_owned() }
            }
            Some(a) if a.contains('$') => Aim::Address(a),
            Some(a) => Aim::Parts { kind, host, port, database: a },
            // Redis has numbers instead of names.
            None if kind == Kind::Redis => Aim::Parts { kind, host, port, database: o.value(&["-n"]).unwrap_or_default() },
            None => Aim::Parts { kind, host, port, database: String::new() },
        };
        self.hit(what, aim, around);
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

impl Hit {
    pub(crate) fn unseen(what: String) -> Hit {
        Hit { what, aim: Aim::Nothing(String::new()), around: Around::default() }
    }

    /// Every database that this command could land on.
    pub fn lands(&self, reach: &Reach, here: &dyn Listening) -> Vec<Landing> {
        let a = &self.around;
        let on = |address: &Address| vec![Landing::On(Box::new(reach.of(address, here, a.container.is_some())))];
        // An address in the command counts, whoever brings the other settings.
        if let Aim::Address(text) = &self.aim {
            let text = self.shell(text, reach);
            return match Address::read(&text) {
                Some(address) if !matches!(address.at, At::Unclear(_)) => on(&address),
                _ if text.contains('$') => vec![Landing::Hidden("The address comes from a variable that isn't set here.".into())],
                _ => vec![Landing::Hidden("The address in it can't be read with certainty.".into())],
            };
        }
        if let Aim::Parts { kind, host, port, database } = &self.aim {
            if *kind == Kind::Sqlite {
                return on(&file_of(Path::new(database), reach));
            }
            return self.client(*kind, host.clone(), port.clone(), &self.shell(database, reach), reach, here);
        }
        if let Aim::Files(gone) = &self.aim {
            let top = &reach.project.top;
            let known = reach
                .databases
                .iter()
                .filter_map(|d| if let At::File(f) = &d.address.at { Some((d, plain_path(&top.join(f)))) } else { None });
            let known: Vec<_> = known.filter(|(_, f)| gone.iter().any(|g| covers(&plain_path(g), f))).collect();
            // One that no setting names is a database all the same.
            let others = gone.iter().filter(|g| is_sqlite(g) && !known.iter().any(|(_, f)| *f == plain_path(g)));
            let others = others.map(|g| Landing::On(Box::new(reach.of(&file_of(g, reach), here, false))));
            return known.iter().map(|(d, _)| Landing::On(Box::new((*d).clone()))).chain(others).collect();
        }
        if let Some(why) = &a.elsewhere {
            return vec![Landing::Hidden(format!("{why}."))];
        }
        match &self.aim {
            Aim::Volumes => {
                let is_own = |found: &(String, String)| found.1.strip_prefix("services.").is_some_and(|s| reach.services.contains_key(s));
                let own = reach.databases.iter().filter(|d| d.found.iter().any(is_own)).map(|d| reach.from_inside(d, here));
                let all: Vec<_> = own.map(|d| Landing::On(Box::new(d))).collect();
                // They are on this computer, whatever their label says about where they lead.
                all.into_iter().filter(|l| matches!(l, Landing::On(d) if d.label.is_some())).collect()
            }
            Aim::Nothing(why) => vec![Landing::Unknown(why.clone())],
            Aim::Tool { tool, file, stage } => self.tool(tool, file.as_deref(), stage.as_deref(), reach, here),
            _ => vec![],
        }
    }

    /// Fills in what the command itself, the commands before it and the shell have set.
    fn shell(&self, text: &str, reach: &Reach) -> String {
        fill(text, &|n| self.around.set.get(n).or_else(|| reach.project.outside.get(n)).cloned())
    }

    fn client(
        &self,
        kind: Kind,
        host: Option<String>,
        port: Option<String>,
        database: &str,
        reach: &Reach,
        here: &dyn Listening,
    ) -> Vec<Landing> {
        let a = &self.around;
        let set = |names: &[&str]| {
            names.iter().find_map(|n| a.set.get(*n).cloned().or_else(|| reach.project.outside.get(*n).cloned())).filter(|v| !v.is_empty())
        };
        let (hosts, ports, names): (&[&str], &[&str], &[&str]) = match kind {
            Kind::Postgres => (&["PGHOSTADDR", "PGHOST"], &["PGPORT"], &["PGDATABASE"]),
            Kind::MySql => (&["MYSQL_HOST"], &["MYSQL_TCP_PORT"], &[]),
            _ => (&[], &[], &[]),
        };
        let own_host = host.is_some();
        let Some(host) = host.map(|h| self.shell(&h, reach)).or_else(|| if a.container.is_some() { None } else { set(hosts) }) else {
            // Without a host, a program talks to the computer or the container that it runs on.
            if let Some(why) = &a.elsewhere {
                return vec![Landing::Hidden(format!("{why}."))];
            }
            if let Some(c) = &a.container {
                let known = c.strip_prefix("service ").filter(|s| reach.services.contains_key(*s));
                return match known {
                    Some(s) => vec![Landing::On(Box::new(reach.of(&Address::from_parts(kind, s, None, database, None, None), here, true)))],
                    None => vec![Landing::Container(c.clone())],
                };
            }
            if kind == Kind::Postgres && set(&["PGSERVICE"]).is_some() {
                return vec![Landing::Hidden("It uses a service that is defined somewhere else.".into())];
            }
            if kind == Kind::MySql
                && set(&["HOME"])
                    .and_then(|h| read_file(&Path::new(&h).join(".my.cnf")))
                    .is_some_and(|t| t.lines().any(|l| l.trim().starts_with("host")))
            {
                return vec![Landing::Hidden("The host comes from the user's own .my.cnf.".into())];
            }
            let host = if kind == Kind::Postgres { "" } else { "localhost" };
            let port = port.or_else(|| set(ports));
            let database = if database.is_empty() { set(names).unwrap_or_default() } else { database.to_string() };
            // PostgreSQL's own socket has a port too, and what listens there is worth a look.
            let host = if port.is_some() { "localhost" } else { host };
            return vec![Landing::On(Box::new(reach.of(
                &Address::from_parts(kind, host, port.as_deref(), &database, None, None),
                here,
                false,
            )))];
        };
        if a.container.is_some() && rowcomb_reach::address::is_this_computer(&host) && host != "host.docker.internal" {
            return vec![Landing::Container(a.container.clone().unwrap())];
        }
        // On another computer, its `localhost` is not ours.
        if let Some(why) = a.elsewhere.as_ref().filter(|_| !own_host || rowcomb_reach::address::is_this_computer(&host)) {
            return vec![Landing::Hidden(format!("{why}."))];
        }
        let port = port.map(|p| self.shell(&p, reach)).or_else(|| set(ports));
        let address = Address::from_parts(kind, &host, port.as_deref(), database, None, None);
        match &address.at {
            At::Unclear(why) => vec![Landing::Hidden(format!("{why}."))],
            _ => vec![Landing::On(Box::new(reach.of(&address, here, a.container.is_some())))],
        }
    }

    fn tool(&self, tool: &str, file: Option<&str>, stage: Option<&str>, reach: &Reach, here: &dyn Listening) -> Vec<Landing> {
        let a = &self.around;
        let p = &reach.project;
        let dir = a.dir.canonicalize().unwrap_or(a.dir.clone());
        let dir = dir.strip_prefix(&p.top).unwrap_or(Path::new("")).to_string_lossy().replace('\\', "/");
        let loaded: Vec<Vars> = a
            .env_files
            .iter()
            .map(|f| read_file(f).map(|t| env_file(&t, &p.outside).into_iter().map(|v| (v.name, v.value)).collect()).unwrap_or_default())
            .collect();
        let from_files = |n: &str| loaded.iter().find_map(|v| v.get(n)).cloned();
        let missing = a.env_files.iter().any(|f| !f.is_file());
        if missing && loaded.iter().all(|l| l.is_empty()) {
            return vec![Landing::Hidden("The file with its settings isn't there.".into())];
        }
        // Helpers disagree about what counts more, the shell or the file they load. So both ways are looked at.
        let ways: [Box<Lookup>; 2] = [
            Box::new(|d, n, s| a.set.get(n).cloned().or_else(|| from_files(n)).or_else(|| p.variable(d, n, s))),
            Box::new(|d, n, s| {
                a.set.get(n).cloned().or_else(|| p.outside.get(n).cloned()).or_else(|| from_files(n)).or_else(|| p.variable(d, n, s))
            }),
        ];
        let mut found: Vec<Address> = vec![];
        for known in &ways {
            let near = |t: &&Tool| {
                let at = t.file.rsplit_once('/').map_or("", |(d, _)| d);
                dir.is_empty() || at.starts_with(&dir) || dir.starts_with(at.split('/').next().unwrap_or(""))
            };
            let fits = |t: &&Tool| {
                t.tool == tool
                    && file.is_none_or(|f| t.file.ends_with(f.trim_start_matches("./")) || f.ends_with(&t.file))
                    && match (tool, stage, &t.stage) {
                        // In development, Rails drops the test database as well.
                        ("rails", Some("development"), Some(s)) => s == "development" || s == "test",
                        ("django", Some(module), _) => {
                            t.file.trim_end_matches(".py").replace('/', ".").ends_with(module.trim_end_matches(".py"))
                        }
                        (_, Some(want), Some(s)) => s == want,
                        _ => true,
                    }
            };
            let mut tools: Vec<&Tool> = p.tools.iter().filter(fits).filter(near).collect();
            if tools.is_empty() {
                tools = p.tools.iter().filter(fits).collect();
            }
            for t in &tools {
                let at = t.file.rsplit_once('/').map_or("", |(d, _)| d);
                let own = t
                    .env_file
                    .as_ref()
                    .and_then(|f| p.env_files.iter().find(|(path, _)| path.ends_with(f.trim_start_matches("./"))))
                    .map(|f| f.1);
                let value = |n: &str| {
                    a.set
                        .get(n)
                        .cloned()
                        .or_else(|| own.and_then(|v| v.get(n)).cloned())
                        .or_else(|| known(at, n, t.stage.as_deref()))
                        .or_else(|| known(&dir, n, t.stage.as_deref()))
                };
                if let Some(mut address) = t.address(&value) {
                    if let At::File(path) = &address.at {
                        address.at = At::File(p.settle(&t.file, path));
                    }
                    found.push(address);
                }
                // Rails puts `DATABASE_URL` over what its settings say.
                if tool == "rails"
                    && let Some(address) = value("DATABASE_URL").as_deref().and_then(Address::read)
                {
                    found.push(address);
                }
            }
            // Tools without settings of their own, or whose settings Rowcomb doesn't read, mostly take the usual variables.
            if tools.is_empty() || found.is_empty() {
                found.extend(self.usual(tool, stage, &dir, reach, known.as_ref()));
            }
        }
        let mut seen: Vec<String> = vec![];
        let mut lands: Vec<Landing> = vec![];
        for address in found {
            let d = reach.of(&address, here, a.container.is_some());
            if !seen.contains(&d.identity) {
                seen.push(d.identity.clone());
                lands.push(match &d.address.at {
                    At::Unclear(why) => Landing::Hidden(format!("{why}.")),
                    _ => Landing::On(Box::new(d)),
                });
            }
        }
        if lands.is_empty() {
            lands.push(Landing::Unknown("Its settings don't say it.".into()));
        }
        lands
    }

    /// `DATABASE_URL`, `DB_HOST` and their like, as they would be when the command runs.
    fn usual(&self, tool: &str, stage: Option<&str>, dir: &str, reach: &Reach, known: &Lookup) -> Vec<Address> {
        let p = &reach.project;
        let mut names: Vec<String> =
            ["DATABASE_URL", "DB_URL", "DIRECT_URL", "POSTGRES_URL", "GOOSE_DBSTRING", "MYSQL_URL"].map(String::from).to_vec();
        for front in ["DB_", "DATABASE_", "POSTGRES_", "MYSQL_"] {
            names.extend(["HOST", "PORT", "DATABASE", "NAME", "CONNECTION", "DB"].map(|e| format!("{front}{e}")));
        }
        let vars: Vars = names.iter().filter_map(|n| Some((n.clone(), known(dir, n, stage)?))).collect();
        let mut found: Vec<Address> = databases_in(&vars).into_iter().map(|f| f.1).filter(|a| a.kind != Kind::Redis).collect();
        if tool == "laravel" && vars.get("DB_CONNECTION").is_some_and(|c| c == "sqlite") {
            let path = vars.get("DB_DATABASE").cloned().unwrap_or("database/database.sqlite".into());
            found = vec![Address::file(&p.settle(".env", &path))];
        }
        for a in &mut found {
            // `DB_HOST` alone doesn't say which kind it is.
            if a.kind == Kind::Unknown
                && let Some(d) = reach.databases.iter().find(|d| d.address.at == a.at && d.address.kind != Kind::Unknown)
            {
                a.kind = d.address.kind;
            }
        }
        found
    }
}
