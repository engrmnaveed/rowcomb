//! ClickHouse, over the HTTP that every server of it speaks. Rowcomb only looks at it: rows there have no key that names them, and nothing
//! can be taken back in one step. Every request says that it may only read, and the server holds it to that.
use crate::{
    Back, Column, Counter, Driver, Edit, Feed, HOURS, Keep, Object, Piece, Pieces, Plan, Result, Rights, Rows, Run, Scope, Table, Take,
    Way, Window, plan,
    wire::{Need, Wire},
};
use rowcomb_reach::address::Address;
use std::{
    io::{BufRead, BufReader, Read, Write},
    time::Duration,
};

pub struct ClickHouse {
    address: Address,
    way: Way,
    user: String,
    password: String,
    /// In seconds. How long a question may take.
    pub patience: u64,
}
const ONLY_LOOKS: &str = "Rowcomb only looks at ClickHouse, and changes nothing there";
/// More than any answer needs that somebody looks at.
const MOST_BYTES: u64 = 64 << 20;

fn name(n: &str) -> String {
    format!("`{}`", n.replace('\\', "\\\\").replace('`', "\\`"))
}
fn text(t: &str) -> String {
    format!("'{}'", t.replace('\\', "\\\\").replace('\'', "\\'"))
}
fn encoded(t: &str) -> String {
    t.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}
