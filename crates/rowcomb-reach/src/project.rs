//! Looks through a project's files for its databases. It reads, and never runs anything.
use crate::{
    address::{Address, At, Kind, Secret, is_this_computer},
    code::{REST, UNREAD, path_of, read as read_code},
    settings,
    text::{
        Node, Vars, all_in_code, branches, code_value, env_file, fill, in_code, is_open, one_value, said_in_code, without_texts,
        written_in_code, yaml,
    },
};
#[cfg(not(unix))]
use std::io::Read as _;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// A database that the project's files lead to.
#[derive(Clone, Debug)]
pub struct Find {
    pub address: Address,
    /// The file, relative to the project, and the name of the setting in it.
    pub file: String,
    pub name: String,
    /// The part of the settings it belongs to, such as `production`, if the file says so.
    pub stage: Option<String>,
    /// The name of its service, if it runs in the project's own compose file.
    pub service: Option<String>,
    /// Only a program's own code says it, and code can change it while it runs.
    pub code: bool,
}

/// The settings of a tool that works on databases, so that the guard can tell where the tool's commands land.
#[derive(Clone, Debug, Default)]
pub struct Tool {
    pub tool: &'static str,
    pub file: String,
    /// Which part of the settings: Rails has one for each environment.
    pub stage: Option<String>,
    /// The `.env` file that the settings name themselves.
    pub env_file: Option<String>,
    pub kind: Option<Kind>,
    /// With variables that aren't filled in yet, because a command can bring its own.
    pub url: Option<String>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub database: Option<String>,
    pub user: Option<String>,
    pub password: Option<String>,
}

impl Tool {
    /// The address, with everything filled in that is known. `None` if the settings don't lead to one.
    pub fn address(&self, known: &dyn Fn(&str) -> Option<String>) -> Option<Address> {
        // A variable that nobody has set is nothing to a program, and it takes its default.
        let unset = |t: String| if t.starts_with("${") && t.ends_with('}') && t.matches('$').count() == 1 { String::new() } else { t };
        let filled = |t: &Option<String>| t.as_ref().map(|t| unset(fill(t, known))).filter(|t| !t.is_empty());
        if let Some(a) = filled(&self.url).and_then(|url| Address::read(&url).or_else(|| words(&url, self.kind))) {
            return Some(a);
        }
        let host = filled(&self.host);
        // What the project's code works out by itself can be any place, whatever the use is. Another port can lead to another computer as well.
        let is_unread = |t: &Option<String>| t.as_ref().map(|t| fill(t, known)).is_some_and(|t| t.contains("${}") || t.contains("${?}"));
        let unread = [&self.url, &self.host, &self.port].into_iter().any(is_unread);
        // Whoever asks a variable for the place has set it somewhere. If that isn't here, nobody can say where this leads, and least of all that
        // it is this computer. Only in development, and in tests, is a program really run without it.
        let here = self.tool != "settings" && self.stage.as_deref().and_then(stage_of).is_some_and(|s| s == "development" || s == "test");
        let asks = |t: &Option<String>| t.as_ref().map(|t| fill(t, known)).filter(|t| unset(t.clone()).is_empty() && t.starts_with("${"));
        // The same goes for the port, because another one can be a tunnel.
        let missing =
            asks(&self.url).or_else(|| asks(&self.host).filter(|_| host.is_none())).or_else(|| asks(&self.port)).filter(|_| !here);
        let missing = missing.or(unread.then(|| "${}".into()));
        // `orchard_test${WORKER}` is `orchard_test` as long as nobody sets the variable.
        let database = filled(&self.database).map(|mut d| {
            while let Some((front, back)) = d.split_once("${").and_then(|(f, r)| Some((f, r.split_once('}')?.1))) {
                d = format!("{front}{back}");
            }
            d
        });
        if host.is_none() && database.is_none() && !unread {
            return None;
        }
        let kind = if unread { self.kind.unwrap_or(Kind::Unknown) } else { self.kind? };
        if kind.is_file() {
            return database.map(|d| Address::file_of(kind, &d));
        }
        if let Some(name) = missing {
            let why = match name.trim_start_matches("${").trim_end_matches('}') {
                "" | "?" => "The project's own code says where it is, and Rowcomb doesn't run that".to_string(),
                name => format!("The variable {name} says where it is, and it isn't set here"),
            };
            let database = database.unwrap_or_default();
            let whole = Secret::new(format!("{}://…/{database}", kind.word()));
            return Some(Address { kind, at: At::Unclear(why), database, user: None, whole });
        }
        let (port, user, password) = (filled(&self.port), filled(&self.user), filled(&self.password));
        Some(Address::from_parts(
            kind,
            host.as_deref().unwrap_or(""),
            port.as_deref(),
            &database.unwrap_or_default(),
            user.as_deref(),
            password.as_deref(),
        ))
    }

    /// The variable that says where it is, if the settings ask one and nobody has set it.
    pub fn unset(&self, known: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        if self.stage.as_deref().and_then(stage_of).is_some_and(|s| s == "development" || s == "test") {
            return None;
        }
        let of = |t: &Option<String>| {
            let t = fill(t.as_ref()?, known);
            let name = t.strip_prefix("${")?.strip_suffix('}')?;
            (!name.contains('$')).then(|| name.to_string())
        };
        of(&self.url).or_else(|| of(&self.host))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Project {
    pub top: PathBuf,
    pub finds: Vec<Find>,
    pub tools: Vec<Tool>,
    /// Every `.env` file by its path in the project, also those that name no database.
    pub env_files: BTreeMap<String, Vars>,
    /// What the shell has set where Rowcomb was started.
    pub outside: Vars,
    /// What the project's compose files give to each of their services. Where they disagree, a variable is only its own name.
    pub given: BTreeMap<String, Vars>,
    /// The settings that each `manage.py` takes if nobody says others, by its folder.
    pub modules: BTreeMap<String, String>,
    /// Settings of Django that take everything from others: `from .base import *`.
    pub takes: BTreeMap<String, Vec<String>>,
    compose_files: Vec<(String, Vec<(String, Node)>)>,
    /// Files whose code connects to a database at a place that can't be read, with a sentence for people.
    pub doubts: Vec<String>,
    /// A file whose code connects to a server at a place that can't be read, and names only the database that every server has.
    pub unplaced: Option<String>,
    /// The variables that its code names. What an `.env` says about any other one proves nothing about a program.
    pub asked: BTreeSet<String>,
    /// Whether it is made with WordPress, whose settings don't say which kind of database it takes, because there is only one.
    wordpress: bool,
}

const SKIP: [&str; 21] = [
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    "out",
    "venv",
    "env",
    "__pycache__",
    "Pods",
    "bin",
    "obj",
    "coverage",
    "tmp",
    "log",
    "logs",
    "fixtures",
    "testdata",
    "__fixtures__",
    "site-packages",
    "DerivedData",
];
const MOST_FOLDERS: usize = 3000;
const MOST_BYTES: u64 = 1 << 20;
const DEEP: usize = 6;

/// The top of the project that a folder belongs to: where its Git repository begins, or the folder itself.
pub fn top_of(folder: &Path) -> PathBuf {
    let folder = folder.canonicalize().unwrap_or(folder.to_path_buf());
    folder.ancestors().find(|a| a.join(".git").exists()).unwrap_or(&folder).to_path_buf()
}

fn read(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MOST_BYTES {
        return None;
    }
    fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Whether a folder with this name is worth a look. Others hold what tools have made or fetched.
pub fn is_worth_a_look(folder: &str) -> bool {
    !SKIP.contains(&folder)
}

pub fn is_sqlite(path: &Path) -> bool {
    match head_of(path) {
        Head::Is(start) => start.starts_with(b"SQLite format 3\0"),
        Head::Unread(bytes) => bytes >= 512 && bytes % 512 == 0,
        Head::None => false,
    }
}
/// Which kind of database a file holds, by how it begins.
pub fn kind_of(path: &Path) -> Option<Kind> {
    match head_of(path) {
        Head::Is(start) if start[8..12] == *b"DUCK" => Some(Kind::DuckDb),
        _ if is_taken(path) && path.extension().is_some_and(|e| ["duckdb", "ddb"].iter().any(|d| e.eq_ignore_ascii_case(d))) => {
            Some(Kind::DuckDb)
        }
        _ => is_sqlite(path).then_some(Kind::Sqlite),
    }
}
/// On Windows, DuckDB doesn't even let others read a file while it writes to it. Then only its name says what it is. Elsewhere this is never so,
/// and there the file isn't opened for it.
pub fn is_taken(path: &Path) -> bool {
    cfg!(windows) && fs::File::open(path).is_err_and(|e| matches!(e.raw_os_error(), Some(32 | 33)))
}
/// How a file begins that may be a database.
pub enum Head {
    Is([u8; 20]),
    /// There are too many such files, and only its size is known.
    Unread(u64),
    None,
}
/// On Unix, closing any handle of a file drops every lock that this whole program has on it. If SQLite is writing to it at that moment, for
/// another request, others can write in the middle of that, and somebody's row is lost. So a database is opened once here, and that handle is
/// never closed.
#[cfg(unix)]
pub fn head_of(path: &Path) -> Head {
    use std::{
        os::unix::fs::{FileExt as _, MetadataExt as _},
        sync::Mutex,
    };
    static OPEN: Mutex<BTreeMap<(u64, u64), fs::File>> = Mutex::new(BTreeMap::new());
    const MOST: usize = 100;
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let id = |m: &fs::Metadata| (m.dev(), m.ino());
    let Ok(about) = fs::metadata(path).map_err(drop).and_then(|m| if m.is_file() { Ok(m) } else { Err(()) }) else { return Head::None };
    let mut start = [0; 20];
    if let Some(f) = open.get(&id(&about)) {
        return if f.read_exact_at(&mut start, 0).is_ok() { Head::Is(start) } else { Head::None };
    }
    if open.len() >= MOST {
        return Head::Unread(about.len());
    }
    let Ok(f) = fs::File::open(path) else { return Head::None };
    let read = f.read_exact_at(&mut start, 0).is_ok();
    // An empty one can become a database at this very moment. What holds something else never has a lock of SQLite.
    if !read || start.starts_with(b"SQLite") {
        match f.metadata() {
            Ok(m) if !open.contains_key(&id(&m)) => drop(open.insert(id(&m), f)),
            _ => std::mem::forget(f),
        }
    }
    if read { Head::Is(start) } else { Head::None }
}
#[cfg(not(unix))]
pub fn head_of(path: &Path) -> Head {
    let mut start = [0; 20];
    match fs::File::open(path).and_then(|mut f| f.read_exact(&mut start)) {
        Ok(()) => Head::Is(start),
        Err(_) => Head::None,
    }
}

/// What a word such as `prod` in a file's or section's name says about its use. Only a hint.
pub fn stage_of(word: &str) -> Option<&'static str> {
    let word = word.to_ascii_lowercase();
    let has = |all: &[&str]| word.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| all.contains(&w));
    match () {
        _ if has(&["production", "prod", "live"]) => Some("production"),
        _ if has(&["staging", "stage", "preview", "uat", "preprod"]) => Some("staging"),
        _ if has(&["development", "dev", "local"]) => Some("development"),
        _ if has(&["test", "testing"]) => Some("test"),
        _ => None,
    }
}

/// The folders and the files in a folder that are worth a look.
fn list(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut folders, mut files) = (vec![], vec![]);
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Links aren't followed: they can lead out of the project, or in circles.
        match entry.file_type() {
            Ok(t)
                if t.is_dir()
                    && (!name.starts_with('.')
                        || [".devcontainer", ".wrangler", ".streamlit", ".vscode", ".idea"].contains(&name.as_str()))
                    && !SKIP.contains(&name.as_str()) =>
            {
                folders.push(entry.path())
            }
            Ok(t) if t.is_file() || t.is_symlink() && name.starts_with(".env") => files.push(entry.path()),
            _ => {}
        }
    }
    folders.sort();
    (folders, files)
}

