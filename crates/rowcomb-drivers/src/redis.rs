//! Redis and Valkey: keys with values of many kinds, and maybe a time when they end.
//!
//! All keys of a database together are one table called `keys`, with the columns `key`, `kind`, `expires` and `value`. So they fit beside
//! other tables, and the memory works without knowing about them. A value is written as people know it from JSON. A kind that has no such
//! form, like a stream, is kept as the bytes in which the server itself would hand it over.
mod reply;

use crate::{
    Back, Column, Counter, Do, Driver, Edit, Feed, How, Keep, Object, Piece, Pieces, Result, Rights, Rows, Run, Scope, Table, Take, Way,
    Window, edit, lines,
    wire::{Need, Wire},
};
use reply::{Reply, words};
use rowcomb_reach::address::Address;
use serde_json::Value;
use std::{
    collections::HashSet,
    io::{BufReader, Write as _},
    time::{Duration, Instant},
};

const COLUMNS: [&str; 4] = ["key", "kind", "expires", "value"];
/// A key that ends this soon counts as gone. It could go at any moment while two states are compared.
const SOON: i64 = 10_000;
/// Up to this many keys are watched while they are rolled back, so that nobody can change one in between.
const WATCHED: usize = 20_000;

pub struct Redis {
    wire: BufReader<Wire>,
    broken: bool,
    /// Whether the last look at some keys showed only the beginning of a value.
    cut: bool,
    version: (u32, u32),
    /// The names of all keys, sorted, and when they were read.
    names: Option<(Instant, String, Vec<Vec<u8>>)>,
    /// The server's time in milliseconds, at the moment that a comparison is about.
    moment: i64,
    half: bool,
}

