//! Changes that a person makes by hand.
use crate::Table;

/// One row, as somebody wants to have it.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub what: Do,
    /// Names the row. Empty for a new one.
    pub key: Vec<String>,
    /// The values as the person saw them. If one of them is different by now, nothing is written.
    pub was: Vec<(String, Option<String>)>,
    pub now: Vec<(String, Option<String>)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Set,
    Add,
    Remove,
}

/// Gives one row after the other, each with a value for every column that was agreed on, and `None` at the end.
pub type Next<'a> = &'a mut dyn FnMut() -> Result<Option<Vec<Option<String>>>, String>;

/// How a statement is run that may change something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    /// Only to see how many rows it changes. Everything is taken back.
    Try,
    /// For real. If the number of rows was seen before, it has to be the same again.
    Write(Option<u64>),
}

/// Whether a number of rows says something about this statement. One that changes the structure is about none, and still does something. This
/// only decides what is said, and not whether it may run.
pub(crate) fn is_about_rows(statement: &str) -> bool {
    let mut left = statement.trim_start();
    // Comments can stand in front. MySQL runs what stands in some of them, so nothing is known about a statement that has one of those.
    if ["/*!", "/*M!"].iter().any(|c| statement.contains(c)) {
        return false;
    }
    loop {
        left = match left {
            l if l.starts_with("--") => l.split_once('\n').map_or("", |l| l.1).trim_start(),
            l if l.starts_with("/*") => l.split_once("*/").map_or("", |l| l.1).trim_start(),
            _ => break,
        };
    }
    let first = left.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_lowercase();
    ["insert", "update", "delete", "replace", "merge", "with"].contains(&first.as_str())
}

pub const NOT_THE_SAME: &str = "Somebody has changed this row since you looked, so nothing was written. Look at it again";

/// Checks what every database would misunderstand in its own way.
pub(crate) fn check(t: &Table, edits: &[Edit]) -> Result<(), String> {
    if t.kind != "table" && t.kind != "keys" {
        return Err(format!("{} is a {}, and only tables can be changed", t.shown(), t.kind));
    }
    for e in edits {
        if e.what != Do::Add && (t.key.is_empty() || e.key.len() != t.key.len()) {
            return Err(format!("{} has no key, so nothing says which row is meant", t.shown()));
        }
        if e.what == Do::Set && e.now.is_empty() {
            return Err("There is nothing to change".into());
        }
        if let Some((c, _)) = e.was.iter().chain(&e.now).find(|(c, _)| !t.columns.iter().any(|x| x.name == *c)) {
            return Err(format!("{} has no column {c}", t.shown()));
        }
    }
    Ok(())
}

/// Builds the statement for one row, for databases that speak SQL. `value` writes a value of a column, and hears whether it is a new one,
/// `name` a name, and `same` a condition that a column holds what the person saw.
pub(crate) fn sql(
    t: &Table,
    e: &Edit,
    full: &str,
    name: &dyn Fn(&str) -> String,
    value: &mut dyn FnMut(&str, &Option<String>, bool) -> String,
    same: &dyn Fn(&str, String) -> String,
) -> String {
    let now: Vec<(String, String)> = e.now.iter().map(|(c, v)| (name(c), value(c, v, true))).collect();
    let mut which: Vec<String> =
        t.key.iter().zip(&e.key).map(|(k, v)| format!("{} = {}", name(k), value(k, &Some(v.clone()), false))).collect();
    which.extend(e.was.iter().filter(|(c, _)| !t.key.contains(c)).map(|(c, v)| {
        let v = value(c, v, false);
        same(c, v)
    }));
    let which = which.join(" and ");
    match e.what {
        Do::Remove => format!("delete from {full} where {which}"),
        Do::Set => {
            format!("update {full} set {} where {which}", now.iter().map(|(c, v)| format!("{c} = {v}")).collect::<Vec<_>>().join(", "))
        }
        Do::Add => {
            let (columns, values): (Vec<String>, Vec<String>) = now.into_iter().unzip();
            format!("insert into {full} ({}) values ({})", columns.join(", "), values.join(", "))
        }
    }
}

pub(crate) fn other_number(seen: u64, now: u64) -> String {
    format!("It would change {now} rows now, and you saw {seen}. So nothing was written. Look at it again")
}

/// So much goes into one statement. More makes it hardly faster, and a server has its own limits.
const ROWS: usize = 500;
const BYTES: usize = 512 << 10;
/// Writes many rows with few statements. `write` runs one and says how many rows it has written, and `back` forgets one that failed, so that
/// its rows can be tried one by one. Then the person hears which one it was. `end` stands behind the names of the columns. Returns how many
/// were written, which are fewer than there were if a trigger leaves some out.
pub(crate) fn many<D>(
    db: &mut D,
    (into, end): (&str, &str),
    next: Next,
    value: &dyn Fn(usize, &Option<String>) -> String,
    write: fn(&mut D, &str) -> Result<u64, String>,
    back: fn(&mut D) -> Result<(), String>,
) -> Result<u64, String> {
    let (mut done, mut written) = (0u64, 0);
    loop {
        let (mut rows, mut bytes) = (vec![], 0);
        while rows.len() < ROWS && bytes < BYTES {
            let Some(row) = next()? else { break };
            let row = format!("({})", row.iter().enumerate().map(|(i, v)| value(i, v)).collect::<Vec<_>>().join(", "));
            bytes += row.len();
            rows.push(row);
        }
        if rows.is_empty() {
            return Ok(written);
        }
        match write(db, &format!("{into} {end} values {}", rows.join(", "))) {
            Ok(n) => written += n,
            Err(why) => {
                // If there is nothing to go back to, the server has ended all of it by itself, as it does with one of two that wait for each
                // other. Whatever came now would be written for good.
                back(db).map_err(|_| format!("Nothing was written, because the server has given up all of it. {why}"))?;
                for (i, row) in rows.iter().enumerate() {
                    write(db, &format!("{into} {end} values {row}")).map_err(|e| misfit(done + i as u64 + 1, &e))?;
                }
                // One by one they all fit, so it was the statement as a whole.
                return Err(why);
            }
        }
        done += rows.len() as u64;
    }
}
pub(crate) fn misfit(row: u64, why: &str) -> String {
    format!("Row {row} doesn't fit, so nothing was written. {why}")
}

#[cfg(test)]
mod tests {
    use super::is_about_rows;

    #[test]
    fn what_mysql_runs_in_a_comment_is_no_comment() {
        for yes in [
            "insert into a values (1)",
            " -- why\nupdate a set b = 1",
            "/* why */ delete from a",
            "with x as (select 1) insert into a select * from x",
        ] {
            assert!(is_about_rows(yes), "{yes}");
        }
        for no in
            ["drop table a", "/*!50000 drop table a -- */ insert into a values (1)\n */", "/*M!100000 drop table a */", "", "/* only this"]
        {
            assert!(!is_about_rows(no), "{no}");
        }
    }
}
