//! Recognises questions that destroy data, for the guard only.
//!
//! This reads text, so it can be fooled. That is fine for a seat belt, and it must never be used to decide whether a question only reads.

/// One statement: its words in capitals, how many brackets each stands in, and the texts in single quotes.
#[derive(Default)]
struct Statement {
    words: Vec<String>,
    deep: Vec<usize>,
    texts: Vec<String>,
}

/// Takes a text apart, without comments and without what stands in quotes. Texts between `$$` are read as well, because they hold code.
/// Databases disagree whether `\'` ends a text, so `escapes` says it.
fn statements(text: &str, escapes: bool) -> Vec<Statement> {
    let c: Vec<char> = text.chars().collect();
    let (mut all, mut now, mut i, mut deep) = (vec![], Statement::default(), 0, 0usize);
    let push = |now: &mut Statement, word: String, deep: usize| {
        now.words.push(word);
        now.deep.push(deep);
    };
    let word_at = |i: usize| c[i..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect::<String>().to_uppercase();
    // Whether nothing but space stands before this place in its line.
    let (mut begins, mut seen) = (true, 0);
    while i < c.len() {
        let two = |a, b| c[i] == a && c.get(i + 1) == Some(&b);
        for x in &c[seen..i] {
            begins = *x == '\n' || begins && x.is_whitespace();
        }
        seen = i;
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
        } else if c[i] == '\\' && c.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == '.') {
            // A command of the client itself, such as `\timing` or `\G`. It goes to the end of the line and ends what stood before it.
            let command = word_at(i + 1);
            if command == "GEXEC" {
                push(&mut now, command, 0);
            }
            all.push(std::mem::take(&mut now));
            deep = 0;
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if begins && word_at(i) == "GO" && c[i + 2..].iter().take_while(|c| **c != '\n').all(|c| c.is_whitespace() || *c == ';') {
            // How SQL Server's own program ends what it sends.
            all.push(std::mem::take(&mut now));
            deep = 0;
            i += 2;
        } else if c[i] == '\'' {
            let start = i + 1;
            i += 1;
            while i < c.len() {
                match c[i] {
                    '\\' if escapes => i += 1,
                    '\'' if c.get(i + 1) == Some(&'\'') => i += 1,
                    '\'' => break,
                    _ => {}
                }
                i += 1;
            }
            now.texts.push(c[start.min(c.len())..i.min(c.len())].iter().collect::<String>().replace("''", "'"));
            i += 1;
            push(&mut now, "'…'".to_string(), deep);
        } else if c[i] == '"' || c[i] == '`' {
            let q = c[i];
            i += 1;
            while i < c.len() && c[i] != q {
                i += 1;
            }
            i += 1;
            push(&mut now, "NAME".to_string(), deep);
        } else if c[i].is_alphabetic() || c[i] == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.') {
                i += 1;
            }
            push(&mut now, c[start..i].iter().collect::<String>().to_uppercase(), deep);
        } else {
            match c[i] {
                ';' => {
                    all.push(std::mem::take(&mut now));
                    deep = 0;
                }
                '(' => deep += 1,
                ')' => deep = deep.saturating_sub(1),
                x if "\\=<>".contains(x) || x.is_ascii_digit() => push(&mut now, x.to_string(), deep),
                _ => {}
            }
            i += 1;
        }
    }
    all.push(now);
    all.retain(|s| !s.words.is_empty());
    all
}

/// What the text would destroy, in words, or `None`.
pub fn destroys(text: &str) -> Option<String> {
    destroys_in(text, 0)
}

fn destroys_in(text: &str, deep: usize) -> Option<String> {
    let look = |escapes| statements(text, escapes).iter().find_map(|s| one(s, deep));
    look(false).or_else(|| if text.contains("\\'") { look(true) } else { None })
}

/// The same for SQL Server, where `DELETE trees` needs no `FROM`.
pub fn destroys_there(text: &str) -> Option<String> {
    let short = |s: &Statement| {
        s.words[0] == "DELETE" && s.words.get(1).is_some_and(|n| n != "FROM") && !s.words.iter().any(|w| w == "WHERE" || w == "FROM")
    };
    destroys(text).or_else(|| statements(text, false).iter().any(short).then(|| "delete every row of a table".into()))
}

