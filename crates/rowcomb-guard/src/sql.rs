//! Recognises questions that destroy data, for the guard only.
//!
//! This reads text, so it can be fooled. That is fine for a seat belt, and it must never be used to decide whether a question only reads.

/// The words of one statement, in capitals, without comments and without what stands in quotes. Texts between `$$` are read as well,
/// because they hold code.
fn statements(text: &str) -> Vec<Vec<String>> {
    let c: Vec<char> = text.chars().collect();
    let (mut all, mut now, mut i) = (vec![], vec![], 0);
    while i < c.len() {
        let two = |a, b| c[i] == a && c.get(i + 1) == Some(&b);
        if two('-', '-') || c[i] == '#' && c.get(i + 1).is_none_or(|n| *n == ' ') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if two('/', '*') {
            // MySQL runs what stands in `/*! … */`.
            if c.get(i + 2) == Some(&'!') {
                i += 3;
                while c.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
                continue;
            }
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if c[i] == '\'' {
            i += 1;
            while i < c.len() {
                match c[i] {
                    '\'' if c.get(i + 1) == Some(&'\'') => i += 1,
                    '\'' => break,
                    _ => {}
                }
                i += 1;
            }
            i += 1;
            now.push("'…'".to_string());
        } else if c[i] == '"' || c[i] == '`' {
            let q = c[i];
            i += 1;
            while i < c.len() && c[i] != q {
                i += 1;
            }
            i += 1;
            now.push("NAME".to_string());
        } else if c[i].is_alphabetic() || c[i] == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.') {
                i += 1;
            }
            now.push(c[start..i].iter().collect::<String>().to_uppercase());
        } else {
            if c[i] == ';' {
                all.push(std::mem::take(&mut now));
            } else if "\\=<>".contains(c[i]) || c[i].is_ascii_digit() {
                now.push(c[i].to_string());
            }
            i += 1;
        }
    }
    all.push(now);
    all.retain(|s| !s.is_empty());
    all
}

/// What the text would destroy, in words, or `None`.
pub fn destroys(text: &str) -> Option<String> {
    statements(text).iter().find_map(|s| one(s))
}

fn one(words: &[String]) -> Option<String> {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    // Only what is asked for or explained isn't done.
    let first = *w.first()?;
    if ["SELECT", "SHOW", "COMMENT", "GRANT", "REVOKE", "DESCRIBE"].contains(&first) || first == "EXPLAIN" && !w.contains(&"ANALYZE") {
        return None;
    }
    let after = |i: usize| w.get(i + 1).copied().unwrap_or("");
    let everything = |from: usize| match w[from..].iter().position(|x| *x == "WHERE") {
        None => true,
        Some(p) => matches!(w[from + p + 1..], ["TRUE", ..] | ["1", "=", "1"] | ["'…'", "=", "'…'"]),
    };
    for (i, word) in w.iter().enumerate() {
        let what = match (*word, after(i)) {
            ("DROP", "DATABASE") => "drop a whole database",
            ("DROP", "SCHEMA") => "drop a schema with everything in it",
            ("DROP", "TABLE" | "OWNED" | "FOREIGN" | "TEMPORARY" | "COLLECTION" | "KEYSPACE" | "TABLESPACE") => "drop tables",
            ("DROP", "COLUMN" | "PARTITION") => "drop a column with its data",
            // `ALTER TABLE x DROP y` drops a column too.
            ("DROP", next)
                if first == "ALTER"
                    && after(0) == "TABLE"
                    && !["CONSTRAINT", "INDEX", "DEFAULT", "NOT", "IDENTITY", "EXPRESSION", "KEY", "PRIMARY", "FOREIGN", "CHECK", ""]
                        .contains(&next) =>
            {
                "drop a column with its data"
            }
            ("DROP", "TYPE" | "EXTENSION") if w.contains(&"CASCADE") => "drop every column of a type",
            ("TRUNCATE", _) if i == 0 || first == "DO" || first == "WITH" || w[i - 1] == "BEGIN" || w[i - 1] == "THEN" => "empty tables",
            ("DELETE", "FROM") if everything(i) => "delete every row of a table",
            ("UPDATE", next) if i == 0 && !next.is_empty() && w.contains(&"SET") && everything(i) => "change every row of a table",
            _ => continue,
        };
        return Some(what.into());
    }
    None
}

/// Whether the text moves on to another database, so that the address in the command says nothing about it any more.
pub fn moves_on(text: &str) -> bool {
    text.lines().any(|l| l.trim_start().starts_with("\\c")) || statements(text).iter().any(|s| s[0] == "USE")
}

