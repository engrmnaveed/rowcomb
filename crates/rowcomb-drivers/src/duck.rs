//! DuckDB: databases that are files, and that only DuckDB's own program can read.
//!
//! That program is an add-on, asked through pipes. DuckDB lets nobody write to a file while somebody else has it open, so the program runs
//! only as long as one piece of work takes. Its own switches keep it in its place: the safe mode from other files, extensions and the shell,
//! and `-readonly` from writing. What somebody else has asked goes through its function `query`, which takes one question that reads.
mod memory;
mod queue;

use crate::{
    Column, Driver, Edit, HOURS, Link, Next, Object, Piece, Pieces, Plan, Result, Rights, Rows, Run, Table, Window, counted_window, edit,
    plan,
};
use rowcomb_reach::{
    address::Kind,
    project::{is_taken, kind_of},
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    borrow::Cow,
    fs,
    hash::{BuildHasher as _, Hasher as _},
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub struct Duck {
    program: PathBuf,
    file: PathBuf,
    /// For looking. It is started when it is needed.
    look: Option<Line>,
    /// For putting back. It is there between `begin` and `finish`.
    write: Option<Line>,
    /// There was no file when the writing began, so it is ours if nothing comes of it.
    made: bool,
    /// What is known about the tables, as long as the file is the same.
    known: Option<(String, Vec<Table>)>,
    /// How the file was just before the moment that `hold_still` holds.
    still: Option<String>,
    /// How long a question may take.
    pub patience: Duration,
}

pub(crate) fn name(n: &str) -> String {
    format!("\"{}\"", n.replace('"', "\"\""))
}
/// A text as it stands in a statement. Its program reads line by line and takes the return away that stands at the end of one, so a text that
/// has one is written in another way.
fn text(t: &str) -> String {
    let t = t.replace('\'', "''");
    if t.contains('\r') { format!("e'{}'", t.replace('\\', "\\\\").replace('\r', "\\r")) } else { format!("'{t}'") }
}
fn full(schema: &str, n: &str) -> String {
    if schema == "main" { name(n) } else { format!("{}.{}", name(schema), name(n)) }
}
fn typed(v: &Option<String>, kind: &str) -> String {
    // Nothing behind a NUL would arrive.
    let whole = |v: &String| match v.split('\0').map(text).collect::<Vec<_>>() {
        one if one.len() == 1 => one.concat(),
        parts => format!("concat({})", parts.join(", chr(0), ")),
    };
    v.as_ref().map_or("null".into(), |v| format!("cast({} as {kind})", whole(v)))
}
/// What somebody else has written, for the one function that takes a single question which reads. A comment at its end mustn't swallow more.
fn asked(question: &str) -> String {
    format!("query({})", text(&format!("{question}\n")))
}

/// What a run of DuckDB's program is for, because that decides what it may use.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Use {
    /// Reading for Rowcomb itself, however much there is.
    Own,
    /// A question that somebody else has written. It gets a part of the computer.
    Question,
    /// All rows of a condition that somebody else has written.
    Condition,
    /// Writing what Rowcomb has put together itself.
    Write,
    /// A statement that somebody else has written.
    Statement,
    /// The same, only to see what it would do. The system lets it write to no file at all, whatever stands in it.
    Trial,
}
impl Use {
    fn writes(self) -> bool {
        matches!(self, Use::Write | Use::Statement | Use::Trial)
    }
    /// DuckDB lets a statement read and write in the folder for what doesn't fit into the memory. So there is none for the words of others.
    fn has_folder(self) -> bool {
        matches!(self, Use::Own | Use::Write)
    }
}

/// One run of DuckDB's program.
struct Line {
    what: Use,
    /// Where it puts what doesn't fit into the memory.
    aside: Option<PathBuf>,
    /// Ends it when Rowcomb is gone.
    watch: Option<Child>,
    /// As long as the program runs, it is its turn.
    turn: Option<queue::Turn>,
    child: Child,
    input: Option<ChildStdin>,
    /// Its answer, in pieces of whole lines.
    out: Receiver<Vec<u8>>,
    /// What has come already and belongs to the next answer.
    left: Vec<u8>,
    errors: Option<JoinHandle<String>>,
    /// Stands behind every answer. Nobody can know it before.
    mark: String,
    file: PathBuf,
}
#[derive(Deserialize)]
struct One<'a> {
    #[serde(borrow, rename = "rowcomb's row")]
    r: Vec<Option<Cow<'a, str>>>,
}

/// Takes one row, whose values stand in the answer and aren't copied.
type Values<'a> = &'a mut dyn FnMut(&[Option<Cow<str>>]) -> Result<()>;

