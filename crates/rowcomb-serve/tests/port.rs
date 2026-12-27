//! Any website and any program on this computer can knock at the port. None of them may get in.
use rowcomb_app::{App, data::Who};
use rowcomb_serve::Server;
use serde_json::Value;
use std::{
    fs,
    io::{Read as _, Write as _},
    net::TcpStream,
    sync::Arc,
    time::Duration,
};

struct Place {
    dir: tempfile::TempDir,
    server: Arc<Server>,
}
impl Place {
    /// A project with a production database, which nothing here ever reaches, and a server for it.
    fn new(idle: Duration) -> (Place, std::thread::JoinHandle<Result<(), String>>) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".env"), "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n").unwrap();
        let server = Server::new(app(&dir), Some(0)).unwrap();
        let run = {
            let s = server.clone();
            std::thread::spawn(move || s.run(idle))
        };
        let place = Place { dir, server };
        let file = place.dir.path().join("home/state/serve");
        while !fs::read_dir(&file).is_ok_and(|mut d| d.next().is_some()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        (place, run)
    }
    fn raw(&self, request: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.server.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let _ = s.write_all(request.as_bytes());
        // An answer that never ends is one as well, such as the news.
        let (mut said, mut part, start) = (vec![], [0; 4096], std::time::Instant::now());
        while let Ok(n) = s.read(&mut part)
            && n > 0
        {
            said.extend(&part[..n]);
            if start.elapsed().as_secs() > 5 {
                break;
            }
        }
        let said = String::from_utf8_lossy(&said).into_owned();
        (said.split(' ').nth(1).and_then(|n| n.parse().ok()).unwrap_or(0), said)
    }
    /// The same while the server may have gone already. Then there is no answer at all.
    fn try_send(&self, first: &str, headers: &[(&str, &str)], body: &str) -> Option<(u16, String)> {
        TcpStream::connect(("127.0.0.1", self.server.port)).ok()?;
        let lines: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let mut s = TcpStream::connect(("127.0.0.1", self.server.port)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
        let host = format!("127.0.0.1:{}", self.server.port);
        write!(s, "{first} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{lines}Content-Length: {}\r\n\r\n{body}", body.len()).ok()?;
        let mut said = String::new();
        let _ = s.read_to_string(&mut said);
        // Nothing at all means that the server never read it.
        if said.is_empty() { None } else { Some((said.split(' ').nth(1)?.parse().ok()?, said)) }
    }
    fn send(&self, first: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
        let host = format!("127.0.0.1:{}", self.server.port);
        let mut all = vec![("Host", host.as_str()), ("Connection", "close")];
        for h in headers {
            all.retain(|a| a.0 != h.0);
            all.push(*h);
        }
        let lines: String = all.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        self.raw(&format!("{first} HTTP/1.1\r\n{lines}Content-Length: {}\r\n\r\n{body}", body.len()))
    }
    /// Comes in through a link, as the page does, and returns its cookie and the secret of the page.
    fn enter(&self) -> (String, String) {
        let link = self.server.link(Who::Somebody).unwrap();
        let path = link.split_once(&format!(":{}", self.server.port)).unwrap().1.to_string();
        let (status, said) = self.send(&format!("GET {path}"), &[], "");
        assert_eq!(status, 303, "{said}");
        let cookie = said.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"), "{cookie}");
        assert_eq!(self.send(&format!("GET {path}"), &[], "").0, 403, "a link works once");
        let page = said.lines().find_map(|l| l.strip_prefix("Location: /#")).unwrap();
        assert!(page.len() == 64 && !cookie.contains(page), "{said}");
        (cookie.split(';').next().unwrap().to_string(), page.to_string())
    }
}
fn app(dir: &tempfile::TempDir) -> App {
    let shell = [("ROWCOMB_HOME".to_string(), dir.path().join("home").to_string_lossy().into_owned())];
    App::new(dir.path().to_path_buf(), shell.into_iter().collect()).unwrap()
}