/// Bytes as text. What isn't text, or looks as if it weren't, becomes `\x` and its bytes.
fn plain(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) if !s.starts_with("\\x") => s.to_string(),
        _ => format!("\\x{}", b.iter().map(|b| format!("{b:02x}")).collect::<String>()),
    }
}
fn bytes(s: &str) -> Vec<u8> {
    let hex = s.strip_prefix("\\x").filter(|h| h.len().is_multiple_of(2) && h.bytes().all(|b| b.is_ascii_hexdigit()));
    match hex {
        Some(h) => (0..h.len()).step_by(2).filter_map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect(),
        None => s.as_bytes().to_vec(),
    }
}
/// A time as people read it, in UTC and with its milliseconds.
pub(crate) fn clock(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Howard Hinnant's way from days to a date, with years that begin in March.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{:03}", rest / 3_600_000, rest / 60_000 % 60, rest / 1000 % 60, rest % 1000)
}
pub(crate) fn unclock(text: &str) -> Option<i64> {
    let n: Vec<i64> = text.split(['-', ' ', ':', '.']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [y, m, d, h, min, s, ms] = n[..] else { return None };
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(((days * 24 + h) * 60 + min) * 60_000 + s * 1000 + ms)
}

impl Redis {
    pub fn connect(address: &Address, way: &Way) -> Result<Redis> {
        let (user, password) = address.login();
        let set = |n: &str| way.shell.get(n).filter(|v| !v.is_empty()).cloned();
        let password = password.or_else(|| way.password.clone()).map(|p| p.reveal().to_string()).or_else(|| set("REDISCLI_AUTH"));
        let wants = ["rediss:", "valkeys:"].iter().any(|s| address.whole.reveal().to_ascii_lowercase().starts_with(s));
        let (mut wire, need) = Wire::open(address, way, &["/var/run/redis/redis-server.sock", "/tmp/redis.sock"])?;
        wire.patience(Some(Duration::from_secs(15)));
        if wants {
            // On this computer, any certificate is better than none.
            let own = if need == Need::No { Way { safe: true, ..way.clone() } } else { way.clone() };
            wire.secure(address, &own, address.setting("ssl_ca_certs").as_deref())?;
        } else if need == Need::Yes {
            // Here the address decides alone. The server can't offer encryption on the same port.
            return Err(Wire::is_open(way) + ". An address with encryption begins with rediss://");
        }
        let mut r = Redis {
            wire: BufReader::with_capacity(64 << 10, wire),
            broken: false,
            cut: false,
            version: (0, 0),
            names: None,
            moment: 0,
            half: false,
        };
        if let Some(p) = &password {
            let mut c: Vec<&[u8]> = vec![b"AUTH"];
            if let Some(u) = user.as_deref().filter(|u| !u.is_empty()) {
                c.push(u.as_bytes());
            }
            c.push(p.as_bytes());
            r.ask_one(&c)?;
        }
        // The newer way to answer tells a map from a list. Servers before version 6 don't know it.
        let hello = r.ask_one(&[b"HELLO", b"3"]);
        if hello.as_ref().is_err_and(|e| e.contains("NOAUTH")) {
            return Err("It needs a password".into());
        }
        if !["", "0"].contains(&address.database.as_str()) {
            r.ask_one(&[b"SELECT", address.database.as_bytes()])?;
        }
        let about = r.info("server")?;
        let version = about.iter().find(|l| l.0 == "redis_version").map(|l| l.1.clone()).unwrap_or_default();
        let mut parts = version.split('.').map(|p| p.parse().unwrap_or(0));
        r.version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        r.wire.get_ref().patience(Some(Duration::from_secs(60)));
        Ok(r)
    }

    /// Sends several commands and reads as many answers. An answer can be an error of its own.
    fn send(&mut self, all: &[Vec<Vec<u8>>]) -> Result<Vec<Reply>> {
        let mut out = vec![];
        for c in all {
            out.extend_from_slice(format!("*{}\r\n", c.len()).as_bytes());
            for part in c {
                out.extend_from_slice(format!("${}\r\n", part.len()).as_bytes());
                out.extend_from_slice(part);
                out.extend_from_slice(b"\r\n");
            }
        }
        // Whatever goes wrong in between, nobody would know any more which answer belongs to what.
        self.broken = true;
        let lost = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "It took too long and was stopped".to_string(),
            _ => format!("The connection to the server broke: {e}"),
        };
        let to = self.wire.get_mut();
        to.write_all(&out).and_then(|_| to.flush()).map_err(lost)?;
        let answers = all.iter().map(|_| Reply::read(&mut self.wire, 0)).collect::<std::io::Result<Vec<_>>>().map_err(lost)?;
        self.broken = false;
        Ok(answers)
    }
    fn ask_one(&mut self, c: &[&[u8]]) -> Result<Reply> {
        let mut all = self.send(&[c.iter().map(|p| p.to_vec()).collect()])?;
        all.pop().unwrap_or(Reply::Null).good()
    }
    fn info(&mut self, part: &str) -> Result<Vec<(String, String)>> {
        let text = String::from_utf8_lossy(&self.ask_one(&[b"INFO", part.as_bytes()])?.bytes()).into_owned();
        Ok(text.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.to_string(), v.trim().to_string())).collect())
    }
    fn time(&mut self) -> Result<i64> {
        let t = self.ask_one(&[b"TIME"])?.list();
        let n = |i: usize| t.get(i).and_then(|r| String::from_utf8_lossy(&r.bytes()).parse::<i64>().ok()).unwrap_or(0);
        Ok(n(0) * 1000 + n(1) / 1000)
    }

    /// Different when somebody has written something, in any of the server's databases.
    fn state(&mut self) -> Result<String> {
        let all = self.info("persistence")?;
        let of = |n: &str| all.iter().find(|l| l.0 == n).map(|l| l.1.clone()).unwrap_or_default();
        Ok(format!("{} {}", of("rdb_changes_since_last_save"), of("rdb_last_save_time")))
    }

    /// All names of keys, sorted. A window needs them, because the server hands them out in no order at all.
    fn names(&mut self) -> Result<Vec<Vec<u8>>> {
        let state = self.state()?;
        if let Some((when, then, all)) = &self.names
            && *then == state
            && when.elapsed() < Duration::from_secs(30)
        {
            return Ok(all.clone());
        }
        let (mut at, mut all) = (b"0".to_vec(), HashSet::new());
        loop {
            let found = self.ask_one(&[b"SCAN", &at, b"COUNT", b"2000"])?.list();
            let [next, some] = <[Reply; 2]>::try_from(found).map_err(|_| "The server lists its keys in a way that Rowcomb doesn't know")?;
            all.extend(some.list().into_iter().map(|k| k.bytes()));
            at = next.bytes();
            if at == b"0" {
                break;
            }
        }
        let mut all: Vec<Vec<u8>> = all.into_iter().collect();
        all.sort_unstable();
        self.names = Some((Instant::now(), state, all.clone()));
        Ok(all)
    }

    /// Everything about some keys. One that is gone by now is `None`. Without `whole`, only the beginning of a long value is read.
    fn details(&mut self, keys: &[Vec<u8>], whole: bool) -> Result<Vec<Option<[Option<String>; 4]>>> {
        let c = |parts: &[&[u8]]| parts.iter().map(|p| p.to_vec()).collect::<Vec<_>>();
        let exact = self.version >= (7, 0);
        let first: Vec<_> =
            keys.iter().flat_map(|k| [c(&[b"TYPE", k]), c(&[if exact { b"PEXPIRETIME".as_slice() } else { b"PTTL" }, k])]).collect();
        let first = self.send(&first)?;
        let kinds: Vec<String> = first.iter().step_by(2).map(|r| String::from_utf8_lossy(&r.bytes()).into_owned()).collect();
        let ask = |(k, kind): (&Vec<u8>, &String)| match (kind.as_str(), whole) {
            ("none", _) => c(&[b"PING"]),
            ("string", true) => c(&[b"GET", k]),
            ("string", false) => c(&[b"GETRANGE", k, b"0", b"20000"]),
            ("list", _) => c(&[b"LRANGE", k, b"0", if whole { b"-1".as_slice() } else { b"199" }]),
            ("set", true) => c(&[b"SMEMBERS", k]),
            ("set", false) => c(&[b"SRANDMEMBER", k, b"200"]),
            ("hash", true) => c(&[b"HGETALL", k]),
            ("hash", false) => c(&[b"HSCAN", k, b"0", b"COUNT", b"200"]),
            ("zset", _) => c(&[b"ZRANGE", k, b"0", if whole { b"-1".as_slice() } else { b"199" }, b"WITHSCORES"]),
            ("ReJSON-RL", _) => c(&[b"JSON.GET", k]),
            ("stream", false) => c(&[b"XRANGE", k, b"-", b"+", b"COUNT", b"50"]),
            _ => c(&[b"DUMP", k]),
        };
        let second: Vec<_> = keys.iter().zip(&kinds).map(ask).collect();
        let second = self.send(&second)?;
        let now = if exact { 0 } else { self.time()? };
        let mut all = vec![];
        for (i, (kind, value)) in kinds.iter().zip(second).enumerate() {
            if kind == "none" || matches!(value, Reply::Null) {
                all.push(None);
                continue;
            }
            // Somebody has put another kind of value there in the meantime. The next look will see it.
            let Ok(value) = value.good() else {
                all.push(None);
                continue;
            };
            let expires = match &first[i * 2 + 1] {
                Reply::Number(n) if *n > 0 => Some(clock(if exact { *n } else { now + n })),
                _ => None,
            };
            if !whole {
                let v = value.clone();
                self.cut |= match kind.as_str() {
                    "string" => v.bytes().len() > 20_000,
                    "list" | "set" => v.list().len() >= 200,
                    "zset" => v.pairs().len() >= 200,
                    "stream" => v.list().len() >= 50,
                    "hash" => v.list().first().is_some_and(|next| next.clone().bytes() != b"0"),
                    _ => false,
                };
            }
            let texts = |v: Vec<Reply>| Value::Array(v.iter().map(|r| Value::String(plain(&r.bytes()))).collect());
            let text = match kind.as_str() {
                "string" => plain(&value.bytes()),
                "list" => texts(value.list()).to_string(),
                "set" => {
                    let mut all: Vec<String> = value.list().iter().map(|r| plain(&r.bytes())).collect();
                    all.sort_unstable();
                    Value::from(all).to_string()
                }
                "hash" => {
                    // A part of a hash comes with a place to go on from.
                    let value = if whole { value } else { value.list().pop().unwrap_or(Reply::Null) };
                    let pairs = value.pairs().into_iter().map(|(k, v)| (plain(&k.bytes()), Value::String(plain(&v.bytes()))));
                    // The map sorts its names, because a hash has no order.
                    Value::Object(pairs.collect::<std::collections::BTreeMap<_, _>>().into_iter().collect()).to_string()
                }
                "zset" => {
                    Value::Array(value.pairs().into_iter().map(|(k, v)| Value::from(vec![plain(&k.bytes()), plain(&v.bytes())])).collect())
                        .to_string()
                }
                "ReJSON-RL" => plain(&value.bytes()),
                "stream" if !whole => value.json().to_string(),
                _ => format!("\\x{}", value.bytes().iter().map(|b| format!("{b:02x}")).collect::<String>()),
            };
            all.push(Some([Some(plain(&keys[i])), Some(kind.clone()), expires, Some(text)]));
        }
        Ok(all)
    }

    /// The commands that make a key as it was.
    fn make(line: &[u8]) -> Result<Vec<Vec<Vec<u8>>>> {
        let v = lines::texts(line);
        let [Some(key), Some(kind), expires, Some(value)] = &v[..] else { return Err("A key in the checkpoint can't be read".into()) };
        let k = bytes(key);
        let odd = |_| format!("The value of the key {key} in the checkpoint can't be read");
        let mut all = vec![vec![b"DEL".to_vec(), k.clone()]];
        let mut parts = |verb: &str, items: Vec<Vec<u8>>, each: usize| {
            for some in items.chunks(each * 500) {
                all.push([verb.as_bytes().to_vec(), k.clone()].into_iter().chain(some.iter().cloned()).collect());
            }
        };
        match kind.as_str() {
            "string" => parts("SET", vec![bytes(value)], 1),
            "list" | "set" => {
                let items: Vec<String> = serde_json::from_str(value).map_err(odd)?;
                parts(if kind == "list" { "RPUSH" } else { "SADD" }, items.iter().map(|i| bytes(i)).collect(), 1);
            }
            "hash" => {
                let items: std::collections::BTreeMap<String, String> = serde_json::from_str(value).map_err(odd)?;
                parts("HSET", items.iter().flat_map(|(f, v)| [bytes(f), bytes(v)]).collect(), 2);
            }
            "zset" => {
                let items: Vec<(String, String)> = serde_json::from_str(value).map_err(odd)?;
                parts("ZADD", items.iter().flat_map(|(m, s)| [s.clone().into_bytes(), bytes(m)]).collect(), 2);
            }
            "ReJSON-RL" => parts("JSON.SET", vec![b"$".to_vec(), bytes(value)], 2),
            _ => parts("RESTORE", vec![b"0".to_vec(), bytes(value)], 2),
        }
        if let Some(ms) = expires.as_ref().and_then(|e| unclock(e)) {
            all.push(vec![b"PEXPIREAT".to_vec(), k, ms.to_string().into_bytes()]);
        }
        Ok(all)
    }

    /// Gives up a change before anything is written.
    fn leave(&mut self, why: &str) -> Result<()> {
        self.ask_one(&[b"UNWATCH"])?;
        Err(why.into())
    }

    fn ends_soon(&self, expires: Option<&str>) -> bool {
        expires.and_then(unclock).is_some_and(|e| e < self.moment + SOON)
    }
}

