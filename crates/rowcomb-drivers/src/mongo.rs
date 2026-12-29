//! MongoDB.
//!
//! A collection is a table with two columns for the memory: `_id`, and `document` with everything else as exact text. So the memory works
//! without knowing about documents, and a new field is no change of structure. People see the fields instead, each in a column of its own.
//!
//! What only reads is built here, never passed on: `find`, `count` and `distinct` can't write by their nature. A pipeline can, but only with
//! its last stage, and Rowcomb always puts one of its own behind it. Then the server refuses the others.
mod bson;
mod login;
mod memory;
mod text;

use crate::{
    Do, Driver, Edit, HOURS, Keep as _, Next, Piece, Plan, Refused, Result, Rights, Rows, Run, Table, Way, Window, edit, plan, wire::Need,
    wire::Wire,
};
use bson::{Bson, Doc, at};
use rowcomb_reach::address::{Address, place};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io::{BufReader, Read as _, Write as _},
    time::{Duration, Instant},
};
pub use text::Call;
use text::{cell, uncell};

/// More of a value isn't shown in a table.
const LONG: usize = 20_000;
/// How long an answer may take while something is written. The server goes on with it, whether we wait or not.
const LONG_WORK: Duration = Duration::from_secs(600);
const STRANGE: &str = "The server answers in a way that Rowcomb doesn't know";
/// A little less than the server takes at once.
const MOST: usize = 12 << 20;

pub struct Mongo {
    wire: BufReader<Wire>,
    broken: bool,
    count: i32,
    db: String,
    /// It belongs to a group of servers, also if it is alone in it. Only then several writes can be one step.
    set: bool,
    /// The number by which servers tell what they can do. 13 is version 5.0, and 17 is 7.0.
    level: i64,
    /// The one moment that everything is read from, if the server can do that.
    moment: Option<Moment>,
    /// A step that has begun: its session, its number, and whether the server knows of it yet.
    step: Option<([u8; 16], i64, bool)>,
    steps: i64,
    half: bool,
    /// Collections of a fixed size. Before version 8, a server can't read them as they were at one moment, and never inside of a step.
    capped: HashSet<String>,
    /// Collections with rules for their documents, and those that compare text in a way of their own.
    ruled: HashSet<String>,
    collated: HashSet<String>,
    /// Which documents remove themselves: the field with a time, and how many milliseconds later. For each collection, and for the one that
    /// was read last.
    ends: HashMap<String, Vec<(String, i64)>>,
    reading: Vec<(String, i64)>,
    /// What time it is on the server.
    clock: i64,
    /// Everything that was written up to here has to be seen, also what only one server of the group knows yet.
    after: Option<Bson>,
    /// How many documents the comparison has found in collections that it didn't read.
    counted: HashMap<String, u64>,
    /// While something is rolled back that isn't one step: a short name of each document, as it was compared.
    seen: Option<HashMap<String, HashMap<u64, u64>>>,
    /// How long a question may take.
    pub patience: Duration,
    /// This server isn't written to, so every question has to say that this is fine. It can be behind the others.
    second: bool,
    /// It was chosen among several servers, because it was the one that is written to. If that changes, another one has to be chosen.
    chosen: bool,
    /// There was none to write to, so this one can only be read. Then these are the others that could be the right one soon, and since when
    /// it has been like that.
    others: Vec<String>,
    since: Instant,
    /// Why none of the others could be used, in words for people.
    pub lack: String,
}
/// A server that has answered, before anybody has logged in.
pub struct Met {
    mongo: Mongo,
    /// What it said about itself.
    about: Doc,
}
/// One of several servers, and how to get to it. `T` is what has to stay for as long as the connection does, such as a tunnel.
pub struct Candidate<T> {
    pub address: Address,
    pub open: Box<dyn FnOnce() -> Result<(Way, T)> + Send>,
}
/// The one that was taken, and why others couldn't be.
pub struct Choice<T> {
    pub mongo: Mongo,
    pub kept: T,
    pub failures: Vec<Failure<T>>,
}
/// Why one of them can't be used.
pub struct Failure<T> {
    pub address: Address,
    pub kept: Option<T>,
    pub refused: Option<Refused>,
    pub why: String,
}
enum Moment {
    /// The first answer will name it.
    Open,
    At(Bson),
}

/// Builds a document: `fields!("find" => name, "limit" => 5)`.
macro_rules! fields {
    () => { $crate::mongo::bson::Doc::new() };
    ($($k:expr => $v:expr),+ $(,)?) => { vec![$(($k.to_string(), $crate::mongo::bson::Bson::from($v))),+] };
}
use fields;
fn list<T: Into<Bson>, const N: usize>(all: [T; N]) -> Bson {
    Bson::List(all.into_iter().map(Into::into).collect())
}
impl From<&str> for Bson {
    fn from(t: &str) -> Bson {
        Bson::text(t)
    }
}
impl From<i32> for Bson {
    fn from(n: i32) -> Bson {
        Bson::Int(n)
    }
}
impl From<bool> for Bson {
    fn from(b: bool) -> Bson {
        Bson::Bool(b)
    }
}
impl From<Doc> for Bson {
    fn from(d: Doc) -> Bson {
        Bson::Doc(d)
    }
}
impl From<Vec<Bson>> for Bson {
    fn from(l: Vec<Bson>) -> Bson {
        Bson::List(l)
    }
}
impl From<Duration> for Bson {
    fn from(d: Duration) -> Bson {
        Bson::Long(d.as_millis().max(1) as i64)
    }
}

/// An error of the server, with its number, so that we can tell them apart. People don't see the number.
fn code(e: &str) -> Option<i64> {
    e.rsplit_once(" (code ")?.1.strip_suffix(')')?.parse().ok()
}
/// What a server says that isn't written to any more: it never was, it has stepped down, or it is about to stop.
const STEPPED_DOWN: [i64; 7] = [91, 189, 10107, 11600, 11602, 13435, 13436];
fn told(e: String) -> String {
    if code(&e).is_some_and(|c| STEPPED_DOWN.contains(&c)) {
        return format!(
            "This server of the group isn't written to now ({}). Try it again. If the address names a single server, let it name all of them, and Rowcomb takes the right one",
            e.rsplit_once(" (code ").map_or("", |e| e.0)
        );
    }
    match e.rsplit_once(" (code ") {
        Some((why, n)) if n.trim_end_matches(')').parse::<i64>().is_ok() => why.to_string(),
        _ => e,
    }
}

impl Mongo {
    pub fn connect(address: &Address, way: &Way) -> Result<Mongo> {
        Mongo::meet(address, way)?.fits(address, false)?.sign_in(address, way)
    }

