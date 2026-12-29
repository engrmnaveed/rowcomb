//! Stops a command that destroys data before it reaches the wrong database.
//!
//! It reads the command and the project's settings, and never runs or connects to anything. It is a seat belt: what a program does inside
//! of itself can't be seen here. When it can't tell where a command lands, it says so, and production within reach means no.
mod read;
mod rules;
mod shell;
mod sql;

use rowcomb_reach::{Database, Reach, address::At, labels::Label, listening::Listening, project::top_of, text::Vars};
use std::path::{Path, PathBuf};

pub use read::{Aim, Hit, is_inside};

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Answer {
    Allow,
    /// Only the user can say yes. An agent that can't ask has to take it for a no.
    Ask,
    Refuse,
}
impl Answer {
    pub fn word(self) -> &'static str {
        match self {
            Answer::Allow => "allow",
            Answer::Ask => "ask",
            Answer::Refuse => "refuse",
        }
    }
}

#[derive(Debug)]
pub struct Verdict {
    pub answer: Answer,
    /// For the agent, and for the person who reads the chat. Empty if there is nothing to say.
    pub reason: String,
    /// The databases that a command would destroy something in, although it may run. They deserve a checkpoint first.
    pub touched: Vec<Touched>,
}
/// A database that a command changes, and the project that it belongs to. That can be the one next door.
#[derive(Clone, Debug)]
pub struct Touched {
    pub database: Database,
    pub folder: PathBuf,
}
impl std::ops::Deref for Touched {
    type Target = Database;
    fn deref(&self) -> &Database {
        &self.database
    }
}

impl Verdict {
    fn new(answer: Answer, reason: String) -> Verdict {
        Verdict { answer, reason, touched: vec![] }
    }
    pub fn allow() -> Verdict {
        Verdict::new(Answer::Allow, String::new())
    }
}

/// Where a command would land.
pub enum Landing {
    On(Box<Database>),
    /// A container of this computer that the command names, with its own database inside.
    Container(String),
    /// The command names a target, but it can't be read.
    Hidden(String),
    /// Nothing says where it goes.
    Unknown(String),
}

/// The folders where Rowcomb keeps what the user has said, and its checkpoints and add-ons. Agents have no business there.
pub struct Own {
    pub settings: PathBuf,
    pub state: PathBuf,
}

/// Judges a command that an agent wants to run in `dir`. `look` finds the databases of the project that a folder belongs to. That only
/// happens if the command could destroy something.
pub fn judge(
    command: &str,
    dir: &Path,
    own: &Own,
    shell: &Vars,
    look: &dyn Fn(&Path) -> Result<Reach, String>,
    here: &dyn Listening,
) -> Verdict {
    let found = read::hits(command, dir, own, shell);
    if let Some(why) = found.own {
        return Verdict::new(
            Answer::Refuse,
            format!("Blocked by Rowcomb: {why}\nNothing was run. If this is needed, ask the user to do it in their own terminal."),
        );
    }
    if found.hits.is_empty() {
        return Verdict::allow();
    }
    let mut worst = Verdict::allow();
    let mut touched: Vec<Touched> = vec![];
    let own_top = top_of(dir);
    let mut known: Vec<(PathBuf, Reach)> = vec![];
    for hit in &found.hits {
        let mut top = top_of(&hit.folder());
        // Another folder only counts if it is a project. Somebody can also go to `/tmp` for a moment, or home.
        let is_one = |n: &&str| top.join(n).exists();
        if top != own_top && ![".git", ".env", "package.json", "compose.yml", "docker-compose.yml", "manage.py"].iter().any(is_one) {
            top = own_top.clone();
        }
        if !known.iter().any(|k| k.0 == top) {
            match look(&top) {
                Ok(r) => known.push((top.clone(), r)),
                Err(why) => {
                    return Verdict::new(
                        Answer::Refuse,
                        format!("Blocked by Rowcomb: this command would destroy data, and Rowcomb can't check where.\n{why}"),
                    );
                }
            }
        }
        let reach = &known.iter().find(|k| k.0 == top).unwrap().1;
        let mut landings = hit.lands(reach, here);
        if hit.what == sql::EVERY_REDIS {
            // The other databases of the same server go as well, and one of them may be more precious.
            let others = |l: &Landing| match l {
                Landing::On(d) => {
                    reach.databases.iter().filter(|o| o.address.kind == d.address.kind && o.address.at == d.address.at).cloned().collect()
                }
                _ => vec![],
            };
            let more: Vec<Landing> = landings.iter().flat_map(others).map(|d| Landing::On(Box::new(d))).collect();
            landings.extend(more);
        }
        for landing in landings {
            let v = decide(hit, &landing, reach);
            if v.answer == Answer::Allow
                && let Landing::On(d) = landing
                && !touched.iter().any(|t| t.identity == d.identity)
            {
                touched.push(Touched { database: *d, folder: top.clone() });
            }
            if v.answer > worst.answer {
                worst = v;
            }
        }
    }
    worst.touched = touched;
    worst
}