#[test]
fn only_our_own_page_gets_in() {
    let (p, _) = Place::new(Duration::from_secs(600));
    let ((cookie, page), (_, other)) = (p.enter(), p.enter());
    let own = format!("http://127.0.0.1:{}", p.server.port);
    let good = [("Cookie", cookie.as_str()), ("Origin", own.as_str()), ("Sec-Fetch-Site", "same-origin"), ("X-Rowcomb", page.as_str())];
    let (status, said) = p.send("POST /api/start", &good, "{}");
    assert!(status == 200 && said.contains("db.orchard.example") && !said.contains("s3cret"), "{said}");
    assert_eq!(p.send("GET /", &[good[0]], "").0, 200);

    let with = |name: &'static str, value: &'static str| {
        good.iter().filter(|h| h.0 != name).copied().chain((!value.is_empty()).then_some((name, value))).collect::<Vec<_>>()
    };
    // To the browser, such a website is at home here: its name and its origin fit together, and only the name is wrong.
    let named = |host: &'static str, origin: &'static str| {
        let own = [("Host", host), ("Origin", origin)];
        good.iter().filter(|h| h.0 != "Origin").copied().chain(own).collect::<Vec<_>>()
    };
    for (what, first, headers) in [
        ("a website that points its own name here", "POST /api/start", named("evil.example", "http://evil.example")),
        ("the same with our port", "POST /api/start", named("evil.example:7692", "http://evil.example:7692")),
        ("a name that only begins like ours", "POST /api/start", named("127.0.0.1.evil.example", "http://127.0.0.1.evil.example")),
        ("a name with ours in front of an @", "POST /api/start", named("localhost:80@evil.example", "http://localhost:80@evil.example")),
        ("no host", "POST /api/start", named(" ", "http://")),
        ("the page, under another name", "GET /", named("evil.example", "http://evil.example")),
        ("another website", "POST /api/start", with("Origin", "https://evil.example")),
        ("a page without an origin of its own", "POST /api/start", with("Origin", "null")),
        ("a project's own page on another port", "POST /api/start", with("Origin", "http://127.0.0.1:3000")),
        ("the same, as the browser tells it", "POST /api/start", with("Sec-Fetch-Site", "same-site")),
        ("a link or a picture on another website", "POST /api/start", with("Sec-Fetch-Site", "cross-site")),
        ("nobody", "POST /api/start", with("Cookie", "")),
        ("somebody who guesses", "POST /api/start", with("Cookie", "rowcomb-1=00; rowcomb=1")),
        ("a form, which can't set our header", "POST /api/start", with("X-Rowcomb", "")),
        // Every program at 127.0.0.1 that the user opens in the same browser gets the cookie, and it can write any header.
        ("another program with our cookie", "POST /api/start", vec![good[0], ("X-Rowcomb", "page")]),
        ("the same, with an origin that it made up", "POST /api/start", with("X-Rowcomb", "page")),
        ("the same, with the secret of another page", "POST /api/start", vec![good[0], ("X-Rowcomb", other.as_str())]),
        ("the news, for another program with our cookie", "GET /api/news", vec![good[0]]),
        ("the news, with a secret at the wrong place", "GET /api/news?page=0", good.to_vec()),
        ("an address in a picture", "GET /api/start", good.to_vec()),
        ("the news, for another website", "GET /api/news", with("Origin", "https://evil.example")),
        ("the news, for nobody", "GET /api/news", with("Cookie", "")),
        ("the page itself, for nobody", "GET /", vec![]),
        ("a link that was never given", "GET /open/0000", vec![]),
        ("a new link, for the page", "POST /link", good.to_vec()),
        ("a new link, with a wrong key", "POST /link", vec![("X-Rowcomb-Key", "00")]),
    ] {
        let (status, said) = p.send(first, &headers, "{}");
        assert_eq!(status, 403, "{what}: {said}");
        assert!(!said.contains("orchard"), "{what}: {said}");
        assert!(!said.to_lowercase().contains("access-control-allow"), "{what}: {said}");
    }
    // The key in the file opens a new link, but not for something that comes from a browser.
    let file = fs::read_dir(p.dir.path().join("home/state/serve")).unwrap().next().unwrap().unwrap().path();
    let key = serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap()["key"].as_str().unwrap().to_string();
    assert_eq!(p.send("POST /link", &[("X-Rowcomb-Key", &key)], "{}").0, 200);
    assert_eq!(p.send("POST /link", &[("X-Rowcomb-Key", &key), ("Origin", &own)], "{}").0, 403);
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
}