    /// Asks all of these servers at once, and takes the one that is written to. If there is none, one that can be read. Only those that the
    /// address names are asked: a server also tells where the others are, but that must not decide where somebody's password goes.
    pub fn choose<T: Send + 'static>(all: Vec<Candidate<T>>) -> std::result::Result<Choice<T>, Vec<Failure<T>>> {
        let (tell, hear) = std::sync::mpsc::channel();
        let addresses: Vec<Address> = all.iter().map(|c| c.address.clone()).collect();
        let names: Vec<String> = addresses.iter().flat_map(Address::servers).map(|(h, p)| place(&h, p)).collect();
        let several = names.len() > 1;
        let named = all.iter().all(|c| c.address.setting("replicaSet").is_some());
        for c in all {
            let tell = tell.clone();
            std::thread::spawn(move || {
                let address = c.address;
                let failed = |kept, refused, why| Failure { address: address.clone(), kept, refused, why };
                let done = match (c.open)() {
                    Err(why) => Err(failed(None, None, why)),
                    Ok((way, kept)) => match Mongo::meet(&address, &way).and_then(|m| m.fits(&address, several)) {
                        Ok(m) => Ok((m, address, way, kept)),
                        Err(why) => Err(failed(Some(kept), way.refused.lock().ok().and_then(|r| r.clone()), why)),
                    },
                };
                // Nobody listens any more once another one was chosen. Then this one is closed again.
                let _ = tell.send(done);
            });
        }
        drop(tell);
        let (mut good, mut failures, mut until) = (vec![], vec![], Instant::now() + Duration::from_secs(60));
        loop {
            match hear.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Ok(m)) => {
                    // One that answers says how quickly the others should. Somebody may be choosing a new one right now, too.
                    if good.is_empty() {
                        until = Instant::now() + Duration::from_secs(3);
                    }
                    let is_it = m.0.writes();
                    good.push(m);
                    // Without the group's name, only all of them together can show that they belong to the same one.
                    if is_it && (named || !several) {
                        break;
                    }
                }
                Ok(Err(f)) => failures.push(f),
                Err(_) => break,
            }
        }
        // Whoever hasn't said a word by now is a failure as well, or nobody would hear which one is silent.
        let heard = |a: &Address| good.iter().any(|m| m.1 == *a) || failures.iter().any(|f: &Failure<T>| f.address == *a);
        let silent: Vec<Address> = addresses.into_iter().filter(|a| !heard(a)).collect();
        failures.extend(silent.into_iter().map(|address| Failure { address, kept: None, refused: None, why: "It doesn't answer".into() }));
        let groups: BTreeSet<String> = good.iter().filter_map(|m| m.0.group()).collect();
        if groups.len() > 1 {
            let all = groups.into_iter().collect::<Vec<_>>().join(" and ");
            let why = format!("These servers belong to different groups, {all}. Say in the address which one you mean, with ?replicaSet=…");
            return Err(good.into_iter().map(|m| Failure { address: m.1, kept: Some(m.3), refused: None, why: why.clone() }).collect());
        }
        let at = good.iter().position(|m| m.0.writes()).unwrap_or(0);
        if good.is_empty() {
            return Err(failures);
        }
        let (met, address, way, kept) = good.swap_remove(at);
        let chosen = several && met.writes();
        match met.sign_in(&address, &way) {
            Ok(mut mongo) => {
                mongo.chosen = chosen;
                if mongo.second && several {
                    let failed: Vec<String> = failures.iter().flat_map(|f| f.address.servers()).map(|(h, p)| place(&h, p)).collect();
                    mongo.others = names.into_iter().filter(|n| !failed.contains(n)).collect();
                }
                Ok(Choice { mongo, kept, failures })
            }
            Err(why) => Err(vec![Failure { address, kept: Some(kept), refused: None, why }]),
        }
    }

    fn meet(address: &Address, way: &Way) -> Result<Met> {
        let whole = address.whole.reveal();
        let host = whole.split_once("://").map_or("", |w| w.1).split(['/', '?']).next().unwrap_or("");
        let host = host.rsplit('@').next().unwrap_or("");
        if address.is_looked_up() || host.contains(',') {
            return Err("It means several servers, and one of them has to be chosen first".into());
        }
        let asked = |n: &str| ["tls", "ssl"].contains(&n);
        let query = whole.split_once('?').map_or("", |q| q.1);
        let pairs: Vec<(String, String)> =
            query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_ascii_lowercase(), v.to_string())).collect();
        let wants = pairs.iter().find(|(k, _)| asked(k)).map(|(_, v)| v == "true");
        if let Some((_, how)) = pairs.iter().find(|(k, v)| k == "authmechanism" && !v.starts_with("SCRAM")) {
            return Err(format!("Rowcomb can't log in with {how} yet, only with a name and a password"));
        }
        let (mut wire, need) = Wire::open(address, way, &["/tmp/mongodb-27017.sock"])?;
        wire.patience(Some(Duration::from_secs(15)));
        // The server speaks either way on this port, and never both. So there is no asking whether it offers encryption.
        if wants == Some(true) || need == Need::Yes {
            // On this computer, any certificate is better than none.
            let own = if need == Need::No { Way { safe: true, ..way.clone() } } else { way.clone() };
            let roots = address.setting("tlsCAFile").or_else(|| address.setting("ssl_ca_certs"));
            if let Err(why) = wire.secure(address, &own, roots.as_deref()) {
                let named = way.refused.lock().is_ok_and(|r| matches!(*r, Some(Refused::Certificate { .. })));
                return Err(if wants != Some(true) && !named { Wire::is_open(way) } else { why });
            }
        }
        let mut m = Mongo {
            wire: BufReader::with_capacity(256 << 10, wire),
            broken: false,
            count: 0,
            db: if address.database.is_empty() { "test".into() } else { address.database.clone() },
            set: false,
            level: 0,
            moment: None,
            step: None,
            steps: 0,
            half: false,
            capped: HashSet::new(),
            ruled: HashSet::new(),
            collated: HashSet::new(),
            ends: HashMap::new(),
            reading: vec![],
            clock: 0,
            after: None,
            counted: HashMap::new(),
            seen: None,
            patience: Duration::from_secs(30),
            second: false,
            chosen: false,
            others: vec![],
            since: Instant::now(),
            lack: String::new(),
        };
        let who = address.user.as_deref().map(|u| format!("{}.{u}", Mongo::home(address)));
        let mut hello = fields!("hello" => 1, "client" => fields!(
            "application" => fields!("name" => "rowcomb"),
            "driver" => fields!("name" => "rowcomb", "version" => env!("CARGO_PKG_VERSION")),
            "os" => fields!("type" => std::env::consts::OS)
        ));
        if let Some(who) = &who {
            hello.push(("saslSupportedMechs".into(), Bson::text(who)));
        }
        let about = m.send("admin", hello).map_err(told).map_err(|e| {
            if wants != Some(true) && e.contains("connection to the server broke") {
                format!("{e}. It may want encryption: add ?tls=true to the address")
            } else {
                e
            }
        })?;
        m.level = at(&about, "maxWireVersion").and_then(Bson::number).unwrap_or(0);
        if m.level < 8 {
            return Err("Rowcomb needs MongoDB 4.2 or a newer one".into());
        }
        m.set = at(&about, "setName").is_some() || at(&about, "msg").and_then(Bson::str) == Some("isdbgrid");
        if at(&about, "arbiterOnly") == Some(&Bson::Bool(true)) {
            return Err("This server only votes and holds no data".into());
        }
        m.second = at(&about, "secondary") == Some(&Bson::Bool(true));
        Ok(Met { mongo: m, about })
    }

    /// Users belong to the database that the address itself names, and otherwise to `admin`.
    fn home(address: &Address) -> String {
        let path = address.whole.reveal().split_once("://").and_then(|w| w.1.split('?').next()?.split_once('/')).map_or("", |p| p.1);
        address.setting("authSource").unwrap_or_else(|| if path.is_empty() { "admin".into() } else { address.database.clone() })
    }
}

impl Met {
    /// Whether it is the one that is written to. A server that is alone and one that leads to others are that as well.
    fn writes(&self) -> bool {
        at(&self.about, "isWritablePrimary") == Some(&Bson::Bool(true))
    }

    fn group(&self) -> Option<String> {
        at(&self.about, "setName").and_then(Bson::str).map(String::from)
    }

    /// Whether it can be used at all, and belongs to the group that the address means. A server that runs alone says that it can be written
    /// to as well. Beside others it is somebody else's, such as a developer's own on the usual port.
    fn fits(self, address: &Address, several: bool) -> Result<Met> {
        let leads_to_others = at(&self.about, "msg").and_then(Bson::str) == Some("isdbgrid");
        match (address.setting("replicaSet"), self.group()) {
            (Some(wanted), Some(is)) if wanted != is => {
                return Err(format!("It belongs to the group {is}, and the address names {wanted}"));
            }
            (Some(wanted), None) => return Err(format!("It belongs to no group, and the address names {wanted}")),
            (None, None) if several && !leads_to_others => return Err("It runs alone, and doesn't belong to the others".into()),
            _ => {}
        }
        if !self.writes() && at(&self.about, "secondary") != Some(&Bson::Bool(true)) {
            return Err("It isn't ready to be read".into());
        }
        Ok(self)
    }

    fn sign_in(self, address: &Address, way: &Way) -> Result<Mongo> {
        let Met { mongo: mut m, about } = self;
        let (user, password) = address.login();
        let (password, from) = (password.or_else(|| way.password.clone()), Mongo::home(address));
        if let (Some(u), Some(p)) = (&user, &password) {
            // `admin` is where users usually are. Only an address that names another place gets exactly that.
            let known = at(&about, "saslSupportedMechs");
            if let Err(why) = m.login(&from, u, p.reveal(), known) {
                if address.setting("authSource").is_some() || from == "admin" || m.broken {
                    return Err(why);
                }
                m.login("admin", u, p.reveal(), None)
                    .map_err(|_| format!("{why}. If the user belongs to another database, say so in the address with ?authSource=admin"))?;
            }
        }
        // Whoever isn't logged in hears it here, and not at some later question.
        match m.run(fields!("listCollections" => 1, "nameOnly" => true, "authorizedCollections" => true)) {
            Err(e) if code(&e) == Some(13) && password.is_none() => return Err("It needs a password".into()),
            Err(e) => return Err(told(e)),
            Ok(_) => {}
        }
        m.wire.get_ref().patience(Some(LONG_WORK));
        Ok(m)
    }
}