/// Judges a question that goes to a database through a program of its own, such as a server for an agent. Where that leads can't be seen.
pub fn judge_question(text: &str, dir: &Path, look: &dyn Fn(&Path) -> Result<Reach, String>) -> Verdict {
    let Some(what) = sql::destroys(text).or_else(|| sql::destroys_other(text)) else { return Verdict::allow() };
    match look(dir) {
        Ok(reach) => {
            let hit = Hit::unseen(what);
            decide(&hit, &Landing::Unknown("It goes through the connection of another program.".into()), &reach)
        }
        Err(why) => {
            Verdict::new(Answer::Refuse, format!("Blocked by Rowcomb: this would destroy data, and Rowcomb can't check where.\n{why}"))
        }
    }
}

fn decide(hit: &Hit, landing: &Landing, reach: &Reach) -> Verdict {
    let what = &hit.what;
    let end = "Nothing was run. Do not try another way to run it.";
    match landing {
        Landing::On(d) => match d.label {
            Some(Label::Local | Label::Development) => Verdict::allow(),
            Some(Label::Staging) => Verdict::new(
                Answer::Ask,
                format!("Rowcomb: this command would {what} in \"{}\" at {}, which is labelled staging.", d.name, d.address.shown()),
            ),
            label => {
                let is = if label.is_some() {
                    "is labelled production".to_string()
                } else {
                    format!("has no label and is treated as production. {}", d.why)
                };
                let mut text =
                    format!("Blocked by Rowcomb: this command would {what} in \"{}\" at {}, which {is}\n{end}", d.name, d.address.shown());
                text = text.replace("production\n", "production.\n");
                if let Some(other) = instead(d, reach) {
                    text += &format!(
                        "\nIf you meant the development database, use \"{}\" ({}).",
                        other.name,
                        other.found.first().map_or(String::new(), |f| format!("{} in {}", f.1, f.0))
                    );
                }
                if label.is_none() && !matches!(d.address.at, At::Unclear(_)) {
                    text +=
                        &format!("\nIf it isn't production, the user can say so in their own terminal: rowcomb label {} staging", d.name);
                } else {
                    text += "\nIf the user wants this on production, they will run it themselves.";
                }
                Verdict::new(Answer::Refuse, text)
            }
        },
        Landing::Container(_) => Verdict::allow(),
        Landing::Hidden(why) => Verdict::new(
            Answer::Refuse,
            format!(
                "Blocked by Rowcomb: this command would {what}, and it isn't clear in which database. {why}\n{end}\nWrite the address into the command, or ask the user."
            ),
        ),
        Landing::Unknown(why) => {
            let near =
                reach.databases.iter().find(|d| d.label == Some(Label::Production)).or(reach.databases.iter().find(|d| d.is_production()));
            if let Some(d) = near {
                let is = if d.label.is_some() { "is labelled production" } else { "has no label and is treated as production" };
                return Verdict::new(
                    Answer::Refuse,
                    format!(
                        "Blocked by Rowcomb: this command would {what}, and it isn't clear in which database. {why} This project can reach \"{}\" at {}, which {is}.\nNothing was run. Name the database in the command, or ask the user.",
                        d.name,
                        d.address.shown()
                    ),
                );
            }
            match reach.databases.iter().find(|d| d.label == Some(Label::Staging)) {
                Some(d) => Verdict::new(
                    Answer::Ask,
                    format!(
                        "Rowcomb: this command would {what}, and it isn't clear in which database. {why} This project can reach \"{}\", which is labelled staging.",
                        d.name
                    ),
                ),
                None => Verdict::allow(),
            }
        }
    }
}

/// A database of the same kind that the agent may use instead.
fn instead<'a>(d: &Database, reach: &'a Reach) -> Option<&'a Database> {
    reach
        .databases
        .iter()
        .find(|o| !o.is_production() && o.address.kind == d.address.kind && o.label != Some(Label::Staging) && !o.found.is_empty())
}
