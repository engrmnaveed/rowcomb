//! `rowcomb label`: the user says what a database is.
//!
//! Anyone may make a label stricter. Only a person in their own terminal may make it looser, because an agent can press buttons and run
//! commands, and agents do remove what stands in their way.
use crate::{Answer, App, Result, VERSION, list::describe};
use rowcomb_reach::{
    Database,
    address::At,
    behind,
    labels::{Label, Said},
    listening::Listener,
};
use serde_json::json;

/// Somebody who can be asked, and whether it is a person at a terminal.
pub trait Person {
    /// Shows the question and returns what was typed. `None` if nobody is there to type.
    fn ask(&mut self, question: &str) -> Option<String>;
    /// The same for a password, which isn't shown while it is typed.
    fn secret(&mut self, question: &str) -> Option<String> {
        self.ask(question)
    }
    fn is_there(&self) -> bool {
        true
    }
}

/// Nobody is there: an agent, a script or the page.
pub struct Nobody;
impl Person for Nobody {
    fn ask(&mut self, _: &str) -> Option<String> {
        None
    }
    fn is_there(&self) -> bool {
        false
    }
}

/// Lets a person confirm something by typing the name of the database.
pub fn confirm(person: &mut dyn Person, what: &str, d: &Database, command: &str) -> Result<()> {
    match person.ask(&format!("{what}\nType {} to confirm: ", d.name)) {
        Some(typed) if typed.trim() == d.name => Ok(()),
        Some(_) => Err("That isn't its name, so nothing was changed".into()),
        None => Err(format!("Only a person can do this, in their own terminal: {command}")),
    }
}

impl App {
    /// `word` is a label, or `none` to forget what was said.
    pub fn label(&self, name: &str, word: &str, person: &mut dyn Person) -> Result<Answer> {
        let new = match word {
            "none" => None,
            "local" => return Err("Rowcomb sees by itself what is local. You can say development, staging, production or none".into()),
            w => Some(Label::from_word(w).ok_or(format!("There is no label \"{w}\". There is development, staging, production and none"))?),
        };
        let reach = self.reach()?;
        let d = self.find(&reach, name)?;
        if let At::Unclear(why) = &d.address.at {
            return Err(format!("It isn't clear where {} leads, so it can't have a label. {why}", d.name));
        }
        if new == Some(Label::Development)
            && let Some(Listener::Tunnel(through)) = &d.listener
        {
            return Err(format!(
                "{} is reached through {through}, and tomorrow the same port can lead somewhere else. So it can be staging or production, but not development",
                d.name
            ));
        }
        // Forgetting can loosen a label too, because what Rowcomb sees by itself may be less strict.
        let strict = |l: Option<Label>| l.unwrap_or(Label::Production);
        if new.is_none() || strict(new) < strict(d.label) {
            let now = d.label.map_or("no label, so it is treated as production".to_string(), |l| format!("the label {}", l.word()));
            let next = match new {
                Some(Label::Development) => "Agents will see its rows and may change it",
                Some(_) => "Agents will see its rows",
                None => "Rowcomb will judge it by what it sees",
            };
            let what = format!("{} at {} has {now}.\nYou want to say: {word}. {next}.", d.name, d.address.shown());
            confirm(person, &what, &d, &format!("rowcomb label {} {word}", d.name))?;
        }
        let mut labels = self.labels()?;
        match new {
            Some(label) => labels
                .0
                .insert(d.identity.clone(), Said { label, rows: false, copies: false, behind: d.listener.as_ref().and_then(behind) }),
            None => {
                // What was said about one of its servers counts for it, too. That goes as well, unless it is about a database of its own.
                let own = |id: &String| reach.databases.iter().any(|o| o.identity == *id);
                reach.one_by_one(&d.address).iter().filter(|id| !own(id)).for_each(|id| drop(labels.0.remove(id)));
                labels.0.remove(&d.identity)
            }
        };
        labels.write(&self.places.labels()).map_err(|e| format!("The label can't be saved: {e}"))?;
        self.note("label", Some(&d.name), None, word);
        let reach = self.reach()?;
        let d = reach.databases.into_iter().find(|n| n.identity == d.identity).unwrap_or(d);
        if d.is_production() {
            self.forget_look(&d.name)?;
        }
        let text = format!("{} is now: {}", d.name, d.label.map_or("no label, so it is treated as production", Label::word));
        Ok(Answer { json: json!({"version": VERSION, "database": describe(&d)}), text })
    }

    /// Agents may see rows of a production database, or not any more.
    pub fn allow_rows(&self, name: &str, yes: bool, person: &mut dyn Person) -> Result<Answer> {
        let reach = self.reach()?;
        let d = self.find(&reach, name)?;
        if let At::Unclear(why) = &d.address.at {
            return Err(format!("It isn't clear where {} leads. {why}", d.name));
        }
        if !d.is_production() {
            return Err(format!("{} isn't a production database, so agents can already see its rows", d.name));
        }
        if yes {
            let what =
                format!("Agents will be able to read every row of {} at {}, which is treated as production.", d.name, d.address.shown());
            confirm(person, &what, &d, &format!("rowcomb allow-rows {}", d.name))?;
        }
        let mut labels = self.labels()?;
        labels.0.insert(
            d.identity.clone(),
            Said { label: Label::Production, rows: yes, copies: false, behind: d.listener.as_ref().and_then(behind) },
        );
        labels.write(&self.places.labels()).map_err(|e| format!("This can't be saved: {e}"))?;
        self.note(if yes { "allowed rows" } else { "refused rows" }, Some(&d.name), None, "");
        let text = if yes {
            format!("Agents may read rows of {0} now. To end that: rowcomb allow-rows {0} no", d.name)
        } else {
            format!("Agents get no rows of {} any more", d.name)
        };
        Ok(Answer { json: json!({"version": VERSION, "database": d.name, "agents_see_rows": yes}), text })
    }
}