/// The server's words without its numbers and its version.
fn told(why: &str) -> String {
    let why = why.trim();
    let own = why.split_once("DB::Exception: ").map_or(why, |w| w.1);
    let own = own.rsplit_once(" (version ").map_or(own, |w| w.0).trim_end();
    if why.starts_with("Code: 164.") { "Only questions that read are answered here".into() } else { own.trim_end_matches('.').to_string() }
}
/// A value as the server wrote it, with tabs between two of them. `\N` alone is NULL.
fn value(t: &[u8]) -> Option<String> {
    if t == b"\\N" {
        return None;
    }
    let mut out = Vec::with_capacity(t.len());
    let mut all = t.iter();
    while let Some(b) = all.next() {
        match b {
            b'\\' => out.push(match all.next() {
                Some(b'n') => b'\n',
                Some(b't') => b'\t',
                Some(b'r') => b'\r',
                Some(b'b') => 8,
                Some(b'f') => 12,
                Some(b'0') => 0,
                Some(other) => *other,
                None => b'\\',
            }),
            b => out.push(*b),
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}
/// Lists, maps and the like hold texts in quotes, and what is escaped in them belongs to them.
fn holds_others(kind: &str) -> bool {
    let kind = kind.strip_prefix("Nullable(").unwrap_or(kind);
    ["Array(", "Map(", "Tuple(", "Nested(", "Variant(", "Point", "Ring", "LineString", "Polygon", "Multi"]
        .iter()
        .any(|k| kind.starts_with(k))
}
/// The values of a line. `whole` says which of them are lists and the like.
fn cells(line: &[u8], whole: &[bool]) -> Vec<Option<String>> {
    let cell = |(i, v): (usize, &[u8])| {
        if whole.get(i) == Some(&true) && v != b"\\N" { Some(String::from_utf8_lossy(v).into_owned()) } else { value(v) }
    };
    line.split(|b| *b == b'\t').enumerate().map(cell).collect()
}
/// The names of columns, or their types.
fn named(line: &[u8]) -> Vec<String> {
    let all = line.split(|b| *b == b'\t').map(|v| value(v).unwrap_or_default());
    if line.is_empty() { vec![] } else { all.collect() }
}
fn broken(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "It took too long".to_string(),
        _ => format!("The connection broke: {e}"),
    }
}
/// What follows the head of an answer, in pieces that each say their size, or in one.
struct Body {
    from: BufReader<Wire>,
    chunked: bool,
    left: u64,
    begun: bool,
    done: bool,
}
impl Read for Body {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            if !self.chunked || self.done {
                return Ok(0);
            }
            if self.begun {
                self.from.read_exact(&mut [0; 2])?;
            }
            let mut l = vec![];
            (&mut self.from).take(100).read_until(b'\n', &mut l)?;
            let size = String::from_utf8_lossy(&l);
            let size = u64::from_str_radix(size.trim().split(';').next().unwrap_or(""), 16);
            self.left = size.map_err(|_| std::io::Error::other("the answer can't be read"))?;
            (self.begun, self.done) = (true, self.left == 0);
            if self.done {
                return Ok(0);
            }
        }
        let n = (&mut self.from).take(self.left).read(to)?;
        // Without a size, the end of the connection is the end of the answer.
        if n == 0 && !to.is_empty() && self.left < u64::MAX - (1 << 60) {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}
type Told = (Vec<String>, Vec<String>, Vec<Vec<Option<String>>>);

impl ClickHouse {
    pub fn connect(address: &Address, way: &Way) -> Result<ClickHouse> {
        let (user, password) = address.login();
        let set = |n: &str| way.shell.get(n).filter(|v| !v.is_empty()).cloned();
        let password = password.or_else(|| way.password.clone()).map(|p| p.reveal().to_string());
        let db = ClickHouse {
            address: address.clone(),
            way: way.clone(),
            user: user.or_else(|| set("CLICKHOUSE_USER")).unwrap_or("default".into()),
            password: password.or_else(|| set("CLICKHOUSE_PASSWORD")).unwrap_or_default(),
            patience: 30,
        };
        // Else they would make another line of the request.
        if [&db.user, &db.password].iter().any(|t| t.chars().any(char::is_control)) {
            return Err("A login can't have such letters in it".into());
        }
        let (_, _, rows) = db.send("select count() from system.databases where name = currentDatabase()", 10)?;
        if rows.first().and_then(|r| r[0].as_deref()) != Some("1") {
            return Err(format!("There is no database {}", address.database));
        }
        Ok(db)
    }

    /// Whether the address wants encryption, whatever the server is.
    fn wants(&self) -> bool {
        let whole = self.address.whole.reveal().to_ascii_lowercase();
        let said = self.address.setting("secure").or_else(|| self.address.setting("ssl")).or_else(|| self.address.setting("tls"));
        whole.starts_with("clickhouses:")
            || said.is_some_and(|s| ["1", "true", "yes"].contains(&s.to_lowercase().as_str()))
            || self.port() == 8443
    }
    fn port(&self) -> u16 {
        use rowcomb_reach::address::At;
        if let At::Host(_, p) | At::Behind { port: p, .. } = &self.address.at { *p } else { 0 }
    }

    /// Sends one statement, and returns its answer to read from, and in which form that is. Never more than `most` rows and one block of the
    /// server's, unless all are wanted.
    fn request(&self, sql: &str, most: Option<usize>) -> Result<(BufReader<Body>, String)> {
        let (mut wire, need) = Wire::open(&self.address, &self.way, &[])?;
        wire.patience(Some(Duration::from_secs(self.patience + 10)));
        if self.wants() {
            let own = if need == Need::No { Way { safe: true, ..self.way.clone() } } else { self.way.clone() };
            wire.secure(&self.address, &own, None)?;
        } else if need == Need::Yes {
            return Err(Wire::is_open(&self.way) + ". An address with encryption ends with ?secure=true, and its port is usually 8443");
        }
        let settings = [
            // The server refuses everything that writes, and every change of these settings.
            ("readonly", "1".to_string()),
            ("database", self.address.database.clone()),
            ("default_format", "TabSeparatedWithNamesAndTypes".into()),
            ("max_execution_time", self.patience.to_string()),
            ("max_result_rows", most.map(|m| m.to_string()).unwrap_or_default()),
            ("result_overflow_mode", most.map(|_| "break".into()).unwrap_or_default()),
            // So that an error in the middle is told as one.
            ("wait_end_of_query", "1".into()),
        ];
        let settings: Vec<String> = settings.iter().filter(|s| !s.1.is_empty()).map(|(n, v)| format!("{n}={}", encoded(v))).collect();
        let head = format!(
            "POST /?{} HTTP/1.1\r\nHost: rowcomb\r\nConnection: close\r\nX-ClickHouse-User: {}\r\nX-ClickHouse-Key: {}\r\nContent-Length: {}\r\n\r\n",
            settings.join("&"),
            self.user,
            self.password,
            sql.len()
        );
        wire.write_all(head.as_bytes()).and_then(|_| wire.write_all(sql.as_bytes())).and_then(|_| wire.flush()).map_err(broken)?;
        let mut from = BufReader::with_capacity(64 << 10, wire);
        let mut line = || -> Result<String> {
            let mut l = vec![];
            (&mut from).take(64 << 10).read_until(b'\n', &mut l).map_err(broken)?;
            Ok(String::from_utf8_lossy(&l).trim_end().to_string())
        };
        let first = line()?;
        let Some(status) = first.strip_prefix("HTTP/1.").and_then(|r| r.get(2..5)).and_then(|s| s.parse::<u16>().ok()) else {
            return Err("This is no HTTP of ClickHouse. Its own programs use another port, and Rowcomb needs the one for HTTP, which is usually 8123, or 8443 with encryption".into());
        };
        let (mut chunked, mut length, mut format) = (false, None, String::new());
        loop {
            let l = line()?;
            if l.is_empty() {
                break;
            }
            let Some((n, v)) = l.split_once(':') else { continue };
            match n.to_ascii_lowercase().as_str() {
                "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                "content-length" => length = v.trim().parse::<u64>().ok(),
                "x-clickhouse-format" => format = v.trim().to_string(),
                _ => {}
            }
        }
        let left = if chunked { 0 } else { length.unwrap_or(u64::MAX) };
        let mut body = BufReader::with_capacity(64 << 10, Body { from, chunked, left, begun: false, done: false });
        if status != 200 {
            let mut why = vec![];
            (&mut body).take(MOST_BYTES).read_to_end(&mut why).map_err(broken)?;
            let why = String::from_utf8_lossy(&why);
            return Err(if why.trim().is_empty() { format!("The server answered with the status {status}") } else { told(&why) });
        }
        Ok((body, format))
    }
    /// The same with all of the answer: names, types and rows.
    fn send(&self, sql: &str, most: usize) -> Result<Told> {
        let (from, format) = self.request(sql, Some(most))?;
        let mut body = vec![];
        from.take(MOST_BYTES + 1).read_to_end(&mut body).map_err(broken)?;
        if body.len() as u64 > MOST_BYTES {
            return Err("This answer is too large to be shown. Ask for fewer columns or rows".into());
        }
        let mut lines = body.split(|b| *b == b'\n');
        // A question can ask for another form. Then its lines are shown as they are.
        if !format.is_empty() && format != "TabSeparatedWithNamesAndTypes" {
            let rows = lines.filter(|l| !l.is_empty()).map(|l| vec![Some(String::from_utf8_lossy(l).into_owned())]).collect();
            return Ok((vec![format], vec!["String".into()], rows));
        }
        let mut one = || lines.next().map(named).unwrap_or_default();
        let (columns, kinds) = (one(), one());
        let whole: Vec<bool> = kinds.iter().map(|k| holds_others(k)).collect();
        // An empty text alone in a row makes an empty line, so only the last one is no row.
        let mut rows: Vec<Vec<Option<String>>> = lines.map(|l| cells(l, &whole)).collect();
        rows.pop();
        Ok((columns, kinds, rows))
    }

    /// A request that may only read can still end the queries of others, with `kill query`. So the server first reads a question as a part of
    /// another one, without running it. Only what reads can stand there.
    fn only_reads(&self, question: &str) -> Result<()> {
        let first = question.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_lowercase();
        // These can't be a part of a question, and all of them only tell something. `describe` isn't among them, because it can be about a
        // file or another server, and goes there without the right that a question would need for it.
        if ["show", "explain", "exists"].contains(&first.as_str()) {
            return Ok(());
        }
        // How a whole answer is written is no part of a question.
        let bare = question
            .to_ascii_lowercase()
            .rfind("format")
            .filter(|i| question[i + 6..].trim().chars().all(char::is_alphanumeric))
            .map_or(question, |i| &question[..i]);
        let ask = |q: &str| self.send(&format!("explain ast select * from (\n{q}\n)"), 1_000_000).map(drop);
        ask(question).or_else(|e| if bare.len() < question.len() { ask(bare) } else { Err(e) }).map_err(|e| {
            let selects = ["select", "with", "from"].contains(&first.as_str()) || question.starts_with('(');
            if selects { e } else { "Only questions that read are answered here".into() }
        })
    }

    fn condition(t: &Table, w: &Window) -> String {
        let mut wanted: Vec<String> = w.condition().map(|c| format!("(\n{c}\n)")).into_iter().collect();
        if let Some(find) = w.find.as_ref().filter(|f| !f.is_empty()) {
            let any: Vec<_> =
                t.columns.iter().map(|c| format!("positionCaseInsensitiveUTF8(toString({}), {}) > 0", name(&c.name), text(find))).collect();
            wanted.push(format!("({})", any.join(" or ")));
        }
        if wanted.is_empty() { String::new() } else { format!(" where {}", wanted.join(" and ")) }
    }
    fn number(&self, sql: &str) -> Result<u64> {
        let (_, _, rows) = self.send(sql, 1)?;
        rows.first().and_then(|r| r[0].as_ref()?.parse().ok()).ok_or("The server gave no number".into())
    }
}

impl Driver for ClickHouse {
    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        let (from, condition) = (name(&t.name), Self::condition(t, w));
        let (skip, limit) = crate::counted_window(w, || self.matching(t, w))?;
        let mut order = String::new();
        if let Some((column, falling)) = &w.sort {
            if !t.columns.iter().any(|c| c.name == *column) {
                return Err(format!("{} has no column {column}", t.name));
            }
            order = format!(" order by {} {}", name(column), if *falling { "desc" } else { "asc" });
        }
        let columns: Vec<String> = t.columns.iter().map(|c| name(&c.name)).collect();
        let sql = format!("select {} from {from}{condition}{order} limit {limit} offset {skip}", columns.join(", "));
        let (_, _, mut rows) = self.send(&sql, limit as usize + 1)?;
        let more = if w.back { skip > 0 } else { rows.len() > w.limit };
        rows.truncate(w.limit);
        rows.iter_mut().enumerate().for_each(|(i, r)| r.push(Some((skip + i as u64 + 1).to_string())));
        let of = |f: fn(&Column) -> &String| t.columns.iter().map(f).cloned().collect();
        Ok(Rows { columns: of(|c| &c.name), kinds: of(|c| &c.kind), rows, more, cut: false })
    }
    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()> {
        let mut order = String::new();
        if let Some((column, falling)) = &w.sort {
            if !t.columns.iter().any(|c| c.name == *column) {
                return Err(format!("{} has no column {column}", t.name));
            }
            order = format!(" order by {} {}", name(column), if *falling { "desc" } else { "asc" });
        }
        let columns: Vec<String> = t.columns.iter().map(|c| name(&c.name)).collect();
        let sql = format!("select {} from {}{}{order}", columns.join(", "), name(&t.name), Self::condition(t, w));
        let patience = std::mem::replace(&mut self.patience, HOURS.as_secs());
        let done = self.request(&sql, None);
        self.patience = patience;
        let mut from = done?.0;
        let whole: Vec<bool> = t.columns.iter().map(|c| holds_others(&c.kind)).collect();
        let (mut out, mut line, mut n) = (Pieces::new(t, each), vec![], 0u64);
        while from.read_until(b'\n', &mut line).map_err(broken)? > 0 {
            line.pop();
            n += 1;
            // Names and types come first.
            if n > 2 {
                out.push(cells(&line, &whole))?;
            }
            line.clear();
        }
        out.end()
    }
    fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        self.number(&format!("select count() from {}{}", name(&t.name), Self::condition(t, w)))
    }
    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        let question = question.trim().trim_end_matches(';').trim_end();
        if question.is_empty() {
            return Err("There is no question".into());
        }
        self.only_reads(question)?;
        let (columns, kinds, mut rows) = self.send(question, limit + 1)?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        Ok(Rows { columns, kinds, rows, more, cut: false })
    }
    fn plan(&mut self, question: &str, run: bool) -> Result<Plan> {
        if run {
            return Err("ClickHouse says how it would answer, and doesn't measure each step".into());
        }
        let question = question.trim().trim_end_matches(';').trim_end();
        self.only_reads(question)?;
        let (_, _, rows) = self.send(&format!("explain json = 1, indexes = 1 {question}"), 1_000_000)?;
        plan::clickhouse(&rows.iter().filter_map(|r| r[0].clone()).collect::<Vec<_>>().join("\n"))
    }
    fn change(&mut self, _: &Table, _: &[Edit]) -> Result<()> {
        Err(ONLY_LOOKS.into())
    }
    fn run_one(&mut self, _: &str, _: Run) -> Result<Option<u64>> {
        Err(ONLY_LOOKS.into())
    }
    fn pulse(&mut self) -> Result<String> {
        let sql = "select concat(toString(count()), ' ', toString(sum(rows)), ' ', toString(max(modification_time))) from system.parts where active and database = currentDatabase()";
        Ok(self.send(sql, 1)?.2.pop().and_then(|r| r.into_iter().next().flatten()).unwrap_or_default())
    }
    /// Each question has a connection of its own.
    fn is_closed(&self) -> bool {
        false
    }
    fn server(&mut self) -> Result<String> {
        Ok(format!(
            "ClickHouse {}",
            self.send("select version()", 1)?.2.pop().and_then(|r| r.into_iter().next().flatten()).unwrap_or_default()
        ))
    }
    fn rights(&mut self, tables: &[Table]) -> Result<Option<Rights>> {
        // With those of its roles. Older servers don't know that word.
        let Ok((_, _, rows)) = self.send("show grants final", 10_000).or_else(|_| self.send("show grants", 10_000)) else {
            return Ok(None);
        };
        let lines: Vec<String> = rows.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect();
        let own: Vec<String> = tables.iter().filter(|t| t.holds_rows()).map(|t| t.name.clone()).collect();
        let db = if self.address.database.is_empty() { "default" } else { &self.address.database };
        let all = lines.iter().any(|l| l.starts_with("GRANT ALL ON *.* "));
        let (reads, changes) = crate::rights::from_grants(&lines, db, &own);
        Ok(Some(Rights { login: Some(self.user.clone()), all, tables: own.len(), reads, changes }))
    }
}

