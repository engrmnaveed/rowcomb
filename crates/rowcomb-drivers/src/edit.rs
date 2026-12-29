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

/// The statement without its end, if it is one and no more. This is for DuckDB's own program, which would take several, one after the other.
///
/// Where a text ends depends on small things, such as `e'\'`, `$tag$` and spaces that aren't usual ones, and DuckDB's own function for it
/// gets some of them wrong. So this doesn't try to know them: without a `\` and a `$`, quotes have only one reading, and with one of them no `;`
/// may stand before the end. It says no too often rather than too seldom. That a trial writes nothing is enforced by the system besides.
pub(crate) fn only_one(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.contains('\0') {
        return Err("There is a NUL in it, and DuckDB's own program reads nothing behind one".into());
    }
    let marks = text.contains(['\\', '$']);
    let odd = |c: char| {
        !c.is_ascii() && c.is_whitespace() || ('\u{200b}'..='\u{200f}').contains(&c) || ['\u{180e}', '\u{2060}', '\u{feff}'].contains(&c)
    };
    if marks && text.contains(odd) {
        return Err("There is a space in it that isn't a usual one, together with a \\ or a $. Write a usual one instead".into());
    }
    let open = || Err("Something in it was opened and isn't closed: a quote or a comment".to_string());
    // Whether anything but comments has come yet, and whether this line has.
    let (mut begun, mut fresh) = (false, true);
    let mut i = 0;
    let mut end = text.len();
    while let Some(c) = text[i..].chars().next() {
        let rest = &text[i..];
        let mut comment = false;
        let long = match c {
            '-' if rest.starts_with("--") => {
                comment = true;
                rest.find(['\n', '\r']).unwrap_or(rest.len())
            }
            '/' if rest.starts_with("/*") => match rest[2..].find("*/") {
                // A comment inside of a comment ends somewhere else for some.
                Some(e) if !rest[2..2 + e].contains("/*") => {
                    comment = true;
                    e + 4
                }
                _ => return open(),
            },
            '\'' | '"' => {
                // `e'it\'s'`
                let escapes =
                    c == '\'' && text[..i].ends_with(['e', 'E']) && !text[..i - 1].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                let mut all = rest[1..].char_indices();
                loop {
                    match all.next() {
                        Some((_, '\\')) if escapes => drop(all.next()),
                        Some((e, x)) if x == c => break e + 2,
                        Some(_) => {}
                        None => return open(),
                    }
                }
            }
            // `$$ … $$` and `$a$ … $a$`
            '$' => match rest[1..].find('$').filter(|e| rest[1..1 + e].chars().all(|c| c.is_alphanumeric() || c == '_')) {
                Some(e) if !rest[1..].starts_with(|c: char| c.is_ascii_digit()) => {
                    let mark = &rest[..e + 2];
                    match rest[mark.len()..].find(mark) {
                        Some(end) => end + 2 * mark.len(),
                        None => return open(),
                    }
                }
                _ => 1,
            },
            // Its own program only takes this for a command where a statement could begin.
            '.' if fresh && !begun => {
                return Err("A line that begins with a dot is a command for DuckDB's own program, and not a statement".into());
            }
            ';' if end == text.len() => {
                end = i;
                1
            }
            c => c.len_utf8(),
        };
        if end < i && !comment && !c.is_whitespace() {
            return Err("Only one statement at a time".into());
        }
        if ['\'', '"', '$'].contains(&c) && rest[..long].contains("\r\n") {
            return Err(
                "The end of a line of Windows inside of a text would get lost on its way to DuckDB. Write it as chr(13) || chr(10)".into(),
            );
        }
        fresh = ['\n', '\r'].contains(&c) || fresh && (comment || c.is_whitespace());
        begun |= !comment && !c.is_whitespace();
        i += long;
    }
    let one = text[..end].trim_end();
    if marks && one.contains(';') {
        return Err(
            "It isn't certain where this statement ends, because a ; stands in it together with a \\ or a $. Write it without one of them"
                .into(),
        );
    }
    if one.is_empty() { Err("There is no statement".into()) } else { Ok(one) }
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
    use super::{is_about_rows, only_one};

    #[test]
    fn one_statement_is_one() {
        for (text, one) in [
            ("select 1", "select 1"),
            (" delete from a ; ", "delete from a"),
            ("delete from a; -- all\n", "delete from a"),
            ("select ';' as \";\" -- ;", "select ';' as \";\" -- ;"),
            ("select $$ a $$, $a$ $$ b $a$, $1; ", "select $$ a $$, $a$ $$ b $a$, $1"),
            ("select e'\\'' /* a */;", "select e'\\'' /* a */"),
            ("delete from a\r\nwhere b = 1;\r\n", "delete from a\r\nwhere b = 1"),
            ("insert into a values ('x',\n.5, '\n.quit', ';')", "insert into a values ('x',\n.5, '\n.quit', ';')"),
            ("select 'Ä\u{a0}b', \"a;b\"", "select 'Ä\u{a0}b', \"a;b\""),
            ("select '\\', 'Ä''s'", "select '\\', 'Ä''s'"),
        ] {
            assert_eq!(only_one(text).as_deref(), Ok(one), "{text}");
        }
        for text in [
            "delete from a; commit",
            "delete from a;; commit",
            "select '\\'; commit; --'",
            "select 1 /* /* */ '; */ ; commit; --'",
            // What only looks like the beginning of a text that knows a backslash, or of one between dollars.
            r"delete from a where b not like'\'; commit; --'",
            r"delete from a where b like 'x' escape'\'; commit; --'",
            "delete from a where b <>\u{a0}$x$ ' $x$ ; commit; --'",
            "delete from a where b <>\u{a0}e'\\' ' ; commit; --'",
            "delete from a where b <>\u{200b}e'\\' ' ; commit; --'",
            "delete from a where b <>\u{a0}e'\\'",
            "delete from a where b <> $\u{1f333}$ ' $\u{1f333}$ ; commit; --'",
            "delete from a where b <> $a\u{301}$ ' $a\u{301}$ ; commit; --'",
            "delete from a where b <> $a\u{a0}$ ' $a\u{a0}$ ; commit; --'",
            "-- all\n.shell ls",
            "/* all\n*/ .shell ls",
            "delete from a as t$x$; commit; --$x$",
            "delete from a where b = $1$ ; commit; --$1$",
            // For DuckDB a return ends a comment as well.
            "delete from a -- all\r; commit",
            "delete from a; -- all\r commit",
            "update a set b = 'a\0' \n'; commit; --'",
            // These are one, and it still says no.
            "select $$;$$",
            "select e'\\';'",
            "select 'a\r\nb'",
            "select 'a",
            "select 1 /*",
            "select $$ ; commit",
            "delete from a;\n.shell ls",
            ".tables",
            "",
        ] {
            assert!(only_one(text).is_err(), "{text}");
        }
    }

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
