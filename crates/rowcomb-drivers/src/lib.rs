//! Talks to databases, one family at a time.
//!
//! A driver never decides what may be done. It also never puts a password into an error, and whatever only reads is kept from writing by
//! the database itself, not by a look at the text.
pub mod clickhouse;
pub mod duck;
pub mod edit;
pub mod lines;
pub mod mongo;
pub mod mysql;
pub mod names;
pub mod plan;
pub mod postgres;
pub mod redis;
pub mod rights;
pub mod sqlite;
pub mod tls;
mod wire;

pub use edit::{Do, Edit, Next, Run};
pub use plan::{Plan, Step};
pub use rights::Rights;
use serde::{Deserialize, Serialize};

/// What went wrong, as a sentence for people. It never holds a password.
pub type Result<T> = std::result::Result<T, String>;

/// What it takes to connect, besides the address.
#[derive(Clone, Default)]
pub struct Way {
    /// The user's own settings, such as `PGPASSWORD`.
    pub shell: rowcomb_reach::text::Vars,
    /// The project's folder, for files that an address names.
    pub folder: std::path::PathBuf,
    /// From the keychain.
    pub password: Option<rowcomb_reach::address::Secret>,
    /// Where to connect, in place of asking which computer has this name. The certificate must be made for the name all the same.
    pub at: Option<std::net::SocketAddr>,
    /// It goes through a tunnel, so it is encrypted already.
    pub safe: bool,
    /// The one certificate that the user has accepted for this server.
    pub certificate: Option<String>,
    /// The user has accepted that this server offers no encryption.
    pub unencrypted: bool,
    /// Why the server was refused, if it was because of its encryption.
    pub refused: std::sync::Arc<std::sync::Mutex<Option<Refused>>>,
}
impl Way {
    pub(crate) fn any_certificate(&self) -> bool {
        self.safe || self.unencrypted
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// The reason is a sentence for people, and the other its fingerprint.
    Certificate {
        why: String,
        print: String,
    },
    Unencrypted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// The type as the database writes it, such as `numeric(8,1)`.
    pub kind: String,
    pub nullable: bool,
    pub default: Option<String>,
    /// The database works out its value, so it can't be written.
    pub generated: bool,
}

/// A link from one table to another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub columns: Vec<String>,
    pub to: String,
    pub to_columns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub schema: String,
    pub name: String,
    /// `table`, `view`, `materialized view` or `foreign table`.
    pub kind: String,
    pub columns: Vec<Column>,
    /// The columns that name a row. Empty if nothing does.
    pub key: Vec<String>,
    pub links: Vec<Link>,
    /// About how many rows, if the database has an idea.
    pub rows: Option<i64>,
    pub bytes: i64,
}

/// Some rows, with every value as text. `None` is NULL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    pub columns: Vec<String>,
    pub kinds: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// There are more than these.
    pub more: bool,
    /// At least one value is so long that only its beginning is here.
    pub cut: bool,
}

/// Which rows of a table are wanted.
#[derive(Clone, Debug, Default)]
pub struct Window {
    /// Go on after the row with this key. Empty means from the start.
    pub after: Vec<String>,
    /// Go backwards from `after`, or from the end.
    pub back: bool,
    pub limit: usize,
    /// Sort by this column first, and from large to small if the second is true.
    pub sort: Option<(String, bool)>,
    /// Only rows in which some value contains this text.
    pub find: Option<String>,
    /// Only rows for which this holds, in the database's own language: what stands behind `where` in SQL, a filter such as
    /// `{kind: "Apple"}` for MongoDB, a pattern such as `cache:*` for Redis. Somebody else has written it, so it is run like a question.
    pub filter: Option<String>,
}
impl Window {
    /// The condition, if there is one.
    pub(crate) fn condition(&self) -> Option<&str> {
        self.filter.as_deref().map(|f| f.trim().trim_end_matches(';').trim_end()).filter(|f| !f.is_empty())
    }
}

impl Table {
    /// Whether its rows can be remembered. A view holds none of its own.
    pub fn holds_rows(&self) -> bool {
        ["table", "keys", "collection"].contains(&self.kind.as_str())
    }
    /// The columns whose values are kept: all but those that the database works out itself.
    pub fn kept(&self) -> Vec<&Column> {
        self.columns.iter().filter(|c| !c.generated).collect()
    }
    /// Its name for people: without the schema that everybody uses.
    pub fn shown(&self) -> String {
        if ["public", "main", ""].contains(&self.schema.as_str()) { self.name.clone() } else { format!("{}.{}", self.schema, self.name) }
    }
    /// Whether an object's full name means this table. Each database writes it in its own way: with a schema or without, in quotes of two
    /// kinds.
    pub fn is_called(&self, full: &str) -> bool {
        let quoted = |n: &str| format!("\"{}\"", n.replace('"', "\"\""));
        let names = [self.name.clone(), quoted(&self.name), format!("`{}`", self.name.replace('`', "``"))];
        let bare = ["", "main", "public"].contains(&self.schema.as_str()) && names.iter().any(|n| n == full);
        bare || [self.schema.clone(), quoted(&self.schema)].iter().any(|s| names.iter().any(|n| format!("{s}.{n}") == full))
    }
}