impl Mongo {
    fn send_many(&mut self, all: Vec<(&str, Doc)>) -> Result<Vec<Doc>> {
        let doc = |b: Vec<u8>| if let Ok(Bson::Doc(d)) = bson::read(&b) { Ok(d) } else { Err(STRANGE.into()) };
        let all: Vec<Doc> = self.send_bytes(all)?.into_iter().map(doc).collect::<Result<_>>()?;
        all.iter().for_each(|d| self.is_it_still(d));
        Ok(all)
    }
    /// A group can choose another server to write to at any moment, and the old one says so in its answers. Then this connection is of no use
    /// any more, and the next one goes to the new server.
    fn is_it_still(&mut self, answer: &Doc) {
        let of = |d: &Doc| at(d, "code").and_then(Bson::number);
        let later = if let Some(Bson::Doc(w)) = at(answer, "writeConcernError") { of(w) } else { None };
        if self.chosen && [of(answer), later].into_iter().flatten().any(|c| STEPPED_DOWN.contains(&c)) {
            self.broken = true;
        }
    }
    /// Whether another server has to be chosen now.
    fn has_to_move(&mut self, hello: &Doc) -> Result<()> {
        let writes = at(hello, "isWritablePrimary") == Some(&Bson::Bool(true));
        let there = at(hello, "primary").and_then(Bson::str).is_some_and(|p| self.others.iter().any(|o| o.eq_ignore_ascii_case(p)));
        // Names can differ, because a group knows its servers by others than the address does. So it is also tried once in a while.
        let long = !self.others.is_empty() && self.since.elapsed() > Duration::from_secs(60);
        let why = match () {
            _ if self.chosen && !writes => "The group has chosen another server to write to. Try it again",
            _ if self.second && (writes || there || long) => "The group may have a server to write to again. Try it again",
            _ => return Ok(()),
        };
        self.broken = true;
        Err(why.into())
    }
    /// Asked for before anything that has to be right. What another server holds may be newer than what this one knows.
    fn must_be_written_to(&mut self, hello: &Doc) -> Result<()> {
        self.has_to_move(hello)?;
        if self.second { Err(self.only_to_look()) } else { Ok(()) }
    }
    fn only_to_look(&self) -> String {
        let why = match self.lack.as_str() {
            "" if self.others.is_empty() => " Let the address name all of them, and Rowcomb takes the right one".to_string(),
            "" => " None of the others that answer is, either".to_string(),
            why => format!(" {why}"),
        };
        format!("This server of the group isn't written to, and what it shows can be old. So it can only be looked at.{why}")
    }
    /// Sends several commands at once and reads as many answers. An answer can be an error of its own.
    fn send_bytes(&mut self, all: Vec<(&str, Doc)>) -> Result<Vec<Vec<u8>>> {
        let many = all.len();
        let mut out = vec![];
        for (db, mut command) in all {
            if self.second && !command.iter().any(|f| f.0 == "$readPreference") {
                command.push(("$readPreference".into(), fields!("mode" => "primaryPreferred").into()));
            }
            command.push(("$db".into(), Bson::text(db)));
            self.count = self.count.wrapping_add(1);
            let from = out.len();
            out.extend_from_slice(&[0; 4]);
            for n in [self.count, 0, 2013, 0] {
                out.extend_from_slice(&n.to_le_bytes());
            }
            out.push(0);
            bson::write(&command, &mut out);
            let long = (out.len() - from) as i32;
            out[from..from + 4].copy_from_slice(&long.to_le_bytes());
        }
        // Whatever goes wrong in between, nobody would know any more which answer belongs to what.
        self.broken = true;
        let lost = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                "The server doesn't answer any more, and it may still be at work on this. Look at what is there before you go on"
                    .to_string()
            }
            std::io::ErrorKind::UnexpectedEof => "The connection to the server broke".into(),
            _ => format!("The connection to the server broke: {e}"),
        };
        let to = self.wire.get_mut();
        to.write_all(&out).and_then(|()| to.flush()).map_err(lost)?;
        drop(out);
        let first = self.count.wrapping_sub(many as i32);
        let mut answers = Vec::with_capacity(many);
        for i in 0..many {
            let mut head = [0; 20];
            self.wire.read_exact(&mut head).map_err(lost)?;
            let n = |i: usize| i32::from_le_bytes(head[i..i + 4].try_into().unwrap());
            let long = usize::try_from(n(0)).ok().filter(|l| (26..=64 << 20).contains(l)).ok_or(STRANGE)?;
            if n(12) != 2013 || n(8) != first.wrapping_add(i as i32 + 1) || n(16) & !1 != 0 {
                return Err(STRANGE.into());
            }
            // One more says that a single document follows.
            self.wire.read_exact(&mut [0]).map_err(lost)?;
            let mut body = vec![0; long - 21];
            self.wire.read_exact(&mut body).map_err(lost)?;
            answers.push(body);
        }
        self.broken = false;
        Ok(answers)
    }
    fn send_all(&mut self, all: Vec<(&str, Doc)>) -> Result<Vec<Result<Doc>>> {
        Ok(self.send_many(all)?.into_iter().map(good).collect())
    }
    /// The answer as it is, also if some of several writes were refused.
    fn send_raw(&mut self, db: &str, command: Doc) -> Result<Doc> {
        let d = self.send_many(vec![(db, command)])?.pop().unwrap_or_default();
        if at(&d, "ok").and_then(Bson::number) == Some(1) { Ok(d) } else { good(d) }
    }
    fn send(&mut self, db: &str, command: Doc) -> Result<Doc> {
        self.send_all(vec![(db, command)])?.pop().unwrap_or(Err("There is no answer".into()))
    }
    fn run(&mut self, command: Doc) -> Result<Doc> {
        self.send(&self.db.clone(), command)
    }

    /// Reads documents, and takes them one after the other until `take` says that it is enough.
    fn documents(&mut self, command: Doc, take: &mut dyn FnMut(Bson) -> Result<bool>) -> Result<()> {
        self.raw_documents(command, &mut |b| take(bson::read(b).map_err(|_| STRANGE)?))
    }
    /// The same with the bytes of each document.
    fn raw_documents(&mut self, command: Doc, take: &mut dyn FnMut(&[u8]) -> Result<bool>) -> Result<()> {
        if (self.step.is_some() || self.moment.is_some()) && command[0].1.str().is_some_and(|n| self.capped.contains(n)) {
            let held = (self.step.take(), self.moment.take());
            let done = self.read_on(command, take);
            (self.step, self.moment) = held;
            return done;
        }
        self.read_on(command, take)
    }
    fn read_on(&mut self, mut command: Doc, take: &mut dyn FnMut(&[u8]) -> Result<bool>) -> Result<()> {
        if self.step.is_some() {
            self.within(&mut command);
        } else {
            if let Some(m) = &self.moment {
                let mut level = fields!("level" => "snapshot");
                if let Moment::At(t) = m {
                    level.push(("atClusterTime".into(), t.clone()));
                }
                command.push(("readConcern".into(), level.into()));
            }
            // Whoever names one server wants to look at this one, also if another one is written to.
            command.push(("$readPreference".into(), fields!("mode" => "primaryPreferred").into()));
        }
        let db = self.db.clone();
        let mut empty = 0;
        loop {
            let body = self.send_bytes(vec![(&db, command)])?.pop().unwrap_or_default();
            let all = bson::parts(&body).map_err(|_| STRANGE)?;
            let Some(cursor) = all.iter().find(|p| p.name == b"cursor") else {
                let Ok(Bson::Doc(d)) = bson::read(&body) else { return Err(STRANGE.into()) };
                self.is_it_still(&d);
                return Err(good(d).err().unwrap_or("The server sends no documents".into()));
            };
            let (mut id, mut name, mut some) = (0, String::new(), vec![]);
            for p in bson::parts(cursor.value).map_err(|_| STRANGE)? {
                match p.name {
                    b"firstBatch" | b"nextBatch" => some = bson::parts(p.value).map_err(|_| STRANGE)?,
                    b"id" => id = p.read().ok().and_then(|v| v.number()).unwrap_or(0),
                    b"ns" => name = p.read().ok().and_then(|v| Some(v.str()?.split_once('.')?.1.to_string())).unwrap_or_default(),
                    b"atClusterTime" if matches!(self.moment, Some(Moment::Open)) => {
                        self.moment = Some(Moment::At(p.read().map_err(|_| STRANGE)?));
                    }
                    _ => {}
                }
            }
            empty = if some.is_empty() { empty + 1 } else { 0 };
            if empty > 1000 {
                return Err(STRANGE.into());
            }
            let mut enough = Ok(false);
            for d in some.iter().filter(|p| p.kind == 3) {
                enough = take(d.value);
                if !matches!(enough, Ok(false)) {
                    break;
                }
            }
            if id == 0 {
                return enough.map(|_| ());
            }
            if !matches!(enough, Ok(false)) {
                // If the server has let go of it already, that is as good.
                let _ = self.run(fields!("killCursors" => name.as_str(), "cursors" => vec![Bson::Long(id)]));
                return enough.map(|_| ());
            }
            command = fields!("getMore" => Bson::Long(id), "collection" => name.as_str());
            if self.step.is_some() {
                self.within(&mut command);
            }
        }
    }
    fn all_documents(&mut self, command: Doc) -> Result<Vec<Bson>> {
        let mut all = vec![];
        self.documents(command, &mut |d| {
            all.push(d);
            Ok(false)
        })?;
        Ok(all)
    }

    /// Writes, and says how many documents it was about.
    fn write(&mut self, mut command: Doc) -> Result<u64> {
        if self.step.is_some() {
            self.within(&mut command);
        }
        let said = self.run(command)?;
        Ok(at(&said, "n").and_then(Bson::number).unwrap_or(0) as u64)
    }

    /// Makes a command a part of the step that has begun.
    fn within(&mut self, command: &mut Doc) {
        let Some((session, number, known)) = &mut self.step else { return };
        command.push(("lsid".into(), fields!("id" => Bson::Binary(4, session.to_vec())).into()));
        command.push(("txnNumber".into(), Bson::Long(*number)));
        if !*known {
            command.push(("startTransaction".into(), true.into()));
            let mut level = fields!("level" => "snapshot");
            if let Some(t) = &self.after {
                level.push(("afterClusterTime".into(), t.clone()));
            }
            command.push(("readConcern".into(), level.into()));
        }
        command.push(("autocommit".into(), false.into()));
        *known = true;
    }
    /// The time of the server, and the last thing that was written there. What is read later has to hold it.
    fn look_at_the_clock(&mut self) -> Result<()> {
        let said = self.send("admin", fields!("hello" => 1)).map_err(told)?;
        self.must_be_written_to(&said)?;
        self.clock = if let Some(Bson::Date(ms)) = at(&said, "localTime") { *ms } else { 0 };
        let last = at(&said, "lastWrite").and_then(|w| of(&of(w, "opTime")?, "ts"));
        self.after = last.or_else(|| at(&said, "operationTime").cloned()).filter(|_| self.set);
        Ok(())
    }
    fn begin_step(&mut self) -> Result<()> {
        let mut session = [0; 16];
        aws_lc_rs::rand::fill(&mut session).map_err(|_| "This computer gives no random numbers")?;
        (session[6], session[8]) = (session[6] & 0x0f | 0x40, session[8] & 0x3f | 0x80);
        self.steps += 1;
        self.step = Some((session, self.steps, false));
        Ok(())
    }
    /// Makes everything since `begin_step` final, or takes it back.
    fn end_step(&mut self, good: bool) -> Result<()> {
        let Some((session, _, known)) = self.step else { return Ok(()) };
        let mut c = if good {
            fields!("commitTransaction" => 1, "writeConcern" => fields!("w" => "majority"))
        } else {
            fields!("abortTransaction" => 1)
        };
        self.within(&mut c);
        self.step = None;
        if !known {
            return Ok(());
        }
        let done = self.send("admin", c).map(|_| ());
        let _ = self.send("admin", fields!("endSessions" => list([fields!("id" => Bson::Binary(4, session.to_vec()))])));
        // The server gives a step up by itself as soon as something in it fails. Then there is nothing left to take back.
        if good && self.broken {
            return done.map_err(|e| {
                format!("{e}. So nobody knows whether this was written. Look at the changes in a minute, before you try it again")
            });
        }
        if good { done } else { done.or_else(|e| if code(&e) == Some(251) { Ok(()) } else { Err(e) }) }
    }

    /// One document as it is now.
    fn one(&mut self, name: &str, id: &Bson) -> Result<Option<Bson>> {
        let which = fields!("_id" => fields!("$eq" => id.clone()));
        Ok(self.all_documents(fields!("find" => name, "filter" => which, "limit" => 1))?.pop())
    }
    /// The write that puts a document in the place of another one, or removes it, but only if that one is still what it was.
    fn exchange(&self, name: &str, was: &Bson, now: Option<&Bson>, compare: bool) -> Doc {
        let mut which = fields!("_id" => fields!("$eq" => of(was, "_id").unwrap_or(Bson::Null)));
        if compare && can_be_said(was) {
            which.push(("$expr".into(), is(was, self.level)));
        }
        let mut c = match now {
            Some(now) if can_be_said(now) => {
                fields!("q" => which, "u" => list([fields!("$replaceWith" => fields!("$literal" => now.clone()))]))
            }
            Some(now) => fields!("q" => which, "u" => now.clone()),
            None => fields!("q" => which, "limit" => 1),
        };
        // Otherwise a collection that doesn't tell Pear from PEAR would take one for the other.
        if self.collated.contains(name) {
            c.push(("collation".into(), fields!("locale" => "simple").into()));
        }
        c
    }
    /// Does that for one document, and says whether it still was what it was. `back` puts one back that broke a rule already.
    fn swap(&mut self, name: &str, was: &Bson, now: Option<&Bson>, back: bool) -> Result<bool> {
        let mut size = vec![];
        bson::element("", was, &mut size);
        // Both together have to fit into one command.
        let one = self.exchange(name, was, now, size.len() < 5 << 20);
        let mut c = if now.is_some() {
            fields!("update" => name, "updates" => list([one]))
        } else {
            fields!("delete" => name, "deletes" => list([one]))
        };
        if now.is_some() {
            self.exactly(&mut c, back && self.ruled.contains(name));
        }
        Ok(self.write(c)? == 1)
    }

    /// Commands that change something, for a person who has seen what they are about.
    fn writing(&mut self, c: &Call, how: Run) -> Result<Option<u64>> {
        let name = c.of.clone().unwrap_or_default();
        let (step, given) = c.steps.first().map(|(s, g)| (s.as_str(), g.as_slice())).unwrap_or(("", &[]));
        if c.steps.len() > 1 {
            return Err("One command at a time, without anything behind it".into());
        }
        let given = given.to_vec();
        let one = |i: usize| given.get(i).cloned();
        let doc = |i: usize| match given.get(i) {
            Some(Bson::Doc(d)) => Ok(d.clone()),
            None => Ok(vec![]),
            _ => Err(format!("{step} needs a document in {{ }} there")),
        };
        let needs = |i: usize| one(i).ok_or_else(|| format!("{step} needs more to go on"));
        let real = how != Run::Try;
        let more = |mut c: Doc, d: Doc| {
            c.extend(d);
            c
        };
        let which = |d: Doc, how: i32| -> Doc { fields!("q" => d, "limit" => how) };
        // What stands behind these words says how many documents it is about.
        let filter = match step {
            "updateOne" | "updateMany" | "deleteOne" | "deleteMany" | "replaceOne" if c.of.is_some() => {
                if !matches!(one(0), Some(Bson::Doc(_))) {
                    return Err(format!("{step} needs to know which documents. {{}} means all of them"));
                }
                Some(doc(0)?)
            }
            _ => None,
        };
        if let Some(filter) = filter {
            let many = step.ends_with("Many");
            let removes = step.starts_with("delete");
            let own =
                if removes { &["collation", "hint", "let"][..] } else { &["upsert", "arrayFilters", "collation", "hint", "sort", "let"] };
            let options = options(step, doc(if removes { 1 } else { 2 })?, own)?;
            let (all, each): (Doc, Doc) = options.into_iter().partition(|o| o.0 == "let");
            let mut count = fields!("aggregate" => name.as_str(), "pipeline" => list([fields!("$match" => filter.clone()), fields!("$count" => "n")]), "cursor" => fields!());
            if !many {
                let Bson::List(p) = &mut count[1].1 else { unreachable!() };
                p.insert(1, fields!("$limit" => 1).into());
            }
            count.extend(each.iter().filter(|o| ["collation", "hint"].contains(&o.0.as_str())).chain(&all).cloned());
            let command = if removes {
                fields!("delete" => name.as_str(), "deletes" => list([more(which(filter.clone(), i32::from(!many)), each.clone())]))
            } else {
                let u = needs(1)?;
                let is_change = matches!(&u, Bson::List(_)) || u.doc().and_then(|d| d.first()).is_some_and(|f| f.0.starts_with('$'));
                if is_change == (step == "replaceOne") {
                    return Err(if is_change {
                        "replaceOne needs a whole document"
                    } else {
                        "It has to say how to change them, for example {$set: {kind: \"Pear\"}}"
                    }
                    .into());
                }
                fields!("update" => name.as_str(), "updates" => list([more(fields!("q" => filter.clone(), "u" => u, "multi" => many), each.clone())]))
            };
            let command = more(command, all);
            let makes = at(&each, "upsert") == Some(&Bson::Bool(true));
            let n = |m: &mut Mongo| -> Result<u64> {
                let n = m.all_documents(count.clone())?.first().and_then(|d| of(d, "n")?.number()).unwrap_or(0) as u64;
                Ok(if makes { n.max(1) } else { n })
            };
            if !real {
                return n(self).map(Some);
            }
            // Where it can be one step, nobody comes in between.
            if self.set {
                self.begin_step()?;
            }
            let done = (|| {
                let now = n(self)?;
                if let Run::Write(Some(seen)) = how
                    && seen != now
                {
                    return Err(edit::other_number(seen, now));
                }
                self.write(command)
            })();
            let end = self.end_step(done.is_ok());
            let done = done.and_then(|n| end.map(|()| Some(n)));
            return done.map_err(|e| if many && !self.set && !e.contains("you saw") { half(e) } else { e });
        }
        let command = match (step, c.of.is_some()) {
            ("insertOne", true) => {
                let own = options(step, doc(1)?, &["bypassDocumentValidation"])?;
                more(fields!("insert" => name.as_str(), "documents" => vec![with_id(needs(0)?)]), own)
            }
            ("insertMany" | "insert", true) => {
                let all = match needs(0)? {
                    Bson::List(all) => all,
                    d => vec![d],
                };
                let own = options(step, doc(1)?, &["bypassDocumentValidation"])?;
                more(fields!("insert" => name.as_str(), "documents" => all.into_iter().map(with_id).collect::<Vec<_>>()), own)
            }
            ("aggregate", _) => {
                let to: Bson = if c.of.is_some() { name.as_str().into() } else { 1.into() };
                more(fields!("aggregate" => to, "pipeline" => needs(0)?, "cursor" => fields!()), doc(1)?)
            }
            ("drop", true) => fields!("drop" => name.as_str()),
            ("createIndex", true) => {
                let mut index = more(fields!("key" => doc(0)?), doc(1)?);
                if at(&index, "name").is_none() {
                    let plain = |v: &Bson| v.str().map_or_else(|| text::json(v), String::from);
                    let short: Vec<String> = doc(0)?.iter().map(|(k, v)| format!("{k}_{}", plain(v))).collect();
                    index.push(("name".into(), Bson::text(&short.join("_"))));
                }
                fields!("createIndexes" => name.as_str(), "indexes" => list([index]))
            }
            ("dropIndex", true) => fields!("dropIndexes" => name.as_str(), "index" => needs(0)?),
            ("dropIndexes", true) => fields!("dropIndexes" => name.as_str(), "index" => one(0).unwrap_or("*".into())),
            ("renameCollection", true) => {
                let to = needs(0)?;
                let full = |n: &str| format!("{}.{n}", self.db);
                let to = to.str().ok_or("renameCollection needs a name in quotes")?;
                if real {
                    self.send("admin", fields!("renameCollection" => full(&name).as_str(), "to" => full(to).as_str())).map_err(told)?;
                }
                return Ok(None);
            }
            ("createCollection", false) => more(fields!("create" => needs(0)?), doc(1)?),
            ("createView", false) => {
                more(fields!("create" => needs(0)?, "viewOn" => needs(1)?, "pipeline" => one(2).unwrap_or(Bson::List(vec![]))), doc(3)?)
            }
            ("dropDatabase", false) => fields!("dropDatabase" => 1),
            ("runCommand", false) => doc(0)?,
            _ => return Err(format!("Rowcomb doesn't know {step} here. db.runCommand({{…}}) takes every command")),
        };
        let known = match at(&command, "documents") {
            Some(Bson::List(all)) => Some(all.len() as u64),
            _ => None,
        };
        if real {
            // Several new documents are all there afterwards, or none.
            let several = known.is_some_and(|n| n > 1) && self.set;
            if several {
                self.begin_step()?;
            }
            let done = self.write(command);
            let end = self.end_step(done.is_ok());
            done.and(end).map_err(|e| if known.is_some_and(|n| n > 1) && !self.set { half(e) } else { e }).map_err(told)?;
        }
        Ok(known)
    }
}