/// Every file that is worth a look, level by level. If there are too many folders, those near the top have been seen.
///
/// The guard waits for this before a command runs, so many folders are read at the same time.
fn walk(top: &Path) -> Vec<PathBuf> {
    let (mut level, mut files, mut left) = (vec![top.to_path_buf()], vec![], MOST_FOLDERS);
    let most = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    for _ in 0..=DEEP {
        level.truncate(left);
        left -= level.len();
        // A thread costs about as much as a few folders.
        let each = level.len().div_ceil(most).max(12);
        let found: Vec<_> = std::thread::scope(|s| {
            let mut parts = level.chunks(each);
            let own = parts.next().unwrap_or_default();
            let others: Vec<_> = parts.map(|part| s.spawn(|| part.iter().map(|d| list(d)).collect::<Vec<_>>())).collect();
            let mut all: Vec<_> = own.iter().map(|d| list(d)).collect();
            all.extend(others.into_iter().flat_map(|o| o.join().unwrap_or_default()));
            all
        });
        level.clear();
        for (folders, more) in found {
            level.extend(folders);
            files.extend(more);
        }
        if level.is_empty() || left == 0 {
            break;
        }
    }
    files
}

pub fn look(folder: &Path, outside: &Vars) -> Project {
    let top = top_of(folder);
    let mut p = Project { top: top.clone(), outside: outside.clone(), ..Project::default() };
    let mut files = walk(&top);
    files.sort();
    // `.env` files first, because the others take their variables from them.
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        // Only `.env.defaults` alone is what programs take if nobody says something else.
        let example = name != ".env.defaults"
            && ["example", "sample", "template", "dist", "defaults", "schema", "vault"]
                .iter()
                .any(|w| name.split('.').any(|part| part == *w));
        if (name == ".env" || name.starts_with(".env."))
            && !example
            && let Some(text) = read(f)
        {
            p.env(f, &text);
        }
    }
    for f in &files {
        p.file(f);
    }
    p.compose();
    p.outside_databases();
    p.kinds();
    p
}