#[test]
fn what_nobody_understands_is_refused() {
    let (p, _) = Place::new(Duration::from_secs(600));
    let (cookie, page) = p.enter();
    let head = format!("Host: 127.0.0.1:{}\r\nCookie: {cookie}\r\nX-Rowcomb: {page}\r\n", p.server.port);
    for (status, request) in [
        (400, "rubbish\r\n\r\n".to_string()),
        (400, format!("POST /api/start HTTP/1.1\r\n{head}Host: evil.example\r\n\r\n")),
        (400, format!("POST /api/start HTTP/1.1\r\n{head}Content-Length: 2\r\nContent-Length: 0\r\n\r\n{{}}")),
        (400, format!("POST /api/start HTTP/1.1\r\n{head}Content-Length: -1\r\n\r\n")),
        (411, format!("POST /api/start HTTP/1.1\r\n{head}Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n")),
        (413, format!("POST /api/start HTTP/1.1\r\n{head}Content-Length: 99999999\r\n\r\n")),
        (431, format!("GET / HTTP/1.1\r\n{head}X: {}\r\n\r\n", "x".repeat(20_000))),
        (404, format!("GET /../../etc/passwd HTTP/1.1\r\n{head}Connection: close\r\n\r\n")),
        (404, format!("GET /.env HTTP/1.1\r\n{head}Connection: close\r\n\r\n")),
    ] {
        let (got, said) = p.raw(&request);
        assert_eq!(got, status, "{}: {said}", &request[..request.len().min(200)]);
    }
    // And it is still there afterwards.
    assert_eq!(p.send("GET /", &[("Cookie", &cookie)], "").0, 200);
}

#[test]
fn the_page_loads_nothing_from_elsewhere() {
    let (p, _) = Place::new(Duration::from_secs(600));
    let (cookie, _) = p.enter();
    for path in ["/", "/app.js", "/style.css", "/icon.svg"] {
        let (status, said) = p.send(&format!("GET {path}"), &[("Cookie", &cookie)], "");
        assert_eq!(status, 200, "{path}");
        for rule in [
            "default-src 'none'",
            "script-src 'self';",
            "connect-src 'self'",
            "frame-ancestors 'none'",
            "form-action 'none'",
            "nosniff",
            "no-referrer",
            "Cache-Control: no-store",
        ] {
            assert!(said.contains(rule), "{path} lacks {rule}");
        }
        let body = said.split_once("\r\n\r\n").unwrap().1.replace("http://www.w3.org/", "");
        assert!(!body.contains("http://") && !body.contains("https://"), "{path} names another address");
    }
}