/// It isn't remembered, so nobody asks for most of this.
impl Keep for ClickHouse {
    fn tables(&mut self) -> Result<Vec<Table>> {
        let sql = "select name, engine, toString(total_rows), toString(ifNull(total_bytes, 0)) from system.tables where database = currentDatabase() and not is_temporary and not startsWith(name, '.inner') order by name";
        let (_, _, list) = self.send(sql, 1_000_000)?;
        let columns = "select table, name, type, default_kind, default_expression from system.columns where database = currentDatabase() order by table, position";
        let (_, _, columns) = self.send(columns, 10_000_000)?;
        let of = |r: &[Option<String>], i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        let mut all: Vec<Table> = list
            .iter()
            .map(|r| Table {
                schema: String::new(),
                name: of(r, 0),
                kind: match of(r, 1).as_str() {
                    "View" => "view",
                    "MaterializedView" => "materialized view",
                    _ => "table",
                }
                .into(),
                columns: vec![],
                // What a table is sorted by names no single row.
                key: vec![],
                links: vec![],
                rows: of(r, 2).parse().ok(),
                bytes: of(r, 3).parse().unwrap_or(0),
            })
            .collect();
        for r in &columns {
            let Some(t) = all.iter_mut().find(|t| t.name == of(r, 0)) else { continue };
            let (kind, how, default) = (of(r, 2), of(r, 3), of(r, 4));
            t.columns.push(Column {
                name: of(r, 1),
                nullable: kind.starts_with("Nullable(") || kind.starts_with("LowCardinality(Nullable("),
                kind,
                default: Some(default).filter(|d| !d.is_empty()),
                generated: ["MATERIALIZED", "ALIAS"].contains(&how.as_str()),
            });
        }
        Ok(all)
    }
    fn objects(&mut self) -> Result<Vec<Object>> {
        let of = |r: &[Option<String>], i: usize| r.get(i).cloned().flatten().unwrap_or_default();
        let mut all = vec![];
        let sql = "select name, engine, create_table_query from system.tables where database = currentDatabase() and not is_temporary and not startsWith(name, '.inner') order by name";
        for r in self.send(sql, 1_000_000)?.2 {
            let kind = match of(&r, 1).as_str() {
                "View" => "view",
                "MaterializedView" => "materialized view",
                "Dictionary" => "dictionary",
                _ => "table",
            };
            all.push(Object { kind: kind.into(), name: name(&of(&r, 0)), of: None, sql: of(&r, 2) });
        }
        // Not everybody may see these, and then they are left out.
        let sql = "select table, name, expr, type_full, toString(granularity) from system.data_skipping_indices where database = currentDatabase() order by table, name";
        for r in self.send(sql, 100_000).map(|r| r.2).unwrap_or_default() {
            let (t, n) = (name(&of(&r, 0)), name(&of(&r, 1)));
            let sql = format!("alter table {t} add index {n} {} type {} granularity {}", of(&r, 2), of(&r, 3), of(&r, 4));
            all.push(Object { kind: "index".into(), name: n, of: Some(t), sql });
        }
        for r in self
            .send("select name, create_query from system.functions where origin = 'SQLUserDefined' order by name", 100_000)
            .map(|r| r.2)
            .unwrap_or_default()
        {
            all.push(Object { kind: "function".into(), name: name(&of(&r, 0)), of: None, sql: of(&r, 1) });
        }
        Ok(all)
    }
    fn identity(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn counters(&mut self) -> Result<Vec<Counter>> {
        Ok(vec![])
    }
    fn hold_still(&mut self) -> Result<()> {
        Err(ONLY_LOOKS.into())
    }
    fn rest(&mut self) -> Result<()> {
        Ok(())
    }
    fn mark(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn sign(&mut self, _: &Table) -> Result<String> {
        Err(ONLY_LOOKS.into())
    }
    fn count(&mut self, _: &Table, _: Option<&str>) -> Result<(u64, u64)> {
        Err(ONLY_LOOKS.into())
    }
    fn lines(&mut self, _: &Table, _: &[&str], _: Option<&str>, _: Take) -> Result<()> {
        Err(ONLY_LOOKS.into())
    }
    fn begin(&mut self, _: &[Table]) -> Result<()> {
        Err(ONLY_LOOKS.into())
    }
    fn put_back(&mut self, _: &[Back], _: &[Table], _: &[Object], _: Scope, _: Feed) -> Result<Vec<Table>> {
        Err(ONLY_LOOKS.into())
    }
    fn set_counters(&mut self, _: &[Counter]) -> Result<()> {
        Err(ONLY_LOOKS.into())
    }
    fn finish(&mut self) -> Result<()> {
        Err(ONLY_LOOKS.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_the_server_writes_them() {
        assert_eq!(value(b"\\N"), None);
        assert_eq!(value(b"a\\tb\\\\n\\n\\'"), Some("a\tb\\n\n'".into()));
        assert_eq!(value(b"\\\\N"), Some("\\N".into()), "a text of two letters is no NULL");
        assert_eq!(value(b""), Some(String::new()));
    }
    #[test]
    fn the_server_is_told_in_its_own_words() {
        let why = "Code: 60. DB::Exception: Unknown table expression identifier 'nowhere' in scope SELECT * FROM nowhere. (UNKNOWN_TABLE) (version 25.8.1.1 (official build))";
        assert_eq!(told(why), "Unknown table expression identifier 'nowhere' in scope SELECT * FROM nowhere. (UNKNOWN_TABLE)");
        assert_eq!(
            told("Code: 164. DB::Exception: default: Cannot execute query in readonly mode. (READONLY)"),
            "Only questions that read are answered here"
        );
    }
}