impl Project {
    /// The `.env` file that code loads by its name. `${}` can't be read. Nothing, if it names none, or if it is surely the usual one.
    pub(crate) fn env_file_of(&self, text: &str, file: &str) -> Option<String> {
        let is_env = |c: &&str| c.contains(".env") && !c.contains("process.env");
        let all: Vec<&str> =
            all_in_code(text, "path").take(20).chain(text.split("loadEnvFile(").skip(1).take(5).map(one_value)).filter(is_env).collect();
        if all.iter().all(|c| self.is_usual_env(c, file)) {
            return None;
        }
        // One that begins at the top of the disk or in somebody's home isn't in this project.
        let read = |c: &str| code_value(c).filter(|v| !v.contains('$') && !v.starts_with(['/', '~'])).unwrap_or(UNREAD.into());
        let is_plain = |f: &str| [".env", "./.env", ".env.local"].contains(&f);
        let first = written_in_code(text, "path").filter(is_env).map(read);
        if first.as_ref().is_some_and(|f| !is_plain(f)) {
            return first;
        }
        // `const path = require("path")` can stand above it, or a plain one that another file is loaded over.
        let names =
            |c: &str| c.split(['"', '\'', '`']).skip(1).step_by(2).filter(|p| p.contains(".env")).map(String::from).collect::<Vec<_>>();
        let own = |p: &String| p.rsplit('/').next().unwrap_or(p).to_string();
        if let Some(code) = all.iter().find(|c| names(c).is_empty() || !names(c).iter().all(|p| is_plain(&own(p)))) {
            return Some(read(code));
        }
        // Several folders can have one of that name. If one of them leads away, nobody knows which is meant.
        let named: BTreeSet<String> = all.iter().flat_map(|c| names(c)).map(|p| own(&p)).collect();
        let far = |vars: &Vars| databases_in(vars).iter().any(|(_, a)| a.servers().iter().any(|(h, _)| !is_this_computer(h)));
        let away = self.env_files.iter().any(|(f, vars)| named.contains(f.rsplit('/').next().unwrap_or(f)) && far(vars));
        let several = all.iter().any(|c| c.contains(['/', '(']));
        if away && several { Some(UNREAD.into()) } else { first }
    }
    /// Whether `path.join(__dirname, "../.env")` is the one file that every lookup in this project ends at.
    fn is_usual_env(&self, code: &str, file: &str) -> bool {
        let parts: Vec<&str> = code.split(['"', '\'']).collect();
        let known = ["path", "join", "resolve", "__dirname"];
        let words = |t: &str| t.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).all(|w| known.contains(&w));
        let begins = ["path.join(__dirname,", "path.resolve(__dirname,", "join(__dirname,", "resolve(__dirname,"];
        if parts.len() < 3 || !begins.contains(&parts[0].trim()) || !parts.iter().step_by(2).all(|p| words(p) && !p.contains(['+', '`'])) {
            return false;
        }
        let mut at: Vec<&str> = file.rsplit_once('/').map_or(vec![], |f| f.0.split('/').collect());
        for part in parts.iter().skip(1).step_by(2).flat_map(|p| p.split('/')) {
            match part {
                "." => {}
                "" => return false,
                ".." if at.pop().is_none() => return false,
                ".." => {}
                _ => at.push(part),
            }
        }
        let at = at.join("/");
        let usual = |f: &String| [".env", ".env.local", ".envrc", ".env.defaults"].contains(&f.rsplit('/').next().unwrap_or(f));
        self.env_files.contains_key(&at) && at.rsplit('/').next() == Some(".env") && self.env_files.keys().filter(|f| usual(f)).count() == 1
    }

    /// What a file of code says that a command names, wherever it lies.
    pub fn code_file(&self, path: &Path) -> Option<Project> {
        // The top is known by its real path, and links lead to it as well.
        let path = &path.canonicalize().ok()?;
        let is_code = path.extension().is_some_and(|e| ["ts", "js", "mjs", "cjs", "mts", "cts"].iter().any(|x| e == *x));
        let text = read(path).filter(|_| is_code)?;
        let (env_files, outside) = (self.env_files.clone(), self.outside.clone());
        let mut one = Project { top: self.top.clone(), env_files, outside, ..Project::default() };
        one.own_code(&self.short(path), &text);
        Some(one)
    }

    fn short(&self, path: &Path) -> String {
        path.strip_prefix(&self.top).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    /// The value of a variable for a program that runs in `dir`: the shell first, then the `.env` files on the way up to the top.
    /// With a stage, such as `production`, that stage's own files count more.
    pub fn variable(&self, dir: &str, name: &str, stage: Option<&str>) -> Option<String> {
        self.outside.get(name).cloned().or_else(|| self.in_files(dir, name, stage))
    }
    /// The same without the shell, of which a container knows nothing.
    pub fn in_files(&self, dir: &str, name: &str, stage: Option<&str>) -> Option<String> {
        let mut dir = Some(dir.trim_matches('/'));
        while let Some(d) = dir {
            let own = stage.map(|s| [format!(".env.{s}.local"), format!(".env.{s}")]);
            for file in own.into_iter().flatten().chain([".env", ".env.local", ".envrc", ".env.defaults"].map(String::from)) {
                let path = if d.is_empty() { file } else { format!("{d}/{file}") };
                if let Some(v) = self.env_files.get(&path).and_then(|vars| vars.get(name)) {
                    return Some(v.clone());
                }
            }
            dir = if d.is_empty() { None } else { Some(d.rsplit_once('/').map_or("", |(up, _)| up)) };
        }
        None
    }

    pub(crate) fn add(&mut self, mut address: Address, file: String, name: &str, stage: Option<&str>) {
        if let At::File(path) = &address.at {
            address.at = At::File(self.settle(&file, path));
        }
        let stage = stage.map(String::from).or(stage_of(&file).map(String::from));
        self.finds.push(Find { address, file, name: name.to_string(), stage, service: None, code: false });
    }

    /// Where a database file is that a setting names. Tools disagree about which folder its path starts in, so an existing file wins.
    pub fn settle(&self, file: &str, path: &str) -> String {
        let mut here = self.top.join(file).parent().unwrap_or(&self.top).to_path_buf();
        // Django's paths start beside its `manage.py`, and Rails' beside its `config`.
        if file.ends_with(".py") {
            here = here
                .ancestors()
                .take_while(|a| a.starts_with(&self.top))
                .find(|a| a.join("manage.py").exists())
                .unwrap_or(&here)
                .to_path_buf();
        } else if file.rsplit_once('/').is_some_and(|(d, n)| (d == "config" || d.ends_with("/config")) && n.starts_with("database.")) {
            here = here.parent().unwrap_or(&here).to_path_buf();
        }
        let places = [here.clone(), here.parent().unwrap_or(&here).to_path_buf(), self.top.clone(), here.join("prisma"), here.join("db")];
        let found = places.iter().map(|d| d.join(path)).find(|p| p.is_file()).unwrap_or(here.join(path));
        let found = found.components().filter(|c| *c != std::path::Component::CurDir).collect::<PathBuf>();
        self.short(&found.canonicalize().unwrap_or(found))
    }

    fn env(&mut self, path: &Path, text: &str) {
        let file = self.short(path);
        let vars: Vars = env_file(text, &self.outside).into_iter().map(|v| (v.name, v.value)).collect();
        for (name, address) in databases_in(&vars) {
            self.add(address, file.clone(), &name, None);
        }
        // `database.default.hostname = localhost`, as CodeIgniter has it.
        let dotted: Vec<(String, String)> = vars.iter().filter(|(k, _)| k.contains('.')).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !dotted.is_empty() {
            self.pairs(&file, &dotted);
        }
        if let Some((name, given)) = sqlite_in(&vars) {
            // Laravel has a default of its own for the file.
            let in_memory = vars.values().any(|v| v == ":memory:");
            let laravel = !in_memory && path.parent().is_some_and(|d| d.join("artisan").exists());
            if let Some(given) = given.or(laravel.then(|| "database/database.sqlite".into())) {
                self.add(Address::file(&given), file.clone(), &name, None);
            }
        }
        self.env_files.insert(file, vars);
    }

    /// The shell that Rowcomb was started from can name databases as well.
    fn outside_databases(&mut self) {
        for (name, address) in databases_in(&self.outside.clone()) {
            self.finds.push(Find { address, file: "the shell".into(), name, stage: None, service: None, code: false });
        }
    }

    fn file(&mut self, path: &Path) {
        let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
        let file = self.short(path);
        let ends = |all: &[&str]| all.iter().any(|e| name.ends_with(e));
        // Beside the databases of Cloudflare's workers lies what their tool keeps for itself.
        let kept = file.contains(".wrangler/") && (!file.contains("/d1/") || name.starts_with("metadata"));
        if ends(&[".db", ".sqlite", ".sqlite3", ".db3", ".duckdb", ".ddb"])
            && !kept
            && let Some(kind) = kind_of(path)
        {
            let address = Address::file_of(kind, &file);
            return self.finds.push(Find { address, file, name: String::new(), stage: None, service: None, code: false });
        }
        let wanted = |p: &mut Self, f: fn(&mut Self, &str, &str)| {
            if let Some(text) = read(path) {
                f(p, &file, &text)
            }
        };
        let is_yaml = ends(&[".yml", ".yaml"]);
        let is_compose = name.starts_with("docker-compose") || name.starts_with("compose.") || name.starts_with("compose-");
        // Some projects give their compose files names such as `docker/postgresql.yml`.
        if is_yaml && (is_compose || file.contains("docker")) {
            wanted(self, |p, file, text| {
                let services = yaml(text).iter().filter_map(|d| d.get("services")).flat_map(|s| s.map().to_vec()).collect();
                p.compose_files.push((file.to_string(), services))
            })
        } else if name.ends_with(".prisma") || name.starts_with("prisma.config.") {
            wanted(self, Self::prisma);
            if name.starts_with("prisma.config.") {
                wanted(self, Self::far_addresses);
            }
        } else if name.starts_with("drizzle") && name.contains("config") && ends(&[".ts", ".js", ".mjs", ".cjs", ".mts", ".json"]) {
            wanted(self, Self::drizzle);
            wanted(self, Self::far_addresses);
        } else if name.starts_with("database.") && name.ends_with(".yml") && (name == "database.yml" || file.contains("config/")) {
            wanted(self, Self::rails)
        } else if (name.starts_with("application") || file.contains("src/main/resources/")) && (is_yaml || name.ends_with(".properties")) {
            wanted(self, Self::spring);
            // MongoDB, Redis and others can stand there in parts.
            if let Some(text) = read(path) {
                self.own_settings(&file, &text, if is_yaml { settings::Shape::Yaml } else { settings::Shape::Sections });
            }
        } else if name.starts_with("appsettings") && name.ends_with(".json") {
            wanted(self, Self::dotnet)
        } else if name == "alembic.ini" {
            wanted(self, Self::alembic)
        } else if name == "env.py" && !file.contains("versions/") {
            wanted(self, Self::alembic_env);
            // Many projects call their own settings `env.py`.
            wanted(self, Self::own_code);
        } else if name == "manage.py" {
            wanted(self, |p, file, text| {
                let named = text.split_once("DJANGO_SETTINGS_MODULE").and_then(|(_, t)| t.split(['"', '\'']).nth(2));
                if let Some(module) = named.filter(|m| !m.is_empty() && m.chars().all(|c| c.is_alphanumeric() || "._".contains(c))) {
                    p.modules.insert(file.rsplit_once('/').map_or("", |f| f.0).to_string(), module.to_string());
                }
            })
        } else if name.ends_with(".py")
            && !name.starts_with("test_")
            && (name.contains("settings") || name.ends_with("conf.py") || file.contains("settings/"))
        {
            wanted(self, Self::django);
            // Celery, caches and others have addresses of their own beside it.
            if let Some(text) = read(path).map(|t| without_texts(&t, "#")) {
                self.addresses_in_code(&file, &text, &read_code(&text));
            }
        } else if name.starts_with("knexfile.") {
            wanted(self, Self::knex);
            wanted(self, Self::far_addresses);
        } else if name.ends_with("repo.ex") {
            // `def init(_, config)` can change everything that the settings say.
            wanted(self, |p, file, text| {
                if text.contains("def init(") && [":hostname", "hostname:", ":url", "url:"].iter().any(|w| text.contains(w)) {
                    let host = Some(UNREAD.into());
                    let kind = Some(if text.contains("MyXQL") { Kind::MySql } else { Kind::Postgres });
                    p.tool(Tool { tool: "ecto", file: file.into(), kind, host, ..Tool::default() }, "init");
                }
            })
        } else if name.ends_with(".exs") && file.rsplit('/').nth(1) == Some("config") {
            wanted(self, Self::ecto)
        } else if name == "mongoid.yml" {
            wanted(self, Self::mongoid)
        } else if name == "wp-config.php" {
            self.wordpress = true;
            wanted(self, Self::wordpress)
        } else if file.ends_with("supabase/config.toml") {
            wanted(self, Self::supabase)
        } else if file.ends_with("config/config.json") {
            wanted(self, Self::sequelize)
        } else if is_yaml
            && !file.contains('/')
            && settings::shape(&file).is_none()
            && !name.contains("lock")
            && let Some(text) = read(path).filter(|t| [".sqlite", ".duckdb"].iter().any(|w| t.contains(w)))
        {
            // `orchard.yaml` at the top can be the settings of the project's own program.
            self.own_settings(&file, &text, settings::Shape::Yaml);
        } else if let Some(shape) = settings::shape(&file)
            && let Some(text) = read(path)
        {
            self.own_settings(&file, &text, shape);
        }
    }

    /// Notes a tool's settings, and the database they lead to when nothing else is asked for.
    pub(crate) fn tool(&mut self, tool: Tool, name: &str) {
        let dir = tool.file.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        if let Some(a) = tool.address(&|n| self.variable(&dir, n, tool.stage.as_deref())) {
            // Settings that only name a variable add nothing to what was found where the variable is set.
            let known = |f: &Find| f.address.at == a.at && f.address.database == a.database && f.address.kind == a.kind;
            let only_names = tool.url.as_deref().is_some_and(|u| u.starts_with("${") && !u.contains(":-"));
            // Without a name, and nobody can say where it is: the guard has to know that, but there is nothing to show.
            let nothing = matches!(a.at, At::Unclear(_)) && a.database.is_empty() && !a.is_looked_up();
            if !nothing && (!only_names || !self.finds.iter().any(known)) {
                self.add(a, tool.file.clone(), name, tool.stage.as_deref().and_then(stage_of));
            }
        }
        self.tools.push(tool);
    }

    /// Several compose files in one folder can describe the same service: the plain one, and what others add to it.
    fn compose(&mut self) {
        let files = std::mem::take(&mut self.compose_files);
        let split = |file: &str| file.rsplit_once('/').map_or((String::new(), file.to_string()), |(d, n)| (d.to_string(), n.to_string()));
        let plain = |name: &str| ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"].contains(&name);
        for (file, services) in &files {
            let (dir, name) = split(file);
            let beside =
                |want: &dyn Fn(&str) -> bool| files.iter().find(|(f, _)| f != file && split(f).0 == dir && want(&split(f).1)).map(|f| &f.1);
            let (base, over) = (beside(&plain), beside(&|n| n.contains(".override.")));
            if name.contains(".override.") && base.is_some() {
                continue;
            }
            for (service, own) in services {
                let of = |all: Option<&Vec<(String, Node)>>| all.and_then(|a| a.iter().find(|(s, _)| s == service)).map(|(_, n)| n.clone());
                // The plain file is completed by the override, and every other file by the plain one.
                let more = if plain(&name) { of(over) } else { of(base) };
                self.service(file, &dir, service, own, more);
            }
        }
    }

    fn service(&mut self, file: &str, dir: &str, service: &str, own: &Node, more: Option<Node>) {
        let known = |p: &Self, t: &str| fill(t, &|n| p.variable(dir, n, None));
        let s = Node::Map([own.map(), more.as_ref().map_or(&[], |m| m.map())].concat());
        let mut env = Vars::new();
        for part in more.iter().chain([own]) {
            match part.get("environment") {
                Some(n @ Node::Map(_)) => {
                    env.extend(n.merged().into_iter().map(|(k, v)| (k.to_string(), known(self, v.text().unwrap_or("")))))
                }
                Some(Node::List(l)) => {
                    env.extend(l.iter().filter_map(|n| n.text()?.split_once('=')).map(|(k, v)| (k.to_string(), known(self, v))))
                }
                _ => {}
            }
        }
        let mut files = vec![];
        s.get("env_file").into_iter().for_each(|n| n.flat("", &mut files));
        let mut given = Vars::new();
        for (_, f) in files.iter().filter(|(n, _)| !n.ends_with("required")) {
            let path = format!("{dir}/{}", known(self, f).trim_start_matches("./"));
            let path = path.trim_start_matches('/');
            // It can have any name, such as `.envs/.local/.postgres`, but it has to lie in the project.
            let read_it = || {
                let whole = self.top.join(path).canonicalize().ok().filter(|p| p.starts_with(&self.top))?;
                Some(env_file(&read(&whole)?, &self.outside).into_iter().map(|v| (v.name, v.value)).collect())
            };
            given.extend(self.env_files.get(path).cloned().or_else(read_it).unwrap_or_default());
        }
        given.extend(env.clone());
        match self.given.get_mut(service) {
            Some(before) => {
                let differ: Vec<String> = before.keys().chain(given.keys()).filter(|k| before.get(*k) != given.get(*k)).cloned().collect();
                differ.into_iter().for_each(|k| {
                    before.insert(k.clone(), format!("${{{k}}}"));
                });
            }
            None => {
                self.given.insert(service.to_string(), given.clone());
            }
        }
        let image = known(self, s.at("image").unwrap_or(""));
        // The last part of an image's name says what it is. The rest is only where it comes from.
        let mut parts = image.rsplit('/');
        let last = parts.next().unwrap_or("").split([':', '@']).next().unwrap_or("").to_string();
        // Microsoft's is called `mssql/server`.
        let image = if last == "server" { parts.next().unwrap_or("").to_string() } else { last };
        let helper = ["exporter", "admin", "commander", "express", "insight", "backup", "proxy", "bouncer", "studio"]
            .iter()
            .any(|w| image.contains(w));
        // A container that only runs a database's own command for a moment, such as `psql`, is no server.
        let mut said = vec![];
        ["command", "entrypoint"].iter().filter_map(|n| s.get(n)).for_each(|n| n.flat("", &mut said));
        let once = ["psql", "createdb", "pg_dump", "pg_restore", "pg_isready", "redis-cli", "mysql ", "mongosh"];
        let client = once.iter().any(|c| said.iter().any(|t| t.1.contains(c)));
        // An image that the project builds itself has no telling name, but the settings of the database's own image give it away.
        let built = s.get("build").is_some() && s.get("ports").is_some();
        let by_settings =
            [("POSTGRES_PASSWORD", Kind::Postgres), ("MYSQL_ROOT_PASSWORD", Kind::MySql), ("MARIADB_ROOT_PASSWORD", Kind::MySql)];
        // Settings that several services share say nothing about which of them is the database.
        let own_env = own.get("environment").map_or(&[][..], |e| e.map());
        let says = |n: &str| env.contains_key(n) && !(own_env.iter().any(|(k, _)| k == "<<") && !own_env.iter().any(|(k, _)| k == n));
        let by_env = || by_settings.iter().find(|(n, _)| built && says(n)).map(|b| b.1);
        let Some(kind) = Kind::from_word(&image).or_else(by_env).filter(|k| !helper && !client && !k.is_file()) else {
            // An app names the databases that it uses.
            for (name, address) in databases_in(&env) {
                self.add(address, file.to_string(), &format!("{service}.{name}"), None);
            }
            return;
        };
        // What a file beside it says counts for the container as well.
        let env = given;
        // A setting that is there but can't be filled in is not the same as one that isn't there.
        let of = |all: &[&str]| {
            all.iter().find_map(|n| env.get(*n)).filter(|v| !v.is_empty()).map(|v| if is_open(v) { String::new() } else { v.clone() })
        };
        let (user, password, database) = match kind {
            Kind::Postgres => {
                let user = of(&["POSTGRES_USER", "POSTGRESQL_USERNAME"]).unwrap_or("postgres".into());
                let database = of(&["POSTGRES_DB", "POSTGRESQL_DATABASE"]).unwrap_or(user.clone());
                (Some(user), of(&["POSTGRES_PASSWORD", "POSTGRESQL_PASSWORD"]), database)
            }
            Kind::MySql => match of(&["MYSQL_USER", "MARIADB_USER"]) {
                Some(u) => {
                    (Some(u), of(&["MYSQL_PASSWORD", "MARIADB_PASSWORD"]), of(&["MYSQL_DATABASE", "MARIADB_DATABASE"]).unwrap_or_default())
                }
                None => (
                    Some("root".into()),
                    of(&["MYSQL_ROOT_PASSWORD", "MARIADB_ROOT_PASSWORD"]),
                    of(&["MYSQL_DATABASE", "MARIADB_DATABASE"]).unwrap_or_default(),
                ),
            },
            Kind::Mongo => (
                of(&["MONGO_INITDB_ROOT_USERNAME"]),
                of(&["MONGO_INITDB_ROOT_PASSWORD"]),
                of(&["MONGO_INITDB_DATABASE"]).unwrap_or_default(),
            ),
            _ => (None, None, String::new()),
        };
        let ports = s.get("ports").map(|p| p.list().to_vec()).unwrap_or_default();
        // `command: mariadbd --port=4001`
        let mut said = vec![];
        ["command", "entrypoint"].iter().filter_map(|n| s.get(n)).for_each(|n| n.flat("", &mut said));
        let said = said.into_iter().map(|w| known(self, &w.1)).collect::<Vec<_>>().join(" ");
        let own_port = said
            .split_once("--port")
            .and_then(|(_, r)| r.trim_start_matches(['=', ' ']).split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
        let listens: u16 = own_port.unwrap_or(kind.port());
        let outside = ports.iter().find_map(|p| {
            let (out, inside) = match p {
                Node::Text(t) => {
                    let t = known(self, t);
                    let (rest, inside) = t.rsplit_once(':')?;
                    (rest.rsplit(':').next()?.to_string(), inside.split('/').next()?.to_string())
                }
                n => (known(self, n.at("published")?), known(self, n.at("target")?)),
            };
            (inside.parse() == Ok(listens)).then(|| out.parse::<u16>().ok()).flatten().filter(|p| *p > 0)
        });
        // Without a port of this computer, only the project's other services reach it, by its name.
        let (host, port) = match outside {
            Some(port) => ("localhost", port),
            None => (service, kind.port()),
        };
        let address = Address::from_parts(kind, host, Some(&port.to_string()), &database, user.as_deref(), password.as_deref());
        let stage = stage_of(file).map(String::from);
        self.finds.push(Find {
            address,
            file: file.to_string(),
            name: format!("services.{service}"),
            stage,
            service: Some(service.to_string()),
            code: false,
        });
    }

    /// Settings such as `DB_HOST` don't always say which kind of database is meant. If the project only knows one kind, it is that one.
    fn kinds(&mut self) {
        let sql = [Kind::Postgres, Kind::MySql, Kind::SqlServer];
        let mut known: Vec<Kind> = self.finds.iter().map(|f| f.address.kind).filter(|k| sql.contains(k)).collect();
        known.sort();
        known.dedup();
        // WordPress takes MySQL or MariaDB, and nothing else.
        if known.is_empty() && self.wordpress {
            known.push(Kind::MySql);
        }
        let [kind] = known[..] else { return };
        for f in self.finds.iter_mut().filter(|f| f.address.kind == Kind::Unknown) {
            f.address.kind = kind;
            let servers = f.address.servers();
            if servers.len() > 1 {
                let known = |(h, p): (String, u16)| (h, if p == 0 { kind.port() } else { p });
                f.address = f.address.on(&servers.into_iter().map(known).collect::<Vec<_>>(), &[]);
            }
            if let At::Host(_, port) = &mut f.address.at
                && *port == 0
            {
                *port = kind.port();
            }
        }
    }

    fn prisma(&mut self, file: &str, text: &str) {
        let text = without_comments(text, "//");
        let code = file.contains("prisma.config.");
        let block = if code { text.as_str() } else { text.split("datasource ").nth(1).and_then(|t| t.split_once('}')).map_or("", |t| t.0) };
        if let Some(mut url) = said_in_code(block, "url") {
            let env_file = if code { self.env_file_of(&text, file) } else { None };
            if code {
                let own = places(&text, block, "url").swap_remove(0).1.unwrap_or(UNREAD.into());
                let open =
                    is_filled_later(&text, &["url"]) || text.contains("datasource.") || env_file.as_ref().is_some_and(|f| f.contains('$'));
                let several = branches(written_in_code(block, "url").unwrap_or("")).is_some();
                url = if open || several || writes(&text, "url") > 1 { UNREAD.into() } else { own };
            }
            let kind = in_code(block, "provider").and_then(|p| Kind::from_word(&p));
            self.tool(Tool { tool: "prisma", file: file.into(), kind, url: Some(url), env_file, ..Tool::default() }, "url");
            // What changes the structure goes this way, past a pooler.
            if let Some(url) = said_in_code(block, "directUrl") {
                self.tool(Tool { tool: "prisma", file: file.into(), kind, url: Some(url), ..Tool::default() }, "directUrl");
            }
        } else if block.contains("provider") {
            self.tools.push(Tool { tool: "prisma", file: file.into(), url: Some("${DATABASE_URL}".into()), ..Tool::default() });
        }
    }

    fn drizzle(&mut self, file: &str, text: &str) {
        let text = without_texts(text, "//");
        let kind = in_code(&text, "dialect").or(in_code(&text, "driver")).and_then(|d| Kind::from_word(&d));
        // `config({ path: ".env.production" })` decides which file the address comes from.
        let env_file = self.env_file_of(&text, file);
        let hidden = env_file.as_ref().is_some_and(|f| f.contains('$'));
        let tool = Tool { tool: "drizzle", file: file.into(), env_file, kind, ..parts(&text) };
        let name = ["url", "connectionString"].into_iter().find(|n| written_in_code(&text, n).is_some());
        // Several objects with a place, or one that is changed later: nobody knows which one is taken.
        let many =
            |n: &str| read_code(&text).entries.iter().filter(|e| e.name == n).map(|e| e.value.clone()).collect::<BTreeSet<_>>().len() > 1;
        let two = text.matches("defineConfig(").count() > 1
            || text.contains(".dbCredentials")
            || name.is_some_and(|n| many(n) && branches(written_in_code(&text, n).unwrap_or("")).is_none());
        let later = two || name.is_some_and(|n| is_filled_later(&text, &[n]));
        for (stage, url) in name.map_or(vec![(None, None)], |n| places(&text, &text, n)) {
            let url = if later || hidden { Some(UNREAD.into()) } else { url };
            self.tool(Tool { stage: stage.map(String::from), url, ..tool.clone() }, "dbCredentials");
        }
    }

    fn rails(&mut self, file: &str, text: &str) {
        // `<%= ENV.fetch("DB_HOST") { "localhost" } %>` is code inside of the YAML.
        let (mut plain, mut rest) = (String::new(), text);
        while let Some((before, code)) = rest.split_once("<%") {
            let (code, after) = code.split_once("%>").unwrap_or((code, ""));
            plain += before;
            if let Some(code) = code.strip_prefix('=') {
                plain += &if code.contains("ENV") { code_value(code).unwrap_or("${?}".into()) } else { "${?}".into() };
            }
            rest = after;
        }
        plain += rest;
        let read = |stage: &str, n: &Node| {
            // The same setting twice stands in an `<% if %>`, and only the program knows which one counts.
            let of = |k: &str| {
                let all = n.all_of(k);
                n.at(k).map(|v| if all.windows(2).any(|w| w[0] != w[1]) { "${?}".into() } else { v.to_string() })
            };
            // The database's own library knows the place by this name.
            let named = ["service", "default_file", "default_group"].iter().any(|k| n.get(k).is_some());
            (of("adapter").is_some() || of("url").is_some()).then(|| Tool {
                tool: "rails",
                file: file.into(),
                stage: Some(stage.into()),
                kind: of("adapter").and_then(|a| Kind::from_word(&a)),
                url: of("url"),
                host: of("host").or(of("socket")).or(named.then(|| "${?}".into())),
                port: of("port"),
                database: of("database"),
                user: of("username"),
                password: of("password"),
                ..Tool::default()
            })
        };
        let Some(all) = yaml(&plain).into_iter().next() else { return };
        for (stage, section) in all.map().iter().filter(|(s, _)| s != "default") {
            // With several databases, each has a section of its own inside.
            match read(stage, section) {
                Some(t) => self.tool(t, stage),
                None => section
                    .map()
                    .iter()
                    .filter_map(|(name, n)| Some((name, read(stage, n)?)))
                    .for_each(|(name, t)| self.tool(t, &format!("{stage}.{name}"))),
            }
        }
    }

    fn spring(&mut self, file: &str, text: &str) {
        let mut all = vec![];
        if file.ends_with(".properties") {
            let lines = text.lines().map(str::trim).filter(|l| !l.starts_with(['#', '!']));
            all.extend(lines.filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())));
        } else {
            yaml(text).iter().for_each(|d| d.flat("", &mut all));
        }
        let of = |end: &str| all.iter().find(|(k, _)| k.ends_with(end)).map(|(_, v)| v.clone());
        let here = |n: &str| all.iter().find(|(k, _)| k == n && k.contains('.')).map(|(_, v)| v.clone());
        for (name, value) in all.iter().filter(|(k, _)| k.to_lowercase().ends_with("url") || k.ends_with(".uri")) {
            let value =
                if value.contains("${") { &with_places(value, &|n| here(n).or_else(|| self.variable("", n, None)), &here) } else { value };
            let user = of("datasource.username");
            self.tool(Tool { tool: "spring", file: file.into(), url: Some(value.clone()), user, ..Tool::default() }, name);
        }
        if let Some(host) = of("redis.host") {
            self.tool(
                Tool {
                    tool: "spring",
                    file: file.into(),
                    kind: Some(Kind::Redis),
                    host: Some(host),
                    port: of("redis.port"),
                    ..Tool::default()
                },
                "redis",
            );
        }
    }

    fn dotnet(&mut self, file: &str, text: &str) {
        let text = without_comments(text, "//");
        let Ok(all) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { return };
        for (name, value) in all.get("ConnectionStrings").and_then(|c| c.as_object()).into_iter().flatten() {
            if let Some(v) = value.as_str() {
                // `appsettings.Production.json`
                let own = file.rsplit('/').next().unwrap_or(file);
                let stage = own.strip_prefix("appsettings.").and_then(|f| f.strip_suffix(".json")).map(str::to_lowercase);
                self.tool(Tool { tool: "dotnet", file: file.into(), url: Some(v.into()), stage, ..Tool::default() }, name);
            }
        }
    }

    fn alembic(&mut self, file: &str, text: &str) {
        let url = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with(['#', ';']))
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == "sqlalchemy.url");
        if let Some((_, url)) = url {
            self.tool(
                Tool { tool: "alembic", file: file.into(), url: Some(url.trim().replace("%%", "%")), ..Tool::default() },
                "sqlalchemy.url",
            );
        }
    }

    /// `alembic/env.py`: `config.set_main_option("sqlalchemy.url", …)` counts more than what `alembic.ini` says.
    fn alembic_env(&mut self, file: &str, text: &str) {
        let text = without_comments(text, "#");
        let sets = |c: &&str| c.trim_start().trim_start_matches(['"', '\'']).starts_with("sqlalchemy.url");
        let value = |c: &str| {
            let code = c.split_once(',').map_or("", |c| one_value(c.1));
            code_value(code.trim().split(".replace(").next().unwrap_or("")).unwrap_or(UNREAD.into())
        };
        let mut all: Vec<String> = text.split("set_main_option(").skip(1).filter(sets).take(21).map(value).collect();
        let many = all.len() > 20;
        all.dedup();
        if all.is_empty() {
            return;
        }
        // If it is set several times, something decides between them, and each of them counts.
        if many || all.len() > 1 && all.iter().any(|u| u == UNREAD) {
            self.doubt(file);
        }
        let dir = file.rsplit_once('/').map_or("", |f| f.0);
        self.tools.retain(|t| t.tool != "alembic" || !dir.starts_with(t.file.rsplit_once('/').map_or("", |f| f.0)));
        for url in all {
            self.tool(Tool { tool: "alembic", file: file.into(), url: Some(url), ..Tool::default() }, "sqlalchemy.url");
        }
    }

    fn django(&mut self, file: &str, text: &str) {
        let text = without_comments(text, "#");
        // Each database is a block of its own with an `ENGINE`, wherever it stands in the file.
        for line in text.lines().filter(|l| l.contains(" import ") && (l.contains('*') || l.contains("DATABASES"))) {
            let Some(from) = line.trim().strip_prefix("from ").and_then(|l| l.split_once(" import ")).map(|l| l.0.trim()) else { continue };
            let up = from.chars().take_while(|c| *c == '.').count();
            let mut dir: Vec<&str> = file.split('/').collect();
            dir.truncate(dir.len().saturating_sub(up));
            let path = from[up..].replace('.', "/");
            let path =
                if up == 0 { path } else { dir.into_iter().chain([path.as_str()]).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/") };
            self.takes.entry(file.to_string()).or_default().push(path);
        }
        // More than a few of them are no settings.
        for (i, _) in text.match_indices("ENGINE").take(500) {
            let Some(block) = opening(&text[..i]).and_then(|start| braces(&text[start..])) else { continue };
            let Some(kind) = in_code(block, "ENGINE").and_then(|e| Kind::from_word(&e)).filter(|k| *k != Kind::Redis) else { continue };
            let said = |n: &str| places(&text, block, n).swap_remove(0).1;
            let of = |n: &str| said(n).filter(|v| v != "${}");
            for (stage, host) in places(&text, block, "HOST") {
                // `**far` behind it, or without it, says another place.
                let rest = block.rfind("**").is_some_and(|r| block.find("HOST").is_none_or(|h| h < r));
                // A service or a file of the database's own library says it as well.
                let rest =
                    rest || kind != Kind::Sqlite && ["'service'", "\"service\"", "read_default_file"].iter().any(|w| block.contains(w));
                let host = if rest { Some(UNREAD.into()) } else { host };
                let host = host.filter(|h| !h.is_empty()).or((kind != Kind::Sqlite).then(|| "localhost".into()));
                let (stage, port) = (stage.map(String::from), said("PORT"));
                // Where a file lies can be put together in many ways, and its name comes last.
                let last = || written_in_code(block, "NAME")?.rsplit(['"', '\'']).nth(1).map(String::from);
                let database = of("NAME").or_else(|| last().filter(|_| kind.is_file()));
                let tool = Tool { tool: "django", file: file.into(), stage, kind: Some(kind), host, port, database, ..Tool::default() };
                self.tool(Tool { user: of("USER"), password: of("PASSWORD"), ..tool }, "DATABASES");
            }
        }
        // `DATABASES['default']['HOST'] = …`, `DATABASES['default'].update(HOST=…)`
        // Any other way to reach them can change them as well: `db = DATABASES['default']`, `for db in DATABASES.values()`.
        let asks = ["dj_database_url.", "env.db", "env.dj_db_url"];
        let opens = |l: &str| {
            let Some((before, after)) = l.split_once("DATABASES") else { return false };
            let sets = |t: &str| t.split_once('=').is_some_and(|(b, v)| !v.starts_with('=') && !b.ends_with(['!', '<', '>', '=']));
            let value = after.split_once('=').map_or("", |v| v.1.trim_start());
            let whole = after.trim_start().starts_with(['=', ':'])
                || after.ends_with("['default'] = ")
                || after.matches('[').count() == 1 && sets(after);
            let known = value.starts_with('{') || asks.iter().any(|a| value.contains(a)) || value.is_empty();
            before.trim_end().ends_with('=')
                || before.contains(" in ")
                || after.contains(".update(") && !after.contains("HOST") && !asks.iter().any(|a| after.contains(a))
                || whole && !known
        };
        let is_open = text.lines().filter(|l| l.contains("DATABASES") && !l.contains(" import ")).take(500).any(opens);
        if is_open {
            let first = |t: &&Tool| t.tool == "django" && t.file == file && t.kind.is_some_and(|k| !k.is_file());
            if let Some(before) = self.tools.iter().find(first).cloned() {
                self.tool(Tool { host: Some(UNREAD.into()), stage: None, ..before }, "DATABASES");
            }
        }
        for (i, _) in text.match_indices("DATABASES").take(50) {
            let line = one_value(&text[i..]);
            let changes = line.contains(".update(") || line.starts_with("DATABASES[");
            let own = ["[\"HOST\"]", "['HOST']", "[\"PORT\"]", "['PORT']"].iter().find_map(|h| line.split_once(h));
            let said =
                own.and_then(|o| o.1.trim_start().strip_prefix('=')).or_else(|| written_in_code(line.split_once(".update(")?.1, "HOST"));
            if let Some(code) = said.filter(|_| changes) {
                let host = code_value(code).filter(|_| !line.contains("PORT")).unwrap_or(UNREAD.into());
                let first = |t: &Tool| t.tool == "django" && t.file == file && t.kind.is_some_and(|k| !k.is_file());
                if let Some(before) = self.tools.iter().find(|t| first(t)).cloned() {
                    self.tool(Tool { host: Some(host), stage: None, ..before }, "DATABASES");
                }
            }
        }
        // `env.db("DATABASE_URL", default="postgres://…")` and its relatives name a variable, an address or both.
        for ask in ["dj_database_url.config(", "dj_database_url.parse(", "env.db(", "env.db_url(", "env.dj_db_url("] {
            for (i, _) in text.match_indices(ask).take(50) {
                let inside = text[i + ask.len()..].split_once("\n\n").map_or(&text[i + ask.len()..], |t| t.0);
                let first = inside.trim_start().strip_prefix(['"', '\'']).and_then(|t| t.split(['"', '\'']).next()).unwrap_or("");
                // `config(env="ORCHARD_URL")`, `parse(os.environ["ORCHARD_URL"])`
                let args = one_value(inside.trim_start());
                let env = Some(args).filter(|a| a.starts_with("env")).and_then(|a| in_code(a, "env"));
                let parsed = (ask.contains(".parse(") && first.is_empty()).then(|| code_value(args).unwrap_or(UNREAD.into()));
                let name = env.unwrap_or(if first.is_empty() || first.contains(':') { "DATABASE_URL".into() } else { first.into() });
                let address = Some(first.to_string()).filter(|f| f.contains("://"));
                let otherwise = address.or_else(|| in_code(inside, "default").filter(|d| d.contains("://")));
                let url = parsed.unwrap_or_else(|| otherwise.map_or(format!("${{{name}}}"), |d| format!("${{{name}:-{d}}}")));
                self.tool(Tool { tool: "django", file: file.into(), url: Some(url), ..Tool::default() }, "DATABASES");
            }
        }
    }

    /// Elixir: `config :orchard, Orchard.Repo, hostname: "localhost", …`
    fn ecto(&mut self, file: &str, text: &str) {
        let text = without_comments(text, "#").replace("config(:", "config :");
        let env = |code: &str| code_value(one_value(code)).filter(|v| v.starts_with("${"));
        let names: std::cell::RefCell<BTreeMap<String, Option<String>>> = Default::default();
        // `hostname: "localhost"`, `hostname: host` with `host = System.get_env("DB_HOST") || "localhost"` before it.
        let value = |block: &str, name: &str| {
            let code = written_in_code(block, name)?;
            if let Some(own) = code_value(code) {
                return Some(own);
            }
            if !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()) {
                return Some(code.to_string());
            }
            let is_word = !code.is_empty() && code.chars().all(|c| c.is_alphanumeric() || c == '_');
            // Each name is looked up once, however many blocks ask it.
            if is_word && !names.borrow().contains_key(code) {
                let all = assigned(&text, code);
                let one = if all.len() == 1 { env(all[0]) } else { None };
                names.borrow_mut().insert(code.to_string(), one);
            }
            names.borrow().get(code).cloned().flatten().or(Some(UNREAD.to_string()))
        };
        // `"orchard_test#{System.get_env("MIX_TEST_PARTITION")}"` is `orchard_test` as long as nobody sets the variable.
        // `config_env()` is known, and what else a program puts into a name isn't.
        let database = |block: &str, stage: Option<&str>| {
            let own = written_in_code(block, "database")?.strip_prefix('"')?;
            let (name, more) = own.split_once("#{").unwrap_or((own.split('"').next()?, ""));
            match more {
                "" => Some(name.to_string()),
                m if m.starts_with("config_env()}") || m.starts_with("Mix.env()}") || m.starts_with("Mix.env}") => {
                    Some(format!("{name}{}{}", stage?, m.split_once('}')?.1.split('"').next()?))
                }
                m if m.contains("get_env(") => Some(name.to_string()),
                _ => None,
            }
        };
        // `dev.exs`, and `dev.secret.exs` that it takes in. `runtime.exs` is mostly only for production, and says so.
        let own = file.rsplit('/').next().and_then(|n| n.split('.').next()).unwrap_or("");
        let stages: Vec<Option<String>> = match own {
            "config" => vec![None],
            "runtime" if text.contains(":prod") => vec![Some("prod".into())],
            "runtime" => vec![None],
            own => vec![Some(own.to_string())],
        };
        let blocks = text.split("config :").skip(1).filter(|b| b.lines().next().is_some_and(|l| l.contains("Repo"))).take(2_000);
        for (stage, block) in stages.iter().flat_map(|s| blocks.clone().map(move |b| (s, b))) {
            let url = value(block, "url");
            let said = value(block, "hostname");
            // `config :orchard, Orchard.Repo, Place.options()`
            let call = block.lines().next().and_then(|l| l.split_once("Repo,")).map_or("", |l| l.1.trim());
            // `config :orchard, Orchard.Repo, [database: "orchard"] ++ place`
            if !call.is_empty() && !block.contains(": ") || block.contains("++") {
                let (kind, host) = (Some(Kind::Postgres), Some(UNREAD.into()));
                self.tool(
                    Tool {
                        tool: "ecto",
                        file: file.into(),
                        stage: stage.clone(),
                        kind,
                        host,
                        database: database(&text, stage.as_deref()),
                        ..Tool::default()
                    },
                    "Repo",
                );
                continue;
            }
            // The settings for all uses leave the place to those for one.
            let base = stage.is_none() && said.is_none();
            let host = said.clone().or_else(|| url.is_none().then(|| if base { UNREAD } else { "localhost" }.to_string()));
            let kind = if block.contains("MyXQL") { Kind::MySql } else { Kind::Postgres };
            let tool = Tool {
                tool: "ecto",
                file: file.into(),
                stage: stage.clone(),
                kind: Some(kind),
                url,
                host,
                port: value(block, "port"),
                database: database(block, stage.as_deref()).or_else(|| database(&text, stage.as_deref())),
                user: value(block, "username"),
                password: value(block, "password"),
                ..Tool::default()
            };
            // Those for one use say the rest.
            if stage.is_none() && tool.database.is_none() && tool.url.is_none() && written_in_code(block, "database").is_some() {
                self.tools.push(tool);
            } else if tool.url.is_some() || said.is_some() || !base && written_in_code(block, "database").is_some() {
                self.tool(tool, "Repo");
            }
        }
    }

    fn knex(&mut self, file: &str, text: &str) {
        let text = without_comments(text, "//");
        let stages = ["development", "test", "staging", "production"];
        // `development: { … }`, `'development': { … }`
        let starts = |s: &str| {
            let quoted = [format!("'{s}':"), format!("\"{s}\":"), format!("{s}:")];
            quoted.iter().find_map(|q| text.find(q.as_str()).map(|i| (i, i + q.len())))
        };
        let env_file = self.env_file_of(&text, file);
        let mut all: Vec<(Option<&str>, &str)> = vec![];
        for stage in stages {
            let Some((_, from)) = starts(stage) else { continue };
            let end = stages.iter().filter_map(|s| starts(s)).map(|s| s.0).filter(|i| *i > from).min().unwrap_or(text.len());
            all.push((Some(stage), &text[from..end]));
        }
        // One for everything.
        if all.is_empty() && text.contains("client") {
            all.push((None, &text));
        }
        for (stage, block) in all {
            let kind = in_code(block, "client").and_then(|c| Kind::from_word(&c));
            let is_object = |c: &str| c.starts_with(['{', '(']) || c.starts_with("async");
            let connection = written_in_code(block, "connection").filter(|c| !is_object(c));
            // `{ client: "pg", connection }`
            let bare = block.contains("connection") && written_in_code(block, "connection").is_none();
            let url = said_in_code(block, "connectionString").or(connection.map(|c| code_value(c).unwrap_or(UNREAD.into())));
            let url = url.or(bare.then(|| UNREAD.into()));
            // What is only known by a name, or changed later, isn't known.
            let other = stage
                .is_some_and(|s| [format!(".{s}"), format!("['{s}']"), format!("[\"{s}\"]")].iter().any(|n| text.contains(n.as_str())));
            let later = other || [".connection.", ".connection=", ".connection ="].iter().any(|h| text.contains(h));
            let mut tool = Tool {
                tool: "knex",
                file: file.into(),
                stage: stage.map(String::from),
                kind,
                url,
                env_file: env_file.clone(),
                ..parts(block)
            };
            // `socketPath: "/cloudsql/…"` counts more than a host.
            if let Some(socket) = said_in_code(block, "socketPath") {
                tool.host = Some(socket);
            }
            if later || env_file.as_ref().is_some_and(|f| f.contains('$')) {
                (tool.host, tool.url) = (Some(UNREAD.into()), None);
            }
            let stage = stage.unwrap_or("connection");
            self.tool(tool, stage);
        }
    }

    fn sequelize(&mut self, file: &str, text: &str) {
        let Ok(serde_json::Value::Object(all)) = serde_json::from_str(text) else { return };
        // `"use_env_variable": "ORCHARD_URL"`
        self.asked.extend(super::program::variables(text).map(String::from));
        for (stage, one) in all.iter().filter(|(_, o)| o.get("dialect").is_some()) {
            let of = |n: &str| one.get(n).map(|v| v.as_str().map_or(v.to_string(), String::from)).filter(|v| v != "null");
            let url = of("use_env_variable").map(|v| format!("${{{v}}}")).or_else(|| of("url"));
            // `"replication": { "write": { "host": … } }`, and a socket that counts more than a host.
            let write = one.pointer("/replication/write/host").and_then(|h| h.as_str());
            let socket = one.pointer("/dialectOptions/socketPath").and_then(|h| h.as_str());
            let place = socket.or(write).map(String::from).or_else(|| one.get("replication").map(|_| UNREAD.to_string()));
            let kind = of("dialect").and_then(|d| Kind::from_word(&d));
            let database = if kind == Some(Kind::Sqlite) { of("storage") } else { of("database") };
            let tool = Tool {
                tool: "sequelize",
                file: file.into(),
                stage: Some(stage.clone()),
                kind,
                url,
                host: place.or_else(|| of("host")),
                port: of("port"),
                database,
                user: of("username"),
                password: of("password"),
                env_file: None,
            };
            self.tool(tool, stage);
        }
    }
}

