//! The memory for the commands and the page: `checkpoint`, `changes`, `rollback`, `forget`.
use crate::{
    Answer, App, Result, VERSION, columns,
    data::size,
    labels::{Person, confirm},
    record::{ago, now},
};
use rowcomb_drivers::Table;
use rowcomb_memory::{Changes, Checkpoint, Copy, Kind, Store, TableChanges, What};
use rowcomb_reach::{Database, address, labels::Label};
use serde_json::{Value, json};
use std::time::Instant;

impl App {
    /// Checkpoints belong to a project. Tomorrow, another one can have a database with the same name on the same port, and putting this
    /// one's rows into that one would be the worst that Rowcomb could do.
    fn here(&self, d: &Database) -> String {
        format!("{}\n{}", crate::top_of(&self.folder).display(), d.identity)
    }
    pub fn store(&self, d: &Database) -> Store {
        let mut store = Store::new(&self.places.state, &self.here(d));
        store.large_from = self.large_from;
        store
    }

    /// Files of this project that have checkpoints and are gone.
    pub(crate) fn lost(&self) -> Vec<address::Address> {
        let top = crate::top_of(&self.folder);
        let all = std::fs::read_dir(self.places.state.join("checkpoints")).into_iter().flatten().flatten();
        let one = |e: std::fs::DirEntry| {
            let about: Value = serde_json::from_slice(&std::fs::read(e.path().join("file.json")).ok()?).ok()?;
            let file = about["file"].as_str().filter(|_| about["folder"] == json!(top))?;
            let kind = about["kind"].as_str().and_then(address::Kind::from_word).unwrap_or(address::Kind::Sqlite);
            (!top.join(file).exists()).then(|| address::Address::file_of(kind, file))
        };
        all.filter_map(one).collect()
    }

    /// Whether this database may have checkpoints. Rolling back is for development.
    pub fn remembers(&self, d: &Database) -> Result<()> {
        use address::Kind::{DuckDb, Mongo, MySql, Postgres, Redis, Sqlite};
        if ![Postgres, MySql, Redis, Sqlite, Mongo, DuckDb].contains(&d.address.kind) {
            return Err(match d.address.kind {
                address::Kind::ClickHouse => {
                    "Rowcomb only looks at ClickHouse. Its rows have no key that names them, so nothing can be compared or rolled back"
                        .into()
                }
                k => format!("Rowcomb can't remember {} yet", k.word()),
            });
        }
        if self.missing_addon(d).is_some() {
            self.needs_duckdb(&d.name)?;
        }
        match d.label {
            Some(Label::Local | Label::Development) if d.is_elsewhere() && !d.copies => Err(format!(
                "{0} is on another computer, and a checkpoint copies its rows to this one. To turn that on, the user takes the first one in their own terminal: rowcomb checkpoint {0}",
                d.name
            )),
            Some(Label::Local | Label::Development) => Ok(()),
            Some(l) => {
                Err(format!("{} is labelled {}. Checkpoints and rolling back are for local and development databases", d.name, l.word()))
            }
            None => Err(format!(
                "{} has no label, so it is treated as production. Checkpoints and rolling back are for local and development databases",
                d.name
            )),
        }
    }

    pub fn take(&self, d: &Database, kind: Kind, why: &str, large: bool, news: rowcomb_memory::News) -> Result<Checkpoint> {
        self.remembers(d)?;
        let store = self.store(d);
        let copy = if large { Copy::All } else { Copy::Usual };
        let c = self.one_at_a_time(d, || store.take(&mut *self.open(d)?, kind, why, copy, news))?;
        self.write_file_name(d, &store)?;
        self.note("checkpoint", Some(&d.name), None, why);
        Ok(c)
    }
    /// Once a file is deleted, nothing else may say that there was one.
    pub(crate) fn write_file_name(&self, d: &Database, store: &Store) -> Result<()> {
        let address::At::File(file) = &d.address.at else { return Ok(()) };
        let text = json!({"folder": crate::top_of(&self.folder), "file": file, "kind": d.address.kind.word()}).to_string();
        std::fs::write(store.folder().join("file.json"), text).map_err(|e| format!("The checkpoint can't be finished: {e}"))
    }