/// An agent may be able to press buttons on the page.
#[test]
fn the_page_can_make_a_label_stricter_and_not_looser() {
    let (p, _) = Place::new(Duration::from_secs(600));
    let (cookie, page) = p.enter();
    let ask = |what: &str, body: &str| p.send(&format!("POST /api/{what}"), &[("Cookie", &cookie), ("X-Rowcomb", &page)], body);
    assert_eq!(ask("label", r#"{"database":"orchard","label":"production"}"#).0, 200);
    for label in ["staging", "development", "local", "none"] {
        let (status, said) = ask("label", &format!(r#"{{"database":"orchard","label":"{label}"}}"#));
        assert!(status == 400, "{label}: {said}");
    }
    for (what, body) in [
        ("allow-rows", r#"{"database":"orchard"}"#),
        ("forget", r#"{"database":"orchard"}"#),
        ("guard", r#"{"command":"ls"}"#),
        ("rows", r#"{"database":"orchard","table":"people"}"#),
        ("ask", r#"{"database":"orchard","question":"select 1"}"#),
        ("checkpoint", r#"{"database":"orchard"}"#),
        ("rollback", r#"{"database":"orchard","since":"1","seen":"1"}"#),
        ("edit", r#"{"database":"orchard","table":"people","edits":[{"what":"remove","key":["1"]}]}"#),
        ("try", r#"{"database":"orchard","statement":"delete from people"}"#),
        ("change", r#"{"database":"orchard","statement":"delete from people"}"#),
        ("take-back", r#"{"database":"orchard","table":"people","since":"1","keys":[["1"]]}"#),
    ] {
        let (status, said) = ask(what, body);
        assert_eq!(status, 400, "{what}: {said}");
        if ["edit", "try", "change"].contains(&what) {
            assert!(said.contains("Only you can change it, in your own terminal"), "{what}: {said}");
        }
    }
    let labels = app(&p.dir).list().unwrap().text;
    assert!(labels.contains("production"), "{labels}");
}

#[test]
fn it_ends_when_nobody_needs_it() {
    let (p, run) = Place::new(Duration::from_secs(1));
    let (cookie, page) = p.enter();
    // A page that is open keeps it going.
    let mut news = TcpStream::connect(("127.0.0.1", p.server.port)).unwrap();
    write!(news, "GET /api/news?page={page} HTTP/1.1\r\nHost: localhost:{}\r\nCookie: {cookie}\r\n\r\n", p.server.port).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert!(!run.is_finished());
    assert!(Server::running(&app(&p.dir), Who::Somebody).is_some_and(|l| l.contains("/open/")));
    drop(news);
    let start = std::time::Instant::now();
    while !run.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(20), "it goes on although nobody is there");
        std::thread::sleep(Duration::from_millis(50));
    }
    run.join().unwrap().unwrap();
    assert!(Server::running(&app(&p.dir), Who::Somebody).is_none());
    assert_eq!(fs::read_dir(p.dir.path().join("home/state/serve")).unwrap().count(), 0);
}

/// Only Rowcomb itself may end the server, and what is in the note about it leads nowhere afterwards.
#[test]
fn it_ends_when_rowcomb_says_so_and_for_nobody_else() {
    let (p, run) = Place::new(Duration::from_secs(600));
    let (cookie, page) = p.enter();
    for headers in [vec![], vec![("Cookie", cookie.as_str()), ("X-Rowcomb", page.as_str())], vec![("X-Rowcomb-Key", "0000")]] {
        assert_eq!(p.send("POST /stop", &headers, "{}").0, 403, "{headers:?}");
    }
    assert!(!run.is_finished());
    let app = app(&p.dir);
    assert_eq!(Server::stop_all(&app), (1, 0));
    run.join().unwrap().unwrap();
    assert!(Server::running(&app, Who::Somebody).is_none());
    assert_eq!(fs::read_dir(p.dir.path().join("home/state/serve")).unwrap().count(), 0);
    assert_eq!(Server::stop_all(&app), (0, 0), "nothing is left to end");
}

/// After an update, the page comes from the new program and not from one that still runs.
#[test]
fn a_server_of_another_version_ends_and_is_not_used() {
    let (p, run) = Place::new(Duration::from_secs(600));
    let app = app(&p.dir);
    assert!(Server::running(&app, Who::Somebody).is_some());
    let note = fs::read_dir(p.dir.path().join("home/state/serve")).unwrap().next().unwrap().unwrap().path();
    let text = fs::read_to_string(&note).unwrap();
    fs::write(&note, text.replace(env!("CARGO_PKG_VERSION"), "0.0.1")).unwrap();
    assert!(Server::running(&app, Who::Somebody).is_none());
    run.join().unwrap().unwrap();
    // A note that leads nowhere goes as well.
    fs::write(&note, r#"{"port": 1, "key": "x", "version": "0.0.1"}"#).unwrap();
    assert!(Server::running(&app, Who::Somebody).is_none() && !note.exists());
}

/// Whoever is told that something was done must be right, also in the moment in which the server ends.
#[test]
fn what_is_in_work_gets_its_answer_before_the_server_ends() {
    for _ in 0..6 {
        let (p, run) = Place::new(Duration::from_secs(600));
        let (cookie, page) = p.enter();
        let app = app(&p.dir);
        let p = &p;
        std::thread::scope(|s| {
            let asking: Vec<_> = (0..8)
                .map(|_| {
                    let headers = [("Cookie", cookie.as_str()), ("X-Rowcomb", page.as_str())];
                    s.spawn(move || p.try_send("POST /api/start", &headers, "{}"))
                })
                .collect();
            std::thread::sleep(Duration::from_millis(2));
            assert_eq!(Server::stop_all(&app), (1, 0));
            for a in asking {
                // Too late for the port, or a whole answer, or a clear no. Never half of one.
                if let Some((status, said)) = a.join().unwrap() {
                    assert!([200, 503].contains(&status), "{said}");
                    let body = said.split_once("\r\n\r\n").unwrap().1;
                    assert!(serde_json::from_str::<Value>(body).is_ok(), "{status} was cut off: {body}");
                }
            }
        });
        run.join().unwrap().unwrap();
    }
}

/// The first version deletes the note of its successor when it ends.
#[test]
fn a_note_that_somebody_took_away_comes_back() {
    let (p, _run) = Place::new(Duration::from_secs(600));
    let app = app(&p.dir);
    let note = fs::read_dir(p.dir.path().join("home/state/serve")).unwrap().next().unwrap().unwrap().path();
    fs::remove_file(&note).unwrap();
    let start = std::time::Instant::now();
    while Server::running(&app, Who::Somebody).is_none() {
        assert!(start.elapsed().as_secs() < 10, "the note never came back");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(Server::stop_all(&app), (1, 0));
}