impl Keep for Redis {
    fn identity(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn tables(&mut self) -> Result<Vec<Table>> {
        let n = match self.ask_one(&[b"DBSIZE"])? {
            Reply::Number(n) => n,
            _ => 0,
        };
        let column =
            |n: &&str| Column { name: n.to_string(), kind: "text".into(), nullable: *n == "expires", default: None, generated: false };
        // How much this database takes alone isn't known, only the whole server.
        let bytes = self.info("memory")?.iter().find(|l| l.0 == "used_memory_dataset").and_then(|l| l.1.parse().ok()).unwrap_or(0);
        Ok(vec![Table {
            schema: String::new(),
            name: "keys".into(),
            kind: "keys".into(),
            columns: COLUMNS.iter().map(column).collect(),
            key: vec!["key".into()],
            links: vec![],
            rows: Some(n),
            bytes: if n == 0 { 0 } else { bytes },
        }])
    }
    fn objects(&mut self) -> Result<Vec<Object>> {
        Ok(vec![])
    }
    fn counters(&mut self) -> Result<Vec<Counter>> {
        Ok(vec![])
    }
    /// The server can't hold still. What changes while it is read can be seen in either state.
    fn hold_still(&mut self) -> Result<()> {
        if self.version < (7, 0) {
            return Err("Before version 7, Redis doesn't tell when exactly a key ends, so Rowcomb can't remember it".into());
        }
        self.moment = self.time()?;
        self.names = None;
        Ok(())
    }
    fn rest(&mut self) -> Result<()> {
        self.half = false;
        self.names = None;
        self.ask_one(&[b"UNWATCH"]).map(|_| ())
    }
    fn mark(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    fn sign(&mut self, _: &Table) -> Result<String> {
        Ok(String::new())
    }
    fn count(&mut self, _: &Table, _: Option<&str>) -> Result<(u64, u64)> {
        Ok((self.names()?.len() as u64, 0))
    }
    fn lines(&mut self, _: &Table, columns: &[&str], _: Option<&str>, take: Take) -> Result<()> {
        let which: Vec<usize> = columns.iter().filter_map(|c| COLUMNS.iter().position(|x| x == c)).collect();
        let names = self.names()?;
        let mut line = vec![];
        for some in names.chunks(500) {
            for one in self.details(some, true)?.into_iter().flatten().filter(|d| !self.ends_soon(d[2].as_deref())) {
                line.clear();
                for (i, w) in which.iter().enumerate() {
                    if i > 0 {
                        line.push(b'\t');
                    }
                    match &one[*w] {
                        Some(v) => lines::push(&mut line, v.as_bytes()),
                        None => line.extend_from_slice(b"\\N"),
                    }
                }
                take(&line)?;
            }
        }
        Ok(())
    }
    fn is_over(&self, line: &[u8]) -> bool {
        lines::texts(line).get(2).is_some_and(|e| self.ends_soon(e.as_deref()))
    }
    fn is_half_done(&self) -> bool {
        self.half
    }

    fn begin(&mut self, _: &[Table]) -> Result<()> {
        self.half = false;
        self.hold_still()?;
        let names = self.names()?;
        if names.len() <= WATCHED {
            for some in names.chunks(1000) {
                let c: Vec<Vec<u8>> = [b"WATCH".to_vec()].into_iter().chain(some.iter().cloned()).collect();
                self.send(&[c])?;
            }
        }
        Ok(())
    }
    fn put_back(&mut self, plan: &[Back], _: &[Table], _: &[Object], _: Scope, feed: Feed) -> Result<Vec<Table>> {
        let mut all: Vec<Vec<Vec<u8>>> = vec![vec![b"MULTI".to_vec()]];
        for b in plan {
            match &b.how {
                How::Whole { .. } => {
                    all.push(vec![b"FLUSHDB".to_vec()]);
                    feed(&b.table, &mut |line| {
                        if !self.is_over(line) {
                            all.extend(Redis::make(line)?);
                        }
                        Ok(())
                    })?;
                }
                How::Rows { remove, change, add } => {
                    let key = |l: &Vec<u8>| lines::texts(l).into_iter().next().flatten().map(|k| vec![b"DEL".to_vec(), bytes(&k)]);
                    all.extend(remove.iter().filter_map(key));
                    for line in change.iter().chain(add) {
                        all.extend(Redis::make(line)?);
                    }
                }
            }
        }
        all.push(vec![b"EXEC".to_vec()]);
        self.names = None;
        let said = self.send(&all)?.pop().unwrap_or(Reply::Null);
        match said.good() {
            Ok(Reply::Null) => {
                return Err("Somebody changed something since you looked, so nothing was rolled back. Look at the changes again".into());
            }
            Ok(done) => {
                // The server does everything in one step, and then there is no way to take it back.
                self.half = true;
                for r in done.list() {
                    r.good()?;
                }
            }
            Err(why) => return Err(why),
        }
        Ok(vec![])
    }
    fn set_counters(&mut self, _: &[Counter]) -> Result<()> {
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        self.half = false;
        self.names = None;
        Ok(())
    }
}

impl Redis {
    /// The names for which a window is meant, sorted.
    fn wanted(&mut self, w: &Window) -> Result<Vec<Vec<u8>>> {
        let mut names = self.names()?;
        if let Some(f) = w.find.as_ref().filter(|f| !f.is_empty()) {
            let f = f.to_lowercase();
            names.retain(|n| plain(n).to_lowercase().contains(&f));
        }
        // Not taken apart in any way: a name can end with a space, and with a semicolon.
        if let Some(pattern) = w.filter.as_ref().filter(|f| !f.is_empty()) {
            names.retain(|n| like(pattern.as_bytes(), n));
        }
        Ok(names)
    }
}

/// Whether a letter is one of those in brackets, and where the brackets end. Without an end, they go on to the end of the pattern.
fn one_of(set: &[u8], c: u8) -> (bool, usize) {
    let not = set.first() == Some(&b'^');
    let (mut i, mut found) = (usize::from(not), false);
    while i < set.len() && set[i] != b']' {
        if set[i] == b'\\' && i + 1 < set.len() {
            found |= set[i + 1] == c;
            i += 2;
        } else if i + 2 < set.len() && set[i + 1] == b'-' {
            found |= set[i].min(set[i + 2]) <= c && c <= set[i].max(set[i + 2]);
            i += 3;
        } else {
            found |= set[i] == c;
            i += 1;
        }
    }
    (found != not, (i + 1).min(set.len()))
}

/// Whether a name fits a pattern as `KEYS` and `SCAN` understand it: `*`, `?`, `[ab]`, `[^a]`, `[a-c]`, and a backslash in front of what
/// is meant as it stands.
fn like(pattern: &[u8], name: &[u8]) -> bool {
    // Where the last star stood, and how much of the name it has taken so far. More than the last one is never needed.
    let (mut p, mut n, mut star) = (0, 0, None);
    loop {
        let one = match pattern.get(p) {
            Some(b'*') => {
                star = Some((p + 1, n));
                p += 1;
                continue;
            }
            None if n == name.len() => return true,
            None => None,
            Some(b'?') => (n < name.len()).then_some(p + 1),
            Some(b'[') => match name.get(n) {
                Some(c) => {
                    let (fits, end) = one_of(&pattern[p + 1..], *c);
                    fits.then_some(p + 1 + end)
                }
                None => None,
            },
            Some(b'\\') if p + 1 < pattern.len() => (name.get(n) == Some(&pattern[p + 1])).then_some(p + 2),
            Some(c) => (name.get(n) == Some(c)).then_some(p + 1),
        };
        match (one, star) {
            (Some(next), _) => (p, n) = (next, n + 1),
            (None, Some((after, from))) if from < name.len() => {
                star = Some((after, from + 1));
                (p, n) = (after, from + 1);
            }
            _ => return false,
        }
    }
}

impl Driver for Redis {
    fn server(&mut self) -> Result<String> {
        let about = self.info("server")?;
        let of = |n: &str| about.iter().find(|a| a.0 == n).map(|a| a.1.clone());
        Ok(of("valkey_version").map_or_else(|| format!("Redis {}", of("redis_version").unwrap_or_default()), |v| format!("Valkey {v}")))
    }
    fn rights(&mut self, _: &[Table]) -> Result<Option<Rights>> {
        let Ok(me) = self.ask_one(&[b"ACL", b"WHOAMI"]).map(|r| r.bytes()) else { return Ok(None) };
        // The server tells whether a command would be allowed, without running it. Most logins may not ask that.
        let mut may = |c: &[&[u8]]| {
            let said = self.ask_one(&[&[&b"ACL"[..], b"DRYRUN", &me], c].concat()).ok()?.bytes();
            Some(said.eq_ignore_ascii_case(b"OK"))
        };
        let (Some(reads), Some(changes)) = (may(&[b"GET", b"rowcomb"]), may(&[b"SET", b"rowcomb", b"1"])) else { return Ok(None) };
        let login = Some(String::from_utf8_lossy(&me).into_owned());
        Ok(Some(Rights { login, all: false, tables: 1, reads: reads as usize, changes: changes as usize }))
    }
    fn matching(&mut self, _: &Table, w: &Window) -> Result<u64> {
        Ok(self.wanted(w)?.len() as u64)
    }
    fn rows(&mut self, t: &Table, w: &Window) -> Result<Rows> {
        let falling = match &w.sort {
            Some((c, falling)) if c == "key" => *falling,
            Some(_) => return Err("Keys can only be sorted by their name".into()),
            None => false,
        };
        let mut names = self.wanted(w)?;
        if falling {
            names.reverse();
        }
        let (from, to) = match (&w.after.first(), w.sort.is_some(), w.back) {
            (Some(n), true, _) => (n.parse().unwrap_or(0).min(names.len()), names.len()),
            (Some(k), false, false) => (names.partition_point(|n| *n <= bytes(k)), names.len()),
            (Some(k), false, true) => (0, names.partition_point(|n| *n < bytes(k))),
            (None, ..) => (0, names.len()),
        };
        let some = &names[from.min(to)..to];
        let more = some.len() > w.limit;
        let some = if w.back { &some[some.len().saturating_sub(w.limit)..] } else { &some[..some.len().min(w.limit)] };
        self.cut = false;
        let rows = self.details(some, false)?.into_iter().flatten().map(|d| d.to_vec()).collect();
        Ok(Rows {
            columns: COLUMNS.map(String::from).to_vec(),
            kinds: t.columns.iter().map(|c| c.kind.clone()).collect(),
            rows,
            more,
            cut: self.cut,
        })
    }

    fn stream(&mut self, t: &Table, w: &Window, each: Piece) -> Result<()> {
        let falling = match &w.sort {
            Some((c, _)) if c != "key" => return Err("Keys can only be sorted by their name".into()),
            s => s.as_ref().is_some_and(|s| s.1),
        };
        let mut names = self.wanted(w)?;
        if falling {
            names.reverse();
        }
        let mut out = Pieces::new(t, each);
        for some in names.chunks(200) {
            self.cut = false;
            let rows = self.details(some, false)?;
            if self.cut {
                return Err("A key holds more than can be saved whole".into());
            }
            rows.into_iter().flatten().try_for_each(|d| out.push(d.to_vec()))?;
        }
        out.end()
    }

    /// One command by somebody else. The server itself says about each of its commands whether it only reads, and only those are passed on.
    /// Scripts are left out, because one that never ends would stop the server for everybody.
    fn ask(&mut self, question: &str, limit: usize) -> Result<Rows> {
        let words = words(question)?;
        let Some(first) = words.first() else { return Err("There is no question".into()) };
        let name = String::from_utf8_lossy(first).to_lowercase();
        let second = words.get(1).map(|w| String::from_utf8_lossy(w).to_lowercase()).unwrap_or_default();
        // Some commands are only a family, and what they do depends on the next word.
        let about = self.send(
            &[format!("COMMAND INFO {name}|{second}"), format!("COMMAND INFO {name}")]
                .map(|c| c.split(' ').map(|p| p.as_bytes().to_vec()).collect()),
        )?;
        let known = |r: &Reply| match r {
            Reply::List(l) => l.first().filter(|c| matches!(c, Reply::List(_))).cloned(),
            _ => None,
        };
        let Some(Reply::List(about)) = about.iter().find_map(known) else {
            return Err(format!("The server doesn't know the command {name}"));
        };
        let flags = |i: usize| {
            about
                .get(i)
                .cloned()
                .unwrap_or(Reply::Null)
                .list()
                .iter()
                .map(|f| String::from_utf8_lossy(&f.bytes()).to_lowercase())
                .collect::<Vec<_>>()
        };
        let (does, groups) = (flags(2), flags(6));
        let bad = does.iter().any(|f| ["write", "admin", "blocking", "pubsub"].contains(&f.as_str()))
            || groups.iter().any(|g| ["@scripting", "@admin", "@blocking", "@write"].contains(&g.as_str()));
        if bad || !does.iter().any(|f| f == "readonly") && name != "info" {
            return Err("Only commands that read are answered here".into());
        }
        let said = self.send(&[words])?.pop().unwrap_or(Reply::Null).good()?;
        let cell = |r: &Reply| match r {
            Reply::Null => None,
            Reply::List(_) | Reply::Map(_) => Some(r.json().to_string()),
            r => Some(plain(&r.bytes())),
        };
        let (columns, mut rows): (Vec<&str>, Vec<Vec<Option<String>>>) = match &said {
            Reply::Map(all) => (vec!["field", "value"], all.iter().map(|(k, v)| vec![cell(k), cell(v)]).collect()),
            Reply::List(all) => (vec!["value"], all.iter().map(|r| vec![cell(r)]).collect()),
            r if name == "info" => {
                (vec!["value"], String::from_utf8_lossy(&r.bytes()).lines().map(|l| vec![Some(l.to_string())]).collect())
            }
            r => (vec!["value"], vec![vec![cell(r)]]),
        };
        let more = rows.len() > limit;
        rows.truncate(limit);
        Ok(Rows {
            kinds: vec!["text".into(); columns.len()],
            columns: columns.into_iter().map(String::from).collect(),
            rows,
            more,
            cut: false,
        })
    }
    fn change(&mut self, t: &Table, edits: &[Edit]) -> Result<()> {
        edit::check(t, edits)?;
        let of = |all: &[(String, Option<String>)], c: &str| all.iter().find(|x| x.0 == c).map(|x| x.1.clone());
        let watched: Vec<Vec<u8>> =
            edits.iter().map(|e| bytes(&e.key.first().cloned().or(of(&e.now, "key").flatten()).unwrap_or_default())).collect();
        if watched.iter().any(Vec::is_empty) {
            return Err("A new key needs a name".into());
        }
        // New names of keys that are there already.
        let moved: Vec<Vec<u8>> = edits
            .iter()
            .filter(|e| e.what == Do::Set)
            .filter_map(|e| of(&e.now, "key").flatten().filter(|n| Some(n) != e.key.first()))
            .map(|n| bytes(&n))
            .collect();
        self.send(&[[b"WATCH".to_vec()].into_iter().chain(watched.iter().chain(&moved).cloned()).collect()])?;
        if self.details(&moved, false)?.iter().any(Option::is_some) {
            return self.leave("There is a key with this name already");
        }
        let there = self.details(&watched, true)?;
        let mut all: Vec<Vec<Vec<u8>>> = vec![vec![b"MULTI".to_vec()]];
        for (e, is) in edits.iter().zip(&there) {
            let mut row = match (e.what, is) {
                (Do::Add, None) => [None, Some("string".into()), None, Some(String::new())],
                (Do::Add, Some(_)) => return self.leave("There is a key with this name already"),
                (_, None) => return self.leave(edit::NOT_THE_SAME),
                (_, Some(row)) => row.clone(),
            };
            // A long value is only shown in part, and then this isn't what the person saw either.
            if e.was.iter().any(|(c, v)| COLUMNS.iter().position(|x| x == c).is_some_and(|i| row[i] != *v)) {
                return self.leave(
                    "Somebody has changed this key since you looked, or its value is too long to be changed here. Nothing was written",
                );
            }
            let name = bytes(row[0].as_deref().unwrap_or(""));
            for (c, v) in &e.now {
                if let Some(i) = COLUMNS.iter().position(|x| x == c) {
                    row[i] = v.clone();
                }
            }
            if e.what != Do::Add {
                all.push(vec![b"DEL".to_vec(), name]);
            }
            if row[2].as_ref().is_some_and(|t| unclock(t).is_none()) {
                return self.leave("A time looks like 2026-12-27 14:30:00.000, in UTC");
            }
            if e.what != Do::Remove {
                match Redis::make(&lines::join(row.iter().map(|v| v.as_ref().map(|v| v.as_bytes())))) {
                    Ok(c) => all.extend(c),
                    Err(_) => {
                        return self
                            .leave("The value doesn't fit its kind. A list looks like [\"a\", \"b\"], and a hash like {\"a\": \"1\"}");
                    }
                }
            }
        }
        all.push(vec![b"EXEC".to_vec()]);
        self.names = None;
        match self.send(&all)?.pop().unwrap_or(Reply::Null).good()? {
            Reply::Null => Err(edit::NOT_THE_SAME.into()),
            done => done.list().into_iter().try_for_each(|r| r.good().map(|_| ())),
        }
    }
    /// Redis can't take anything back, so nothing can be tried.
    fn run_one(&mut self, statement: &str, how: Run) -> Result<Option<u64>> {
        let words = words(statement)?;
        if words.is_empty() {
            return Err("There is no command".into());
        }
        if how != Run::Try {
            self.names = None;
            self.send(&[words])?.pop().unwrap_or(Reply::Null).good()?;
        }
        Ok(None)
    }
    fn pulse(&mut self) -> Result<String> {
        self.state()
    }
    fn is_closed(&self) -> bool {
        self.broken || !self.wire.get_ref().is_alive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_bytes_come_back() {
        for ms in [0, 1, 951_782_400_000, 1_798_311_999_123, 4_102_444_800_000, 253_402_300_799_999] {
            assert_eq!(unclock(&clock(ms)), Some(ms), "{}", clock(ms));
        }
        assert_eq!(clock(1_798_329_600_123), "2026-12-27 00:00:00.123");
        for b in [b"".as_slice(), b"abc", b"\\x41", b"\\", &[0xff, 0], "Äpfel 🍎".as_bytes()] {
            assert_eq!(bytes(&plain(b)), b);
        }
    }
}
