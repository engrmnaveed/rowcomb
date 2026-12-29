//! Where checkpoints are kept, and how one is taken.
use crate::{Print, Result};
use rowcomb_drivers::{Counter, Keep, Object, Table};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::HashSet,
    fs,
    io::{BufRead as _, BufReader, BufWriter, Write as _},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Everything about a checkpoint but the rows.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checkpoint {
    pub version: u32,
    /// Its folder. Later ones sort after earlier ones.
    pub id: String,
    /// Seconds since 1970.
    pub taken: u64,
    /// Why it was taken, for people.
    pub why: String,
    /// What the user calls it. It stands in a file of its own, so that the rest never has to be written again.
    #[serde(skip)]
    pub name: Option<String>,
    /// If it is held against another database than the one it was taken of.
    #[serde(skip)]
    pub elsewhere: Option<Names>,
    pub kind: Kind,
    /// The checkpoint that this one was taken for, before rolling back to it.
    pub beside: Option<String>,
    pub identity: Option<String>,
    pub mark: Option<String>,
    pub tables: Vec<Kept>,
    pub objects: Vec<Object>,
    pub counters: Vec<Counter>,
}
impl Checkpoint {
    /// The same for comparing another database with it. Nothing that a server knows about its own history says anything about another one.
    pub fn against(self, there: &str, here: &str) -> Checkpoint {
        Checkpoint { elsewhere: Some(Names { there: there.into(), here: here.into() }), identity: None, mark: None, ..self }
    }
    /// The same with everything as it would stand in the database that it is held against.
    pub(crate) fn as_here(&self, db: &mut dyn Keep, is: &[Object]) -> Result<Cow<'_, Checkpoint>> {
        if self.elsewhere.is_none() {
            return Ok(Cow::Borrowed(self));
        }
        Ok(Cow::Owned(Checkpoint { objects: db.as_here(&self.objects, &self.counters, is)?, ..self.clone() }))
    }
    /// The tables that aren't in it, because they were too large.
    pub fn left_out(&self) -> Vec<String> {
        self.tables.iter().filter(|t| t.file.is_none()).map(|t| t.table.shown()).collect()
    }
    /// What holds data and is never kept, whatever its size. That it was there is known, and what was in it isn't.
    pub fn not_kept(&self) -> Vec<String> {
        self.objects.iter().filter(|o| o.kind == "time series").map(|o| o.name.clone()).collect()
    }
}

/// Which tables are copied although they are large.
#[derive(Clone, Copy)]
pub enum Copy<'a> {
    /// None.
    Usual,
    All,
    /// Those for which this says so.
    Where(&'a dyn Fn(&str) -> bool),
}

/// What a checkpoint was taken for. What changed is shown since the last start, and not since the last command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// By hand, when a database was opened for the first time, or when an agent began to work.
    Start,
    /// Before a single command that destroys something.
    Command,
    /// Before rolling back.
    Back,
    /// To compare another database with it.
    Compare,
}

/// Two databases that are compared, by the names that people know them by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Names {
    /// The one that the checkpoint is of.
    pub there: String,
    pub here: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept {
    pub table: Table,
    /// Names this very table in its database.
    pub sign: String,
    pub rows: u64,
    pub print: String,
    /// The file with the rows. `None` if the table was too large to copy.
    pub file: Option<String>,
}

/// Hears about every table before it is copied: the table, its number, and how many there are.
pub type News<'a> = &'a mut dyn FnMut(&Table, usize, usize);

/// The checkpoints of one database.
pub struct Store {
    dir: PathBuf,
    /// Tables that take more bytes are only copied if the user has said yes.
    pub large_from: i64,
    /// So much of the disk all checkpoints of this database may take, except for the last one of each kind and those with a name.
    pub most_space: u64,
}

/// What counts as a large table, if nobody says something else.
pub const LARGE: i64 = 1 << 30;
/// So many checkpoints of each kind are kept for each database.
const MOST: [(Kind, usize); 4] = [(Kind::Start, 5), (Kind::Command, 4), (Kind::Back, 2), (Kind::Compare, 2)];