impl Line {
    fn start(program: &Path, file: &Path, what: Use) -> Result<Line> {
        let writing = what.writes();
        let mut c = if cfg!(unix) && what == Use::Trial {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", "ulimit -f 0 && exec \"$0\" \"$@\""]).arg(program);
            c
        } else {
            Command::new(program)
        };
        c.args(["-no-init", "-batch", "-no-agent", "-bail", "-jsonlines"]);
        // A file that is gone counts as empty, and nothing is made by looking. What is only in the memory can't be opened for reading alone.
        let there = file.is_file();
        if !writing && there {
            c.arg("-readonly");
        }
        c.arg(if writing || there { file.as_os_str() } else { ":memory:".as_ref() });
        // Nothing of this shell is its business. Times are always told in the same zone, or all rows would change on a journey.
        c.env_clear().env("TZ", "UTC").env("HOME", program.parent().unwrap_or(Path::new("/")));
        if let Some(root) = std::env::var_os("SYSTEMROOT") {
            c.env("SYSTEMROOT", root);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            c.creation_flags(0x0800_0000);
        }
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("DuckDB's own program can't be started: {e}"))?;
        let watch = watch(&child);
        let (input, output, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        // Few pieces wait here, so that a long answer doesn't fill the memory. Each of them ends with the end of a line.
        let (tell, out) = sync_channel(16);
        std::thread::spawn(move || {
            let mut from = output.unwrap();
            let (mut piece, mut room) = (vec![], vec![0; 1 << 16]);
            while let Ok(n @ 1..) = from.read(&mut room) {
                piece.extend_from_slice(&room[..n]);
                let Some(end) = piece.iter().rposition(|b| *b == b'\n') else { continue };
                let rest = piece.split_off(end + 1);
                if tell.send(std::mem::replace(&mut piece, rest)).is_err() {
                    return;
                }
            }
        });
        let errors = std::thread::spawn(move || {
            let mut all = vec![];
            let mut from = errors.unwrap();
            let _ = from.by_ref().take(1 << 16).read_to_end(&mut all);
            let _ = std::io::copy(&mut from, &mut std::io::sink());
            String::from_utf8_lossy(&all).into_owned()
        });
        let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let aside = program.parent().filter(|_| what.has_folder()).map(|p| {
            drop_left_behind(p);
            p.join(format!("aside-{random:x}"))
        });
        let (mark, file) = (format!("rowcomb {random:x}"), file.to_path_buf());
        let mut line = Line { what, aside, watch, turn: None, child, input, out, left: vec![], errors: Some(errors), mark, file };
        // Behind the safe mode, nothing of this can be changed any more, and it can't be left. So it comes last, and before any other word.
        let folder = line.aside.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let mut first = format!("set temp_directory={};\n", text(&folder));
        if what == Use::Question {
            first += &format!("set memory_limit='25%';\nset threads={THREADS};\n");
        }
        let safe = "select current_setting('lock_configuration') l, current_setting('enable_external_access') x";
        let is = line.all(&format!("{first}.safe_mode\n{safe}"))?;
        if is.len() == 1 && is[0]["l"] == true && is[0]["x"] == false {
            Ok(line)
        } else {
            Err("DuckDB's own program can't be kept from other files".into())
        }
    }

    fn tell(&mut self, sql: &str) -> Result<()> {
        // Behind it, nothing of the line would arrive, also not the end of a text.
        if sql.contains('\0') {
            return Err("There is a NUL in it, and DuckDB's own program reads nothing behind one".into());
        }
        let Some(input) = &mut self.input else { return Err("DuckDB has ended already".into()) };
        // If it has ended, its last words say why.
        let sent = input.write_all(sql.as_bytes()).and_then(|()| input.write_all(b"\n;\n")).and_then(|()| input.flush());
        sent.map_err(|_| self.why())
    }
    /// Runs one statement, and hands over its answer line by line. The first thing that goes wrong ends the program, and with it everything
    /// that wasn't final.
    fn each(&mut self, sql: &str, patience: Duration, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        self.say(sql)?;
        self.hear(patience, take)
    }
    fn say(&mut self, sql: &str) -> Result<()> {
        self.tell(&format!("{sql}\n;\n.print {}", self.mark))
    }
    /// The answer to what was said first and not heard yet. Several can come in one piece, so what is left of it waits for the next call.
    fn hear(&mut self, patience: Duration, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let end = Instant::now() + patience;
        loop {
            let mut piece = std::mem::take(&mut self.left);
            if piece.is_empty() {
                piece = match self.out.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok(piece) => piece,
                    Err(RecvTimeoutError::Timeout) => {
                        self.stop();
                        return Err(TOO_LONG.into());
                    }
                    Err(RecvTimeoutError::Disconnected) => return Err(self.why()),
                };
            }
            let mut read = 0;
            for whole in piece.split_inclusive(|b| *b == b'\n') {
                read += whole.len();
                let line = whole.strip_suffix(b"\n").unwrap_or(whole);
                match line.strip_suffix(b"\r").unwrap_or(line) {
                    line if line == self.mark.as_bytes() => {
                        self.left = piece.split_off(read);
                        return Ok(());
                    }
                    // It ends some answers with an empty one, which is no row.
                    [] => {}
                    line => take(line).inspect_err(|_| self.stop())?,
                }
            }
        }
    }
    fn run(&mut self, sql: &str) -> Result<()> {
        self.each(sql, HOURS, &mut |_| Ok(()))
    }
    /// The answer to one of our own questions, whose columns have names of our own.
    fn all(&mut self, sql: &str) -> Result<Vec<Value>> {
        self.all_within(sql, HOURS)
    }
    fn all_within(&mut self, sql: &str, patience: Duration) -> Result<Vec<Value>> {
        let mut all = vec![];
        self.each(sql, patience, &mut |line| {
            if !is_row(line) {
                return Ok(());
            }
            all.push(serde_json::from_slice(line).map_err(|e| format!("DuckDB's answer can't be read: {e}"))?);
            Ok(())
        })?;
        Ok(all)
    }
    /// Rows whose only column is a list of texts.
    fn rows(&mut self, sql: &str, patience: Duration, take: &mut dyn FnMut(Vec<Option<String>>) -> Result<()>) -> Result<()> {
        self.values(sql, patience, &mut |r| take(r.iter().map(|v| v.as_ref().map(|v| v.to_string())).collect()))
    }
    /// The same without a copy of each value, for whole tables.
    fn values(&mut self, sql: &str, patience: Duration, take: Values) -> Result<()> {
        self.each(sql, patience, &mut |line| {
            if !is_row(line) {
                return Ok(());
            }
            let one: One = serde_json::from_slice(line).map_err(|e| format!("DuckDB's answer can't be read: {e}"))?;
            take(&one.r)
        })
    }
    /// Why it has ended, in its own words or in better ones.
    fn why(&mut self) -> String {
        self.input = None;
        self.unwatch();
        let ended = self.child.wait();
        self.turn = None;
        #[cfg(unix)]
        if ended.is_ok_and(|s| std::os::unix::process::ExitStatusExt::signal(&s) == Some(SIGXFSZ)) {
            return NOT_ALLOWED.into();
        }
        #[cfg(not(unix))]
        drop(ended);
        let all = self.errors.take().and_then(|e| e.join().ok()).unwrap_or_default();
        let file = self.file.file_name().unwrap_or_default().to_string_lossy();
        said(&all, &file)
    }
    fn stop(&mut self) {
        self.input = None;
        self.unwatch();
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.turn = None;
        self.tidy();
    }
    /// Before anybody waits for the program: afterwards its number can belong to another one.
    fn unwatch(&mut self) {
        if let Some(mut w) = self.watch.take() {
            let _ = w.kill();
            let _ = w.wait();
        }
    }
    /// DuckDB takes this folder away itself, unless it was stopped.
    fn tidy(&mut self) {
        if let Some(p) = self.aside.take() {
            let _ = fs::remove_dir_all(p);
        }
    }
    /// Lets it end by itself, so that everything is in the file and nothing beside it.
    fn end(mut self) -> Result<()> {
        self.input = None;
        while self.out.recv().is_ok() {}
        self.unwatch();
        match self.child.wait() {
            Ok(s) if s.success() => Ok(()),
            _ => Err(self.why()),
        }
    }
}
impl Drop for Line {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Folders of programs that were stopped in the middle. They hold rows, so they don't stay.
fn drop_left_behind(beside: &Path) {
    for f in fs::read_dir(beside).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("aside-")) {
        if f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t.as_secs() > 86_400) {
            let _ = fs::remove_dir_all(f.path());
        }
    }
}
/// Rowcomb can be stopped in the middle, for example by an agent whose patience has ended. A long question would go on without it, and nobody else
/// could write to the file. So a shell waits for the end of a pipe that only Rowcomb holds, and then ends DuckDB's program. Windows has no
/// such shell. There, a question goes on until it has its answer.
fn watch(child: &Child) -> Option<Child> {
    if cfg!(windows) {
        return None;
    }
    let mut c = Command::new("/bin/sh");
    c.args(["-c", "read x; kill -9 \"$0\"", &child.id().to_string()]).env_clear();
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}
/// What a program ends with that has tried to write a file longer than it may, on Linux as on macOS.
#[cfg(unix)]
const SIGXFSZ: i32 = 25;
const TOO_LONG: &str = "It took too long and was stopped";
/// How long a trial may keep others from the file.
const TRIAL: Duration = Duration::from_secs(60);
const NOT_ALLOWED: &str = "DuckDB has tried to write to the file, and here it may not";
/// Rows are objects of JSON, one in each line. Between them can stand warnings, and how many rows a statement has changed.
fn is_row(line: &[u8]) -> bool {
    line.first() == Some(&b'{')
}
/// The name under which a row comes as one list. It has to be none that a column has, because `order by` would take the list for that column.
const ROW: &str = "\"rowcomb's row\"";
/// How many a question gets. An answer hardly comes later than with all of them, and the computer stays usable meanwhile.
const THREADS: u64 = 4;
const TAKEN: &str = "and DuckDB lets nobody else in meanwhile";
fn said(all: &str, file: &str) -> String {
    // Only what went wrong, without colours and without the picture of the place, because that shows more than what was asked.
    let mut plain = String::new();
    let mut from = all.chars();
    while let Some(c) = from.next() {
        if c == '\u{1b}' {
            from.by_ref().find(char::is_ascii_alphabetic);
        } else {
            plain.push(c);
        }
    }
    let first = plain.trim().split("\nLINE ").next().unwrap_or("").trim();
    let first = first.split("See also https://").next().unwrap_or(first).trim().replace('\n', " ");
    let has = |w: &str| first.contains(w);
    if has("Could not set lock on file") {
        let who = first.split_once("Conflicting lock is held in ").and_then(|(_, w)| w.split_once(" by user")).map(|w| w.0);
        let who = who.map_or("Another program".into(), |w| w.rsplit(['/', '\\']).next().unwrap_or(w).to_string());
        return format!("{who} has {file} open, {TAKEN}. Close it there, and try again");
    }
    // The same in Windows' words, and there it can be several of them.
    if has("File is already open in") || has("being used by another process") {
        let who = first.split_once("File is already open in").and_then(|(_, w)| {
            let id = w.find(" (PID ")?;
            Some(w[..id + w[id..].find(')')? + 1].trim())
        });
        let who = who.map_or("Another program", |w| w.rsplit(['/', '\\']).next().unwrap_or(w));
        return format!("{who} has {file} open, {TAKEN}. Close it there, and try again");
    }
    // Some other files, such as CSV, it would take in as a view of an empty database.
    if has("is not a valid DuckDB database") || has("Cannot launch in-memory database") {
        return "This file is no DuckDB database, or it is encrypted".into();
    }
    if has("Expected a single SELECT statement") || has("attached in read-only mode") {
        return "Only questions that read are answered here, one at a time".into();
    }
    if has("file system operations are disabled") || has("external extensions is disabled") {
        return format!("Rowcomb lets DuckDB read nothing but {file}: no other files, and no extensions");
    }
    if first.is_empty() {
        "DuckDB's own program ended without a word".into()
    } else {
        format!("DuckDB says: {}", first.trim_end_matches('.'))
    }
}