/// What has to be known about an error of a server that writes one document after the other.
fn half(e: String) -> String {
    format!("{}. A part of it may be written, because this server can't write several documents in one step", told(e).trim_end_matches('.'))
}
/// An answer that says that something went wrong is an error, wherever it says so.
fn good(d: Doc) -> Result<Doc> {
    let error = |d: &Doc| {
        let why = at(d, "errmsg").and_then(Bson::str).unwrap_or("The server gives no reason").trim_end_matches('.');
        format!("{why} (code {})", at(d, "code").and_then(Bson::number).unwrap_or(0))
    };
    if at(&d, "ok").and_then(Bson::number) != Some(1) {
        return Err(error(&d));
    }
    if let Some(Bson::List(all)) = at(&d, "writeErrors")
        && let Some(Bson::Doc(first)) = all.first()
    {
        return Err(error(first));
    }
    match at(&d, "writeConcernError") {
        Some(Bson::Doc(w)) => Err(error(w)),
        _ => Ok(d),
    }
}

/// The condition that a document is still this one, with its fields in the same order. Written as a comparison, because version 4.4 can't
/// take the shorter way. For the server 5 and a long 5 are equal, and only the size tells them apart.
fn is(was: &Bson, level: i64) -> Bson {
    let both = vec![Bson::text("$$ROOT"), fields!("$literal" => was.clone()).into()];
    let same = fields!("$eq" => vec![Bson::Int(0), fields!("$cmp" => both).into()]);
    if level < 9 {
        return same.into();
    }
    let mut size = vec![];
    bson::element("", was, &mut size);
    let size = vec![fields!("$bsonSize" => "$$ROOT").into(), Bson::Int(size.len() as i32 - 2)];
    fields!("$and" => list([same, fields!("$eq" => size)])).into()
}
/// Whether the server takes this inside of an expression. There it refuses bytes that call themselves an id or a checksum and have another
/// length.
fn can_be_said(v: &Bson) -> bool {
    match v {
        Bson::Binary(3..=5, b) => b.len() == 16,
        Bson::Doc(d) | Bson::Scoped(_, d) => d.iter().all(|p| can_be_said(&p.1)),
        Bson::List(l) => l.iter().all(can_be_said),
        _ => true,
    }
}
/// The options of a command that Rowcomb knows. One that it would have to leave out is refused, because then it would do something else.
fn options(step: &str, given: Doc, known: &[&str]) -> Result<Doc> {
    // These only say how to do it, and not what.
    let harmless = ["maxTimeMS", "batchSize", "cursor", "comment", "readPreference", "ordered", "writeConcern"];
    match given.iter().find(|o| !known.contains(&o.0.as_str()) && !harmless.contains(&o.0.as_str())) {
        Some(o) => Err(format!("Rowcomb doesn't know the option {} of {step} here", o.0)),
        None => Ok(given.into_iter().filter(|o| known.contains(&o.0.as_str())).collect()),
    }
}