fn one(s: &Statement, deep: usize) -> Option<String> {
    let w: Vec<&str> = s.words.iter().map(String::as_str).collect();
    let first = *w.first()?;
    // Text that is put together and then run as a statement of its own.
    let runs = ["EXECUTE", "EXEC", "PREPARE", "GEXEC", "SP_EXECUTESQL"];
    // DuckDB sends the second text of these on to another server as it is, also in the middle of a question.
    let sends = ["POSTGRES_EXECUTE", "POSTGRES_QUERY", "MYSQL_EXECUTE", "MYSQL_QUERY"];
    let sent = w.iter().position(|x| sends.contains(x));
    if deep < 3 && (sent.is_some() || first != "CREATE" && w.iter().any(|x| runs.contains(x))) {
        let found = s.texts.iter().find_map(|t| destroys_in(t, deep + 1));
        if found.is_some() {
            return found;
        }
    }
    // `postgres_execute('p', 'drop ' || 'table trees')`: a text that is put together there isn't seen here.
    if let Some(i) = sent {
        let inside: Vec<&str> = (i + 1..w.len()).take_while(|k| s.deep[*k] > s.deep[i]).map(|k| w[k]).collect();
        if !matches!(inside[..], ["'…'", "'…'"] | ["'…'", "'…'", "USE_TRANSACTION" | "PARAMS", ..]) {
            return Some("run something that can't be seen here".into());
        }
    }
    // Only what is asked for or explained isn't done.
    if ["SELECT", "SHOW", "COMMENT", "GRANT", "REVOKE", "DESCRIBE"].contains(&first) || first == "EXPLAIN" && !w.contains(&"ANALYZE") {
        return None;
    }
    let after = |i: usize| w.get(i + 1).copied().unwrap_or("");
    // A condition inside of brackets is about something else.
    let everything = |from: usize| match (from..w.len()).find(|i| w[*i] == "WHERE" && s.deep[*i] == s.deep[from]) {
        None => true,
        Some(p) => {
            matches!(w[p + 1..], ["TRUE", ..] | ["1"] | ["1", "LIMIT" | "ORDER" | "RETURNING", ..] | ["1", "=", "1"] | ["'…'", "=", "'…'"])
        }
    };
    for (i, word) in w.iter().enumerate() {
        let what = match (*word, after(i)) {
            ("DROP", "DATABASE") => "drop a whole database",
            ("DROP", "SCHEMA") => "drop a schema with everything in it",
            ("DROP", "FOREIGN") if after(i + 1) == "KEY" => continue,
            ("DROP", "TABLE" | "OWNED" | "FOREIGN" | "COLLECTION" | "KEYSPACE" | "TABLESPACE") => "drop tables",
            // `CREATE OR REPLACE TABLE`, in MariaDB, DuckDB, ClickHouse and others.
            ("REPLACE", "TABLE") if first == "CREATE" && i == 2 => "drop a table and put a new one in its place",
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

/// Where a text moves on to, away from the database that the command names.
#[derive(Debug, PartialEq)]
pub enum Move {
    /// Another database of the same server.
    Database(String),
    /// Another server: its address, or its host, its port and the database.
    Address(String),
    Server(String, Option<String>, String),
}

/// The last place that a text moves on to, if it moves at all.
pub fn moves_on(text: &str) -> Option<Move> {
    let mut last = None;
    for line in text.lines() {
        let mut words = line.trim().trim_end_matches(';').split_whitespace();
        let first = words.next().unwrap_or("");
        let rest: Vec<String> = words.map(|w| w.trim_matches(['\'', '"', '`']).to_string()).collect();
        if first == "\\c" || first == "\\connect" {
            // `\c database name host port`, and `-` stands for "as before".
            let of = |i: usize| rest.get(i).filter(|w| *w != "-").cloned();
            last = match (of(0), of(2)) {
                (Some(a), _) if a.contains("://") || a.contains('=') => Some(Move::Address(a)),
                (database, Some(host)) => Some(Move::Server(host, of(3), database.unwrap_or_default())),
                (Some(database), None) => Some(Move::Database(database)),
                _ => last,
            };
        }
    }
    let used = |s: &Statement| (s.words[0] == "USE").then(|| s.words.get(1).cloned().unwrap_or_default());
    if let Some(name) = statements(text, false).iter().filter_map(used).next_back() {
        // Names in this list are in capitals, so the text itself has to say how it is written.
        let at = text.to_uppercase().rfind(&format!("USE {name}")).map(|i| i + 4);
        let own = at.and_then(|i| text.get(i..i + name.len())).filter(|_| name != "NAME").map(String::from);
        let quoted = || text.split('`').nth(1).unwrap_or("").to_string();
        last = Some(Move::Database(own.unwrap_or_else(quoted)));
    }
    last
}

/// What a text for DuckDB or SQLite brings in beside the file that the command names.
#[derive(Debug, PartialEq)]
pub enum Brought {
    /// As it is written there, and what kind it is said to be.
    Named(String, Option<String>),
    /// It is put together there, or stands somewhere else.
    Unseen,
}

/// What stands behind a word of a statement.
fn behind<'a>(s: &'a Statement, n: &str) -> Option<&'a str> {
    s.words.iter().position(|x| x == n).map(|i| s.words.get(i + 1).map_or("", String::as_str))
}
/// Whether it brings something in only to read there: `(TYPE postgres, READ_ONLY)`. Whatever else stands in the brackets could change that, so
/// only what is known here counts.
fn only_reads(s: &Statement) -> bool {
    if s.words[0] != "ATTACH" {
        return false;
    }
    let mut options = s.words.iter().zip(&s.deep).filter(|(_, d)| **d > 0).map(|(w, _)| w.as_str()).peekable();
    let mut only = false;
    while let Some(w) = options.next() {
        match w {
            "READ_ONLY" => {
                only = true;
                options.next_if(|v| ["TRUE", "ON", "YES", "1"].contains(v));
            }
            "TYPE" if options.next_if(|v| ["POSTGRES", "MYSQL", "SQLITE", "DUCKDB", "'…'"].contains(v)).is_some() => {}
            "SCHEMA" if options.next_if_eq(&"'…'").is_some() => {}
            // Where the password lies. It says nothing about writing.
            "SECRET" if options.next_if(|v| *v != "READ_ONLY" && *v != "READ_WRITE").is_some() => {}
            _ => return false,
        }
    }
    only
}

/// A text without the names of what it brings in only to read there. Fetching rows from somewhere is no danger to that place.
pub fn without_what_it_reads(text: &str) -> String {
    let mut left = text.to_string();
    for t in statements(text, false).iter().filter(|s| only_reads(s)).filter_map(|s| s.texts.first()).filter(|t| !t.is_empty()) {
        left = left.replacen(t.as_str(), "", 1);
    }
    left
}

/// Everything that a text brings in and could write to.
pub fn brings_in(text: &str) -> Vec<Brought> {
    let one = |s: &Statement| {
        let w: Vec<&str> = s.words.iter().map(String::as_str).collect();
        if w[0] != "ATTACH" || only_reads(s) {
            return None;
        }
        let what = w[1..].iter().find(|x| !["OR", "REPLACE", "DATABASE", "IF", "NOT", "EXISTS"].contains(*x));
        Some(match s.texts.first() {
            Some(t) if what == Some(&"'…'") && behind(s, "SECRET").is_none() => {
                // `TYPE postgres` or `TYPE 'postgres'`
                let at = s.words.iter().position(|w| w == "TYPE").map_or(0, |i| i + 1);
                let quoted = || s.texts.get(s.words[..at].iter().filter(|w| *w == "'…'").count()).map(|t| t.to_uppercase());
                Brought::Named(t.clone(), behind(s, "TYPE").and_then(|k| if k == "'…'" { quoted() } else { Some(k.into()) }))
            }
            _ => Brought::Unseen,
        })
    };
    // `.open other.db`, a command of their own programs. They take the beginning of the word as well.
    let opened = text.lines().filter_map(|l| {
        let mut words = l.trim().strip_prefix('.')?.split_whitespace();
        let is = words.next().is_some_and(|w| "open".starts_with(w));
        words.next_back().filter(|_| is)
    });
    let opened = opened.map(|f| Brought::Named(f.trim_matches(['\'', '"']).to_string(), None));
    statements(text, false).iter().filter_map(one).chain(opened).collect()
}

/// The same for Redis, where `SELECT` picks a database.
pub fn selects(text: &str) -> Option<String> {
    let one = |l: &str| l.trim().to_lowercase().strip_prefix("select ").map(|n| n.trim().to_string());
    text.lines().filter_map(one).rfind(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What `FLUSHALL` does, whichever of the server's databases it is sent to.
pub const EVERY_REDIS: &str = "empty every Redis database of the server";

/// Commands of Redis and MongoDB, and calls in code, that destroy everything.
pub fn destroys_other(text: &str) -> Option<String> {
    // `delete_many({ })`, `deleteMany( {} )` and `DELETEMANY({})` are the same.
    let plain: String = text.chars().filter(|c| !c.is_whitespace() && *c != '_').flat_map(char::to_lowercase).collect();
    let has = |all: &[&str]| all.iter().any(|w| plain.contains(w));
    // Names without a bracket have to stand alone. `deleteAllowed` isn't one of them.
    let words = text.replace('_', "").to_lowercase();
    let says = |all: &[&str]| words.split(|c: char| !c.is_alphanumeric()).any(|w| all.contains(&w));
    if says(&["flushall"]) {
        return Some(EVERY_REDIS.into());
    }
    if says(&["flushdb"]) {
        return Some("empty a whole Redis database".into());
    }
    if has(&["dropdatabase(", "dropdatabase\""]) {
        return Some("drop a whole database".into());
    }
    let drops = [
        ".drop()",
        "dropcollection(",
        "droptable(",
        "droptableifexists(",
        "dropall(",
        "dropschema(",
        "schema::drop(",
        "schema::dropifexists(",
        "sync({force:true",
    ];
    if has(&drops) || says(&["dropalltables"]) {
        return Some("drop tables or collections".into());
    }
    let empties = [
        "deletemany({})",
        "deletemany()",
        ".remove({})",
        "objects.all().delete()",
        // `f.truncate()` cuts off a file.
        "::truncate(",
        "->truncate(",
        ").truncate(",
    ];
    // `DB::table('trees')->delete()`, without a condition.
    let some = |s: &str| s.contains(".where(") || s.contains("->where(") || s.contains("::where(");
    let all = |s: &str| (s.contains("deleteall") || s.contains("destroyall")) && !some(s);
    let whole = |s: &str| s.contains("->delete()") && (s.contains("table(") || s.contains("::query()")) && !s.contains("where");
    if has(&empties) || says(&["deleteall", "destroyall"]) && plain.split(';').any(all) || plain.split(';').any(whole) {
        return Some("delete every row of a table".into());
    }
    None
}

/// Whether a text begins a statement with something that only the shell knows, such as `$SQL` or `$(…)`. In the middle of a statement it is
/// a value, and that destroys nothing.
pub fn begins_unseen(text: &str) -> bool {
    text.split([';', '\n']).any(|s| s.trim_start().strip_prefix('$').is_some_and(|r| r.starts_with(|c: char| c != '$' && c != ' ')))
}

/// The texts in a piece of code that could be questions, and the code without its texts. Texts that are only searched for, replaced, printed
/// or written aren't among them.
pub fn texts_in_code(code: &str) -> (Vec<String>, String) {
    const ONLY_TEXT: [&str; 26] = [
        "replace",
        "replaceall",
        "sub",
        "gsub",
        "split",
        "find",
        "index",
        "indexof",
        "includes",
        "contains",
        "startswith",
        "endswith",
        "match",
        "search",
        "test",
        "print",
        "println",
        "printf",
        "puts",
        "log",
        "echo",
        "write",
        "writefile",
        "writefilesync",
        "write_text",
        "count",
    ];
    let mut outside = String::new();
    let c: Vec<char> = code.chars().collect();
    let (mut found, mut calls, mut i) = (vec![], Vec::<String>::new(), 0);
    let mut name = String::new();
    while i < c.len() {
        match c[i] {
            '\'' | '"' | '`' => {
                let q = c[i];
                // `"""` in Python.
                let wide = q != '`' && c.get(i + 1) == Some(&q) && c.get(i + 2) == Some(&q);
                let step = if wide { 3 } else { 1 };
                let start = i + step;
                i = start;
                while i < c.len() && !(c[i] == q && (!wide || c.get(i + 1) == Some(&q) && c.get(i + 2) == Some(&q))) {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
                if !calls.last().is_some_and(|n| ONLY_TEXT.contains(&n.as_str())) {
                    found.push(c[start.min(c.len())..i.min(c.len())].iter().collect());
                }
                i += step;
                name.clear();
                outside.push_str("''");
                continue;
            }
            '(' => calls.push(std::mem::take(&mut name)),
            ')' => drop(calls.pop()),
            x if x.is_alphanumeric() || x == '_' => name.extend(x.to_lowercase()),
            x if x.is_whitespace() => {}
            _ => name.clear(),
        }
        outside.push(c[i]);
        i += 1;
    }
    (found, outside)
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
            "create or replace table harvests (id int)",
            "call postgres_execute('p', 'drop table harvests')",
            "from postgres_query('p', 'truncate harvests')",
            "call postgres_execute('p', 'drop ' || 'table harvests')",
            "call postgres_execute('p', concat('drop ', 'table harvests'))",
            "create table gone as from postgres_query('p', 'delete from harvests returning *')",
            "select * from postgres_query('p', x) where a > 1",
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
            "create or replace view heavy as select 1",
            "create or replace temp table harvests (id int)",
            "from postgres_query('p', 'select * from harvests')",
            "select count(*) from postgres_query('p', 'select a from harvests') q where a > 1 and b = 'x' limit 5",
            "create table copy as from postgres_query('p', 'select * from harvests')",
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
            assert!(destroys_other(text).is_some(), "{text}");
        }
        for text in ["GET trees", "db.trees.find({})", "db.trees.deleteMany({row: 3})", "Tree.where(row: 3).count"] {
            assert_eq!(destroys_other(text), None, "{text}");
        }
        let database = |n: &str| Some(Move::Database(n.into()));
        assert_eq!(moves_on("\\c orchard\nselect 1"), database("orchard"));
        assert_eq!(moves_on("select 1; use Orchard; select 1"), database("Orchard"));
        assert_eq!(moves_on("use `my orchard`; select 1"), database("my orchard"));
        assert_eq!(moves_on("\\copy trees from 'x'\n\\conninfo\nselect 1"), None);
    }

    #[test]
    fn what_is_brought_in() {
        let named = |t: &str, kind: Option<&str>| vec![Brought::Named(t.into(), kind.map(String::from))];
        assert_eq!(brings_in("attach 'a.db'"), named("a.db", None));
        assert_eq!(
            brings_in("ATTACH OR REPLACE DATABASE IF NOT EXISTS 'host=x' AS p (TYPE postgres, SCHEMA 'a')"),
            named("host=x", Some("POSTGRES"))
        );
        assert_eq!(brings_in("attach 'a.db' as a (read_only false)"), named("a.db", None));
        assert_eq!(brings_in(".open 'b.db'\nselect 1"), named("b.db", None));
        assert_eq!(brings_in("attach 'b.db' as b (type 'duckdb')"), named("b.db", Some("DUCKDB")));
        assert_eq!(brings_in(".op --new b.db"), named("b.db", None));
        for text in [
            "attach 'a.db' as read_only (type sqlite)",
            "attach 'a.db' as a (read_only f)",
            "attach 'a.db' as a (read_only not true)",
            "attach 'a.db' as a (read_only 'false')",
            "attach 'a.db' as a (type sqlite, schema read_only)",
            "attach 'a.db' as a (read_only, read_write)",
            "attach 'a.db' as a (type read_only)",
        ] {
            assert_eq!(brings_in(text).len(), 1, "{text}");
        }
        for text in ["attach getenv('X') as p", "attach '' as p (type postgres, secret s)", "attach 'a' || 'b'"] {
            let all = brings_in(text);
            assert!(all == [Brought::Unseen] || text.contains("||"), "{text}: {all:?}");
        }
        for text in [
            "attach 'postgres://x/y' as p (type postgres, read_only)",
            "attach 'a' (read_only true)",
            "attach 'a' as a (schema 'b', type mysql, read_only)",
            "attach '' as a (type postgres, read_only, secret live)",
            "select 'attach'",
            "detach a",
        ] {
            assert_eq!(brings_in(text), vec![], "{text}");
        }
    }

    #[test]
    fn strange_text_never_crashes() {
        let odd = ["'", "\"", "$$", "/*", "*/", "--", ";", "\\", "é", "DROP", "#", "`", "/*!", "\n"];
        for a in odd {
            for b in odd {
                for c in odd {
                    let _ = (destroys(&format!("{a}{b}{c}")), destroys_other(&format!("{a} {b} {c}")), moves_on(&format!("{a}{b}{c}")));
                    brings_in(&format!("attach {a}{b}{c}"));
                }
            }
        }
    }
}
