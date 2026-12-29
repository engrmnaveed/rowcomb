//! Changing data by hand.
//!
//! On the page, only local and development databases can be changed, and each change has a checkpoint in front of it. Staging and production
//! are only changed by a person in their own terminal. The page offers no way to it, because an agent may be able to press its buttons.
use crate::{
    Answer, App, Result, VERSION,
    labels::{Person, confirm},
    memory::about,
};
use rowcomb_drivers::{Do, Edit, Run};
use rowcomb_memory::{Kind, What};
use rowcomb_reach::Database;
use serde_json::{Value, json};

pub(crate) fn plural(n: u64) -> String {
    format!("{n} row{}", if n == 1 { "" } else { "s" })
}

/// Reads what the page sends: `{"what": "set", "key": […], "was": {…}, "now": {…}}`.
pub fn edits(v: &Value) -> Result<Vec<Edit>> {
    let values = |v: &Value| -> Result<Vec<(String, Option<String>)>> {
        let one = |(k, v): (&String, &Value)| match v {
            Value::Null => Ok((k.clone(), None)),
            Value::String(s) => Ok((k.clone(), Some(s.clone()))),
            _ => Err("Every value has to be text or nothing".to_string()),
        };
        v.as_object().into_iter().flatten().map(one).collect()
    };
    let one = |v: &Value| {
        let what = match v["what"].as_str() {
            Some("set") => Do::Set,
            Some("add") => Do::Add,
            Some("remove") => Do::Remove,
            _ => return Err("It isn't clear what to do with a row".to_string()),
        };
        let key = v["key"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|k| k.as_str().map(String::from).ok_or("A key has to be text"))
            .collect::<std::result::Result<_, _>>()?;
        Ok(Edit { what, key, was: values(&v["was"])?, now: values(&v["now"])? })
    };
    let all: Vec<Edit> = v.as_array().into_iter().flatten().map(one).collect::<Result<_>>()?;
    if all.is_empty() { Err("There is nothing to change".into()) } else { Ok(all) }
}

impl App {
    /// Whether the page may change this database.
    pub(crate) fn may_change(&self, d: &Database) -> Result<()> {
        if d.is_production() || d.label == Some(rowcomb_reach::labels::Label::Staging) {
            let is = d.label.map_or("has no label and is treated as production".to_string(), |l| format!("is labelled {}", l.word()));
            return Err(format!("{0} {is}. Only you can change it, in your own terminal: rowcomb change {0}", d.name));
        }
        self.remembers(d)
    }

    /// Writes rows that were changed by hand, after a checkpoint.
    pub fn edit(&self, name: &str, table: &str, edits: &[Edit]) -> Result<Value> {
        let d = self.fresh(name)?;
        self.may_change(&d)?;
        let mut db = self.open(&d)?;
        let t = self.find_table(&db.tables()?, table)?;
        let before = self.take(&d, Kind::Command, &format!("Before a change by hand in {}", t.shown()), false, &mut |_, _, _| {})?;
        db.change(&t, edits)?;
        drop(db);
        self.note("changed by hand", Some(&d.name), None, &format!("{} of {}", plural(edits.len() as u64), t.shown()));
        // What the rows are now, so that taking this back writes over nobody. Without it, that is refused.
        let written = self.rows_since(&d, &t.shown(), &before.id).map(|r| r.0).unwrap_or_default();
        Ok(
            json!({"version": VERSION, "database": d.name, "table": t.shown(), "changed": edits.len(), "before": about(&before), "written": written}),
        )
    }

    /// Every row of a table that is different since a checkpoint, by its key, with a short name for what is in it now. The second part names
    /// all changes together.
    fn rows_since(&self, d: &Database, table: &str, since: &str) -> Result<(serde_json::Map<String, Value>, String)> {
        const MOST: usize = 10_000;
        let (_, changes) = self.changes_of(d, Some(table), Some(since), MOST)?;
        let rows = changes.tables.iter().filter(|t| !t.too_large).flat_map(|t| &t.rows);
        Ok((rows.map(|r| (json!(r.key).to_string(), json!(crate::short_name(&json!(r.now).to_string())))).collect(), changes.seen))
    }

    /// The tables that a checkpoint leaves out. What is written there can't be taken back, and people have to know that before.
    fn too_large(&self, db: &mut crate::Open) -> Result<Vec<String>> {
        Ok(db.tables()?.iter().filter(|t| t.holds_rows() && t.bytes > self.large_from).map(|t| t.shown()).collect())
    }

    /// How many rows a statement would change. Nothing stays changed.
    pub fn try_change(&self, name: &str, statement: &str) -> Result<Value> {
        let d = self.fresh(name)?;
        self.may_change(&d)?;
        let mut db = self.open(&d)?;
        let rows = db.run_one(statement, Run::Try)?;
        Ok(json!({"version": VERSION, "database": d.name, "rows": rows, "too_large": self.too_large(&mut db)?}))
    }