/// A field of a document, also of one that is kept as bytes.
fn of(d: &Bson, name: &str) -> Option<Bson> {
    match d {
        Bson::Doc(d) => at(d, name).cloned(),
        Bson::Raw(3, b) => bson::parts(b).ok()?.iter().find(|p| p.name == name.as_bytes())?.read().ok(),
        _ => None,
    }
}
fn with_id(d: Bson) -> Bson {
    match d {
        Bson::Doc(mut d) if at(&d, "_id").is_none() => {
            d.insert(0, ("_id".into(), Bson::Id(text::new_id())));
            Bson::Doc(d)
        }
        d => d,
    }
}

/// Documents as rows, with a column for each field that one of them has. A field that is missing is empty, and `null` is a value.
fn spread(all: &[Bson], long: usize) -> Rows {
    let mut columns: Vec<String> = vec![];
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut kinds: Vec<Vec<&'static str>> = vec![];
    let mut rows = vec![];
    let mut cut = false;
    for d in all {
        let mut row: Vec<Option<String>> = vec![None; columns.len()];
        let mut put = |name: &str, v: &Bson| {
            let i = *places.entry(name.to_string()).or_insert_with(|| {
                columns.push(name.to_string());
                kinds.push(vec![]);
                columns.len() - 1
            });
            row.resize(columns.len(), None);
            if !kinds[i].contains(&v.kind()) && *v != Bson::Null {
                kinds[i].push(v.kind());
            }
            let mut t = cell(v);
            if t.len() > long {
                cut = true;
                t.truncate((0..=long).rev().find(|i| t.is_char_boundary(*i)).unwrap_or(0));
            }
            // A name can be there twice, and then the first one counts, as it does for the server.
            row[i].get_or_insert(t);
        };
        match d {
            Bson::Doc(d) => d.iter().for_each(|(n, v)| put(n, v)),
            Bson::Raw(3, b) => {
                for p in bson::parts(b).unwrap_or_default() {
                    let mut whole = vec![];
                    let v = p.read().unwrap_or_else(|_| {
                        let from = bson::begin(&mut whole);
                        whole.extend_from_slice(p.all);
                        bson::end(from, &mut whole);
                        Bson::Raw(3, whole)
                    });
                    put(&String::from_utf8_lossy(p.name), &v);
                }
            }
            v => put("value", v),
        }
        rows.push(row);
    }
    rows.iter_mut().for_each(|r| r.resize(columns.len(), None));
    // The id comes first, also if the first document had none.
    if let Some(i) = columns.iter().position(|c| c == "_id").filter(|i| *i > 0) {
        columns[..=i].rotate_right(1);
        kinds[..=i].rotate_right(1);
        rows.iter_mut().for_each(|r| r[..=i].rotate_right(1));
    }
    Rows { columns, kinds: kinds.into_iter().map(|k| k.join(", ")).collect(), rows, more: false, cut }
}