/// The columns that the database works out by itself. Only the statement that makes the table says so.
fn worked_out(sql: &str) -> Vec<String> {
    // The table's own name can hold a bracket as well.
    let mut named = false;
    let begin = sql.char_indices().find(|(_, c)| {
        named ^= *c == '"';
        *c == '(' && !named
    });
    let Some(inside) = begin.map(|b| &sql[b.0 + 1..]) else { return vec![] };
    let (mut parts, mut deep, mut quote, mut from) = (vec![], 0, None, 0);
    for (i, c) in inside.char_indices() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => deep += 1,
            (None, ')') => deep -= 1,
            (None, ',') if deep == 0 => {
                parts.push(&inside[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        if deep < 0 {
            parts.push(&inside[from..i]);
            break;
        }
    }
    let is_one = |p: &&&str| p.split(['"', '\'']).step_by(2).any(|p| p.contains("GENERATED ALWAYS AS("));
    let named = |p: &str| match p.trim().strip_prefix('"') {
        Some(rest) => rest.replace("\"\"", "\0").split('"').next().unwrap_or("").replace('\0', "\""),
        None => p.split_whitespace().next().unwrap_or("").to_string(),
    };
    parts.iter().filter(is_one).map(|p| named(p)).collect()
}

/// Views in an order in which they can be made: behind those that they are built on. They come in the order in which they were made, which is
/// right unless one was made anew. So DuckDB takes each of them apart, and that says which others it names. Where it doesn't, as in
/// `query_table('trees')`, the name of another one in the text is a hint.
fn in_order(mut views: Vec<Value>, c: &mut Line) -> Result<Vec<Value>> {
    fn names(v: &Value, all: &mut Vec<(String, String)>) {
        match v {
            Value::Object(o) => {
                if let Some(n) = o.get("table_name").and_then(Value::as_str) {
                    let schema = o.get("schema_name").and_then(Value::as_str).filter(|s| !s.is_empty());
                    all.push((schema.unwrap_or("main").to_string(), n.to_string()));
                }
                o.values().for_each(|v| names(v, all));
            }
            Value::Array(a) => a.iter().for_each(|v| names(v, all)),
            _ => {}
        }
    }
    if views.len() < 2 {
        return Ok(views);
    }
    let one = |(i, v): (usize, &Value)| {
        let sql = of(v, "sql");
        // `CREATE VIEW "a AS b" (c) AS SELECT …`
        let mut quoted = false;
        let at = sql.char_indices().find(|(i, c)| {
            quoted ^= *c == '"';
            !quoted && sql[*i..].starts_with(" AS ")
        });
        format!("select {i} i, json_serialize_sql({}) j", text(at.map_or("", |a| sql[a.0 + 4..].trim_end_matches(';'))))
    };
    let apart = c.all(&format!("{} order by i", views.iter().enumerate().map(one).collect::<Vec<_>>().join(" union all ")))?;
    let mut needs: Vec<Vec<(String, String)>> = vec![];
    for a in &apart {
        let mut all = vec![];
        let own = a["j"].as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(a["j"].clone());
        names(&own, &mut all);
        needs.push(all);
    }
    let mut done = vec![];
    while !views.is_empty() {
        // `create view Able as select * from zed` finds `Zed`.
        let is = |v: &Value, n: &(String, String)| of(v, "s").eq_ignore_ascii_case(&n.0) && of(v, "n").to_lowercase() == n.1.to_lowercase();
        let free = |i: &usize| !needs[*i].iter().any(|n| views.iter().enumerate().any(|(o, v)| o != *i && is(v, n)));
        let hinted = |i: &usize| {
            let sql = of(&views[*i], "sql").to_lowercase();
            let sql = sql.split_once(" as ").map_or("", |s| s.1);
            views.iter().enumerate().any(|(o, v)| o != *i && sql.contains(&of(v, "n").to_lowercase()))
        };
        let i = (0..views.len()).find(|i| free(i) && !hinted(i)).or((0..views.len()).find(free)).unwrap_or(0);
        needs.remove(i);
        done.push(views.remove(i));
    }
    Ok(done)
}

/// A value of the catalogue as text.
fn of(v: &Value, n: &str) -> String {
    match &v[n] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
fn list(v: &Value, n: &str) -> Vec<String> {
    v[n].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect()
}
const OWN: &str = "database_name = current_database() and not internal and not temporary";

impl Duck {
    /// `may_be_gone` is for a file that has checkpoints. Then a missing one counts as empty, and can be put back.
    pub fn connect(program: &Path, file: &Path, may_be_gone: bool) -> Result<Duck> {
        if !file.is_file() && !may_be_gone {
            return Err(format!("There is no file {}", file.display()));
        }
        // The file says itself what it is. DuckDB's program is only started for the first question, because whoever watches a file has none, and
        // must not keep others from writing to it.
        let is_one = || is_taken(file) || kind_of(file) == Some(Kind::DuckDb);
        if file.is_file() && !is_one() {
            return Err("This file is no DuckDB database, or it is encrypted".into());
        }
        let (program, file) = (program.to_path_buf(), file.to_path_buf());
        Ok(Duck { program, file, look: None, write: None, made: false, known: None, still: None, patience: Duration::from_secs(30) })
    }

    /// Whoever has the file open mostly has it for a moment, as another look of this very page. So this waits a little before it gives up. Nothing
    /// was asked yet, so nothing can happen twice.
    fn start(&self, what: Use) -> Result<Line> {
        // First the requests of this program among themselves. This one doesn't begin before it is its turn, so its time doesn't run yet.
        let mut turn = Some(queue::wait(&self.file, what.writes(), Duration::from_secs(20)).ok_or_else(|| {
            let file = self.file.file_name().unwrap_or_default().to_string_lossy();
            format!("Rowcomb is still working on {file}. Try again in a moment")
        })?);
        let end = Instant::now() + Duration::from_secs(if what.writes() { 8 } else { 3 });
        loop {
            match Line::start(&self.program, &self.file, what) {
                Ok(mut line) => {
                    line.turn = turn.take();
                    return Ok(line);
                }
                Err(why) if (why.contains(TAKEN) || is_taken(&self.file)) && Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(40))
                }
                Err(why) => return Err(why),
            }
        }
    }
    /// For a change by hand, in one step.
    fn open_to_change(&mut self, what: Use) -> Result<Line> {
        self.look = None;
        if !self.file.is_file() {
            return Err(format!("There is no file {}", self.file.display()));
        }
        let mut line = self.start(what)?;
        line.run("begin transaction")?;
        Ok(line)
    }
    fn now(&mut self) -> Result<&mut Line> {
        self.now_for(Use::Own)
    }
    fn now_for(&mut self, what: Use) -> Result<&mut Line> {
        // One that an error has ended is of no use any more, and neither is one for something else. But what is held still, or written, can't go
        // on in another one.
        if self.still.is_none() && self.look.as_ref().is_some_and(|l| l.input.is_none() || l.what != what) {
            self.look = None;
        }
        if self.write.is_none() && self.look.is_none() {
            self.look = Some(self.start(what)?);
        }
        self.write.as_mut().or(self.look.as_mut()).ok_or("It isn't open".into())
    }
    /// Asks in a program that has just begun, because an error ends the one that heard it.
    fn anew(&mut self, what: Use) -> Result<&mut Line> {
        if self.write.is_none() && self.still.is_none() {
            self.look = None;
        }
        self.now_for(what)
    }

    /// Different when the file was written.
    fn stamp(&self) -> String {
        let mut wal = self.file.clone().into_os_string();
        wal.push(".wal");
        let one = |p: &Path| {
            let m = fs::metadata(p).ok()?;
            let when = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(format!("{} {}", m.len(), when.as_nanos()))
        };
        format!("{:?} {:?}", one(&self.file), one(Path::new(&wal)))
    }

    pub fn tables(&mut self) -> Result<Vec<Table>> {
        let stamp = self.stamp();
        if self.write.is_none()
            && let Some((s, all)) = &self.known
            && *s == stamp
        {
            return Ok(all.clone());
        }
        let c = self.now()?;
        let tables =
            c.all(&format!("select schema_name s, table_name n, estimated_size r, sql from duckdb_tables() where {OWN} order by s, n"))?;
        let views = c.all(&format!("select schema_name s, view_name n from duckdb_views() where {OWN} order by s, n"))?;
        let columns = c.all(
            "select schema_name s, table_name t, column_name n, data_type k, is_nullable e, column_default d from duckdb_columns()
             where database_name = current_database() and not internal order by s, t, column_index",
        )?;
        let rules = c.all(
            "select schema_name s, table_name t, constraint_type k, constraint_column_names c, referenced_table rt, referenced_column_names rc
             from duckdb_constraints() where database_name = current_database() order by s, t, constraint_index",
        )?;
        // How much each takes, in blocks. Many tables together would take longer than that is worth.
        let mut sizes = vec![];
        if !tables.is_empty() && tables.len() <= 200 {
            let one = |(i, t): (usize, &Value)| {
                let n = text(&full(&of(t, "s"), &of(t, "n")));
                format!("select {i} i, count(distinct block_id) n from pragma_storage_info({n}) where persistent")
            };
            let all = tables.iter().enumerate().map(one).collect::<Vec<_>>().join(" union all ");
            sizes =
                c.all(&format!("select i, n * (select any_value(block_size) from pragma_database_size()) b from ({all}) order by i"))?;
        }
        let of_table =
            |all: &[Value], t: &Value| -> Vec<Value> { all.iter().filter(|x| x["s"] == t["s"] && x["t"] == t["n"]).cloned().collect() };
        let mut all = vec![];
        for (i, t) in tables.iter().chain(&views).enumerate() {
            let is_table = i < tables.len();
            let made = if is_table { worked_out(&of(t, "sql")) } else { vec![] };
            let one = |c: &Value| Column {
                name: of(c, "n"),
                kind: of(c, "k"),
                nullable: c["e"].as_bool().unwrap_or(true),
                default: c["d"].as_str().map(String::from),
                generated: made.contains(&of(c, "n")),
            };
            let rules = of_table(&rules, t);
            let key = rules.iter().find(|r| r["k"] == "PRIMARY KEY").map(|r| list(r, "c")).unwrap_or_default();
            let schema = of(t, "s");
            let link = |r: &Value| Link {
                columns: list(r, "c"),
                to: if schema == "main" { of(r, "rt") } else { format!("{schema}.{}", of(r, "rt")) },
                to_columns: list(r, "rc"),
            };
            all.push(Table {
                name: of(t, "n"),
                kind: if is_table { "table" } else { "view" }.into(),
                columns: of_table(&columns, t).iter().map(one).collect(),
                key,
                links: rules.iter().filter(|r| r["k"] == "FOREIGN KEY").map(link).collect(),
                rows: t["r"].as_i64(),
                bytes: if is_table { sizes.get(i).and_then(|b| b["b"].as_f64()).unwrap_or(0.0) as i64 } else { 0 },
                schema,
            });
        }
        all.sort_by(|a, b| (a.schema != "main", &a.schema, &a.name).cmp(&(b.schema != "main", &b.schema, &b.name)));
        if self.write.is_none() {
            self.known = Some((stamp, all.clone()));
        }
        Ok(all)
    }

    /// Everything that can be made again, in the order in which it can be. Macros aren't among it, because DuckDB doesn't say which values
    /// their parameters have by themselves, and neither are types of one's own except for lists of words.
    pub fn objects(&mut self) -> Result<Vec<Object>> {
        let c = self.now()?;
        let mut all = vec![];
        let mut add = |kind: &str, name: String, of: Option<String>, sql: String| all.push(Object { kind: kind.into(), name, of, sql });
        for s in
            c.all("select schema_name n from duckdb_schemas() where database_name = current_database() and not internal order by oid")?
        {
            add("schema", name(&of(&s, "n")), None, format!("create schema {}", name(&of(&s, "n"))));
        }
        let own = "database_name = current_database() and not internal";
        for t in c.all(&format!(
            "select schema_name s, type_name n, labels l from duckdb_types() where {own} and logical_type = 'ENUM' order by type_oid"
        ))? {
            let n = full(&of(&t, "s"), &of(&t, "n"));
            let words = list(&t, "l").iter().map(|w| text(w)).collect::<Vec<_>>().join(", ");
            add("type", n.clone(), None, format!("create type {n} as enum ({words})"));
        }
        let own = "database_name = current_database() and not temporary";
        for s in c.all(&format!(
            "select schema_name s, sequence_name n, increment_by::varchar b, min_value::varchar l, max_value::varchar h, cycle c from duckdb_sequences() where {own} order by sequence_oid"
        ))? {
            let n = full(&of(&s, "s"), &of(&s, "n"));
            // Where it stands is no part of how it is made.
            let cycle = if s["c"] == true { "cycle" } else { "no cycle" };
            let sql = format!("create sequence {n} increment by {} minvalue {} maxvalue {} {cycle}", of(&s, "b"), of(&s, "l"), of(&s, "h"));
            add("sequence", n, None, sql);
        }
        let mut comments = vec![];
        for t in c.all(&format!("select schema_name s, table_name n, sql, comment from duckdb_tables() where {OWN} order by table_oid"))? {
            let n = full(&of(&t, "s"), &of(&t, "n"));
            comments.extend(t["comment"].as_str().map(|c| (n.clone(), format!("table {n}"), c.to_string())));
            add("table", n, None, of(&t, "sql"));
        }
        let views = c.all(&format!("select schema_name s, view_name n, sql, comment from duckdb_views() where {OWN} order by view_oid"))?;
        for v in in_order(views, c)? {
            let n = full(&of(&v, "s"), &of(&v, "n"));
            comments.extend(v["comment"].as_str().map(|c| (n.clone(), format!("view {n}"), c.to_string())));
            add("view", n, None, of(&v, "sql"));
        }
        for i in c.all(
            "select schema_name s, index_name n, table_name t, sql from duckdb_indexes() where database_name = current_database() and sql is not null order by index_oid",
        )? {
            let (s, n) = (of(&i, "s"), of(&i, "n"));
            add("index", full(&s, &n), Some(full(&s, &of(&i, "t"))), of(&i, "sql"));
        }
        for x in c.all(
            "select schema_name s, table_name t, column_name n, comment c from duckdb_columns() where database_name = current_database() and not internal and comment is not null order by table_oid, column_index",
        )? {
            let t = full(&of(&x, "s"), &of(&x, "t"));
            comments.push((t.clone(), format!("column {t}.{}", name(&of(&x, "n"))), of(&x, "c")));
        }
        for (table, on, comment) in comments {
            // Here DuckDB takes no text with a return in it, so the ends of lines of Windows count as plain ones.
            add("comment", on.clone(), Some(table), format!("comment on {on} is {}", text(&comment.replace("\r\n", "\n"))));
        }
        Ok(all)
    }

    /// What a row has to fulfil. A condition can end with a comment, so its bracket stands on a line of its own.
    fn wanted(t: &Table, w: &Window) -> Vec<String> {
        let mut wanted = vec![];
        if let Some(find) = w.find.as_ref().filter(|f| !f.is_empty()) {
            let part = text(&format!("%{}%", find.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
            let any: Vec<_> = t.columns.iter().map(|c| format!("{}::varchar ilike {part} escape '\\'", name(&c.name))).collect();
            wanted.push(format!("({})", any.join(" or ")));
        }
        wanted.extend(w.condition().map(|c| format!("(\n{c}\n)")));
        wanted
    }
    /// Lets DuckDB look first at what somebody else has written: whether it is a condition of one question that reads, and nothing more.
    fn checked(&mut self, t: &Table, w: &Window, what: Use) -> Result<&mut Line> {
        let patience = self.patience;
        let c = self.anew(what)?;
        if let Some(own) = w.condition() {
            // The look before would see it, and the question itself wouldn't.
            if own.contains("\r\n") {
                return Err("The end of a line of Windows would get lost on its way to DuckDB. Write the condition in one line".into());
            }
            let one = format!("select 1 from {} where (\n{own}\n) limit 0", full(&t.schema, &t.name));
            c.each(&format!("select 1 from {}", asked(&one)), patience, &mut |_| Ok(()))?;
        }
        Ok(c)
    }
    fn read(t: &Table, w: &Window, place: bool) -> String {
        let mut columns: Vec<String> = t.columns.iter().map(|c| format!("{}::varchar", name(&c.name))).collect();
        if place {
            columns.push("rowid::varchar".into());
        }
        let wanted = Self::wanted(t, w);
        let wanted = if wanted.is_empty() { String::new() } else { format!(" where {}", wanted.join(" and ")) };
        format!("select [{}] as {ROW} from {}{wanted}", columns.join(", "), full(&t.schema, &t.name))
    }
    fn sorted(t: &Table, w: &Window) -> Result<Option<String>> {
        let Some((column, falling)) = &w.sort else { return Ok(None) };
        if !t.columns.iter().any(|c| c.name == *column) {
            return Err(format!("{} has no column {column}", t.name));
        }
        // An empty value stands where SQLite and MySQL have it: before all others.
        let (way, empty) = if *falling != w.back { ("desc", "last") } else { ("asc", "first") };
        Ok(Some(format!("{} {way} nulls {empty}", name(column))))
    }
}

impl Driver for Duck {
    fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        let wanted = Self::wanted(t, w);
        let wanted = if wanted.is_empty() { String::new() } else { format!(" where {}", wanted.join(" and ")) };
        let (sql, patience) = (format!("select [count(*)::varchar] as {ROW} from {}{wanted}", full(&t.schema, &t.name)), self.patience);
        let mut n = 0;
        self.checked(t, w, Use::Question)?.rows(&sql, patience, &mut |r| {
            n = r.first().cloned().flatten().and_then(|n| n.parse().ok()).unwrap_or(0);
            Ok(())
        })?;
        Ok(n)
    }

    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        let free = !t.columns.iter().any(|c| c.name.eq_ignore_ascii_case("rowid"));
        let by_place = t.key.is_empty() && t.kind == "table" && free;
        let key: Vec<(String, String)> = if by_place {
            vec![("rowid".into(), "bigint".into())]
        } else {
            let kind = |k: &String| t.columns.iter().find(|c| c.name == *k).map_or("varchar".into(), |c| c.kind.clone());
            t.key.iter().map(|k| (name(k), kind(k))).collect()
        };
        // What has neither a key nor places of its own, such as a view, is counted from the start.
        let counted = key.is_empty() && w.sort.is_none();
        let (up, down) = if w.back { ("<", "desc") } else { (">", "asc") };
        let mut order: Vec<String> = key.iter().map(|k| format!("{} {down}", k.0)).collect();
        let mut sql = Self::read(t, w, by_place);
        let mut skip = 0;
        if let Some(sorted) = Self::sorted(t, w)? {
            order.insert(0, sorted);
            skip = w.after.first().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        } else if !w.after.is_empty() && !counted {
            if w.after.len() != key.len() {
                return Err(format!("The key of {} has {} parts", t.name, key.len()));
            }
            let places: Vec<String> = w.after.iter().zip(&key).map(|(v, k)| typed(&Some(v.clone()), &k.1)).collect();
            let names: Vec<&str> = key.iter().map(|k| k.0.as_str()).collect();
            let and = if Self::wanted(t, w).is_empty() { "where" } else { "and" };
            sql += &format!(" {and} ({}) {up} ({})", names.join(", "), places.join(", "));
        }
        let (first, most) = if counted { counted_window(w, || self.matching(t, w))? } else { (skip, w.limit as u64 + 1) };
        if !order.is_empty() {
            sql += &format!(" order by {}", order.join(", "));
        }
        sql += &format!(" limit {most} offset {first}");
        let patience = self.patience;
        let mut rows = vec![];
        self.checked(t, w, Use::Question)?.rows(&sql, patience, &mut |r| {
            // It can't come to more, and nobody's memory should depend on that.
            if rows.len() <= w.limit {
                rows.push(r);
            }
            Ok(())
        })?;
        let more = if counted && w.back { first > 0 } else { rows.len() > w.limit };
        rows.truncate(w.limit);
        if counted {
            (first + 1..).zip(&mut rows).for_each(|(n, r)| r.push(Some(n.to_string())));
        } else if w.back {
            rows.reverse();
        }
        let of = |f: fn(&Column) -> &String| t.columns.iter().map(|c| f(c).clone()).collect();
        Ok(Rows { columns: of(|c| &c.name), kinds: of(|c| &c.kind), rows, more, cut: false })
    }

    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()> {
        let mut out = Pieces::new(t, each);
        let mut order: Vec<String> = t.key.iter().map(|k| name(k)).collect();
        if let Some(sorted) = Self::sorted(t, w)? {
            order.insert(0, sorted);
        }
        let order = if order.is_empty() { String::new() } else { format!(" order by {}", order.join(", ")) };
        let sql = Self::read(t, w, false) + &order;
        let what = if w.condition().is_some() { Use::Condition } else { Use::Own };
        self.checked(t, w, what)?.rows(&sql, HOURS, &mut |r| out.push(r))?;
        out.end()
    }

    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        let (question, patience) = (question.trim().trim_end_matches(';').trim_end(), self.patience);
        if question.is_empty() {
            return Err("There is no question".into());
        }
        let from = asked(question);
        let described =
            self.anew(Use::Question)?.all_within(&format!("select column_name n, column_type k from (describe from {from})"), patience);
        let about = match described {
            Ok(about) => about,
            // What tells about the database, such as `pragma table_info('trees')`, isn't taken by the function. It is still kept from writing.
            Err(why) if why.starts_with("Only questions that read") => return self.plainly(question, limit),
            Err(why) => return Err(why),
        };
        let names: Vec<String> = (0..about.len()).map(|i| format!("c{i}")).collect();
        let texts = names.iter().map(|n| format!("{n}::varchar")).collect::<Vec<_>>().join(", ");
        let sql = format!("select [{texts}] as {ROW} from {from} as q({}) limit {}", names.join(", "), limit + 1);
        let mut rows = vec![];
        self.now_for(Use::Question)?.rows(&sql, patience, &mut |r| {
            rows.push(r);
            Ok(())
        })?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        let of = |n: &str| about.iter().map(|c| of(c, n)).collect();
        Ok(Rows { columns: of("n"), kinds: of("k"), rows, more, cut: false })
    }

    fn plan(&mut self, question: &str, run: bool) -> Result<Plan> {
        let how = if run { "analyze, format json" } else { "format json" };
        let (sql, patience) = (format!("explain ({how}) from {}", asked(question.trim().trim_end_matches(';'))), self.patience);
        let mut text = String::new();
        self.anew(Use::Question)?.each(&sql, patience, &mut |line| {
            text += &format!("{}\n", String::from_utf8_lossy(line));
            Ok(())
        })?;
        plan::duck(&text, run)
    }

    fn change(&mut self, t: &Table, edits: &[Edit]) -> Result<()> {
        edit::check(t, edits)?;
        let kind = |c: &str| t.columns.iter().find(|x| x.name == c).map_or("varchar", |x| x.kind.as_str());
        let mut c = self.open_to_change(Use::Write)?;
        for e in edits {
            let mut value = |c: &str, v: &Option<String>, _: bool| typed(v, kind(c));
            let same = |c: &str, v: String| format!("{} is not distinct from {v}", name(c));
            let sql = edit::sql(t, e, &full(&t.schema, &t.name), &|c| name(c), &mut value, &same);
            if c.all_within(&format!("{sql} returning 1 as one"), Duration::from_secs(300))?.len() != 1 {
                return Err(edit::NOT_THE_SAME.into());
            }
        }
        c.run("commit")?;
        c.end()
    }

    fn bring(&mut self, t: &Table, columns: &[String], next: Next) -> Result<u64> {
        edit::check(t, &[])?;
        let kinds: Vec<&str> =
            columns.iter().map(|c| t.columns.iter().find(|x| x.name == *c).map_or("varchar", |x| x.kind.as_str())).collect();
        let names: Vec<&str> = columns.iter().map(String::as_str).collect();
        let mut c = self.open_to_change(Use::Write)?;
        let mut n = 0u64;
        loop {
            let (mut rows, mut bytes) = (vec![], 0);
            while rows.len() < 5_000 && bytes < 2 << 20 {
                let Some(row) = next()? else { break };
                bytes += row.iter().flatten().map(String::len).sum::<usize>();
                rows.push(row);
            }
            if rows.is_empty() {
                break;
            }
            if let Err(why) = c.run(&memory::insert(t, &names, &kinds, &rows)?) {
                // The program has ended, and with it everything is taken back. The rows of this piece say one by one which of them it was.
                let mut again = self.open_to_change(Use::Write)?;
                for (i, row) in rows.iter().enumerate() {
                    again
                        .run(&memory::insert(t, &names, &kinds, std::slice::from_ref(row))?)
                        .map_err(|e| edit::misfit(n + i as u64 + 1, &e))?;
                }
                return Err(format!("{why}. So nothing was written"));
            }
            n += rows.len() as u64;
        }
        c.run("commit")?;
        c.end()?;
        Ok(n)
    }

    fn run_one(&mut self, statement: &str, how: Run) -> Result<Option<u64>> {
        let one = edit::only_one(statement)?;
        let trial = how == Run::Try;
        let mut c = match self.open_to_change(if trial { Use::Trial } else { Use::Statement }) {
            // Its last changes stand in a file beside it, and DuckDB wants to take them in first.
            Err(why) if why == NOT_ALLOWED => return Ok(None),
            c => c?,
        };
        let which = "select txid_current() t";
        let begun = c.all(which)?;
        c.say(".changes on\nselect 1")?;
        c.say(one)?;
        c.say(which)?;
        if trial {
            c.say("rollback")?;
            // If something in it isn't closed after all, nothing more comes that it could wait for.
            c.input = None;
        }
        let patience = if trial { TRIAL } else { HOURS };
        c.hear(patience, &mut |_| Ok(()))?;
        let (mut n, mut returned) = (0, 0);
        let done = c.hear(patience, &mut |line| {
            returned += u64::from(is_row(line));
            // `changes: 5   total_changes: 6`
            let line = String::from_utf8_lossy(line);
            if let Some(all) = line.split_once("total_changes:").filter(|_| line.starts_with("changes:")) {
                n = all.1.trim().parse().unwrap_or(n);
            }
            Ok(())
        });
        match done {
            // So many rows would have to go into the file before anything is final, or it takes so long. That can't be tried without doing it.
            Err(why) if why == NOT_ALLOWED || trial && why == TOO_LONG => return Ok(None),
            done => done?,
        }
        // With `returning`, DuckDB's program counts nothing itself. Then each row that comes back is one that was changed.
        if n == 0 && edit::is_about_rows(one) && one.to_lowercase().contains("returning") {
            n = returned;
        }
        // If it wasn't one statement after all, it could have made something final. In a trial the system doesn't let it, and otherwise somebody
        // wants it. It still isn't passed over in silence.
        let mut now = vec![];
        c.hear(patience, &mut |l| {
            now.extend(is_row(l).then(|| serde_json::from_slice::<Value>(l).unwrap_or_default()));
            Ok(())
        })?;
        if now != begun {
            return Err("This statement has ended its own transaction, so something may have been written. Look at what changed".into());
        }
        match how {
            Run::Try => c.hear(patience, &mut |_| Ok(()))?,
            Run::Write(Some(seen)) if seen != n => return Err(edit::other_number(seen, n)),
            Run::Write(_) => {
                c.run("commit")?;
                c.end()?;
            }
        }
        Ok((n > 0 || edit::is_about_rows(statement)).then_some(n))
    }

    fn server(&mut self) -> Result<String> {
        let all = self.now()?.all("select library_version v from pragma_version()")?;
        Ok(format!("DuckDB {}", all.first().map(|v| of(v, "v")).unwrap_or_default().trim_start_matches('v')))
    }
    fn rights(&mut self, tables: &[Table]) -> Result<Option<Rights>> {
        let n = tables.iter().filter(|t| t.holds_rows()).count();
        let may = fs::OpenOptions::new().write(true).open(&self.file).is_ok();
        Ok(Some(Rights { login: None, all: false, tables: n, reads: n, changes: if may { n } else { 0 } }))
    }
    /// The file says it, so that nobody who writes to it is kept waiting by a page that asks often.
    fn pulse(&mut self) -> Result<String> {
        Ok(self.stamp())
    }
    fn is_closed(&self) -> bool {
        true
    }
    fn let_go(&mut self) {
        self.look = None;
    }
}