/// What a setting of a block can be, and in which part of the settings, if the code decides that. `HOST: DB_HOST` is looked up where the name
/// gets its value. What can't be read is a variable without a name, and what isn't there is none.
fn places(text: &str, block: &str, name: &str) -> Vec<(Option<&'static str>, Option<String>)> {
    let Some(mut code) = written_in_code(block, name) else { return vec![(None, None)] };
    if !code.is_empty()
        && code.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !code.starts_with(|c: char| c.is_ascii_digit())
        && code != "None"
    {
        // One that gets several values depends on something, and one that other code gives a value is only known there.
        let mut all = assigned(text, code);
        code = if all.len() == 1 && writes(text, code) == 1 { all.remove(0) } else { "?" };
    }
    let one = |c: &str| match c {
        "" | "None" | "null" | "undefined" => None,
        c if c.bytes().all(|b| b.is_ascii_digit()) => Some(c.into()),
        c => Some(code_value(c).or_else(|| path_of(c).filter(|_| name == "NAME")).unwrap_or(UNREAD.into())),
    };
    match branches(code) {
        Some((first, a, b)) => {
            let part = |production: Option<bool>| production.map(|p| if p { "production" } else { "development" });
            vec![(part(first), one(a)), (part(first.map(|f| !f)), one(b))]
        }
        None => vec![(None, one(code))],
    }
}
/// How often a name gets a value, in whatever way: `a = …`, `a += …`, `a, b = …`, `if x: a = …`, `from places import a`.
fn writes(text: &str, name: &str) -> usize {
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    let whole = |i: usize| !text[..i].ends_with(is_name) && !text[i + name.len()..].starts_with(is_name);
    let is_write = |i: usize| {
        let before = text[..i].rsplit('\n').next().unwrap_or("");
        let after = text[i + name.len()..].lines().next().unwrap_or("").trim_start().trim_start_matches([']', '}', ')']).trim_start();
        let sets = |a: &str| a.starts_with('=') && !a.starts_with("==") && !a.starts_with("=>");
        // `a, b = …` and `[a, b] = …`, but not `f(a, b=1)`.
        let several = || {
            after.starts_with(',')
                && !before.contains('(')
                && after.split_once('=').is_some_and(|(n, v)| n.chars().all(|c| is_name(c) || ", ]})".contains(c)) && !v.starts_with('='))
        };
        let typed = || {
            after
                .strip_prefix(':')
                .is_some_and(|t| t.split_once('=').is_some_and(|(k, v)| k.trim().chars().all(is_name) && !v.starts_with(['=', '>'])))
        };
        before.trim_start().starts_with("from ") && before.contains(" import ")
            || before.trim_start().starts_with("import ")
            || sets(after)
            || !after.starts_with("=")
                && after.len() > 1
                && after.is_char_boundary(1)
                && sets(&after[1..])
                && "+-|?&.".contains(&after[..1])
            || several()
            || typed()
    };
    text.match_indices(name).take(200).filter(|(i, _)| whole(*i) && is_write(*i)).count()
}
/// Every value that a name gets in code: `DB_HOST = …`, `const url = …`
fn assigned<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let starts = text.match_indices(name).filter(|(i, _)| {
        let line = text[..*i].rsplit('\n').next().unwrap_or("").trim();
        ["", "const", "let", "var", "export const", "export let"].contains(&line)
    });
    let value = |i: usize| text[i + name.len()..].trim_start().strip_prefix('=').filter(|v| !v.starts_with('='));
    starts.filter_map(|(i, _)| value(i)).map(|v| one_value(v.trim_start()).trim()).collect()
}