/// Something that can be made again: a table, an index, a view and so on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Object {
    /// What it is, in words.
    pub kind: String,
    /// Its full name in SQL. With its kind, it names one object.
    pub name: String,
    /// The table it belongs to, if it goes with one.
    pub of: Option<String>,
    /// Makes it.
    pub sql: String,
}

impl Object {
    /// Its name for people: without the table it belongs to, the schema that everybody uses, and quotes.
    pub fn short(&self) -> String {
        let own = self.name.strip_prefix(&format!("{} ", self.of.as_deref().unwrap_or(""))).unwrap_or(&self.name);
        without_quotes(own.trim_start_matches("public."))
    }
    /// The same where its table is known already, so the schema of that table goes without saying. Statements put it in front again.
    pub fn own_name(&self) -> String {
        let of = self.of.as_deref().unwrap_or("");
        let own = self.name.strip_prefix(&format!("{of} ")).unwrap_or(&self.name);
        let mut quoted = false;
        let point = of.char_indices().find(|(_, c)| {
            quoted ^= ['"', '`'].contains(c);
            *c == '.' && !quoted
        });
        let own = point.and_then(|p| own.strip_prefix(&of[..=p.0])).unwrap_or(own);
        without_quotes(own.trim_start_matches("public."))
    }
}
fn without_quotes(own: &str) -> String {
    // Two quotes inside of a name are one that belongs to it. A single one there means that these are two names.
    let bare = ['"', '`'].iter().find_map(|q| {
        let (inside, twice) = (own.strip_prefix(*q)?.strip_suffix(*q)?, format!("{q}{q}"));
        (!inside.replace(&twice, "").contains(*q)).then(|| inside.replace(&twice, &q.to_string()))
    });
    bare.unwrap_or_else(|| own.to_string())
}

/// The state of something that counts up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counter {
    pub name: String,
    /// The table whose rows it counts, as [`Table::shown`] writes it.
    #[serde(default)]
    pub of: Option<String>,
    pub last: i64,
    pub used: bool,
}

/// What must be done to put a table back.
#[derive(Debug)]
pub struct Back {
    /// The table as it was.
    pub table: Table,
    pub how: How,
}
#[derive(Debug)]
pub enum How {
    /// Only some rows. `remove` are lines with keys, the others are whole rows in lines.
    Rows { remove: Vec<Vec<u8>>, change: Vec<Vec<u8>>, add: Vec<Vec<u8>> },
    /// All of them. `again` means that the table itself has to be made again, because it is gone or has other columns.
    Whole { again: bool },
}

/// How much is rolled back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Everything,
    /// The tables of the plan, with their indexes, links, triggers and whatever else belongs to them.
    Table,
    /// Single rows, and nothing around them.
    Rows,
}

/// A link between two tables, and the values in it that lead to no row.
#[derive(Debug)]
pub struct Astray {
    pub from: String,
    pub columns: Vec<String>,
    pub to: String,
    pub values: std::collections::HashSet<Vec<Option<String>>>,
}

/// Takes one line, which holds one row.
pub type Take<'a> = &'a mut dyn FnMut(&[u8]) -> Result<()>;

/// Sends the rows of a whole table, as they were.
pub type Feed<'a> = &'a mut dyn FnMut(&Table, Take) -> Result<()>;

/// What the memory needs from a database. Rows travel as [lines].
pub trait Keep {
    /// Names the server and the database, so that a checkpoint is never compared with something else. `None` if the database can't say it.
    fn identity(&mut self) -> Result<Option<String>>;
    fn tables(&mut self) -> Result<Vec<Table>>;
    fn objects(&mut self) -> Result<Vec<Object>>;
    fn counters(&mut self) -> Result<Vec<Counter>>;
    /// From here to `rest`, everything is seen as it was at one moment, if the database can do that.
    fn hold_still(&mut self) -> Result<()>;
    /// Ends what `hold_still` or `begin` have begun, and takes back what isn't final.
    fn rest(&mut self) -> Result<()>;
    /// A mark in the history of the database. Whatever is written later can be told from it. `None` if the database has no such thing.
    fn mark(&mut self) -> Result<Option<String>>;
    /// Names this very table. Another one with the same name has another sign.
    fn sign(&mut self, t: &Table) -> Result<String>;
    /// How many rows there are, and how many of them were written since the mark.
    fn count(&mut self, t: &Table, since: Option<&str>) -> Result<(u64, u64)>;
    /// Sends rows, sorted by key, with the given columns. With a mark, only those written since.
    fn lines(&mut self, t: &Table, columns: &[&str], since: Option<&str>, take: Take) -> Result<()>;