    pub fn checkpoint(&self, name: &str, large: bool, person: &mut dyn Person, news: rowcomb_memory::News) -> Result<Answer> {
        let mut d = self.fresh(name)?;
        if d.label == Some(Label::Development) && d.is_elsewhere() && !d.copies && person.is_there() {
            let bytes: i64 = self.open(&d)?.tables()?.iter().map(|t| t.bytes).sum();
            let what = format!(
                "{} is on another computer, at {}. A checkpoint copies its rows to this one, about {} of them, and keeps them until they are pushed out by newer ones.\nFrom now on Rowcomb takes them by itself, before an agent begins to work and before a command that destroys something.",
                d.name,
                d.address.shown(),
                size(bytes)
            );
            confirm(person, &what, &d, &format!("rowcomb checkpoint {name}"))?;
            let mut labels = self.labels()?;
            if let Some(said) = labels.0.get_mut(&d.identity) {
                said.copies = true;
            }
            labels.write(&self.places.labels()).map_err(|e| format!("This can't be saved: {e}"))?;
            d = self.fresh(name)?;
        }
        let start = Instant::now();
        let c = self.take(&d, Kind::Start, "By hand", large, news)?;
        let skipped = c.left_out();
        let unkept = c.not_kept();
        let mut text = format!("Checkpoint of {}: {}, {:.1} s", d.name, summary(&c), start.elapsed().as_secs_f64());
        if !skipped.is_empty() {
            text += &format!("\nToo large to copy: {}. To copy them as well: rowcomb checkpoint {} --large", skipped.join(", "), d.name);
        }
        if !unkept.is_empty() {
            text += &format!("\nNot in it, because Rowcomb doesn't keep time series: {}", unkept.join(", "));
        }
        Ok(Answer {
            json: json!({"version": VERSION, "database": d.name, "checkpoint": about(&c), "too_large": skipped, "not_kept": unkept}),
            text,
        })
    }

    /// Takes a checkpoint of every database that may have one and can be reached. For the start of an agent's session.
    pub fn checkpoint_all(&self) -> Result<Answer> {
        let mut done = vec![];
        for d in self.reach()?.databases.iter().filter(|d| self.remembers(d).is_ok()) {
            // One that was taken a moment ago is as good.
            let fresh = self.store(d).start().is_some_and(|c| now().saturating_sub(c.taken) < 60);
            if !fresh && self.take(d, Kind::Start, "Before an agent began to work", false, &mut |_, _, _| {}).is_ok() {
                done.push(d.name.clone());
            }
        }
        Ok(Answer { text: format!("Checkpoints: {}", done.join(", ")), json: json!({"version": VERSION, "databases": done}) })
    }

    fn pick(&self, d: &Database, since: Option<&str>) -> Result<Checkpoint> {
        let store = self.store(d);
        match since {
            Some(id) => store.find(id).ok_or(format!("There is no checkpoint {id} of {}. See them with: rowcomb checkpoints {0}", d.name)),
            None => store.start().ok_or(format!("There is no checkpoint of {0} yet. Take one with: rowcomb checkpoint {0}", d.name)),
        }
    }

    /// What changed in a database. `most` is the number of rows of each kind and table.
    pub fn changes_of(&self, d: &Database, table: Option<&str>, since: Option<&str>, most: usize) -> Result<(Checkpoint, Changes)> {
        self.remembers(d)?;
        let c = self.pick(d, since)?;
        if let Some(t) = table.filter(|t| c.not_kept().iter().any(|n| n == t)) {
            return Err(format!("{t} is a time series, and Rowcomb doesn't keep those. So it can't say what changed in it"));
        }
        let changes = self.one_at_a_time(d, || self.store(d).changes(&mut *self.open(d)?, &c, table, most))?;
        Ok((c, changes))
    }