/// Where the bracket begins that is still open at the end of this text.
fn opening(text: &str) -> Option<usize> {
    let mut deep = 0;
    text.char_indices()
        .rev()
        .take(20_000)
        .find(|(_, c)| {
            deep += i32::from(*c == '{') - i32::from(*c == '}');
            deep == 1
        })
        .map(|(i, _)| i)
}
/// The text from an opening bracket to the one that closes it.
pub(crate) fn braces(text: &str) -> Option<&str> {
    let mut deep = 0;
    let end = text.char_indices().find(|(_, c)| {
        deep += i32::from(*c == '{') - i32::from(*c == '}');
        deep == 0
    });
    end.map(|(i, _)| &text[..i])
}

/// `${orchard.place:localhost}`, if the same file says what `orchard.place` is. Everything else as it was.
fn with_places(value: &str, known: &dyn Fn(&str) -> Option<String>, here: &dyn Fn(&str) -> Option<String>) -> String {
    let names = value.split("${").skip(1).filter_map(|p| p.split([':', '}']).next());
    if names.into_iter().any(|n| here(n).is_some()) { fill(value, known) } else { value.to_string() }
}
/// `config({ path: ".env.production" })` decides which file the variables come from. `${}` if it depends on something.
/// An address, or what .NET calls a connection string: `Host=…;Database=…`.
pub fn address_of(text: &str) -> Option<Address> {
    // With two names for the server, nobody knows which one wins.
    let names = ["host", "server", "datasource", "address", "addr", "networkaddress", "failoverpartner"];
    let is_name = |p: &&str| p.split_once('=').is_some_and(|(k, _)| names.contains(&k.replace(' ', "").to_ascii_lowercase().as_str()));
    Address::read(text).or_else(|| words(text, None).filter(|_| text.split(';').filter(is_name).count() == 1))
}
/// Whether something is filled in from elsewhere behind the address, which then counts more.
fn is_filled_later(code: &str, names: &[&str]) -> bool {
    let all = read_code(code).entries;
    let last = |n: &[&str]| all.iter().rposition(|e| n.contains(&e.name.as_str()));
    last(&[REST]).is_some_and(|r| last(names).is_some_and(|u| u < r))
}
/// Host, port and the rest, as code writes them. What is there and can't be read, or has several values, says so.
fn parts(code: &str) -> Tool {
    let all = read_code(code).entries;
    let of = |names: &[&str]| {
        let mut said =
            names.iter().map(|n| all.iter().filter(|e| e.name == *n).map(|e| &e.value).collect::<Vec<_>>()).find(|v| !v.is_empty())?;
        said.dedup();
        Some(if said.len() == 1 { said[0].clone() } else { UNREAD.to_string() })
    };
    // What is filled in from elsewhere can name the place, or another one than what stands before it.
    let place = |n: &[&str]| all.iter().rposition(|e| n.contains(&e.name.as_str()));
    let open = place(&[REST]).is_some_and(|r| place(&["host", "server"]).is_none_or(|h| h < r));
    // `get host() { … }`
    let open = open || code.contains("get host");
    let host = if open { Some(UNREAD.to_string()) } else { of(&["host", "server"]) };
    Tool {
        host,
        port: of(&["port"]),
        database: of(&["database", "filename"]).filter(|d| d != UNREAD),
        user: of(&["user"]),
        password: of(&["password"]),
        ..Tool::default()
    }
}