    /// Whether a row, as a whole line, would be gone by now without anybody deleting it. Such a row counts neither before nor afterwards.
    fn is_over(&self, _line: &[u8]) -> bool {
        false
    }
    /// How things of another database would stand in this one. Who owns something, and who may do what, belongs to a server and not to what is
    /// in it, so that stays as `is` has it here. `counters` are those of the other one.
    fn as_here(&mut self, was: &[Object], _counters: &[Counter], _is: &[Object]) -> Result<Vec<Object>> {
        Ok(was.to_vec())
    }
    /// What a person has to know before a roll back begins, if it can't be done in one step. `structure` means that more than rows differ,
    /// `tables` are those that differ, and `rows` is how many rows do.
    fn caveat(&mut self, _structure: bool, _tables: &[String], _rows: u64) -> Result<Option<String>> {
        Ok(None)
    }
    /// Whether something is final already, although `finish` hasn't come yet. Then nobody may say that nothing was done.
    fn is_half_done(&self) -> bool {
        false
    }

    /// Begins to write. The tables are locked against others who write.
    fn begin(&mut self, tables: &[Table]) -> Result<()>;
    /// Puts tables back. `feed` sends the lines of a whole table. `was` is everything that there was. What came later has to go, as far as
    /// the scope reaches, and nothing beyond it may be lost on the way: then this has to fail. Rolling back everything can take more tables
    /// along than the plan holds, for example when a type has to be made again. `tables` are all that can be asked for. Returns those that
    /// were made again although the plan didn't say so.
    fn put_back(&mut self, plan: &[Back], tables: &[Table], was: &[Object], scope: Scope, feed: Feed) -> Result<Vec<Table>>;
    /// Links from or to these tables that lead nowhere, for databases that don't check them during a roll back.
    fn astray(&mut self, _tables: &[String]) -> Result<Vec<Astray>> {
        Ok(vec![])
    }
    /// Comes last, right before `finish`, because some databases can't take it back.
    fn set_counters(&mut self, counters: &[Counter]) -> Result<()>;
    /// Makes final what was written since `begin`.
    fn finish(&mut self) -> Result<()>;
}

/// For what can only be counted from the start: how many rows are left out, and how many are read, which is one more than wanted if they come
/// from the start. `after` holds the place of the row to go on from.
pub(crate) fn counted_window(w: &Window, all: impl FnOnce() -> Result<u64>) -> Result<(u64, u64)> {
    let place = w.after.first().and_then(|n| n.parse::<u64>().ok());
    if !w.back {
        return Ok((place.unwrap_or(0), w.limit as u64 + 1));
    }
    let end = place.map_or_else(all, |n| Ok(n.saturating_sub(1)))?;
    let first = end.saturating_sub(w.limit as u64);
    Ok((first, end - first))
}