    /// Runs a statement for real, after a checkpoint. `seen` is what `try_change` said.
    pub fn change(&self, name: &str, statement: &str, seen: Option<u64>) -> Result<Value> {
        let d = self.fresh(name)?;
        self.may_change(&d)?;
        let before = self.take(&d, Kind::Command, "Before a statement by hand", false, &mut |_, _, _| {})?;
        let rows = self.open(&d)?.run_one(statement, Run::Write(seen))?;
        self.note("changed by hand", Some(&d.name), Some(statement), &rows.map(plural).unwrap_or_default());
        Ok(json!({"version": VERSION, "database": d.name, "rows": rows, "before": about(&before)}))
    }

    /// `rowcomb change`: one statement, or a sitting in which one follows the other. Only for a person, for every database.
    pub fn sitting(&self, name: &str, statement: Option<&str>, person: &mut dyn Person, tell: &mut dyn FnMut(&str)) -> Result<Answer> {
        let d = self.fresh(name)?;
        let command = format!("rowcomb change {name}");
        let careful = self.may_change(&d).is_err();
        if !person.is_there() {
            return Err(format!("Only a person can do this, in their own terminal: {command}"));
        }
        if careful {
            let is = d.label.map_or("has no label and is treated as production".to_string(), |l| format!("is labelled {}", l.word()));
            let what = format!(
                "{} at {} {is}. There are no checkpoints of it, so nothing that you write here can be rolled back by Rowcomb.",
                d.name,
                d.address.shown()
            );
            confirm(person, &what, &d, &command)?;
        }
        let (mut written, mut last) = (0u64, String::new());
        let mut one = |statement: &str, person: &mut dyn Person| -> Result<String> {
            // What only reads is answered at once.
            let mut db = self.open(&d)?;
            if let Ok(r) = db.ask(statement, 50) {
                return Ok(crate::data::grid(&r));
            }
            let rows = db.run_one(statement, Run::Try)?;
            let large = if careful { vec![] } else { self.too_large(&mut db)? };
            let but = if large.is_empty() {
                String::new()
            } else {
                format!("Too large for the checkpoint, so nothing can be taken back there: {}.\n", large.join(", "))
            };
            let sure = match rows {
                Some(0) => return Ok("It would change no row, so nothing was written".into()),
                Some(n) => (format!("{but}This changes {}. Type {n} to write it: ", plural(n)), n.to_string()),
                None => {
                    (format!("{but}{} can't try this without doing it. Type {} to do it: ", d.address.kind.word(), d.name), d.name.clone())
                }
            };
            if person.ask(&sure.0).is_none_or(|t| t.trim() != sure.1) {
                return Ok("Nothing was written".into());
            }
            let before =
                if careful { None } else { Some(self.take(&d, Kind::Command, "Before a statement by hand", false, &mut |_, _, _| {})?) };
            db.run_one(statement, Run::Write(rows))?;
            written += 1;
            self.note("changed by hand", Some(&d.name), Some(statement), &rows.map(plural).unwrap_or_default());
            Ok(match before {
                Some(b) => format!("Written. To take it back: rowcomb rollback {} --since {}", d.name, b.id),
                None => "Written".into(),
            })
        };
        match statement {
            Some(s) => last = one(s, person)?,
            None => {
                tell("Type a statement and end it with a semicolon. An empty line ends this.");
                let mut open = String::new();
                loop {
                    let asked = if open.is_empty() { format!("{}> ", d.name) } else { "… ".to_string() };
                    let Some(line) = person.ask(&asked) else { break };
                    // At the end of the input there isn't even the end of a line.
                    if line.is_empty() || line.trim().is_empty() && open.is_empty() {
                        break;
                    }
                    open += &line;
                    if open.trim_end().ends_with(';') {
                        tell(&one(open.trim(), person).unwrap_or_else(|why| why));
                        open.clear();
                    }
                }
            }
        }
        Ok(Answer { json: json!({"version": VERSION, "database": d.name, "written": written}), text: last })
    }

    /// Takes back rows that were changed by hand a moment ago, if nobody has changed them since. `written` is what `edit` has said about them.
    pub fn take_back(&self, name: &str, table: &str, since: &str, keys: Vec<Vec<Option<String>>>, written: &Value) -> Result<Value> {
        let d = self.fresh(name)?;
        let c = self.store(&d).all().into_iter().find(|c| c.id == since).ok_or("This checkpoint is gone")?;
        let (now, seen) = self.rows_since(&d, table, since)?;
        for k in &keys {
            let k = json!(k).to_string();
            if now.get(&k).is_none_or(|n| written[&k] != *n) {
                return Err(
                    "Somebody has changed one of these rows since you wrote it, so nothing was taken back. Look at the changes".into()
                );
            }
        }
        self.roll_back(&d, &c, &What::Rows(table.into(), keys), Some(&seen))
    }
}