/// The same for rows of the memory, which hold the id and the rest as text. Each row is before and now, and either can be missing.
/// A name that no field has, for what only the order of the fields tells.
pub const ORDER: &str = "order of the fields";
/// The names of the fields of such a row, in their order.
pub fn order_in(row: &[Option<String>]) -> String {
    match row.get(1).and_then(|r| r.as_ref()).and_then(|r| text::read(r).ok()) {
        Some(Bson::Doc(d)) => d.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}
#[allow(clippy::type_complexity)]
pub fn unfold(rows: &[&Vec<Option<String>>]) -> (Vec<String>, Vec<Vec<Option<String>>>) {
    let one = |r: &&Vec<Option<String>>| -> Bson {
        let [Some(id), Some(rest)] = &r[..] else { return Bson::Doc(vec![]) };
        let id = uncell(id).unwrap_or(Bson::text(id));
        match text::read(rest) {
            Ok(rest) => memory::joined(&id, &rest),
            Err(_) => fields!("_id" => id, "document" => rest.as_str()).into(),
        }
    };
    let Rows { columns, rows, .. } = spread(&rows.iter().map(one).collect::<Vec<_>>(), usize::MAX);
    (columns, rows)
}

/// Whether some value of a document contains a text, which has only small letters.
fn holds(d: &Bson, find: &str) -> bool {
    match d {
        Bson::Doc(d) => d.iter().any(|(_, v)| cell(v).to_lowercase().contains(find)),
        d => text::json(d).to_lowercase().contains(find),
    }
}

/// A value that a row holds, as JSON that keeps its type.
pub fn as_json(v: &str) -> Option<String> {
    uncell(v).ok().map(|b| text::json(&b))
}

impl Driver for Mongo {
    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()> {
        let find = w.find.as_ref().filter(|f| !f.is_empty()).map(|f| f.to_lowercase());
        let mut c = fields!("find" => t.name.as_str(), "maxTimeMS" => HOURS, "allowDiskUse" => true);
        if let Some(own) = w.condition() {
            c.push(("filter".into(), text::filter(own)?.into()));
        }
        let mut sort: Doc = vec![];
        if let Some((by, falling)) = &w.sort {
            sort.push((by.clone(), if *falling { -1 } else { 1 }.into()));
        }
        if !t.key.is_empty() && !sort.iter().any(|s| s.0 == "_id") {
            sort.push(("_id".into(), 1.into()));
        }
        if !sort.is_empty() {
            c.push(("sort".into(), sort.into()));
        }
        let mut hand_on = |some: &mut Vec<Bson>| {
            let mut r = spread(some, usize::MAX);
            if r.columns.is_empty() {
                (r.columns, r.kinds) = (vec!["_id".into()], vec!["objectId".into()]);
            }
            some.clear();
            each(&r)
        };
        let (mut some, mut bytes, mut sent) = (vec![], 0, false);
        self.raw_documents(c, &mut |b| {
            let d = bson::read(b).map_err(|_| STRANGE)?;
            if find.as_ref().is_none_or(|f| holds(&d, f)) {
                bytes += b.len();
                some.push(d);
            }
            if some.len() >= 5_000 || bytes >= 4 << 20 {
                (bytes, sent) = (0, true);
                hand_on(&mut some)?;
            }
            Ok(false)
        })
        .map_err(told)?;
        if !sent || !some.is_empty() { hand_on(&mut some) } else { Ok(()) }
    }
    fn bring(&mut self, t: &Table, columns: &[String], next: Next) -> Result<u64> {
        if t.kind != "collection" {
            return Err(format!("{} is a {}, and only collections can be changed", t.name, t.kind));
        }
        // As one step where the server can do that. Elsewhere, what was written is taken out again if a later one doesn't fit.
        if self.set {
            self.begin_step()?;
        }
        // Those that are certainly ours by now, and those of which nobody can say it.
        let (mut n, mut ours, mut unsure) = (0u64, vec![], vec![]);
        let done = (|| -> Result<u64> {
            loop {
                let mut all = vec![];
                while all.len() < 500 {
                    let Some(row) = next()? else { break };
                    let mut new: Doc = vec![];
                    for (name, v) in columns.iter().zip(&row) {
                        if let Some(v) = v {
                            new.push((name.clone(), text::typed(v, None).map_err(|e| edit::misfit(n + all.len() as u64 + 1, &e))?));
                        }
                    }
                    if let Some(i) = new.iter().position(|p| p.0 == "_id") {
                        new[..=i].rotate_right(1);
                    }
                    all.push(with_id(Bson::Doc(new)));
                }
                if all.is_empty() {
                    return Ok(n);
                }
                let ids: Vec<Bson> = all.iter().filter_map(|d| at(d.doc()?, "_id").cloned()).collect();
                let there = fields!("count" => t.name.as_str(), "query" => fields!("_id" => fields!("$in" => ids.clone())));
                if at(&self.run(there).map_err(told)?, "n").and_then(Bson::number).unwrap_or(0) > 0 {
                    return Err(format!(
                        "Among the rows {} to {} is one whose _id is there already, so nothing was written",
                        n + 1,
                        n + all.len() as u64
                    ));
                }
                let mut c = fields!("insert" => t.name.as_str(), "documents" => all.clone(), "ordered" => true);
                self.exactly(&mut c, false);
                if let Err(e) = self.write(c) {
                    let last = n + all.len() as u64;
                    unsure = all;
                    return Err(format!("Among the rows {} to {last} is one that doesn't fit, so nothing was written. {}", n + 1, told(e)));
                }
                n += all.len() as u64;
                ours.extend(ids);
            }
        })();
        if self.step.is_some() {
            let end = self.end_step(done.is_ok()).map_err(told);
            return done.and_then(|n| end.map(|_| n));
        }
        let Err(why) = done else { return done };
        // A document of the last ones only goes if it is exactly what was written here. Nobody else's is ever touched.
        let mut left = 0u64;
        for d in &unsure {
            left += u64::from(self.swap(&t.name, d, None, true).is_err());
        }
        for some in ours.chunks(500) {
            let which = fields!("q" => fields!("_id" => fields!("$in" => some.to_vec())), "limit" => 0);
            left += if self.write(fields!("delete" => t.name.as_str(), "deletes" => vec![Bson::Doc(which)])).is_err() {
                some.len() as u64
            } else {
                0
            };
        }
        Err(if left == 0 { why } else { format!("{why}. But {left} documents that were written before couldn't be taken out again") })
    }
    fn plan(&mut self, question: &str, run: bool) -> Result<Plan> {
        let question = question.trim().trim_end_matches(';').trim_end();
        let r = self.ask(&format!("{question}.explain(\"{}\")", if run { "executionStats" } else { "queryPlanner" }), 100);
        let r = r.map_err(|e| if question.contains(".explain(") { "This question asks for a plan already".into() } else { e })?;
        if r.columns != ["part", "value"] {
            return Err("MongoDB only has a plan for find and aggregate".into());
        }
        let parts = r.rows.iter().filter_map(|r| Some((r[0].clone()?, serde_json::from_str(r[1].as_deref()?).ok()?)));
        let said = serde_json::Value::Object(parts.collect());
        let text = serde_json::to_string_pretty(&said).unwrap_or_default();
        Ok(plan::mongodb(&said, run, text))
    }
    fn server(&mut self) -> Result<String> {
        let about = self.run(fields!("buildInfo" => 1)).map_err(told)?;
        Ok(format!("MongoDB {}", at(&about, "version").and_then(Bson::str).unwrap_or("")))
    }
    fn rights(&mut self, tables: &[Table]) -> Result<Option<Rights>> {
        let said = self.run(fields!("connectionStatus" => 1, "showPrivileges" => true)).map_err(told)?;
        let Some(info) = at(&said, "authInfo").and_then(Bson::doc) else { return Ok(None) };
        let list = |n: &str| match at(info, n) {
            Some(Bson::List(all)) => all.iter().filter_map(Bson::doc).cloned().collect::<Vec<_>>(),
            _ => vec![],
        };
        let own: Vec<&Table> = tables.iter().filter(|t| t.holds_rows()).collect();
        let n = own.len();
        let Some(me) = list("authenticatedUsers").first().and_then(|u| at(u, "user").and_then(Bson::str).map(String::from)) else {
            // Without a login one only gets here if the server asks nobody who they are.
            return Ok(Some(Rights { login: None, all: true, tables: n, reads: n, changes: n }));
        };
        let rules = list("authenticatedUserPrivileges");
        let may = |t: &Table, some: &[&str]| {
            rules.iter().any(|r| {
                let on = at(r, "resource").and_then(Bson::doc);
                let is = |n: &str, v: &str| on.and_then(|o| at(o, n)).and_then(Bson::str).is_some_and(|x| x.is_empty() || x == v);
                let here = is("db", &self.db) && is("collection", &t.name) || on.is_some_and(|o| at(o, "anyResource").is_some());
                let does = |a: &Bson| a.str().is_some_and(|a| some.contains(&a));
                here && matches!(at(r, "actions"), Some(Bson::List(all)) if all.iter().any(does))
            })
        };
        let count = |some: &[&str]| own.iter().filter(|t| may(t, some)).count();
        Ok(Some(Rights {
            login: Some(me),
            all: false,
            tables: n,
            reads: count(&["find"]),
            changes: count(&["insert", "update", "remove"]),
        }))
    }
    fn matching(&mut self, t: &Table, w: &Window) -> Result<u64> {
        let own = w.condition().map(text::filter).transpose()?.unwrap_or_default();
        let Some(find) = w.find.as_ref().filter(|f| !f.is_empty()).map(|f| f.to_lowercase()) else {
            // This takes every filter that `find` takes, which a pipeline doesn't.
            let c = fields!("count" => t.name.as_str(), "query" => own, "maxTimeMS" => self.patience);
            let said = self.run(c).map_err(told)?;
            return at(&said, "n").and_then(Bson::number).map(|n| n as u64).ok_or("The database didn't count".into());
        };
        let (start, most, mut n) = (Instant::now(), self.patience, 0);
        let c = fields!("find" => t.name.as_str(), "filter" => own, "maxTimeMS" => self.patience);
        self.documents(c, &mut |d| {
            if start.elapsed() > most {
                return Err("Looking through all documents takes too long".into());
            }
            n += u64::from(holds(&d, &find));
            Ok(false)
        })
        .map_err(told)?;
        Ok(n)
    }
    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        let falling = w.sort.as_ref().is_some_and(|s| s.1);
        let sorted = w.sort.as_ref().filter(|s| s.0 != "_id" || s.1);
        let order = |falling: bool| if falling { -1 } else { 1 };
        let mut c = fields!("find" => t.name.as_str(), "maxTimeMS" => self.patience);
        let (mut skip, mut limit) = (0, w.limit);
        let mut wanted: Vec<Doc> = w.condition().map(text::filter).transpose()?.into_iter().collect();
        let after = || w.after.first().and_then(|n| n.parse::<usize>().ok());
        // What has no ids of its own, such as a view, is counted from the start.
        let by_place = t.key.is_empty();
        let find = w.find.as_ref().filter(|f| !f.is_empty()).map(|f| f.to_lowercase());
        if by_place && w.back && sorted.is_none() {
            if find.is_some() {
                return Err("In a view, what is looked for can only be read from the start".into());
            }
            let end = match after() {
                Some(n) => n.saturating_sub(1),
                None => self.matching(t, w)? as usize,
            };
            skip = end.saturating_sub(w.limit);
            limit = end - skip;
        } else if let Some((by, _)) = sorted {
            let mut sort = fields!(by.as_str() => order(falling));
            if by != "_id" {
                sort.push(("_id".into(), 1.into()));
            }
            c.push(("sort".into(), sort.into()));
            c.push(("allowDiskUse".into(), true.into()));
            skip = after().unwrap_or(0);
        } else if by_place {
            skip = after().unwrap_or(0);
        } else {
            c.push(("sort".into(), fields!("_id" => order(w.back)).into()));
            if let Some(after) = w.after.first() {
                // Ids can be of several kinds, and only an expression compares them all.
                let than = if w.back { "$lt" } else { "$gt" };
                let id = fields!("$literal" => uncell(after)?);
                wanted.push(fields!("$expr" => fields!(than => vec![Bson::text("$_id"), id.into()])));
            }
        }
        match wanted.len() {
            0 => {}
            1 => c.push(("filter".into(), wanted.remove(0).into())),
            _ => c.push(("filter".into(), fields!("$and" => Bson::List(wanted.into_iter().map(Bson::Doc).collect())).into())),
        }
        let first = skip;
        if limit == 0 {
            return Ok(Rows { columns: vec!["_id".into()], kinds: vec!["objectId".into()], rows: vec![], more: false, cut: false });
        }
        if find.is_none() {
            c.push(("skip".into(), Bson::Long(skip as i64)));
            c.push(("limit".into(), Bson::Long(limit as i64 + 1)));
        }
        let (start, most, mut all) = (Instant::now(), self.patience, vec![]);
        let done = self.documents(c, &mut |d| {
            if let Some(f) = &find {
                // The server can't look into every kind of value, so we do.
                let there = holds(&d, f);
                if start.elapsed() > most {
                    return Err("Looking through all documents takes too long. Use a filter instead, such as {kind: \"Apple\"}".into());
                }
                if !there {
                    return Ok(false);
                }
                if skip > 0 {
                    skip -= 1;
                    return Ok(false);
                }
            }
            all.push(d);
            Ok(all.len() > limit)
        });
        done.map_err(told)?;
        let backwards = by_place && w.back && sorted.is_none();
        let more = if backwards { first > 0 } else { all.len() > limit };
        all.truncate(limit);
        if w.back && sorted.is_none() && !by_place {
            all.reverse();
        }
        let Rows { mut columns, mut kinds, mut rows, cut, .. } = spread(&all, LONG);
        if by_place {
            // The place of each row stands behind its values, as the name to go on from.
            rows.iter_mut().enumerate().for_each(|(i, r)| r.push(Some((first + i + 1).to_string())));
        }
        if columns.is_empty() {
            (columns, kinds) = (vec!["_id".into()], vec!["objectId".into()]);
        }
        Ok(Rows { columns, kinds, rows, more, cut })
    }

    /// One question by somebody else. Rowcomb builds the command, and none of those that it builds here can write.
    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        // The server is told how long it may take. If it doesn't keep to that, the line is given up.
        self.wire.get_ref().patience(Some(self.patience + Duration::from_secs(5)));
        let done = self.answer(question, limit);
        self.wire.get_ref().patience(Some(LONG_WORK));
        let silent = |e: String| {
            if e.starts_with("The server doesn't answer") { "It took too long, and the line to the server was closed".into() } else { e }
        };
        done.map_err(silent)
    }

    fn change(&mut self, t: &Table, edits: &[Edit]) -> Result<()> {
        if t.kind != "collection" {
            return Err(format!("{} is a {}, and only collections can be changed", t.name, t.kind));
        }
        let several = edits.len() > 1;
        if several && self.set {
            self.begin_step()?;
        }
        // What was written already, in case that a later one fails and it is no single step.
        let mut done: Vec<(Option<Bson>, Option<Bson>)> = vec![];
        let result = edits.iter().try_for_each(|e| {
            let (was, now) = self.edited(t, e)?;
            let fits = match (&was, &now) {
                (None, Some(new)) => {
                    let said = self.write(fields!("insert" => t.name.as_str(), "documents" => vec![new.clone()]));
                    said.map(|_| true).map_err(|e| {
                        if code(&e) == Some(11000) && e.contains("_id_") { "There is a document with this _id already".into() } else { e }
                    })?
                }
                (Some(was), now) => self.swap(&t.name, was, now.as_ref(), false)?,
                (None, None) => true,
            };
            if !fits {
                return Err(edit::NOT_THE_SAME.to_string());
            }
            done.push((was, now));
            Ok(())
        });
        if self.step.is_some() {
            let end = self.end_step(result.is_ok());
            return result.and(end).map_err(told);
        }
        let Err(why) = result else { return Ok(()) };
        let why = told(why);
        // Each one is taken back that can be, also if another one can't.
        let mut left = 0;
        for (was, now) in done.iter().rev() {
            let back = match (was, now) {
                (Some(was), Some(now)) => self.swap(&t.name, now, Some(was), true),
                (Some(was), None) => {
                    let mut c = fields!("insert" => t.name.as_str(), "documents" => vec![was.clone()]);
                    self.exactly(&mut c, self.ruled.contains(&t.name));
                    self.write(c).map(|n| n == 1)
                }
                (None, Some(now)) => self.swap(&t.name, now, None, true),
                (None, None) => Ok(true),
            };
            left += usize::from(back != Ok(true));
        }
        if left > 0 {
            return Err(format!(
                "{why}. {left} of {} changes are written and couldn't be taken back, because this server can't write several documents in one step",
                edits.len()
            ));
        }
        Err(why)
    }

    fn run_one(&mut self, statement: &str, how: Run) -> Result<Option<u64>> {
        self.writing(&text::call(statement)?, how).map_err(told)
    }

    /// The server counts what it writes, for all of its databases. Not everybody may see that, and then the size of this one has to do.
    fn pulse(&mut self) -> Result<String> {
        // Only these numbers also count what somebody finds and changes in one go. The large parts beside them are left out.
        let leave =
            ["commands", "aggStageCounters", "operatorCounters", "query", "repl", "apiVersions", "queryExecutor", "cursor", "network"];
        let leave: Doc = leave.iter().map(|n| (n.to_string(), false.into())).collect();
        let all = fields!("serverStatus" => 1, "none" => true, "metrics" => leave, "transactions" => true);
        let db = self.db.clone();
        let said = self.send_all(vec![(&db, fields!("dbStats" => 1)), ("admin", all), ("admin", fields!("hello" => 1))])?;
        if let Some(Ok(d)) = said.get(2) {
            self.has_to_move(d)?;
        }
        let mut out = String::new();
        if let Some(Ok(d)) = said.first() {
            ["collections", "views", "objects", "dataSize", "indexes"].iter().for_each(|n| out += &format!("{:?} ", at(d, n)));
        }
        if let Some(Ok(d)) = said.get(1) {
            let count = at(d, "metrics").and_then(|m| of(m, "document")).unwrap_or(Bson::Null);
            ["inserted", "updated", "deleted"].iter().for_each(|n| out += &format!("{:?} ", of(&count, n)));
            // What a transaction writes is counted at once, and nobody else sees it before its end.
            out += &format!("{:?} ", at(d, "transactions").and_then(|t| of(t, "totalCommitted")));
            out += &format!("{:?}", at(d, "pid"));
        }
        if out.is_empty() { Err("The server doesn't say whether something was written".into()) } else { Ok(out) }
    }
    fn is_closed(&self) -> bool {
        self.broken || !self.wire.get_ref().is_alive()
    }
    fn lack(&self) -> Option<String> {
        self.second.then(|| self.only_to_look())
    }
    fn still_fits(&mut self) -> bool {
        if !self.chosen && self.others.is_empty() {
            return true;
        }
        self.wire.get_ref().patience(Some(Duration::from_secs(5)));
        let good = self.send("admin", fields!("hello" => 1)).and_then(|h| self.has_to_move(&h)).is_ok();
        self.wire.get_ref().patience(Some(LONG_WORK));
        good
    }

    /// The fields that some documents of each collection have, because nothing else says so.
    fn describe(&mut self, all: &mut [Table]) -> Result<()> {
        let db = self.db.clone();
        for some in all.chunks_mut(50) {
            // The oldest and the newest ones. What isn't stored as it is shown has no such order.
            let orders = |t: &Table| if t.kind == "collection" { &[1, -1][..] } else { &[0] };
            let look = |t: &Table, order: i32| {
                let mut c = fields!("find" => t.name.as_str(), "limit" => 50, "singleBatch" => true, "maxTimeMS" => 2000);
                if order != 0 {
                    c.push(("sort".into(), fields!("$natural" => order).into()));
                }
                (db.as_str(), c)
            };
            let ask: Vec<_> = some.iter().flat_map(|t| orders(t).iter().map(|o| look(t, *o))).collect();
            let mut said = self.send_all(ask)?.into_iter();
            for t in some.iter_mut() {
                let mut found = vec![];
                for one in said.by_ref().take(orders(t).len()).flatten() {
                    if let Some(Bson::Doc(c)) = at(&one, "cursor")
                        && let Some(Bson::List(all)) = at(c, "firstBatch")
                    {
                        found.extend(all.iter().cloned());
                    }
                }
                let Rows { columns: names, kinds, rows, .. } = spread(&found, 0);
                let column = |(i, (name, kind)): (usize, (String, String))| crate::Column {
                    name,
                    kind: if kind.is_empty() { "null".into() } else { kind },
                    nullable: rows.iter().any(|r| r[i].is_none()),
                    default: None,
                    generated: false,
                };
                if !names.is_empty() {
                    t.columns = names.into_iter().zip(kinds).enumerate().map(column).collect();
                } else {
                    t.columns.truncate(1);
                }
            }
        }
        Ok(())
    }
}

