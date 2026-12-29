//! Serves Rowcomb's page to this computer, and to nobody else.
//!
//! Any page on the internet can try to talk to a program on this computer, and any program here can connect to it. So every request has to
//! name this computer as its host, and has to come with a secret that only our own page has. It must never offer anything that loosens a
//! label, lets a stopped command through or changes production, because an agent may be able to use the page.
mod api;
mod http;

use http::{Request, Response};
use rowcomb_app::{App, data::Who, record::now};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{
            AtomicBool, AtomicU64, AtomicUsize,
            Ordering::{Relaxed, SeqCst},
        },
    },
    time::{Duration, Instant},
};

/// The files of the page. They are part of the program.
const FILES: [(&str, &str, &[u8]); 4] = [
    ("/", "text/html; charset=utf-8", include_bytes!("../page/index.html")),
    ("/app.js", "text/javascript; charset=utf-8", include_bytes!("../page/app.js")),
    ("/style.css", "text/css; charset=utf-8", include_bytes!("../page/style.css")),
    ("/icon.svg", "image/svg+xml", include_bytes!("../page/icon.svg")),
];

/// The first port that is tried. It is ROWC on the keys of a telephone.
const PORT: u16 = 7692;
const MOST_CONNECTIONS: usize = 64;

pub struct Server {
    pub(crate) app: App,
    listener: TcpListener,
    pub port: u16,
    /// For other calls of Rowcomb by the same user. It is in a file that only they can read.
    key: String,
    /// Links that work once, and whom each is for.
    links: Mutex<BTreeMap<String, Who>>,
    /// Pages that came through a link, by their cookie, with a second secret that never is in a cookie.
    sessions: Mutex<BTreeMap<String, (String, Who)>>,
    connections: AtomicUsize,
    /// Pages that are open now.
    pub(crate) pages: AtomicUsize,
    pub(crate) busy: AtomicUsize,
    last: AtomicU64,
    /// It was told to end, and does so as soon as nothing is in work.
    ending: AtomicBool,
}

/// A secret of 32 random bytes.
/// Answers that come bit by bit.
enum Streams {
    News,
    Save(Value, Who),
}

fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("This system gives no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compares without telling by its speed how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

/// Counts something as long as it lives, whatever goes wrong meanwhile. Otherwise the server would wait for it for ever.
pub(crate) struct Counted<'a>(&'a AtomicUsize);
impl<'a> Counted<'a> {
    pub(crate) fn new(n: &'a AtomicUsize) -> Counted<'a> {
        n.fetch_add(1, SeqCst);
        Counted(n)
    }
}
impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

impl Server {
    /// Begins to listen. Without a port, the usual one is taken, or any that is free.
    pub fn new(app: App, port: Option<u16>) -> Result<Arc<Server>, String> {
        let on = |p: u16| TcpListener::bind(("127.0.0.1", p));
        let listener = match port {
            Some(p) => on(p).map_err(|e| format!("Port {p} can't be used: {e}"))?,
            None => (PORT..PORT + 10).find_map(|p| on(p).ok()).map_or_else(|| on(0), Ok).map_err(|e| format!("No port is free: {e}"))?,
        };
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        Ok(Arc::new(Server {
            app,
            listener,
            port,
            key: secret()?,
            links: Mutex::default(),
            sessions: Mutex::default(),
            connections: AtomicUsize::new(0),
            pages: AtomicUsize::new(0),
            busy: AtomicUsize::new(0),
            last: AtomicU64::new(now()),
            ending: AtomicBool::new(false),
        }))
    }

    /// A link that opens the page once.
    pub fn link(&self, who: Who) -> Result<String, String> {
        let token = secret()?;
        self.links.lock().unwrap().insert(token.clone(), who);
        Ok(format!("http://127.0.0.1:{}/open/{token}", self.port))
    }

    /// Where this server can be found by other calls of Rowcomb in the same project.
    fn note_file(app: &App) -> PathBuf {
        let top = rowcomb_app::top_of(&app.folder).to_string_lossy().into_owned();
        app.places.state.join("serve").join(format!("{}.json", rowcomb_app::short_name(&top)))
    }

    /// Asks a server that already runs for this project to open another page. One of another version ends instead, because after an update
    /// everybody expects the new one.
    pub fn running(app: &App, who: Who) -> Option<String> {
        let file = Self::note_file(app);
        let note: Value = serde_json::from_slice(&fs::read(&file).ok()?).ok()?;
        if note["version"] != env!("CARGO_PKG_VERSION") {
            Self::stop(&file);
            return None;
        }
        let answer = Self::tell(&note, "/link", &json!({"person": who == Who::Person}))?;
        answer["url"].as_str().map(String::from)
    }