/// Takes out comments, but not the slashes in `postgres://`.
pub(crate) fn without_comments(text: &str, mark: &str) -> String {
    let cut = |line: &str| {
        let end = line.match_indices(mark).map(|(i, _)| i).find(|i| {
            let before = &line[..*i];
            !before.ends_with(':') && ['"', '\'', '`'].iter().all(|q| before.matches(*q).count() % 2 == 0)
        });
        line[..end.unwrap_or(line.len())].to_string()
    };
    text.lines().map(cut).collect::<Vec<_>>().join("\n")
}

/// ClickHouse speaks HTTP, so its programs take a web address such as `CLICKHOUSE_URL=http://localhost:8123`. The rest stands around it.
fn clickhouse_at(name: &str, value: &str, vars: &Vars) -> Option<Address> {
    let front = &name[..name.find("CLICKHOUSE")? + "CLICKHOUSE".len()];
    let (secure, rest) = value.strip_prefix("https://").map(|r| (true, r)).or_else(|| value.strip_prefix("http://").map(|r| (false, r)))?;
    let read = |t: &str| Address::read(t);
    // As a web address means it, whatever the usual port of ClickHouse is.
    let a = read(&format!("clickhouse://{rest}"))?;
    let hosts = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let port = hosts
        .rsplit_once(':')
        .filter(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        .map_or(if secure { "443" } else { "80" }, |(_, p)| p);
    let (user, password) = a.login();
    let of = |ends: &[&str]| ends.iter().find_map(|e| vars.get(&format!("{front}_{e}"))).filter(|v| !v.is_empty()).map(String::as_str);
    let database = Some(a.database.as_str()).filter(|d| !d.is_empty()).or_else(|| of(&["DATABASE", "DB", "DB_NAME"])).unwrap_or("");
    let host = match &a.at {
        At::Host(h, _) => h.clone(),
        _ => return Some(a),
    };
    let made = Address::from_parts(
        Kind::ClickHouse,
        &host,
        Some(port),
        database,
        user.as_deref().or_else(|| of(&["USERNAME", "USER"])),
        password.as_ref().map(|p| p.reveal()).or_else(|| of(&["PASSWORD", "PASS"])),
    );
    if secure { read(&format!("{}?secure=true", made.whole.reveal())) } else { Some(made) }
}

/// Databases among variables: whole addresses, and hosts with the settings around them.
pub fn databases_in(vars: &Vars) -> Vec<(String, Address)> {
    let mut found: Vec<(String, Address)> = vec![];
    // `database_name_here`: nobody has filled it in yet.
    let empty = |d: &str| d.ends_with("name_here") || d.ends_with("namehere") || d.starts_with("your") && d.ends_with("here");
    for (name, value) in vars {
        let address = Address::read(value)
            .or_else(|| clickhouse_at(name, value, vars))
            .or_else(|| if name.contains("ConnectionStrings") || name.contains("CONNECTION_STRING") { words(value, None) } else { None });
        // `file:` is used for much more than databases.
        if let Some(mut a) = address
            && (!a.kind.is_file() || !value.starts_with("file:") || name.contains("DATABASE") || name.contains("DB"))
        {
            // Programs for MongoDB often keep the name of the database apart. Two different ones say nothing.
            if a.kind == Kind::Mongo && a.database.is_empty() {
                let own = ["URI", "URL", "CONNECTION_STRING"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or("");
                let fronts = [own.trim_end_matches('_'), "MONGO", "MONGODB"].into_iter().filter(|f| !f.is_empty()).map(|f| format!("{f}_"));
                let ends = ["DB", "DB_NAME", "DBNAME", "DATABASE", "DATABASE_NAME", "NAME"];
                // `DB_NAME` can belong to another database, whose other settings stand around it.
                let others = ["CONNECTION", "HOST", "HOSTNAME", "PORT", "USER", "USERNAME", "PASSWORD", "DRIVER", "DIALECT", "ENGINE"];
                let alone = |f: &&str| !others.iter().any(|o| vars.contains_key(&format!("{f}_{o}")));
                let plain_names = ["DB", "DATABASE"].iter().copied().filter(|f| alone(f)).map(|f| format!("{f}_NAME"));
                let all = fronts.flat_map(|f| ends.map(|e| format!("{f}{e}"))).chain(plain_names);
                let plain = |v: &&String| !v.is_empty() && v.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
                let named: std::collections::BTreeSet<&String> = all.filter_map(|n| vars.get(&n)).filter(plain).collect();
                if let [one] = named.into_iter().collect::<Vec<_>>()[..] {
                    a.database = one.clone();
                }
            }
            found.push((name.clone(), a));
        }
    }
    let lite = sqlite_in(vars).map(|s| s.0);
    for (name, host) in vars {
        let Some(front) = ["HOSTNAME", "HOST", "SERVER"].iter().find_map(|e| name.strip_suffix(e)) else { continue };
        let of = |ends: &[&str]| {
            ends.iter().find_map(|e| vars.get(&format!("{front}{e}"))).map(String::as_str).filter(|v| !v.is_empty() && *v != "null")
        };
        let about = front.trim_end_matches('_').to_ascii_uppercase();
        let said = of(&["CONNECTION", "DRIVER", "DIALECT", "ENGINE", "TYPE", "CLIENT", "ADAPTER"]).and_then(Kind::from_word);
        let port = of(&["PORT"]);
        // `EXAMPLES_HOST` beside `EXAMPLES_DB` and `EXAMPLES_USER`
        let around = of(&["DB", "DATABASE", "DBNAME", "DB_NAME"]).is_some() && of(&["USERNAME", "USER"]).is_some();
        let is_database = around
            || said.is_some()
            || Kind::from_word(&about).is_some()
            || about.split('_').any(|w| ["DB", "DATABASE", "SQL", "PG"].contains(&w));
        // Settings for a server that aren't used, because the same settings choose a file.
        let unused = lite.as_ref().is_some_and(|l| l.starts_with(front));
        // `DB_SSL_VERIFY_SERVER` is no server.
        let about_ssl = about.split('_').any(|w| ["SSL", "TLS", "VERIFY", "SSH"].contains(&w));
        // A web address there has been read above, as a whole.
        let read_above = host.contains("://") && Kind::from_word(&about) == Some(Kind::ClickHouse);
        if !is_database || about_ssl || host.is_empty() || host == "null" || unused || read_above {
            continue;
        }
        let by_port = || {
            [Kind::Postgres, Kind::MySql, Kind::Redis, Kind::Mongo, Kind::SqlServer]
                .into_iter()
                .find(|k| port == Some(k.port().to_string().as_str()))
        };
        let kind = said.or_else(|| Kind::from_word(&about)).or_else(by_port).unwrap_or(Kind::Unknown);
        let database = of(&["DATABASE", "NAME", "DB", "DBNAME", "DB_NAME"]).unwrap_or("");
        let a = Address::from_parts(kind, host, port, database, of(&["USERNAME", "USER"]), of(&["PASSWORD", "PASS"]));
        if !empty(database) && !found.iter().any(|(_, f)| f.at == a.at && f.database == a.database) {
            found.push((name.clone(), a));
        }
    }
    found
}

/// The setting that chooses SQLite, such as `DB_CONNECTION=sqlite`, and the file that the settings around it name, if they do.
fn sqlite_in(vars: &Vars) -> Option<(String, Option<String>)> {
    let chooses = ["CONNECTION", "CLIENT", "DRIVER", "DIALECT", "ENGINE", "TYPE", "ADAPTER", "PROVIDER"];
    vars.iter().find_map(|(name, value)| {
        let front = chooses.iter().find_map(|c| name.strip_suffix(c)).filter(|f| f.contains("DB") || f.contains("DATABASE"))?;
        if Kind::from_word(value) != Some(Kind::Sqlite) {
            return None;
        }
        let path = ["FILENAME", "FILE", "PATH", "STORAGE", "DATABASE", "NAME"].iter().find_map(|e| vars.get(&format!("{front}{e}")));
        Some((name.clone(), path.filter(|p| !p.is_empty() && !p.starts_with(':')).cloned()))
    })
}

/// `Host=localhost;Database=orchard;Username=…`, as .NET writes it.
pub(crate) fn words(text: &str, kind: Option<Kind>) -> Option<Address> {
    let all: Vars = text
        .split(';')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase().replace(' ', ""), v.trim().to_string()))
        .collect();
    let of = |names: &[&str]| names.iter().find_map(|n| all.get(*n)).map(String::as_str);
    let server = of(&["host", "server", "datasource", "address", "addr", "networkaddress"]).filter(|s| !s.contains(":memory:"))?;
    let file = [".db", ".sqlite", ".sqlite3", ".db3"].iter().any(|e| server.ends_with(e));
    let kind = kind.unwrap_or(match () {
        _ if file => Kind::Sqlite,
        _ if all.contains_key("host") => Kind::Postgres,
        _ if of(&["port"]) == Some("3306") || all.contains_key("uid") && !all.contains_key("initialcatalog") => Kind::MySql,
        _ if of(&["port"]) == Some("5432") => Kind::Postgres,
        _ => Kind::SqlServer,
    });
    if kind == Kind::Sqlite {
        return Some(Address {
            kind,
            at: At::File(server.into()),
            database: String::new(),
            user: None,
            whole: crate::address::Secret::new(text),
        });
    }
    let (mut host, mut port) = (server.strip_prefix("tcp:").unwrap_or(server), of(&["port"]));
    if kind == Kind::SqlServer {
        if let Some((h, p)) = host.split_once(',') {
            (host, port) = (h.trim(), Some(p));
        }
        host = host.split('\\').next().unwrap_or(host);
        if [".", "(local)", "(localdb)"].contains(&host.to_ascii_lowercase().as_str()) {
            host = "localhost";
        }
    }
    let database = of(&["database", "initialcatalog"]).unwrap_or("");
    Some(Address::from_parts(kind, host, port, database, of(&["username", "userid", "uid", "user"]), of(&["password", "pwd"])))
}

