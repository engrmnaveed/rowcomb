//! Comparing two databases, and making one like the other. The first one named is the one that this is about: it is what stands here, and the
//! other one is what it is held against.
use crate::{
    Answer, App, Result, VERSION,
    labels::{Person, confirm},
    memory::{about, shown, tell},
    record::now,
};
use rowcomb_drivers::Keep;
use rowcomb_memory::{Changes, Checkpoint, Copy, Kind, Made, Names, What, compare_made};
use rowcomb_reach::{Database, address};
use serde_json::{Value, json};

/// Two databases, and what differs between them.
pub struct Compared {
    pub here: Database,
    pub there: Database,
    pub changes: Changes,
    /// The other one as it was, if its rows could be copied. Without it, only how both are made is compared.
    pub point: Option<Checkpoint>,
    /// Why no rows were compared.
    pub why: Option<String>,
}

impl App {
    fn two(&self, here: &str, there: &str) -> Result<(Database, Database)> {
        let (here, there) = (self.fresh(here)?, self.fresh(there)?);
        if here.identity == there.identity {
            return Err("These are the same database".into());
        }
        if here.address.kind != there.address.kind {
            let word = |d: &Database| format!("{} is {}", d.name, d.address.kind.word());
            return Err(format!("{} and {}, and only databases of the same kind can be compared", word(&here), word(&there)));
        }
        Ok((here, there))
    }

    /// Compares two databases. The rows go through a checkpoint of the other one, so that needs what a checkpoint needs. Otherwise only how
    /// they are made is compared, and no row is read. Nothing is written to either of them.
    pub fn compare_two(&self, here: &str, there: &str, table: Option<&str>, most: usize) -> Result<Compared> {
        let (here, there) = self.two(here, there)?;
        if let Err(why) = self.remembers(&here).and_then(|()| self.remembers(&there)) {
            if [address::Kind::Redis, address::Kind::ClickHouse].contains(&here.address.kind) {
                return Err(why);
            }
            let changes =
                compare_made(&self.made(&there)?, &self.made(&here)?, &Names { there: there.name.clone(), here: here.name.clone() });
            let changes =
                Changes { tables: changes.tables.into_iter().filter(|t| table.is_none_or(|n| t.table == n)).collect(), ..changes };
            return Ok(Compared { here, there, changes, point: None, why: Some(why) });
        }
        let why = format!("To compare {} with it", here.name);
        let store = self.store(&there);
        let point = self.one_at_a_time(&there, || {
            let point = store.take(&mut *self.open(&there)?, Kind::Compare, &why, Copy::Usual, &mut |_, _, _| {})?;
            self.write_file_name(&there, &store).map(|()| point)
        })?;
        let against = point.clone().against(&there.name, &here.name);
        let changes = self.one_at_a_time(&here, || store.changes(&mut *self.open(&here)?, &against, table, most))?;
        Ok(Compared { here, there, changes, point: Some(point), why: None })
    }
    fn made(&self, d: &Database) -> Result<Made> {
        let mut db = self.open(d)?;
        Ok(Made { tables: Keep::tables(&mut *db)?, objects: db.objects()? })
    }

    pub fn compare_for_page(&self, here: &str, there: &str, table: Option<&str>, most: usize) -> Result<Value> {
        let c = self.compare_two(here, there, table, most)?;
        let tables: Vec<Value> = c.changes.tables.iter().map(|t| shown(&c.here, t, &[])).collect();
        Ok(json!({
            "version": VERSION, "database": c.here.name, "other": c.there.name, "since": c.point.as_ref().map(about), "at": now(), "why": c.why,
            "tables": tables, "others": c.changes.others, "seen": c.changes.seen, "careful": c.changes.careful,
        }))
    }

    pub fn compare(&self, here: &str, there: &str, table: Option<&str>) -> Result<Answer> {
        let c = self.compare_two(here, there, table, if table.is_some() { 100 } else { 5 })?;
        Ok(Answer {
            text: said(&c, table.is_some()),
            json: json!({"version": VERSION, "database": c.here.name, "other": c.there.name, "rows_compared": c.point.is_some(), "why": c.why, "tables": c.changes.tables.iter().map(|t| shown(&c.here, t, &[])).collect::<Vec<_>>(), "others": c.changes.others}),
        })
    }

