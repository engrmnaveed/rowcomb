//! What the page can ask for. It is the same as what the commands offer, less what only a person in a terminal may do.
use crate::{Counted, Server, http};
use rowcomb_app::{
    App, Database, Window,
    bring::Into,
    data::Who,
    labels::Nobody,
    list::describe,
    record::now,
    save::{What as Saved, Wish},
};
use rowcomb_memory::{Kind, What};
use serde_json::{Value, json};
use std::{io::Write as _, net::TcpStream, sync::Arc, time::Duration};

type Answer = Result<Value, String>;

fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str, String> {
    v[name].as_str().filter(|t| !t.is_empty()).ok_or(format!("The page forgot to say which {name}"))
}
fn texts(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect()
}

fn window(v: &Value) -> Window {
    let some = |name: &str| v[name].as_str().map(String::from);
    Window {
        after: texts(&v["after"]),
        back: v["back"] == true,
        limit: v["limit"].as_u64().unwrap_or(200) as usize,
        sort: some("sort").map(|s| (s, v["down"] == true)),
        find: some("find"),
        filter: some("filter"),
    }
}

pub fn answer(app: &App, what: &str, v: &Value, who: Who) -> Answer {
    let since = v["since"].as_str().filter(|s| !s.is_empty());
    match what {
        "start" => {
            let all: Vec<Value> = app
                .databases(false)?
                .iter()
                .map(|d| {
                    let mut one = describe(d);
                    one["addon"] = json!(app.missing_addon(d));
                    one["remembers"] = json!(app.remembers(d).is_ok());
                    one["checkpoints"] = json!(app.store(d).all().iter().map(rowcomb_app::memory::about).collect::<Vec<_>>());
                    one["space"] = json!(app.store(d).space());
                    one
                })
                .collect();
            let top = rowcomb_app::top_of(&app.folder);
            let name = top.file_name().map_or("Rowcomb".into(), |n| n.to_string_lossy().into_owned());
            Ok(
                json!({"project": name, "folder": top, "databases": all, "person": who == Who::Person, "now": now(), "version": env!("CARGO_PKG_VERSION")}),
            )
        }
        "record" => Ok(json!({"record": app.record(300)?})),
        "addons" => Ok(app.addons()),
        "addon" => app.addon_on_page(text(v, "name")?, text(v, "do")?, who),
        "look" => Ok(app.look()),
        "keep" => app.keep_look(&v["look"]).map(|()| json!({})),
        "structure" => app.structure(text(v, "database")?, v["table"].as_str()).map(|a| a.json),
        "about" => app.about(text(v, "database")?).map(|a| a.json),
        "rows" => app.rows(text(v, "database")?, text(v, "table")?, &window(v), who).map(|a| a.json),
        "count" => Ok(json!({"rows": app.count(text(v, "database")?, text(v, "table")?, &window(v), who)?})),
        "ask" => {
            let start = std::time::Instant::now();
            let mut a = app.ask(text(v, "database")?, text(v, "question")?, 1000, who)?.json;
            a["milliseconds"] = json!(start.elapsed().as_millis() as u64);
            Ok(a)
        }
        "plan" => app.plan(text(v, "database")?, text(v, "question")?, v["run"] == true, who).map(|a| a.json),
        "changes" => app.changes_for_page(text(v, "database")?, v["table"].as_str(), since, v["most"].as_u64().unwrap_or(500) as usize),
        "review" => app.review(text(v, "database")?, &texts(&v["ids"]), v["on"] == true),
        "checkpoint" => {
            let d = app.fresh(text(v, "database")?)?;
            let c = app.take(&d, Kind::Start, "By hand", v["large"] == true, &mut |_, _, _| {})?;
            Ok(json!({"checkpoint": rowcomb_app::memory::about(&c)}))
        }
        "name" => app.keep(text(v, "database")?, text(v, "checkpoint")?, text(v, "name")?, &mut Nobody).map(|a| a.json),
        "rollback" => {
            let d = app.fresh(text(v, "database")?)?;
            let id = text(v, "since")?;
            let c = app.store(&d).all().into_iter().find(|c| c.id == id).ok_or("This checkpoint is gone")?;
            app.roll_back(&d, &c, &part(v), Some(text(v, "seen")?))
        }
        "compare" => app.compare_for_page(text(v, "database")?, text(v, "other")?, v["table"].as_str(), 500),
        // Only for local and development databases, like rolling back.
        "make-like" => app.make_like(text(v, "database")?, text(v, "other")?, &part(v), text(v, "since")?, text(v, "seen")?),
        // These refuse everything but local and development databases.
        "edit" => app.edit(text(v, "database")?, text(v, "table")?, &rowcomb_app::change::edits(&v["edits"])?),
        "try" => app.try_change(text(v, "database")?, text(v, "statement")?),
        "change" => app.change(text(v, "database")?, text(v, "statement")?, v["rows"].as_u64()),
        "take-back" => {
            let keys = v["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|k| k.as_array().into_iter().flatten().map(|p| p.as_str().map(String::from)).collect());
            app.take_back(text(v, "database")?, text(v, "table")?, text(v, "since")?, keys.collect(), &v["written"])
        }
        "connect" => {
            let some = |n: &str| v[n].as_str().unwrap_or("");
            let ssh = Some(some("ssh")).filter(|s| !s.is_empty());
            app.connect_on_page(some("name"), some("address"), ssh, some("password"), v["anyway"] == true, who)
        }
        // A file from the browser. Whatever it holds, it is only written into a local or development database.
        "part" => {
            let part = base64::Engine::decode(&base64::prelude::BASE64_STANDARD, v["data"].as_str().unwrap_or(""))
                .map_err(|_| "This part can't be read")?;
            app.take_part(v["file"].as_str(), &part).map(|id| json!({"file": id}))
        }
        "look-at-file" | "bring" => {
            let (file, table) = (text(v, "file")?, text(v, "table")?);
            let path = app.sent(file)?;
            let into = if v["new"] == true { Into::New(table, v["statement"].as_str()) } else { Into::Table(table) };
            let leave = texts(&v["leave"]);
            if what == "look-at-file" {
                return app.look_at_file(text(v, "database")?, &path, &into, &leave);
            }
            let done = app.bring(text(v, "database")?, &path, &into, &leave)?;
            app.drop_sent(file);
            Ok(done)
        }
        "drop-file" => {
            app.drop_sent(text(v, "file")?);
            Ok(json!({}))
        }
        // Nobody is there to confirm, so this can only make a label stricter.
        "label" => app.label(text(v, "database")?, text(v, "label")?, &mut Nobody).map(|a| a.json),
        _ => Err("Rowcomb doesn't know this".into()),
    }
}

/// What of the changes is meant: all of them, those of a table, or single rows.
fn part(v: &Value) -> What {
    match (v["table"].as_str(), v["keys"].as_array()) {
        (None, _) => What::Everything,
        (Some(t), None) => What::Table(t.into()),
        (Some(t), Some(keys)) => What::Rows(
            t.into(),
            keys.iter().map(|k| k.as_array().into_iter().flatten().map(|p| p.as_str().map(String::from)).collect()).collect(),
        ),
    }
}

/// Sends an answer in pieces, whose length nobody knows at the beginning. Nothing goes out before the first piece is full, so that a wish that
/// can't be fulfilled gets a plain answer.
struct Pieces {
    stream: TcpStream,
    kind: &'static str,
    held: Vec<u8>,
    begun: bool,
}
impl Pieces {
    fn send(&mut self) -> std::io::Result<()> {
        if !self.begun {
            let more = [("Connection", "close".to_string()), ("Transfer-Encoding", "chunked".to_string())];
            self.stream.write_all((http::head(200, self.kind, &more) + "\r\n").as_bytes())?;
            self.begun = true;
        }
        if !self.held.is_empty() {
            self.stream.write_all(format!("{:x}\r\n", self.held.len()).as_bytes())?;
            self.held.extend_from_slice(b"\r\n");
            self.stream.write_all(&self.held)?;
            self.held.clear();
        }
        Ok(())
    }
}
impl std::io::Write for Pieces {
    fn write(&mut self, from: &[u8]) -> std::io::Result<usize> {
        self.held.extend_from_slice(from);
        if self.held.len() >= 128 << 10 {
            self.send()?;
        }
        Ok(from.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.send()
    }
}
/// Every row that a table shows, as a file. If it breaks off, the browser hears that it isn't whole.
pub fn save(app: &App, stream: TcpStream, v: &Value, who: Who) {
    let some = |n: &str| v[n].as_str().filter(|t| !t.is_empty()).map(String::from);
    let json = v["form"] == "json";
    let mut to = Pieces { stream, kind: if json { "application/json" } else { "text/csv; charset=utf-8" }, held: vec![], begun: false };
    let wish = Wish {
        filter: some("filter"),
        find: some("find"),
        sort: some("sort").map(|s| (s, v["down"] == true)),
        first: texts(&v["columns"]),
        hidden: texts(&v["hidden"]),
    };
    let done = text(v, "database").and_then(|d| app.save(d, &Saved::Table(text(v, "table")?, wish), json, &mut to, who, &mut |_| {}));
    match done {
        Ok(_) => drop(to.stream.write_all(b"0\r\n\r\n")),
        Err(why) if !to.begun => drop(http::write(&mut to.stream, &http::Response::json(400, &json!({"why": why})), false)),
        Err(_) => {}
    }
}

/// Tells the page when something happens: a new entry in the record, or a change in the database that it shows.
pub fn news(server: &Arc<Server>, mut stream: TcpStream, database: Option<&str>) {
    let _open = Counted::new(&server.pages);
    let app = &server.app;
    let mut tell = |text: &str| stream.write_all(text.as_bytes()).and_then(|_| stream.flush()).is_ok();
    let size = || std::fs::metadata(app.places.state.join("record.jsonl")).map(|m| (m.len(), m.modified().ok())).ok();
    // Production is never watched.
    let find = || database.and_then(|n| app.database(n).ok());
    let watched = |d: Option<Database>| d.filter(|d| !d.is_production());
    // It can also count as production only because nobody could say what it is, for example while Docker was too busy to answer.
    let doubt = |d: &Option<Database>| d.as_ref().is_none_or(|d| d.label.is_none());
    let ask = |db: &mut Option<rowcomb_app::Open>| {
        let pulse = db.as_mut().and_then(|d| d.pulse().ok());
        db.iter_mut().for_each(|d| d.let_go());
        pulse
    };
    let mut record = size();
    let first = find();
    let mut doubtful = doubt(&first);
    let mut which = watched(first);
    let mut db = which.as_ref().and_then(|d| app.open(d).ok());
    let (mut pulse, mut round) = (ask(&mut db), 0u32);
    // Whether it has ever answered, when to try again, and how long to wait after that.
    let (mut answered, mut again, mut pause) = (pulse.is_some(), SOON, 2 * SOON);
    // The newest state of a file in which somebody is still writing, and for how many rounds it has gone on.
    let (mut restless, mut rounds) = (None, 0u32);
    let said = |event: &str, pulse: &Option<String>| format!("event: {event}\ndata: {}\n\n", json!({"pulse": pulse}));
    let mut going = tell(&(http::head(200, "text/event-stream", &[("Connection", "close".into())]) + "\r\nretry: 1000\n\n"));
    // From where on this stream hears. The page looks again at what is older than that, so nothing is lost in between.
    going = going && tell(&said("here", &pulse));
    while going {
        std::thread::sleep(Duration::from_millis(500));
        round += 1;
        let grown = size() != record;
        if grown {
            record = size();
            going = tell("event: record\ndata: {}\n\n");
        }
        // The record can say that there is a label, which decides whether this database is watched at all.
        if grown || (which.is_none() && doubtful && round.is_multiple_of(3 * SOON)) {
            let now = find();
            doubtful = doubt(&now);
            let now = watched(now);
            // Nobody listens any more. The page has to know, unless it is production by its label, which it hears of anyway.
            if now.is_none() && doubtful && pulse.take().is_some() {
                going = going && tell(&said("changed", &None));
            }
            if now.as_ref().map(|d| &d.identity) != which.as_ref().map(|d| &d.identity) {
                (which, db, answered, again, pause) = (now, None, false, round, SOON);
            }
        }
        // A server that was stopped can come back. One elsewhere is only asked again if it has answered before, here or to the page itself:
        // with a wrong password, asking again and again could lock somebody out.
        let mut fresh = false;
        if db.is_none()
            && round >= again
            && let Some(d) = which.as_ref().filter(|d| answered || pause == SOON || !d.is_elsewhere() || app.is_open(d))
        {
            db = app.open(d).ok();
            fresh = db.is_some();
            (again, pause) = (round + pause, (2 * pause).min(120));
        }
        if db.is_some() && (fresh || rounds > 0 || round.is_multiple_of(3)) {
            let next = ask(&mut db);
            if next.is_some() {
                (answered, pause) = (true, SOON);
            } else {
                db = None;
                again = again.max(round + 2);
            }
            // Also when nobody answers any more, because the page would go on showing what it has as if it were current.
            // DuckDB turns away whoever wants to write while somebody reads. So the page looks again only when nobody has written for a moment,
            // and not in the middle of a program that writes several times.
            let one_at_a_time = which.as_ref().is_some_and(|d| d.address.kind.word() == "duckdb");
            if next == pulse {
                rounds = 0;
            } else if one_at_a_time && next.is_some() && next != restless && rounds < SOON {
                (restless, rounds) = (next, rounds + 1);
            } else {
                (pulse, rounds) = (next, 0);
                going = going && tell(&said("changed", &pulse));
            }
        }
        // Whether the page is still there only shows when something is sent.
        if round.is_multiple_of(10) {
            going = going && tell(": still here\n\n");
        }
    }
}
/// Five seconds, in rounds of [`news`].
const SOON: u32 = 10;