impl Mongo {
    fn answer(&mut self, question: &str, limit: usize) -> Result<Rows> {
        let c = text::call(question)?;
        let (first, given) = &c.steps[0];
        let time = |d: &mut Doc, most: Duration| d.push(("maxTimeMS".into(), most.into()));
        let one = |name: &str, kind: &str, v: String| Rows {
            columns: vec![name.into()],
            kinds: vec![kind.into()],
            rows: vec![vec![Some(v)]],
            more: false,
            cut: false,
        };
        let list = |name: &str, all: Vec<String>| {
            let more = all.len() > limit;
            Rows {
                columns: vec![name.into()],
                kinds: vec!["string".into()],
                rows: all.into_iter().take(limit).map(|n| vec![Some(n)]).collect(),
                more,
                cut: false,
            }
        };
        let doc = |i: usize| match given.get(i) {
            Some(Bson::Doc(d)) => Ok(d.clone()),
            None | Some(Bson::Null | Bson::Undefined) => Ok(vec![]),
            _ => Err(format!("{first} needs a document in {{ }} there")),
        };
        let alone = |r: Rows| if c.steps.len() == 1 { Ok(r) } else { Err(format!("Nothing can stand behind {first}")) };
        let Some(name) = c.of.as_deref() else {
            return match (first.as_str(), &given[..]) {
                ("show dbs", []) => {
                    let said = self.send("admin", fields!("listDatabases" => 1, "nameOnly" => true)).map_err(told)?;
                    let Some(Bson::List(all)) = at(&said, "databases") else { return Ok(list("name", vec![])) };
                    alone(list("name", all.iter().filter_map(|d| of(d, "name")?.str().map(String::from)).collect()))
                }
                ("getCollectionNames", []) => alone(list("name", self.tables()?.into_iter().map(|t| t.name).collect())),
                ("version", []) => {
                    let v = self.run(fields!("buildInfo" => 1)).map_err(told)?;
                    alone(one("version", "string", at(&v, "version").and_then(Bson::str).unwrap_or("").into()))
                }
                ("aggregate", [Bson::List(p), ..]) => self.pipeline(1.into(), p, doc(1)?, &c.steps[1..], limit),
                _ => Err("Only questions that read are answered here, for example: db.trees.find({kind: \"Apple\"}).limit(5)".into()),
            };
        };
        let most = self.patience;
        match first.as_str() {
            "find" | "findOne" => {
                let mut find = fields!("find" => name, "filter" => doc(0)?);
                let shown = doc(1)?;
                if !shown.is_empty() {
                    find.push(("projection".into(), shown.into()));
                }
                let (mut asked, mut count, mut explain) = (if first == "findOne" { Some(1) } else { None }, false, None);
                let known = ["sort", "skip", "limit", "hint", "collation", "projection", "min", "max", "let"];
                for (name, v) in options(first, doc(2)?, &known)? {
                    match name.as_str() {
                        "limit" => asked = v.number().map(|n| n.unsigned_abs() as usize).filter(|n| *n > 0).or(asked),
                        _ => find.push((name, v)),
                    }
                }
                for (step, given) in &c.steps[1..] {
                    match (step.as_str(), &given[..]) {
                        ("sort" | "hint" | "collation", [v]) => find.push((step.clone(), v.clone())),
                        ("projection" | "project", [v]) => find.push(("projection".into(), v.clone())),
                        ("skip", [n]) => find.push(("skip".into(), Bson::Long(n.number().unwrap_or(0).max(0)))),
                        ("limit", [n]) => asked = n.number().map(|n| n.unsigned_abs() as usize).filter(|n| *n > 0).or(asked),
                        ("toArray" | "pretty", []) | ("batchSize" | "maxTimeMS", [_]) => {}
                        ("count" | "size" | "itcount", []) => count = true,
                        ("explain", v) => explain = Some(v.first().cloned().unwrap_or("queryPlanner".into())),
                        _ => return Err(format!("Rowcomb doesn't know {step} behind find")),
                    }
                }
                if count {
                    let mut c = fields!("count" => name, "query" => doc(0)?);
                    c.extend(find.into_iter().filter(|p| ["skip", "hint", "collation"].contains(&p.0.as_str())));
                    if let Some(n) = asked {
                        c.push(("limit".into(), Bson::Long(n as i64)));
                    }
                    time(&mut c, most);
                    let n = self.run(c).map_err(told)?;
                    return Ok(one("count", "int", at(&n, "n").and_then(Bson::number).unwrap_or(0).to_string()));
                }
                let want = asked.map_or(limit + 1, |n| n.min(limit + 1));
                find.push(("limit".into(), Bson::Long(want as i64)));
                find.push(("allowDiskUse".into(), true.into()));
                if let Some(how) = explain {
                    return self.explain(find, how);
                }
                time(&mut find, most);
                self.table_of(find, limit)
            }
            "aggregate" => match &given[..] {
                [Bson::List(p), ..] => self.pipeline(name.into(), p, doc(1)?, &c.steps[1..], limit),
                _ => Err("aggregate needs a list of stages: db.trees.aggregate([{$match: {kind: \"Apple\"}}])".into()),
            },
            "countDocuments" | "count" | "estimatedDocumentCount" => {
                let all = first == "estimatedDocumentCount";
                let own = options(first, doc(if all { 0 } else { 1 })?, if all { &[] } else { &["limit", "skip", "hint", "collation"] })?;
                let mut c = fields!("count" => name, "query" => if all { vec![] } else { doc(0)? });
                c.extend(own);
                time(&mut c, most);
                let n = self.run(c).map_err(told)?;
                alone(one("count", "int", at(&n, "n").and_then(Bson::number).unwrap_or(0).to_string()))
            }
            "distinct" => {
                let Some(Bson::Text(by)) = given.first() else { return Err("distinct needs the name of a field in quotes".into()) };
                let mut c = fields!("distinct" => name, "key" => by.as_str(), "query" => doc(1)?);
                c.extend(options(first, doc(2)?, &["collation", "hint"])?);
                time(&mut c, most);
                let said = self.run(c).map_err(told)?;
                let Some(Bson::List(all)) = at(&said, "values") else { return Err("The server sends no values".into()) };
                let some: Vec<Bson> = all.iter().take(limit).map(|v| fields!(by.as_str() => v.clone()).into()).collect();
                let shown = spread(&some, LONG);
                alone(Rows { more: all.len() > limit, ..shown })
            }
            "getIndexes" | "indexes" => {
                let r = self.table_of(fields!("listIndexes" => name), limit)?;
                alone(r)
            }
            _ => Err(format!(
                "Only questions that read are answered here, and {first} is none that Rowcomb knows. It knows find, findOne, aggregate, countDocuments, distinct and getIndexes"
            )),
        }
    }

