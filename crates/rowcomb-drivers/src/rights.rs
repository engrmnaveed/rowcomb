//! What a login may do. The server says it, and nothing is tried.
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rights {
    /// Who this is for the server. A file has no logins.
    pub login: Option<String>,
    /// No rule holds for it.
    pub all: bool,
    pub tables: usize,
    pub reads: usize,
    pub changes: usize,
}
impl Rights {
    /// One sentence for people.
    pub fn told(&self, what: &str) -> String {
        let who = self.login.as_ref().map_or("This".to_string(), |l| format!("The login {l}"));
        let n = |n: usize| if n == self.tables { format!("all {n}") } else { n.to_string() };
        match (self.tables, self.changes) {
            _ if self.all => format!("{who} may do everything on this server"),
            (0, _) => format!("{who} sees no {what}"),
            (_, 0) if self.reads == 0 => format!("{who} can read and change none of {} {what}", self.tables),
            (_, 0) => format!("{who} can read {} {what}, and change none", n(self.reads)),
            (_, c) => format!("{who} can read {} {what}, and change {}", n(self.reads), n(c)),
        }
    }
}

/// Counts what MySQL and MariaDB allow for these tables, from the lines of `show grants`.
pub(crate) fn from_grants(lines: &[String], db: &str, tables: &[String]) -> (usize, usize) {
    let all: Vec<Grant> = lines.iter().filter_map(|l| grant(l)).collect();
    let may = |t: &String, what: fn(&Grant) -> bool| {
        let mine = |g: &&Grant| what(g) && like(&g.db, db) && (g.table == "*" || g.table == *t);
        all.iter().filter(mine).any(|g| !g.taken) && !all.iter().filter(mine).any(|g| g.taken)
    };
    (tables.iter().filter(|t| may(t, |g| g.reads)).count(), tables.iter().filter(|t| may(t, |g| g.changes)).count())
}
#[derive(Debug, PartialEq)]
struct Grant {
    /// It takes something away from a wider right.
    taken: bool,
    db: String,
    table: String,
    reads: bool,
    changes: bool,
}
fn grant(line: &str) -> Option<Grant> {
    let (taken, rest) = line.strip_prefix("GRANT ").map(|r| (false, r)).or_else(|| line.strip_prefix("REVOKE ").map(|r| (true, r)))?;
    // Names of columns stand in brackets and quotes, and any word can be such a name.
    let (mut deep, mut quoted, mut parts, mut from, mut on) = (0, false, vec![], 0, None);
    for (i, c) in rest.char_indices() {
        match c {
            '`' => quoted = !quoted,
            _ if quoted => {}
            '(' => deep += 1,
            ')' => deep -= 1,
            ',' if deep == 0 => {
                parts.push(&rest[from..i]);
                from = i + 1;
            }
            ' ' if deep == 0 && rest[i..].starts_with(" ON ") => {
                parts.push(&rest[from..i]);
                on = Some(&rest[i + 4..]);
                break;
            }
            _ => {}
        }
    }
    let word = |p: &&str| p.trim().split('(').next().unwrap_or("").trim().to_ascii_uppercase();
    let words: Vec<String> = parts.iter().map(word).collect();
    let has = |some: &[&str]| words.iter().any(|w| some.contains(&w.as_str()) || w == "ALL PRIVILEGES" || w == "ALL");
    let (db, rest) = name(on?.strip_prefix("TABLE ").unwrap_or(on?))?;
    let (table, _) = name(rest.strip_prefix('.')?)?;
    Some(Grant { taken, db, table, reads: has(&["SELECT"]), changes: has(&["INSERT", "UPDATE", "DELETE"]) })
}
/// A name in quotes, or a star. Anything else, such as a procedure, isn't about tables.
fn name(text: &str) -> Option<(String, &str)> {
    if let Some(rest) = text.strip_prefix('*') {
        return Some(("%".into(), rest)).map(|(n, r)| if r.starts_with('.') { (n, r) } else { ("*".into(), r) });
    }
    let Some(rest) = text.strip_prefix('`') else {
        // ClickHouse leaves the quotes out where it can.
        let end = text.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(text.len());
        return (end > 0 && text[end..].starts_with(['.', ' '])).then(|| (text[..end].to_string(), &text[end..]));
    };
    let mut end = rest.find('`')?;
    while rest[end + 1..].starts_with('`') {
        end = end + 2 + rest[end + 2..].find('`')?;
    }
    Some((rest[..end].replace("``", "`"), &rest[end + 1..]))
}
/// Whether a name fits a pattern with `%` and `_`, in which `\` takes their meaning away.
fn like(pattern: &str, name: &str) -> bool {
    fn fits(p: &[char], n: &[char]) -> bool {
        match (p, n) {
            ([], _) => n.is_empty(),
            (['%', p @ ..], _) => (0..=n.len()).any(|i| fits(p, &n[i..])),
            (['\\', c, p @ ..], [x, n @ ..]) => c == x && fits(p, n),
            (['_', p @ ..], [_, n @ ..]) => fits(p, n),
            ([c, p @ ..], [x, n @ ..]) => c == x && fits(p, n),
            _ => false,
        }
    }
    fits(&pattern.chars().collect::<Vec<_>>(), &name.chars().collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_are_read_as_mysql_writes_them() {
        let tables: Vec<String> = ["trees", "harvests", "od`d"].map(String::from).into();
        let count = |lines: &[&str]| from_grants(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>(), "orchard_dev", &tables);
        assert_eq!(count(&["GRANT USAGE ON *.* TO `ann`@`%`"]), (0, 0));
        assert_eq!(count(&["GRANT ALL PRIVILEGES ON *.* TO `ann`@`%` WITH GRANT OPTION", "GRANT PROXY ON ``@`` TO `ann`@`%`"]), (3, 3));
        assert_eq!(count(&["GRANT SELECT, SHOW VIEW ON `orchard\\_dev`.* TO `ann`@`%`"]), (3, 0));
        assert_eq!(count(&["GRANT SELECT ON `orchard\\_de`.* TO `ann`@`%`", "GRANT SELECT ON `other`.* TO `ann`@`%`"]), (0, 0));
        assert_eq!(count(&["GRANT SELECT ON `orch%`.* TO `ann`@`%`", "GRANT INSERT ON `orchard_dev`.`trees` TO `ann`@`%`"]), (3, 1));
        assert_eq!(count(&["GRANT SELECT (`a ON b`, `c)`), UPDATE (`d`) ON `orchard_dev`.`od``d` TO `ann`@`%`"]), (1, 1));
        assert_eq!(count(&["GRANT EXECUTE ON PROCEDURE `orchard_dev`.`trees` TO `ann`@`%`", "GRANT `role`@`%` TO `ann`@`%`"]), (0, 0));
        assert_eq!(count(&["GRANT SELECT, DELETE ON *.* TO `ann`@`%`", "REVOKE DELETE ON `orchard_dev`.* FROM `ann`@`%`"]), (3, 0));
    }

    #[test]
    fn people_get_one_sentence() {
        let r = |login: Option<&str>, all, tables, reads, changes| {
            Rights { login: login.map(String::from), all, tables, reads, changes }.told("tables")
        };
        assert_eq!(r(Some("ann"), false, 12, 12, 3), "The login ann can read all 12 tables, and change 3");
        assert_eq!(r(Some("ann"), false, 12, 5, 0), "The login ann can read 5 tables, and change none");
        assert_eq!(r(Some("root"), true, 12, 12, 12), "The login root may do everything on this server");
        assert_eq!(r(None, false, 2, 2, 2), "This can read all 2 tables, and change all 2");
    }
}