impl Duck {
    /// A question that isn't a `select`, in a program of its own that can only read. Whatever its answer looks like is shown.
    fn plainly(&mut self, question: &str, limit: usize) -> Result<Rows> {
        let one = edit::only_one(question)?;
        let patience = self.patience;
        let mut rows: Vec<Vec<(String, Value)>> = vec![];
        let mut texts = vec![];
        self.anew(Use::Question)?.each(one, patience, &mut |line| {
            if rows.len() + texts.len() > limit {
                return Ok(());
            }
            match serde_json::from_slice::<Pairs>(line) {
                Ok(p) => rows.push(p.0),
                Err(_) => texts.push(vec![Some(String::from_utf8_lossy(line).into_owned())]),
            }
            Ok(())
        })?;
        self.look = None;
        let shown = |v: Value| match v {
            Value::Null => None,
            Value::String(s) => Some(s),
            v => Some(v.to_string()),
        };
        let (columns, rows) = match rows.first() {
            Some(first) => (
                first.iter().map(|p| p.0.clone()).collect::<Vec<_>>(),
                rows.into_iter().map(|r| r.into_iter().map(|p| shown(p.1)).collect()).collect(),
            ),
            None => (vec!["answer".to_string()], texts),
        };
        let mut rows: Vec<Vec<Option<String>>> = rows;
        let more = rows.len() > limit;
        rows.truncate(limit);
        Ok(Rows { kinds: vec![String::new(); columns.len()], columns, rows, more, cut: false })
    }
}