/// Takes some rows of many.
pub type Piece<'a> = &'a mut dyn FnMut(&Rows) -> Result<()>;
/// Hands rows on before they take much memory, however many there are and however long they are.
pub(crate) struct Pieces<'a> {
    each: Piece<'a>,
    piece: Rows,
    bytes: usize,
    sent: bool,
}
impl<'a> Pieces<'a> {
    const ROWS: usize = 5_000;
    const BYTES: usize = 4 << 20;
    pub fn new(t: &Table, each: Piece<'a>) -> Pieces<'a> {
        let of = |f: fn(&Column) -> &String| t.columns.iter().map(f).cloned().collect();
        let piece = Rows { columns: of(|c| &c.name), kinds: of(|c| &c.kind), rows: vec![], more: false, cut: false };
        Pieces { each, piece, bytes: 0, sent: false }
    }
    pub fn push(&mut self, row: Vec<Option<String>>) -> Result<()> {
        self.bytes += row.iter().flatten().map(String::len).sum::<usize>() + 24 * row.len();
        self.piece.rows.push(row);
        if self.piece.rows.len() >= Self::ROWS || self.bytes >= Self::BYTES { self.send() } else { Ok(()) }
    }
    fn send(&mut self) -> Result<()> {
        (self.each)(&self.piece)?;
        self.piece.rows.clear();
        (self.bytes, self.sent) = (0, true);
        Ok(())
    }
    pub fn end(mut self) -> Result<()> {
        if self.sent && self.piece.rows.is_empty() { Ok(()) } else { self.send() }
    }
}
/// So long a single statement may take that goes through a whole table to save it.
pub(crate) const HOURS: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

/// One family of databases: what the memory needs, and what people and agents look at.
pub trait Driver: Keep + Send {
    /// One window of a table's rows.
    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows>;
    /// Every row that a window would show if it had no end, in pieces: each row once, whoever writes meanwhile. The first piece names the
    /// columns, also if there is no row at all.
    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()>;
    /// How many rows a window without a limit would have. That can take long in a large table.
    fn matching(&mut self, t: &Table, w: &Window) -> Result<u64>;
    /// One question by somebody else. The database itself has to keep it from writing.
    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows>;
    /// How the database would answer a question, or how it did if `run` is wanted. The question goes through the same protection as in `ask`.
    fn plan(&mut self, _question: &str, _run: bool) -> Result<Plan> {
        Err("This database has no plan that it could show".into())
    }
    /// Writes what a person has changed by hand, all of it or nothing. Links and triggers work as they do for everybody.
    fn change(&mut self, t: &Table, edits: &[Edit]) -> Result<()>;
    /// Writes many new rows into these columns, all of them or none. Triggers and rules work as they do for everybody.
    fn bring(&mut self, _t: &Table, _columns: &[String], _next: Next) -> Result<u64> {
        Err("Rowcomb can't bring rows into this database".into())
    }
    /// Runs one statement that may change something, and says how many rows it changed. `None` if that can't be said, or can't be tried
    /// without doing it.
    fn run_one(&mut self, statement: &str, how: Run) -> Result<Option<u64>>;
    /// Something that is different when rows may have changed. Asking for it must cost almost nothing.
    fn pulse(&mut self) -> Result<String>;
    /// Whether this connection is of no use any more.
    fn is_closed(&self) -> bool;
    /// Fills in what is only known after a look at some rows, for databases whose tables have no fixed columns. Only for showing it.
    fn describe(&mut self, _tables: &mut [Table]) -> Result<()> {
        Ok(())
    }
    /// What one table is made of besides its columns: how it is made, its indexes, rules, links and triggers, and the text of a view, each as
    /// the database itself writes it. Only for showing it.
    fn parts(&mut self, t: &Table) -> Result<Vec<Object>> {
        let itself = |o: &Object| ["table", "view", "materialized view"].contains(&o.kind.as_str()) && t.is_called(&o.name);
        Ok(self.objects()?.into_iter().filter(|o| o.of.as_ref().map_or_else(|| itself(o), |of| t.is_called(of))).collect())
    }
    /// The values that a column can only have, where its type doesn't say them by itself.
    fn choices(&mut self, _t: &Table) -> Result<Vec<(String, Vec<String>)>> {
        Ok(vec![])
    }
    /// Which server this is, with its version, for people.
    fn server(&mut self) -> Result<String>;
    /// What this login may do with these tables. `None` if the server doesn't say it.
    fn rights(&mut self, tables: &[Table]) -> Result<Option<Rights>>;
    /// Lets go of what others may need, until the next use.
    fn let_go(&mut self) {}
    /// What it can't be used for, if there is anything.
    fn lack(&self) -> Option<String> {
        None
    }
    /// Whether it still leads to the right server, after a rest.
    fn still_fits(&mut self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Object;

    #[test]
    fn a_name_is_said_without_what_goes_without_saying() {
        for (name, of, short, own) in [
            ("farm.\"by roof\"", "farm.barns", "farm.\"by roof\"", "by roof"),
            ("\"my farm\".\"by.roof\"", "\"my farm\".\"a.b\"", "\"my farm\".\"by.roof\"", "by.roof"),
            ("\"by \"\"roof\"", "\"a.b\"", "by \"roof", "by \"roof"),
            ("farm.barns tall", "farm.barns", "tall", "tall"),
            ("public.by_roof", "public.barns", "by_roof", "by_roof"),
            ("other.by_roof", "farm.barns", "other.by_roof", "other.by_roof"),
        ] {
            let o = Object { kind: "index".into(), name: name.into(), of: Some(of.into()), sql: String::new() };
            assert_eq!((o.short().as_str(), o.own_name().as_str()), (short, own), "{name}");
        }
    }
}