    /// Ends the servers of all projects. Says how many have ended, and how many go on. What is in work is finished first.
    pub fn stop_all(app: &App) -> (usize, usize) {
        let all = fs::read_dir(app.places.state.join("serve")).into_iter().flatten().flatten();
        let all: Vec<bool> = all.filter_map(|f| Self::stop(&f.path())).collect();
        (all.iter().filter(|e| **e).count(), all.iter().filter(|e| !**e).count())
    }
    /// Whether it has ended, if there was one at all.
    fn stop(file: &Path) -> Option<bool> {
        let note: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        let told = Self::tell(&note, "/stop", &json!({})).is_some_and(|a| a["ending"] == true);
        // A roll back can take its time, and nobody may cut it off.
        let start = Instant::now();
        while told && file.exists() && start.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(20));
        }
        if told {
            return Some(!file.exists());
        }
        if Self::connect(&note).is_some() {
            return Some(false);
        }
        // Whoever wrote this has gone without tidying up.
        let _ = fs::remove_file(file);
        None
    }
    fn connect(note: &Value) -> Option<TcpStream> {
        TcpStream::connect_timeout(&([127, 0, 0, 1], note["port"].as_u64()? as u16).into(), Duration::from_millis(300)).ok()
    }

    /// Says something to another server of ours, and returns its answer.
    fn tell(note: &Value, path: &str, body: &Value) -> Option<Value> {
        let (port, key, body) = (note["port"].as_u64()?, note["key"].as_str()?, body.to_string());
        let mut s = Self::connect(note)?;
        http::patience(&s, 3);
        write!(s, "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Rowcomb-Key: {key}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
        let mut said = String::new();
        s.take(65536).read_to_string(&mut said).ok()?;
        serde_json::from_str(said.split_once("\r\n\r\n")?.1).ok()
    }

    /// Serves until nobody has needed the page for `idle`.
    pub fn run(self: &Arc<Server>, idle: Duration) -> Result<(), String> {
        let file = Self::note_file(&self.app);
        let note = || -> std::io::Result<()> {
            fs::create_dir_all(file.parent().unwrap())?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options
                .open(&file)?
                .write_all(json!({"port": self.port, "key": self.key, "version": env!("CARGO_PKG_VERSION")}).to_string().as_bytes())
        };
        note().map_err(|e| format!("{} can't be written: {e}", file.display()))?;
        self.listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        self.app.drop_left_behind();
        let mut looked = Instant::now();
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    if self.connections.load(Relaxed) >= MOST_CONNECTIONS {
                        continue;
                    }
                    let me = self.clone();
                    std::thread::spawn(move || {
                        let _here = Counted::new(&me.connections);
                        me.talk(stream);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
            // In this order. Whoever begins to work counts first and looks at `ending` afterwards, so nothing is cut off.
            if self.ending.load(SeqCst) && self.busy.load(SeqCst) == 0 {
                self.forget(&file);
                return Ok(());
            }
            // An older version takes away the note when it ends, also if it is ours by then.
            if looked.elapsed() > Duration::from_secs(2) {
                looked = Instant::now();
                if !file.exists() && self.app.places.state.exists() {
                    let _ = note();
                }
            }
            if self.pages.load(Relaxed) > 0 || self.busy.load(Relaxed) > 0 {
                self.last.store(now(), Relaxed);
            } else if now().saturating_sub(self.last.load(Relaxed)) > idle.as_secs() {
                self.forget(&file);
                return Ok(());
            }
        }
    }
    /// Takes the note away that leads here, but not one of a newer server for the same project.
    fn forget(&self, file: &Path) {
        self.app.drop_all_sent();
        if fs::read_to_string(file).is_ok_and(|t| t.contains(&self.key)) {
            let _ = fs::remove_file(file);
        }
    }

    fn talk(self: &Arc<Server>, mut stream: TcpStream) {
        http::patience(&stream, 60);
        let Ok(copy) = stream.try_clone() else { return };
        let mut from = BufReader::new(copy);
        loop {
            let r = match http::read(&mut from) {
                Ok(Some(r)) => r,
                Ok(None) => return,
                Err(status) => return drop(http::write(&mut stream, &Response::text(status, "Rowcomb can't read this request"), false)),
            };
            self.last.store(now(), Relaxed);
            let last = r.header("connection").eq_ignore_ascii_case("close");
            // It is in work until its answer has gone out.
            let busy = Counted::new(&self.busy);
            if self.ending.load(SeqCst) {
                let why = json!({"why": "Rowcomb is closing its pages, because it is updated or removed. Nothing was done"});
                return drop(http::write(&mut stream, &Response::json(503, &why), false));
            }
            match self.answer(&r) {
                Ok(answer) => {
                    if http::write(&mut stream, &answer, r.method == "HEAD").is_err() {
                        return;
                    }
                }
                // This one stays open and tells the page what happens.
                Err(Streams::News) => {
                    drop(busy);
                    return api::news(self, stream, r.query.get("db").map(String::as_str));
                }
                Err(Streams::Save(what, who)) => return api::save(&self.app, stream, &what, who),
            }
            drop(busy);
            if last {
                return;
            }
        }
    }

    /// Every request goes through here. The error means that the request asks for a stream, and may have it.
    fn answer(self: &Arc<Server>, r: &Request) -> Result<Response, Streams> {
        let no = |why: &str| Ok(Response::text(403, why));
        // A website can point its own name at this computer, but then its name stands here. The port can be another one through a tunnel.
        let host = r.header("host");
        let name = host.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map_or(host, |h| h.0);
        if !["127.0.0.1", "localhost", "[::1]"].contains(&name) {
            return no("Rowcomb only answers to 127.0.0.1 and localhost");
        }
        // Another call of Rowcomb by the same user.
        if r.path == "/link" || r.path == "/stop" {
            if r.method != "POST" || !same(r.header("x-rowcomb-key"), &self.key) || !r.header("origin").is_empty() {
                return no("This is only for Rowcomb itself");
            }
            if r.path == "/stop" {
                self.ending.store(true, SeqCst);
                return Ok(Response::json(200, &json!({"ending": true})));
            }
            let body: Value = serde_json::from_slice(&r.body).unwrap_or_default();
            let who = if body["person"] == true { Who::Person } else { Who::Somebody };
            return Ok(match self.link(who) {
                Ok(url) => Response::json(200, &json!({"url": url})),
                Err(why) => Response::text(500, &why),
            });
        }
        let cookie = format!("rowcomb-{}", self.port);
        if let Some(token) = r.path.strip_prefix("/open/") {
            // A link works once, so whoever finds it later in a history has nothing.
            let Some(who) = self.links.lock().unwrap().remove(token) else {
                return no("This link was used already. Run rowcomb again for a new one.");
            };
            let (Ok(session), Ok(page)) = (secret(), secret()) else { return Ok(Response::text(500, "No random numbers")) };
            self.sessions.lock().unwrap().insert(session.clone(), (page.clone(), who));
            let mut go = Response::text(303, "");
            // What stands after the # is never sent anywhere. The page keeps it for itself and takes it out of the address.
            go.more =
                vec![("Location", format!("/#{page}")), ("Set-Cookie", format!("{cookie}={session}; HttpOnly; SameSite=Strict; Path=/"))];
            return Ok(go);
        }
        let who = r.cookie(&cookie).and_then(|c| self.sessions.lock().unwrap().iter().find(|s| same(s.0, c)).map(|s| s.1.clone()));
        if let Some((_, kind, body)) = FILES.iter().find(|f| f.0 == r.path).filter(|_| ["GET", "HEAD"].contains(&r.method.as_str())) {
            if who.is_none() && r.path == "/" {
                return no("Open this page with the link that rowcomb prints. Run rowcomb in your project's folder.");
            }
            return Ok(Response::new(200, kind, *body));
        }
        let Some((page, who)) = who else { return no("Open this page with the link that rowcomb prints.") };
        // Our own page says so itself, and no other page can make it say so.
        let from = r.header("origin");
        let elsewhere =
            !from.is_empty() && from != format!("http://{host}") || !["", "same-origin", "none"].contains(&r.header("sec-fetch-site"));
        if elsewhere {
            return no("This came from another page");
        }
        // Browsers send a cookie to every port of this computer, so another program here can know it. It can't know this.
        let lost = "This page has lost its secret. Run rowcomb again in your project's folder for a new link.";
        if r.path == "/api/news" && r.method == "GET" {
            // A browser can't send a header with this one.
            return if r.query.get("page").is_some_and(|p| same(p, &page)) { Err(Streams::News) } else { no(lost) };
        }
        if !r.path.starts_with("/api/") {
            return Ok(Response::text(404, "There is nothing here"));
        }
        if r.method != "POST" || r.header("x-rowcomb").is_empty() {
            return no("Only Rowcomb's own page may ask this");
        }
        if !same(r.header("x-rowcomb"), &page) {
            return no(lost);
        }
        let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if r.path == "/api/save" {
            return Err(Streams::Save(body, who));
        }
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| api::answer(&self.app, &r.path["/api/".len()..], &body, who)));
        Ok(match done {
            Ok(Ok(json)) => Response::json(200, &json),
            Ok(Err(why)) => Response::json(400, &json!({"why": why})),
            Err(_) => Response::json(500, &json!({"why": "Rowcomb has a fault here. What you did before is safe"})),
        })
    }
}
