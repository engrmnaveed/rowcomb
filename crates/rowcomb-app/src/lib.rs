//! What Rowcomb can do, for the commands and the page alike.
//!
//! Everything here answers with data and with words for people. It must never know whether a terminal, a page or an agent asked,
//! except where only a person may decide. Then it has to be told that a person is there.
pub mod data;
pub mod guard;
pub mod labels;
pub mod list;
pub mod memory;
pub mod record;

pub use rowcomb_drivers::{Table, Window};
use rowcomb_reach::{Database, Reach, address::Address, labels::Labels, listening::Listening, text::Vars};
use serde_json::Value;
use std::path::PathBuf;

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
}
impl Places {
    /// `ROWCOMB_HOME` puts everything into one folder. Tests need that.
    pub fn from(shell: &Vars) -> Result<Places> {
        let var = |n: &str| shell.get(n).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
        if let Some(home) = var("ROWCOMB_HOME") {
            return Ok(Places { settings: home.join("settings"), state: home.join("state") });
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
        })
    }
    pub fn labels(&self) -> PathBuf {
        self.settings.join("labels.json")
    }
}

/// Rowcomb in one folder.
pub struct App {
    pub folder: PathBuf,
    pub shell: Vars,
    pub places: Places,
    pub here: Box<dyn Listening + Send + Sync>,
}

impl App {
    pub fn new(folder: PathBuf, shell: Vars) -> Result<App> {
        let places = Places::from(&shell)?;
        Ok(App { folder, shell, places, here: Box::new(rowcomb_reach::listening::Here) })
    }

    pub fn labels(&self) -> Result<Labels> {
        Labels::read(&self.places.labels()).map_err(|e| format!("Your labels can't be read, so nothing is safe to do. {e}"))
    }

    pub fn reach(&self) -> Result<Reach> {
        Ok(Reach::look(&self.folder, &self.shell, self.labels()?, &*self.here))
    }

    /// The database that a word means: its name, or its address as `rowcomb list` shows it.
    pub fn find(&self, reach: &Reach, word: &str) -> Result<Database> {
        let all = &reach.databases;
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