/// So many can have a name. They are never cleaned away, so there has to be an end.
const NAMED: usize = 20;

fn failed(what: &str) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Makes a folder that only the user can look into. Checkpoints hold data as plainly as the database does.
fn private(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

impl Store {
    /// `name` says which database this is, and in which project. Its last line is the part that people would recognise.
    pub fn new(state: &Path, name: &str) -> Store {
        let last = name.lines().last().unwrap_or("");
        let plain: String = last.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let plain = &plain[plain.len().saturating_sub(60)..];
        Store {
            dir: state.join("checkpoints").join(format!("{plain}-{}", &blake3::hash(name.as_bytes()).to_hex()[..16])),
            large_from: LARGE,
            most_space: 2 << 30,
        }
    }

    /// Where its checkpoints are.
    pub fn folder(&self) -> &Path {
        &self.dir
    }

    /// All checkpoints, the newest first. One that can't be read is left out.
    pub fn all(&self) -> Vec<Checkpoint> {
        let mut names: Vec<_> =
            fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names.reverse();
        let read = |n: &String| {
            let c: Checkpoint = serde_json::from_slice(&fs::read(self.dir.join(n).join("about.json")).ok()?).ok()?;
            Some(Checkpoint { name: fs::read_to_string(self.dir.join(n).join("name.txt")).ok(), ..c })
        };
        names.iter().filter_map(read).filter(|c| c.version == 1).collect()
    }

    /// The one with this id or this name.
    pub fn find(&self, which: &str) -> Option<Checkpoint> {
        self.all().into_iter().find(|c| c.id == which || c.name.as_deref() == Some(which))
    }

    /// Gives a checkpoint a name, or another one. From then on it stays until the user deletes it.
    pub fn call(&self, id: &str, name: &str) -> Result<()> {
        let (all, name) = (self.all(), name.trim());
        let c = all.iter().find(|c| c.id == id).ok_or("This checkpoint is gone")?;
        if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
            return Err("A name has up to 60 letters, on one line".into());
        }
        if name.chars().all(|c| c.is_ascii_digit() || c == '-') {
            return Err("A name needs a letter, or it would look like the number of a checkpoint".into());
        }
        if all.iter().any(|o| o.id != id && o.name.as_deref() == Some(name)) {
            return Err(format!("Another checkpoint is called {name} already"));
        }
        if c.name.is_none() && all.iter().filter(|c| c.name.is_some()).count() >= NAMED {
            return Err(format!("{NAMED} checkpoints have a name, and more would fill the disk. Delete one first, in your own terminal"));
        }
        let (dir, open) = (self.dir.join(id), self.dir.join(id).join(".name"));
        fs::write(&open, name).and_then(|_| fs::rename(&open, dir.join("name.txt"))).map_err(failed("The name can't be saved"))
    }

    /// The space that all of them take, in bytes. What several share is only there once.
    pub fn space(&self) -> u64 {
        let mut seen = HashSet::new();
        let all =
            fs::read_dir(&self.dir).into_iter().flatten().flatten().flat_map(|e| fs::read_dir(e.path()).into_iter().flatten().flatten());
        all.filter_map(|e| e.metadata().ok()).filter(|m| is_another(m, &mut seen)).map(|m| m.len()).sum()
    }

    /// What this one takes of the disk, besides files that were seen in others already.
    fn adds(&self, id: &str, seen: &mut HashSet<(u64, u64)>) -> u64 {
        let files = fs::read_dir(self.dir.join(id)).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok());
        files.filter(|m| is_another(m, seen)).map(|m| m.len()).sum()
    }

    /// Takes a checkpoint. `large` allows tables above 1 GB. `news` hears about every table before it is copied.
    pub fn take(&self, db: &mut dyn Keep, kind: Kind, why: &str, copy: Copy, news: News) -> Result<Checkpoint> {
        self.take_beside(db, kind, why, copy, None, news)
    }

    /// The checkpoint that changes are shown against, unless somebody picks another one.
    pub fn start(&self) -> Option<Checkpoint> {
        self.all().into_iter().find(|c| c.kind == Kind::Start)
    }

    /// The same before rolling back to the checkpoint `beside`, which must not be cleaned up meanwhile.
    pub(crate) fn take_beside(
        &self,
        db: &mut dyn Keep,
        kind: Kind,
        why: &str,
        copy: Copy,
        beside: Option<&str>,
        news: News,
    ) -> Result<Checkpoint> {
        let before = self.all().into_iter().next();
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let id = format!("{:012}-{:03}", time.as_secs(), time.subsec_millis());
        private(self.dir.parent().unwrap_or(&self.dir))
            .and_then(|_| private(&self.dir))
            .map_err(failed("The folder for checkpoints can't be made"))?;
        // Under another name until it is complete, so that half of one is never taken for a whole.
        let open = self.dir.join(format!(".{id}"));
        private(&open).map_err(failed("The folder for a checkpoint can't be made"))?;
        let done = self.fill(db, &open, before, copy, news).and_then(|c| {
            let c = Checkpoint { id: id.clone(), taken: time.as_secs(), why: why.to_string(), kind, beside: beside.map(String::from), ..c };
            let text = serde_json::to_vec(&c).map_err(|e| e.to_string())?;
            fs::write(open.join("about.json"), text).map_err(failed("The checkpoint can't be written"))?;
            fs::rename(&open, self.dir.join(&id)).map_err(failed("The checkpoint can't be finished"))?;
            Ok(c)
        });
        if done.is_err() {
            let _ = fs::remove_dir_all(&open);
        } else {
            self.tidy();
        }
        done
    }

    fn fill(&self, db: &mut dyn Keep, open: &Path, before: Option<Checkpoint>, copy: Copy, news: News) -> Result<Checkpoint> {
        let identity = db.identity()?;
        db.hold_still()?;
        let done = (|| -> Result<_> {
            let mark = db.mark()?;
            let all = db.tables()?;
            let tables: Vec<&Table> = all.iter().filter(|t| t.holds_rows()).collect();
            let mut kept = vec![];
            for (i, t) in tables.iter().enumerate() {
                news(t, i, tables.len());
                let file = format!("{i}.rows");
                let sign = db.sign(t)?;
                // A table in which nothing was written since the last checkpoint isn't copied again. Both share the file.
                let same = before.as_ref().filter(|b| b.identity.is_some() && b.identity == identity).and_then(|b| {
                    let old = b.tables.iter().find(|k| k.sign == sign && k.table.columns == t.columns && k.table.key == t.key)?;
                    let (from, mark) =
                        (self.dir.join(&b.id).join(old.file.as_ref()?), b.mark.as_ref().filter(|m| is_later(mark.as_deref(), m))?);
                    let (rows, written) = db.count(t, Some(mark)).ok()?;
                    (written == 0 && rows == old.rows && fs::hard_link(from, open.join(&file)).is_ok()).then(|| old.clone())
                });
                if let Some(old) = same {
                    kept.push(Kept { table: (*t).clone(), file: Some(file), ..old });
                    continue;
                }
                let wanted = match copy {
                    Copy::Usual => false,
                    Copy::All => true,
                    Copy::Where(wanted) => wanted(&t.shown()),
                };
                if t.bytes > self.large_from && !wanted {
                    let (rows, _) = db.count(t, None)?;
                    kept.push(Kept { table: (*t).clone(), sign, rows, print: String::new(), file: None });
                    continue;
                }
                let out = fs::File::create(open.join(&file)).map_err(failed("The checkpoint can't be written"))?;
                let mut out = zstd::Encoder::new(BufWriter::new(out), 1).map_err(failed("The checkpoint can't be written"))?;
                let mut print = Print::default();
                let columns: Vec<&str> = t.kept().iter().map(|c| c.name.as_str()).collect();
                db.lines(t, &columns, None, &mut |line| {
                    print.add(line);
                    out.write_all(line).and_then(|_| out.write_all(b"\n")).map_err(failed("The checkpoint can't be written"))
                })?;
                out.finish().and_then(|mut w| w.flush()).map_err(failed("The checkpoint can't be written"))?;
                kept.push(Kept { table: (*t).clone(), sign, rows: print.rows, print: print.text(), file: Some(file) });
            }
            Ok((mark, kept, db.counters()?, db.objects()?))
        })();
        db.rest()?;
        let (mark, tables, counters, objects) = done?;
        Ok(Checkpoint {
            version: 1,
            id: String::new(),
            taken: 0,
            why: String::new(),
            name: None,
            elsewhere: None,
            kind: Kind::Start,
            beside: None,
            identity,
            mark,
            tables,
            objects,
            counters,
        })
    }

    /// Sends every row of a table in a checkpoint.
    pub fn read(&self, c: &Checkpoint, k: &Kept, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let file =
            k.file.as_ref().ok_or_else(|| format!("{} was too large to copy, so its rows aren't in the checkpoint", k.table.shown()))?;
        let from = fs::File::open(self.dir.join(&c.id).join(file)).map_err(failed("The checkpoint can't be read"))?;
        let mut from = BufReader::with_capacity(1 << 20, zstd::Decoder::new(from).map_err(failed("The checkpoint can't be read"))?);
        let mut line = vec![];
        while from.read_until(b'\n', &mut line).map_err(failed("The checkpoint is damaged"))? > 0 {
            line.pop();
            take(&line)?;
            line.clear();
        }
        Ok(())
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        // Only folders that are checkpoints, whatever the name says.
        match self.all().iter().find(|c| c.id == id) {
            Some(c) => fs::remove_dir_all(self.dir.join(&c.id)).map_err(failed("The checkpoint can't be deleted")),
            None => Err(format!("There is no checkpoint {id}")),
        }
    }

    fn tidy(&self) {
        let all = self.all();
        // The last roll back must stay possible, in both directions, so what it went back to stays as well.
        let needed = all.iter().find(|c| c.kind == Kind::Back).and_then(|b| b.beside.clone());
        for (kind, most) in MOST {
            for old in all.iter().filter(|c| c.kind == kind && c.name.is_none()).skip(most).filter(|c| Some(&c.id) != needed.as_ref()) {
                let _ = fs::remove_dir_all(self.dir.join(&old.id));
            }
        }
        // A few of a large database can take more of the disk than many of a small one.
        let all = self.all();
        let last_of = |c: &Checkpoint| all.iter().find(|o| o.kind == c.kind).is_some_and(|o| o.id == c.id);
        let (stay, can_go): (Vec<_>, Vec<_>) = all.iter().partition(|c| c.name.is_some() || Some(&c.id) == needed.as_ref() || last_of(c));
        let mut seen = HashSet::new();
        for c in stay {
            self.adds(&c.id, &mut seen);
        }
        // From the newest to the oldest: each one stays as long as there is room for what only it and older ones have.
        let mut taken = 0;
        for c in can_go {
            let more = self.adds(&c.id, &mut seen);
            // One that shares its rows with others takes next to nothing, and to delete it would win nothing.
            if more > self.most_space / 1000 && taken + more > self.most_space {
                let _ = fs::remove_dir_all(self.dir.join(&c.id));
            } else {
                taken += more;
            }
        }
        // What was left behind by a program that ended in the middle of a checkpoint, a day ago or more.
        for e in fs::read_dir(&self.dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')) {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t.as_secs() > 86_400);
            if old {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Whether this file wasn't counted yet under another name.
#[cfg(unix)]
fn is_another(m: &fs::Metadata, seen: &mut HashSet<(u64, u64)>) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    seen.insert((m.dev(), m.ino()))
}
/// There a file doesn't say which one it is, so what several share is counted for each.
#[cfg(not(unix))]
fn is_another(_: &fs::Metadata, _: &mut HashSet<(u64, u64)>) -> bool {
    true
}

/// Whether the history went on from `then` to `now`. If it didn't, it is another history, and a mark in it means nothing.
pub(crate) fn is_later(now: Option<&str>, then: &str) -> bool {
    match (now.and_then(|n| n.parse::<u64>().ok()), then.parse::<u64>()) {
        (Some(now), Ok(then)) => now >= then && now - then < 1 << 31,
        _ => false,
    }
}
