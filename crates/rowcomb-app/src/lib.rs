//! What Rowcomb can do, for the commands and the page alike.
//!
//! Everything here answers with data and with words for people. It must never know whether a terminal, a page or an agent asked,
//! except where only a person may decide. Then it has to be told that a person is there.
pub mod addons;
pub mod beside;
pub mod bring;
pub mod change;
pub mod compare;
pub mod connections;
pub mod data;
pub mod files;
pub mod guard;
mod hide;
pub mod labels;
pub mod list;
mod look;
pub mod memory;
pub mod record;
pub mod save;
mod tunnel;
mod vault;

use rowcomb_drivers::Driver;
pub use rowcomb_drivers::{Table, Window};
pub use rowcomb_reach::Database;
pub use rowcomb_reach::project::top_of;
use rowcomb_reach::{Reach, address::Address, labels::Labels, listening::Listening, text::Vars};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, TryLockError},
    time::{Duration, Instant},
};

pub use rowcomb_memory::What;

/// The version of the answers. It goes up when a field changes its meaning.
pub const VERSION: u32 = 1;

/// An answer, once for programs and once for people.
#[derive(Debug)]
pub struct Answer {
    pub json: Value,
    pub text: String,
}

/// Why something wasn't done, as a sentence that says what to do next. It never holds a password.
pub type Result<T> = std::result::Result<T, String>;

/// Where Rowcomb keeps what it knows. Never in a project.
#[derive(Clone, Debug)]
pub struct Places {
    /// What the user has said: labels, and what agents may see.
    pub settings: PathBuf,
    /// What Rowcomb has collected: checkpoints and the record.
    pub state: PathBuf,
    /// Everything is in one folder of its own, for a trial or a test. The system's keychain is left alone then.
    pub trial: bool,
}
impl Places {
    /// `ROWCOMB_HOME` puts everything into one folder. Tests need that.
    pub fn from(shell: &Vars) -> Result<Places> {
        let var = |n: &str| shell.get(n).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
        if let Some(home) = var("ROWCOMB_HOME") {
            return Ok(Places { settings: home.join("settings"), state: home.join("state"), trial: true });
        }
        let home = var("HOME").or(var("USERPROFILE"));
        let place = |given: &str, windows: &str, own: &str| {
            let found = if cfg!(windows) { var(windows) } else { var(given).or(home.as_ref().map(|h| h.join(own))) };
            found
                .map(|p| p.join("rowcomb"))
                .ok_or("Rowcomb can't find your home folder. Set HOME, or ROWCOMB_HOME to a folder of your choice".to_string())
        };
        Ok(Places {
            settings: place("XDG_CONFIG_HOME", "APPDATA", ".config")?,
            state: place("XDG_STATE_HOME", "LOCALAPPDATA", ".local/state")?,
            trial: false,
        })
    }
    pub fn labels(&self) -> PathBuf {
        self.settings.join("labels.json")
    }
    /// Which agents the user has been asked about.
    fn asked(&self) -> PathBuf {
        self.settings.join("asked.json")
    }
}

/// Rowcomb in one folder.
pub struct App {
    pub folder: PathBuf,
    pub shell: Vars,
    pub places: Places,
    pub here: Box<dyn Listening + Send + Sync>,
    /// For how long what was found in the project counts. The page asks often, and a command only once.
    pub patience: Duration,
    /// Whom to ask for the servers behind `mongodb+srv`. Empty for those that this computer asks anyway.
    pub names: Vec<std::net::SocketAddr>,
    /// Tables that take more bytes are only copied into a checkpoint if the user has said so.
    pub large_from: i64,
    found: Mutex<Option<Found>>,
    /// Connections that nobody uses right now, by the identity of their database.
    idle: Mutex<BTreeMap<String, Vec<(Instant, Line)>>>,
    /// Files that a page has sent to this program.
    coming_in: Mutex<std::collections::BTreeSet<String>>,
    /// Passwords that were typed in and that no keychain keeps, for as long as this runs.
    typed: Mutex<BTreeMap<String, rowcomb_reach::address::Secret>>,
    /// An add-on that is being fetched.
    fetching: Mutex<addons::Fetching>,
    /// Who works on the whole of a database now, by its identity.
    at_work: Mutex<BTreeMap<String, Arc<Mutex<()>>>>,
}

/// A short name for a longer text, for files.
pub fn short_name(text: &str) -> String {
    rowcomb_memory::name_of(text.as_bytes())
}

/// A connection, and the tunnel that it goes through.
pub(crate) struct Line {
    db: Box<dyn Driver>,
    _tunnel: Option<tunnel::Tunnel>,
}

/// A connection that goes back to the others when it isn't needed any more.
pub struct Open<'a> {
    app: &'a App,
    identity: String,
    line: Option<Line>,
    /// Nobody can know in which state it is, so nobody else may get it.
    spent: bool,
}
impl Open<'_> {
    /// Runs what somebody has written themselves. That can leave the connection in another database, or with other settings.
    pub fn run_one(&mut self, statement: &str, how: rowcomb_drivers::Run) -> Result<Option<u64>> {
        self.spent = true;
        (**self).run_one(statement, how)
    }
}
impl std::ops::Deref for Open<'_> {
    type Target = dyn Driver;
    fn deref(&self) -> &(dyn Driver + 'static) {
        &*self.line.as_ref().unwrap().db
    }
}
impl std::ops::DerefMut for Open<'_> {
    fn deref_mut(&mut self) -> &mut (dyn Driver + 'static) {
        &mut *self.line.as_mut().unwrap().db
    }
}
impl Drop for Open<'_> {
    fn drop(&mut self) {
        let line = self.line.take().filter(|l| !self.spent && !l.db.is_closed());
        if let (Some(line), Ok(mut idle)) = (line, self.app.idle.lock()) {
            let same = idle.entry(self.identity.clone()).or_default();
            same.retain(|c| c.0.elapsed() < Duration::from_secs(60));
            if same.len() < 3 {
                same.push((Instant::now(), line));
            }
        }
    }
}