/// An object of JSON in the order in which it was written.
struct Pairs(Vec<(String, Value)>);
impl<'de> Deserialize<'de> for Pairs {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Pairs, D::Error> {
        struct Read;
        impl<'de> serde::de::Visitor<'de> for Read {
            type Value = Pairs;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> std::result::Result<Pairs, A::Error> {
                let mut all = vec![];
                while let Some(p) = m.next_entry()? {
                    all.push(p);
                }
                Ok(Pairs(all))
            }
        }
        d.deserialize_map(Read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_says_which_columns_it_works_out() {
        let sql = "CREATE TABLE \"my farm\".t(id INTEGER PRIMARY KEY, \"o, d\"\"d\" INTEGER GENERATED ALWAYS AS((a * f(2, 3))), a INTEGER DEFAULT(('GENERATED ALWAYS AS(')), b INTEGER GENERATED ALWAYS AS((1)));";
        assert_eq!(worked_out(sql), ["o, d\"d", "b"]);
    }

    #[test]
    fn texts_arrive_as_they_are() {
        assert_eq!(text(r"it's a \ b"), r"'it''s a \ b'");
        assert_eq!(text("a\\\r\n'"), "e'a\\\\\\r\n'''");
        assert_eq!(typed(&Some("a\0b".into()), "varchar"), "cast(concat('a', chr(0), 'b') as varchar)");
        assert_eq!(worked_out("CREATE TABLE \"trees (old)\"(id INTEGER, b INTEGER GENERATED ALWAYS AS((1)));"), ["b"]);
    }

    #[test]
    fn errors_are_told_in_plain_words() {
        let lock = "IO Error: Could not set lock on file \"/a/orchard.duckdb\": Conflicting lock is held in /usr/bin/python3.12 (PID 77) by user ann. See also https://duckdb.org/docs\n";
        assert_eq!(
            said(lock, "orchard.duckdb"),
            "python3.12 (PID 77) has orchard.duckdb open, and DuckDB lets nobody else in meanwhile. Close it there, and try again"
        );
        // As Windows says it, with every program that has it, or with none.
        let taken = "IO Error: Cannot open file \"C:\\a\\orchard.duckdb\": The process cannot access the file because it is being used by another process.\r\r\n\r\nFile is already open in \r\nC:\\Program Files (x86)\\Orchard\\press.exe (PID 77)\r\nDuckDB shell (PID 78)";
        assert!(said(taken, "orchard.duckdb").starts_with("press.exe (PID 77) has orchard.duckdb open, and DuckDB lets nobody else in"));
        let short = taken.split("\r\r").next().unwrap();
        assert!(said(short, "orchard.duckdb").starts_with("Another program has orchard.duckdb open, and DuckDB lets nobody else in"));
        let odd = "\u{1b}[31mBinder Error: Referenced column \"zz\" not found in FROM clause!\nCandidate bindings: \"id\"\n\nLINE 1: select 1 from query('…')\n   ^";
        assert_eq!(
            said(odd, "a"),
            "DuckDB says: Binder Error: Referenced column \"zz\" not found in FROM clause! Candidate bindings: \"id\""
        );
    }
}