    /// What changed, with everything that the page needs to show it and to roll it back.
    pub fn changes_for_page(&self, name: &str, table: Option<&str>, since: Option<&str>, most: usize) -> Result<Value> {
        let d = self.database(name)?;
        self.remembers(&d)?;
        // Whoever opens a database for the first time wants to see from here on what changes.
        if since.is_none() && self.store(&d).start().is_none() {
            self.take(&d, Kind::Start, "When it was opened for the first time", false, &mut |_, _, _| {})?;
        }
        // Before comparing, so that whatever comes meanwhile has another one.
        let pulse = self.open(&d)?.pulse().ok();
        let (c, changes) = self.changes_of(&d, table, since, most)?;
        let seen = self.reviewed(&d);
        let tables: Vec<Value> = changes.tables.iter().map(|t| shown(&d, t, &seen)).collect();
        Ok(
            json!({"version": VERSION, "database": d.name, "since": about(&c), "tables": tables, "others": changes.others, "seen": changes.seen, "careful": changes.careful, "pulse": pulse}),
        )
    }

    fn review_file(&self, d: &Database) -> std::path::PathBuf {
        self.places.state.join("reviewed").join(format!("{}.json", crate::short_name(&self.here(d))))
    }
    fn reviewed(&self, d: &Database) -> Vec<String> {
        std::fs::read(self.review_file(d)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
    }

    /// Marks changes as reviewed. A mark belongs to the content of a change, so it is gone when the row changes again.
    pub fn review(&self, name: &str, ids: &[String], on: bool) -> Result<Value> {
        let d = self.database(name)?;
        let mut all = self.reviewed(&d);
        all.retain(|i| !ids.contains(i));
        if on {
            all.extend(ids.iter().cloned());
        }
        // Old marks don't have to be kept for ever.
        let all = &all[all.len().saturating_sub(100_000)..];
        let file = self.review_file(&d);
        std::fs::create_dir_all(file.parent().unwrap())
            .and_then(|_| std::fs::write(&file, json!(all).to_string()))
            .map_err(|e| format!("The marks can't be saved: {e}"))?;
        Ok(json!({"reviewed": all.len()}))
    }

    pub fn changes(&self, name: Option<&str>, table: Option<&str>, since: Option<&str>) -> Result<Answer> {
        let reach = self.reach()?;
        let all = match name {
            Some(n) => vec![self.find(&reach, n)?],
            None => reach.databases.iter().filter(|d| self.remembers(d).is_ok() && self.store(d).start().is_some()).cloned().collect(),
        };
        let (mut json, mut text) = (vec![], vec![]);
        for d in &all {
            let (c, mut changes) = self.changes_of(d, table, since, if table.is_some() { 100 } else { 5 })?;
            changes.tables = changes.tables.iter().map(|t| fields(d, t)).collect();
            text.push(format!(
                "{}, since the checkpoint {} ({}):\n{}",
                d.name,
                ago(c.taken),
                c.why.to_lowercase(),
                tell(&changes, table.is_some(), None)
            ));
            json.push(json!({"database": d.name, "since": about(&c), "tables": changes.tables, "others": changes.others}));
        }
        if all.is_empty() {
            text.push("There is no checkpoint yet. Take one with: rowcomb checkpoint <database>".into());
        }
        Ok(Answer { json: json!({"version": VERSION, "changes": json}), text: text.join("\n\n") })
    }

    /// Rolls back after a person has seen what that means.
    pub fn rollback(&self, name: &str, table: Option<&str>, since: Option<&str>, person: &mut dyn Person) -> Result<Answer> {
        let d = self.database(name)?;
        let (c, changes) = self.changes_of(&d, table, since, 0)?;
        if changes.tables.is_empty() && changes.others.is_empty() {
            return Ok(Answer {
                json: json!({"version": VERSION, "database": d.name, "rolled_back": false}),
                text: format!("Nothing has changed in {} since the checkpoint {}", d.name, ago(c.taken)),
            });
        }
        let what = table.map_or("everything".to_string(), String::from);
        let careful = changes.careful.as_ref().map(|c| format!("\n{c}.")).unwrap_or_default();
        let ask =
            format!("{}\nRolling back {what} in {} to the checkpoint {}.{careful}", tell(&changes, false, None), d.name, ago(c.taken));
        confirm(person, &ask, &d, &format!("rowcomb rollback {}{}", d.name, table.map(|t| format!(" {t}")).unwrap_or_default()))?;
        let what = table.map_or(What::Everything, |t| What::Table(t.into()));
        let done = self.roll_back(&d, &c, &what, Some(&changes.seen))?;
        let text = format!(
            "Rolled back. To take that back again: rowcomb rollback {} --since {}",
            d.name,
            done["before"]["id"].as_str().unwrap_or("")
        );
        Ok(Answer { json: done, text })
    }

    pub fn roll_back(&self, d: &Database, c: &Checkpoint, what: &What, seen: Option<&str>) -> Result<Value> {
        self.remembers(d)?;
        let done = self.one_at_a_time(d, || self.store(d).roll_back(&mut *self.open(d)?, c, what, seen))?;
        let words = match what {
            What::Everything => "everything".to_string(),
            What::Table(t) => t.clone(),
            What::Rows(t, keys) => format!("{} row{} of {t}", keys.len(), if keys.len() == 1 { "" } else { "s" }),
        };
        self.note("rolled back", Some(&d.name), None, &words);
        Ok(
            json!({"version": VERSION, "database": d.name, "rolled_back": true, "what": words, "tables": done.changes.tables, "before": about(&done.before)}),
        )
    }

    /// The checkpoints of a database, the newest first.
    pub fn checkpoints(&self, name: &str) -> Result<Answer> {
        let d = self.database(name)?;
        let store = self.store(&d);
        let all = store.all();
        let rows = all.iter().map(|c| vec![c.id.clone(), ago(c.taken), c.name.clone().unwrap_or_default(), c.why.clone(), summary(c)]);
        let text = if all.is_empty() {
            format!("There is no checkpoint of {}", d.name)
        } else {
            format!("{}\nTogether they take {}", columns(&rows.collect::<Vec<_>>()), size(store.space() as i64))
        };
        let json = json!({"version": VERSION, "database": d.name, "checkpoints": all.iter().map(about).collect::<Vec<_>>(), "bytes": store.space()});
        Ok(Answer { json, text })
    }

    /// Gives a checkpoint a name, so that it isn't cleaned away. One that has a name only gets another one from a person: under a name that is
    /// free again, an agent could put another state, and somebody would roll back to that.
    pub fn keep(&self, name: &str, which: &str, called: &str, person: &mut dyn Person) -> Result<Answer> {
        let d = self.database(name)?;
        let store = self.store(&d);
        let c = self.pick(&d, Some(which))?;
        if let Some(own) = c.name.as_ref().filter(|n| *n != called.trim()) {
            let what = format!("The checkpoint \"{own}\" of {}, taken {}, gets the name \"{}\".", d.name, ago(c.taken), called.trim());
            confirm(person, &what, &d, &format!("rowcomb keep {} \"{own}\" \"{}\"", d.name, called.trim()))?;
        }
        store.call(&c.id, called)?;
        let c = self.pick(&d, Some(&c.id))?;
        Ok(Answer {
            json: json!({"version": VERSION, "database": d.name, "checkpoint": about(&c)}),
            text: format!("It is called {} now, and stays until you delete it: rowcomb forget {} \"{0}\"", called.trim(), d.name),
        })
    }

    pub fn forget(&self, name: &str, which: Option<&str>, person: &mut dyn Person) -> Result<Answer> {
        let d = self.database(name)?;
        let store = self.store(&d);
        let all = match which {
            Some(w) => vec![self.pick(&d, Some(w))?],
            None => store.all(),
        };
        if all.is_empty() {
            return Err(format!("There is no checkpoint of {}", d.name));
        }
        let (what, command) = match (which, &all[0]) {
            (Some(w), c) => {
                let called = c.name.as_ref().map_or(String::new(), |n| format!(" \"{n}\""));
                (
                    format!("Delete the checkpoint{called} of {}, taken {}: {}", d.name, ago(c.taken), summary(c)),
                    format!("rowcomb forget {} \"{w}\"", d.name),
                )
            }
            _ => {
                let named = all.iter().filter(|c| c.name.is_some()).count();
                let also = if named > 0 { format!(", also the {named} with a name") } else { String::new() };
                (
                    format!("Delete all {} checkpoints of {}{also}, {}", all.len(), d.name, size(store.space() as i64)),
                    format!("rowcomb forget {}", d.name),
                )
            }
        };
        confirm(person, &format!("{what}. That can't be undone."), &d, &command)?;
        all.iter().try_for_each(|c| store.forget(&c.id))?;
        let told = if which.is_some() {
            format!("the checkpoint {}", all[0].name.as_ref().unwrap_or(&all[0].id))
        } else {
            "all checkpoints".into()
        };
        self.note("forgot", Some(&d.name), None, &told);
        Ok(Answer {
            json: json!({"version": VERSION, "database": d.name, "deleted": all.len()}),
            text: if which.is_some() {
                format!("Deleted {told} of {}", d.name)
            } else {
                format!("Deleted {} checkpoints of {}", all.len(), d.name)
            },
        })
    }

    /// Before a command that destroys something. Returns what the agent should know, whatever happens.
    pub fn before_command(&self, d: &Database, command: &str) -> Option<String> {
        let not = |why: String| {
            format!("Rowcomb could not take a checkpoint of \"{}\" before this command, so it can't be rolled back. {why}", d.name)
        };
        if let Err(why) = self.remembers(d) {
            // What Rowcomb never remembers is no news. What it would remember if its add-on were here is.
            return self.missing_addon(d).map(|_| not(why));
        }
        let start = Instant::now();
        // The start of the memory has to be before the first command, so that the changes can be seen from there.
        let kind = if self.store(d).start().is_some() { Kind::Command } else { Kind::Start };
        // Agents can read this, so it doesn't hold the whole command. The record does, for the user.
        let why = format!("Before: {}", crate::hide::in_short(command));
        Some(match self.take(d, kind, &why, false, &mut |_: &Table, _, _| {}) {
            Ok(c) => {
                let out = c.left_out();
                let unkept = c.not_kept();
                let series = if unkept.is_empty() {
                    String::new()
                } else {
                    format!(
                        " But it doesn't hold what is in time series, so nothing that happens there can be rolled back: {}.",
                        unkept.join(", ")
                    )
                };
                let but = if out.is_empty() {
                    String::new()
                } else {
                    format!(
                        " But {} too large and not in it, so nothing that happens there can be rolled back. To copy large tables as well: rowcomb checkpoint {} --large",
                        if out.len() == 1 { format!("{} is", out[0]) } else { format!("{} are", out.join(", ")) },
                        d.name
                    )
                };
                format!(
                    "Rowcomb took a checkpoint of \"{}\" first ({}, {:.1} s). The user can see what this command changes, and roll it back.{but}{series}",
                    d.name,
                    summary(&c),
                    start.elapsed().as_secs_f64()
                )
            }
            Err(why) => not(why),
        })
    }
}

fn summary(c: &Checkpoint) -> String {
    let held = || c.tables.iter().filter(|t| t.file.is_some());
    format!("{} tables, {} rows", held().count(), held().map(|t| t.rows).sum::<u64>())
}

/// A checkpoint for programs, without everything that is in it.
pub fn about(c: &Checkpoint) -> Value {
    json!({"id": c.id, "taken": c.taken, "name": c.name, "why": c.why, "kind": c.kind, "tables": c.tables.len(), "rows": c.tables.iter().map(|t| t.rows).sum::<u64>(), "too_large": c.left_out()})
}

/// The same changes with a column for each field, for documents that are kept as one text.
/// What changed in a table, for the page. `reviewed` names the changes that somebody has looked at.
pub(crate) fn shown(d: &Database, t: &TableChanges, reviewed: &[String]) -> Value {
    // The marks belong to what is kept, and people see it with its fields.
    let mut one = json!(fields(d, t));
    for (r, row) in t.rows.iter().zip(one["rows"].as_array_mut().into_iter().flatten()) {
        let id = crate::short_name(&json!([t.table, r]).to_string());
        row["reviewed"] = json!(reviewed.contains(&id));
        row["id"] = json!(id);
    }
    one["seen"] = json!(t.seen);
    one
}
fn fields(d: &Database, t: &TableChanges) -> TableChanges {
    let mut t = t.clone();
    if d.address.kind != address::Kind::Mongo || t.columns != ["_id", "document"] {
        return t;
    }
    use rowcomb_drivers::mongo::{ORDER, order_in, unfold};
    let raw = t.rows.clone();
    let all: Vec<_> = t.rows.iter().flat_map(|r| [&r.before, &r.now]).flatten().collect();
    let (columns, rows) = unfold(&all);
    let mut rows = rows.into_iter();
    for r in &mut t.rows {
        r.before = r.before.is_some().then(|| rows.next()).flatten();
        r.now = r.now.is_some().then(|| rows.next()).flatten();
    }
    if !columns.is_empty() {
        t.columns = columns;
    }
    // Two documents with the same fields in another order are different ones, and that would show nowhere.
    let orders = |r: &rowcomb_memory::Row| Some((order_in(r.before.as_ref()?), order_in(r.now.as_ref()?)));
    let moved: Vec<_> = raw.iter().zip(&t.rows).map(|(raw, r)| orders(raw).filter(|_| r.before == r.now)).collect();
    if moved.iter().any(Option::is_some) {
        t.columns.push(ORDER.into());
        for (r, m) in t.rows.iter_mut().zip(moved) {
            let (before, now) = m.unzip();
            r.before.iter_mut().for_each(|b| b.push(before.clone()));
            r.now.iter_mut().for_each(|n| n.push(now.clone()));
        }
    }
    t
}

/// Changes in words. With `rows`, the rows themselves as well.
/// In words. `between` names two databases, if this isn't about two times.
pub(crate) fn tell(c: &Changes, rows: bool, between: Option<(&str, &str)>) -> String {
    if c.tables.is_empty() && c.others.is_empty() {
        return "  Nothing has changed".into();
    }
    let n = |sign: &str, n: u64| if n == 0 { String::new() } else { format!("{sign}{n}") };
    let note = |t: &TableChanges| match () {
        _ if t.made => between.map_or("a new table".to_string(), |b| format!("the table is only in {}", b.0)),
        _ if t.dropped => between.map_or("the table is gone".to_string(), |b| format!("the table is only in {}", b.1)),
        _ if between.is_some() && t.too_large => "too large to copy, so its rows weren't compared".to_string(),
        _ if t.unknown => "too large to copy, so what changed in it isn't known, and it can't be rolled back".to_string(),
        _ if t.too_large => "too large to copy, so it can't be rolled back".to_string(),
        _ => t.structure.join(", "),
    };
    let table = columns(
        &c.tables
            .iter()
            .map(|t| vec![format!("  {}", t.table), n("+", t.new), n("~", t.changed), n("−", t.gone), note(t)])
            .collect::<Vec<_>>(),
    );
    let mut text = [vec![table], c.others.iter().map(|o| format!("  {o}")).collect()].concat().join("\n");
    if rows {
        for t in &c.tables {
            let plain = |v: &Option<String>| {
                v.as_ref().map_or("·".to_string(), |v| v.chars().map(|c| if c.is_control() { ' ' } else { c }).take(60).collect())
            };
            for r in &t.rows {
                text += "\n";
                text += &match (&r.before, &r.now) {
                    (Some(b), Some(n)) => {
                        let cells = t
                            .columns
                            .iter()
                            .zip(b.iter().zip(n))
                            .filter(|(_, (b, n))| b != n)
                            .map(|(c, (b, n))| format!("{c}: {} → {}", plain(b), plain(n)));
                        format!("  ~ {}  {}", r.key.iter().map(plain).collect::<Vec<_>>().join(", "), cells.collect::<Vec<_>>().join("; "))
                    }
                    (None, Some(n)) => format!("  + {}", n.iter().map(plain).collect::<Vec<_>>().join(", ")),
                    (b, _) => format!("  − {}", b.iter().flatten().map(plain).collect::<Vec<_>>().join(", ")),
                };
            }
            let shown = t.rows.len() as u64;
            if shown < t.new + t.changed + t.gone {
                text += &format!("\n  and {} more", t.new + t.changed + t.gone - shown);
            }
        }
    }
    text
}