/// The databases as they were a moment ago, and how the file with the labels stood then.
struct Found {
    when: Instant,
    labels: Option<Stand>,
    all: Vec<Database>,
}
/// What tells whether a file is still the same, without reading it.
type Stand = (u64, Option<std::time::SystemTime>);
fn stand(file: &std::path::Path) -> Option<Stand> {
    std::fs::metadata(file).ok().map(|m| (m.len(), m.modified().ok()))
}

impl App {
    pub fn new(folder: PathBuf, shell: Vars) -> Result<App> {
        let places = Places::from(&shell)?;
        Ok(App::with(folder, shell, places))
    }

    fn with(folder: PathBuf, shell: Vars, places: Places) -> App {
        let here = Box::new(rowcomb_reach::listening::Here);
        App {
            folder,
            shell,
            places,
            here,
            patience: Duration::ZERO,
            names: vec![],
            large_from: rowcomb_memory::LARGE,
            found: Mutex::default(),
            idle: Mutex::default(),
            coming_in: Mutex::default(),
            typed: Mutex::default(),
            fetching: Mutex::default(),
            at_work: Mutex::default(),
        }
    }

    /// The project's databases. `fresh` looks again, whatever was found a moment ago.
    pub fn databases(&self, fresh: bool) -> Result<Vec<Database>> {
        if let Ok(found) = self.found.lock()
            && let Some(Found { when, labels, all }) = found.as_ref()
            && !fresh
            && when.elapsed() < self.patience
            // A label that somebody gives in a terminal counts at once.
            && *labels == stand(&self.places.labels())
        {
            return Ok(all.clone());
        }
        let labels = stand(&self.places.labels());
        let all = self.reach()?.databases;
        if let Ok(mut found) = self.found.lock() {
            *found = Some(Found { when: Instant::now(), labels, all: all.clone() });
        }
        Ok(all)
    }

    /// Comparing, copying and rolling back go through whole tables. One of them at a time is enough for a database: two would only read the
    /// same rows beside each other, and need the memory twice.
    pub(crate) fn one_at_a_time<T>(&self, d: &Database, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.one_within(d, Duration::from_secs(60), f)
    }
    /// A server can stop answering in the middle. Then nobody may wait for ever, and without a word.
    fn one_within<T>(&self, d: &Database, most: Duration, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let own = self.at_work.lock().unwrap_or_else(|e| e.into_inner()).entry(d.identity.clone()).or_default().clone();
        let start = Instant::now();
        let _mine = loop {
            match own.try_lock() {
                Ok(mine) => break mine,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(TryLockError::WouldBlock) if start.elapsed() < most => std::thread::sleep(Duration::from_millis(10)),
                Err(TryLockError::WouldBlock) => {
                    return Err(format!(
                        "Rowcomb is still going through all of {0}, for something that began earlier. Try again when that is done. If it never ends, {0} has stopped answering",
                        d.name
                    ));
                }
            }
        };
        f()
    }

    pub fn labels(&self) -> Result<Labels> {
        Labels::read(&self.places.labels()).map_err(|e| format!("Your labels can't be read, so nothing is safe to do. {e}"))
    }

    pub fn reach(&self) -> Result<Reach> {
        Ok(Reach::look(&self.folder, &self.shell, self.labels()?, &self.added()?, &self.lost(), &*self.here))
    }

    /// The database that a word means: its name, or its address as `rowcomb list` shows it.
    pub fn find(&self, reach: &Reach, word: &str) -> Result<Database> {
        find(&reach.databases, word)
    }
}

fn find(all: &[Database], word: &str) -> Result<Database> {
    if let Some(d) = all.iter().find(|d| d.name == word).or_else(|| all.iter().find(|d| d.address.shown() == word)) {
        return Ok(d.clone());
    }
    // The first part is enough when only one name starts that way.
    let near: Vec<_> = all.iter().filter(|d| d.name.split('@').next() == Some(word)).collect();
    let names = |all: &[&Database]| all.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
    match near[..] {
        [one] => Ok(one.clone()),
        [] if Address::read(word).is_some() => {
            Err("Rowcomb only opens databases that the project's own settings lead to. See rowcomb list".into())
        }
        [] if all.is_empty() => {
            Err("There is no database in this project's settings. Start Rowcomb in the folder of a project that has one".into())
        }
        [] => Err(format!("There is no database \"{word}\" here. There is: {}", names(&all.iter().collect::<Vec<_>>()))),
        _ => Err(format!("\"{word}\" could be one of several: {}", names(&near))),
    }
}

/// Text in columns, as wide as its longest part.
pub fn columns(rows: &[Vec<String>]) -> String {
    let wide = |i: usize| rows.iter().filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or(0);
    let line = |r: &Vec<String>| {
        let cells: Vec<_> = r.iter().enumerate().map(|(i, c)| format!("{c}{}", " ".repeat(wide(i) - c.chars().count()))).collect();
        cells.join("  ").trim_end().to_string()
    };
    rows.iter().map(line).collect::<Vec<_>>().join("\n")
}