    /// Makes the first database like the other one was when both were compared: `since` names that moment, and `seen` what the user has looked
    /// at. Only for databases that may be changed, and after a checkpoint of them.
    pub fn make_like(&self, here: &str, there: &str, what: &What, since: &str, seen: &str) -> Result<Value> {
        let (here, there) = self.two(here, there)?;
        self.may_change(&here)?;
        self.remembers(&there)?;
        let store = self.store(&there);
        let point = store.find(since).ok_or_else(|| format!("What {} was like then is gone. Compare them again", there.name))?;
        let against = point.against(&there.name, &here.name);
        let done = self
            .one_at_a_time(&here, || store.make_like(&self.store(&here), &mut *self.open(&here)?, &against, what, Some(seen)))
            .map_err(|e| {
            e.replace("nothing was rolled back", "nothing was changed").replace("Look at the changes again", "Compare them again")
        })?;
        let words = match what {
            What::Everything => "everything".to_string(),
            What::Table(t) => t.clone(),
            What::Rows(t, keys) => format!("{} of {t}", crate::change::plural(keys.len() as u64)),
        };
        self.note("made alike", Some(&here.name), None, &format!("{words}, like {}", there.name));
        Ok(
            json!({"version": VERSION, "database": here.name, "other": there.name, "what": words, "tables": done.changes.tables, "before": about(&done.before)}),
        )
    }

    /// The same for the user in a terminal, after a look and a yes.
    pub fn make_like_by_hand(&self, here: &str, there: &str, table: Option<&str>, person: &mut dyn Person) -> Result<Answer> {
        let command = format!("rowcomb make-like {here} {there}{}", table.map(|t| format!(" {t}")).unwrap_or_default());
        if !person.is_there() {
            return Err(format!("Only a person can do this, in their own terminal: {command}"));
        }
        let c = self.compare_two(here, there, table, 0)?;
        self.may_change(&c.here)?;
        let Some(point) = c.point.as_ref() else {
            return Err(format!("Only databases whose rows can be compared can be made alike. {}", c.why.unwrap_or_default()));
        };
        if c.changes.tables.is_empty() && c.changes.others.is_empty() {
            return Ok(Answer { text: said(&c, false), json: json!({"version": VERSION, "database": c.here.name, "changed": false}) });
        }
        let what = table.map_or("Everything".to_string(), String::from);
        let careful = c.changes.careful.as_ref().map(|c| format!("\n{c}.")).unwrap_or_default();
        let ask = format!(
            "{}\n{what} in {} becomes as it is in {}. A checkpoint is taken before that, so it can be rolled back. Who owns what, and who may do what, stays as it is.{careful}",
            said(&c, false),
            c.here.name,
            c.there.name
        );
        confirm(person, &ask, &c.here, &command)?;
        let what = table.map_or(What::Everything, |t| What::Table(t.into()));
        let done = self.make_like(&c.here.name, &c.there.name, &what, &point.id, &c.changes.seen)?;
        let text = format!(
            "{} is like {} now. To take that back: rowcomb rollback {} --since {}",
            table.map_or(c.here.name.clone(), |t| format!("{t} in {}", c.here.name)),
            c.there.name,
            c.here.name,
            done["before"]["id"].as_str().unwrap_or("")
        );
        Ok(Answer { json: done, text })
    }
}

fn said(c: &Compared, rows: bool) -> String {
    let (here, there) = (&c.here.name, &c.there.name);
    let none = c.changes.tables.is_empty() && c.changes.others.is_empty();
    let why = c.why.as_ref().map(|w| format!("\nOnly how they are made was compared, and no rows. {w}")).unwrap_or_default();
    if none {
        return format!("{here} and {there} are {}{why}", if c.point.is_some() { "alike" } else { "made alike" });
    }
    let signs = if c.point.is_some() { format!("  (+ only in {here}, − only in {there}, ~ different)\n") } else { String::new() };
    format!("{here}, compared with {there}:\n{signs}{}{why}", tell(&c.changes, rows, Some((here, there))))
}
