//! Talks to databases, one family at a time.
//!
//! A driver never decides what may be done. It also never puts a password into an error, and whatever only reads is kept from writing by
//! the database itself, not by a look at the text.
pub mod postgres;

/// What went wrong, as a sentence for people. It never holds a password.
pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub columns: Vec<String>,
    pub to: String,
    pub to_columns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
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
}