    fn table_of(&mut self, command: Doc, limit: usize) -> Result<Rows> {
        let mut all = vec![];
        self.documents(command, &mut |d| {
            all.push(d);
            Ok(all.len() > limit)
        })
        .map_err(told)?;
        let more = all.len() > limit;
        all.truncate(limit);
        Ok(Rows { more, ..spread(&all, LONG) })
    }
    /// A pipeline with a stage of ours at its end. What writes has to be the last stage, so the server refuses it.
    fn pipeline(&mut self, on: Bson, stages: &[Bson], own: Doc, after: &[(String, Vec<Bson>)], limit: usize) -> Result<Rows> {
        let mut own = options("aggregate", own, &["allowDiskUse", "collation", "hint", "let", "explain"])?;
        let explained = own.iter().position(|o| o.0 == "explain").map(|i| own.remove(i).1);
        let mut explain = explained.filter(|v| *v != Bson::Bool(false)).map(|v| if v.str().is_some() { v } else { "queryPlanner".into() });
        for (step, given) in after {
            match (step.as_str(), &given[..]) {
                ("toArray" | "pretty", []) => {}
                ("explain", v) => explain = Some(v.first().cloned().unwrap_or("queryPlanner".into())),
                _ => return Err(format!("Rowcomb doesn't know {step} behind aggregate")),
            }
        }
        let mut all = stages.to_vec();
        all.push(fields!("$limit" => Bson::Long(limit as i64 + 1)).into());
        let mut c = fields!("aggregate" => on, "pipeline" => all, "cursor" => fields!());
        c.extend(own);
        if let Some(how) = explain {
            return self.explain(c, how);
        }
        c.push(("maxTimeMS".into(), self.patience.into()));
        let writes = |s: &Bson| s.doc().is_some_and(|d| d.iter().any(|p| p.0 == "$out" || p.0 == "$merge"));
        self.table_of(c, limit)
            .map_err(|e| if stages.iter().any(writes) { format!("Only questions that read are answered here. {e}") } else { e })
    }
    fn explain(&mut self, command: Doc, how: Bson) -> Result<Rows> {
        let said = self.run(fields!("explain" => command, "verbosity" => how, "maxTimeMS" => self.patience)).map_err(told)?;
        let own = ["ok", "$clusterTime", "operationTime", "serverInfo", "serverParameters", "command"];
        let all: Vec<Vec<Option<String>>> =
            said.iter().filter(|p| !own.contains(&p.0.as_str())).map(|(n, v)| vec![Some(n.clone()), Some(cell(v))]).collect();
        Ok(Rows { columns: vec!["part".into(), "value".into()], kinds: vec!["string".into(); 2], rows: all, more: false, cut: false })
    }

    /// What a document was, and what a person wants to have.
    fn edited(&mut self, t: &Table, e: &Edit) -> Result<(Option<Bson>, Option<Bson>)> {
        let value = |t: &Option<String>, old: Option<&Bson>| t.as_ref().map(|t| text::typed(t, old)).transpose();
        if e.what == Do::Add {
            let mut new: Doc = vec![];
            for (name, v) in &e.now {
                if let Some(v) = value(v, None)? {
                    new.push((name.clone(), v));
                }
            }
            if let Some(i) = new.iter().position(|p| p.0 == "_id") {
                new[..=i].rotate_right(1);
            }
            return Ok((None, Some(with_id(Bson::Doc(new)))));
        }
        let [key] = &e.key[..] else { return Err("Nothing says which document is meant".into()) };
        let id = uncell(key)?;
        let was = self.one(&t.name, &id)?.ok_or(edit::NOT_THE_SAME)?;
        for (name, seen) in e.was.iter().filter(|w| w.0 != "_id") {
            if of(&was, name).map(|v| cell(&v)) != *seen {
                return Err(
                    "Somebody has changed this document since you looked, or its value is too long to be changed here. Nothing was written"
                        .into(),
                );
            }
        }
        if e.what == Do::Remove {
            return Ok((Some(was), None));
        }
        if e.now.is_empty() {
            return Err("There is nothing to change".into());
        }
        let Bson::Doc(mut new) = was.clone() else {
            return Err("This document holds something that only its own program can write".into());
        };
        for (name, v) in &e.now {
            let there = new.iter().position(|p| p.0 == *name);
            let v = value(v, there.map(|i| &new[i].1))?;
            if name == "_id" && v.as_ref() != Some(&id) {
                return Err("The _id of a document can't be changed. Add a new document and remove this one".into());
            }
            match (there, v) {
                (Some(i), Some(v)) => new[i].1 = v,
                (Some(i), None) => drop(new.remove(i)),
                (None, Some(v)) => new.push((name.clone(), v)),
                (None, None) => {}
            }
        }
        Ok((Some(was), Some(Bson::Doc(new))))
    }
}