/// Two addresses that mean the same database have the same text here.
pub fn identity(a: &Address, services: &BTreeMap<String, Option<u16>>) -> String {
    let place = |h: &String, p: &u16| match services.get(h) {
        Some(Some(port)) => format!("localhost:{port}"),
        _ if is_this_computer(h) => format!("localhost:{p}"),
        _ => format!("{h}:{p}"),
    };
    // With several servers it is another database than with one of them, because what was said about one says nothing about the others.
    let several = |place: &dyn Fn(&String, &u16) -> String| {
        let mut all: Vec<String> = a.servers().iter().map(|(h, p)| place(h, p)).collect();
        all.sort();
        all.dedup();
        all.join(",")
    };
    let many = a.servers().len() > 1;
    let at = match &a.at {
        // What the network names is something else than the one server of that name.
        At::Host(h, _) if a.is_looked_up() => format!("srv:{h}"),
        At::Behind { ssh, host, .. } if a.is_looked_up() => format!("ssh:{ssh}:srv:{host}"),
        At::Host(..) if many => several(&place),
        At::Behind { ssh, .. } if many => format!("ssh:{ssh}:{}", several(&|h, p| crate::address::place(h, *p))),
        At::Host(h, p) => place(h, p),
        At::Socket(s) => format!("socket:{s}"),
        At::File(f) => format!("file:{f}"),
        At::Behind { ssh, host, port } if is_this_computer(host) => format!("ssh:{ssh}:localhost:{port}"),
        At::Behind { ssh, host, port } => format!("ssh:{ssh}:{host}:{port}"),
        At::Unclear(_) => format!("unclear:{}", a.whole.reveal().len()),
    };
    // Redis starts with number 0 when nobody says another one.
    let database = if a.kind == Kind::Redis && a.database == "0" { "" } else { &a.database };
    format!("{} {at} {database}", a.kind.word())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_env_file_that_code_loads() {
        let project =
            |files: &[&str]| Project { env_files: files.iter().map(|f| (f.to_string(), Vars::new())).collect(), ..Project::default() };
        let join = |inside: &str| format!("const path = require('path');\nrequire('dotenv').config({{ path: path.join({inside}) }});");
        let one = project(&[".env", ".env.live"]);
        for (code, want) in [
            (join("__dirname, '../../.env'"), None),
            (join("__dirname, '..', '..', '.env'"), None),
            (join("__dirname, '.env.live'"), Some(UNREAD)),
            ("config({ path: path.join(__dirname, '../../.env') })".into(), None),
            ("config({ path: path.join(__dirname, '../.env') })".into(), Some(UNREAD)),
            ("config({ path: path.join(__dirname, '../../../.env') })".into(), Some(UNREAD)),
            ("config({ path: path.join(process.cwd(), '.env') })".into(), Some(UNREAD)),
            ("config({ path: '../../.env' })".into(), Some("../../.env")),
            ("config({ path: '.env.live' })".into(), Some(".env.live")),
            ("config({ path: ['./config.env', '.env'] })".into(), Some(UNREAD)),
            ("config({ path: '.env' }); config({ path: '.env.live', override: true })".into(), Some(".env.live")),
            ("config({ path: '/etc/orchard/.env' })".into(), Some(UNREAD)),
            ("process.loadEnvFile('.env.live')".into(), Some(".env.live")),
            ("const path = require('path');".into(), None),
        ] {
            assert_eq!(one.env_file_of(&code, "app/config/data-source.ts").as_deref(), want, "{code}");
        }
        // With a second one that a lookup could end at, nobody knows.
        let two = project(&[".env", "app/.env"]);
        let code = "config({ path: path.join(__dirname, '../../.env') })";
        assert_eq!(two.env_file_of(code, "app/config/data-source.ts").as_deref(), Some(UNREAD));
    }
}