/// The same for Redis, where `SELECT` picks a database.
pub fn selects(text: &str) -> bool {
    text.lines().any(|l| l.trim().to_lowercase().strip_prefix("select ").is_some_and(|n| n.trim().bytes().all(|b| b.is_ascii_digit())))
}

/// What `FLUSHALL` does, whichever of the server's databases it is sent to.
pub const EVERY_REDIS: &str = "empty every Redis database of the server";

/// Commands of Redis and MongoDB, and calls in code, that destroy everything.
pub fn destroys_other(text: &str) -> Option<String> {
    let plain: String = text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let has = |all: &[&str]| all.iter().any(|w| plain.contains(w));
    if has(&["flushall"]) {
        return Some(EVERY_REDIS.into());
    }
    if has(&["flushdb"]) {
        return Some("empty a whole Redis database".into());
    }
    if has(&["dropdatabase(", "dropdatabase\""]) {
        return Some("drop a whole database".into());
    }
    if has(&[".drop()", "dropcollection(", "droptable(", "drop_all(", "dropschema(", "dropalltables"]) {
        return Some("drop tables or collections".into());
    }
    if has(&[
        "deletemany({})",
        "deletemany()",
        ".remove({})",
        "delete_all",
        "destroy_all",
        "objects.all().delete()",
        "::truncate()",
        "truncate()",
    ]) {
        return Some("delete every row of a table".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_destroys_is_recognised() {
        for text in [
            "DROP TABLE harvests",
            "drop table if exists harvests cascade;",
            "select 1; Drop  Database orchard",
            "/* fine */ DROP/**/SCHEMA public CASCADE",
            "-- only a look\nTRUNCATE harvests",
            "TRUNCATE TABLE harvests, trees RESTART IDENTITY",
            "DELETE FROM harvests",
            "delete from harvests where true",
            "delete from harvests where 1=1;",
            "WITH gone AS (DELETE FROM harvests RETURNING *) SELECT count(*) FROM gone",
            "update harvests set kilos = 0",
            "ALTER TABLE harvests DROP COLUMN kilos",
            "ALTER TABLE harvests DROP kilos",
            "DO $$ BEGIN DROP TABLE harvests; END $$",
            "BEGIN; TRUNCATE harvests; COMMIT;",
            "/*!40000 DROP DATABASE orchard */",
            "DROP TABLE \"harvests\"",
            "explain analyze delete from harvests",
        ] {
            assert!(destroys(text).is_some(), "{text}");
        }
    }

    #[test]
    fn ordinary_questions_pass() {
        for text in [
            "",
            "select * from harvests",
            "SELECT 'DROP TABLE harvests'",
            "select \"drop table\" from x -- drop table y",
            "insert into notes values ('please delete from harvests')",
            "delete from harvests where id = 4",
            "update harvests set kilos = 1 where id = 4",
            "create table drops (id int); create index on drops (id)",
            "alter table harvests drop constraint harvests_tree_fkey",
            "alter table harvests alter column kilos drop not null",
            "drop index harvests_day",
            "explain delete from harvests",
            "create table truncate_log (id int)",
            "comment on table harvests is 'truncate this'",
        ] {
            assert_eq!(destroys(text), None, "{text}");
        }
    }

    #[test]
    fn other_languages() {
        for text in [
            "FLUSHALL",
            "flushdb async",
            "db.dropDatabase()",
            "db.trees.drop()",
            "db.trees.deleteMany({ })",
            "Tree.delete_all",
            "Tree::truncate()",
        ] {
            assert!(destroys_other(&text.replace("{ }", "{}")).is_some(), "{text}");
        }
        for text in ["GET trees", "db.trees.find({})", "db.trees.deleteMany({row: 3})", "Tree.where(row: 3).count"] {
            assert_eq!(destroys_other(text), None, "{text}");
        }
        assert!(moves_on("\\c orchard\nselect 1") && moves_on("use orchard; select 1") && !moves_on("select 1"));
    }

    #[test]
    fn strange_text_never_crashes() {
        let odd = ["'", "\"", "$$", "/*", "*/", "--", ";", "\\", "é", "DROP", "#", "`", "/*!", "\n"];
        for a in odd {
            for b in odd {
                for c in odd {
                    let _ = (destroys(&format!("{a}{b}{c}")), destroys_other(&format!("{a} {b} {c}")), moves_on(&format!("{a}{b}{c}")));
                }
            }
        }
    }
}
