//! The part of MySQL's protocol that we need: logging in, and questions with their answers as text.
//!
//! We never say that we could send a file or take several statements at once, so no server and no question can make us do it.
use super::Result;
use crate::{
    Way,
    wire::{Need, Wire},
};
use aws_lc_rs::{
    digest::{SHA1_FOR_LEGACY_USE_ONLY, SHA256, digest},
    rsa::{OAEP_SHA1_MGF1SHA1, OaepPublicEncryptingKey, PublicEncryptingKey},
};
use rowcomb_reach::address::Address;
use rustls::pki_types::{SubjectPublicKeyInfoDer, pem::PemObject as _};
use std::{
    io::{BufReader, Read as _, Write as _},
    time::Duration,
};

const LONG_PASSWORD: u32 = 1;
/// Count the rows that a change has found, also when they were like that before.
const FOUND_ROWS: u32 = 2;
const LONG_FLAG: u32 = 4;
const WITH_DATABASE: u32 = 8;
const PROTOCOL_41: u32 = 0x200;
const SECURE: u32 = 0x800;
const TRANSACTIONS: u32 = 0x2000;
const SECURE_LOGIN: u32 = 0x8000;
const OTHER_LOGINS: u32 = 0x8_0000;

/// A value as the server sends it. `None` is NULL.
pub type Cell<'a> = Option<&'a [u8]>;
/// Takes one row of an answer.
pub type Each<'a> = &'a mut dyn FnMut(&[Told], &[Cell]) -> Result<()>;

pub struct Line {
    wire: BufReader<Wire>,
    next: u8,
    packet: Vec<u8>,
    pub version: String,
    broken: bool,
    found: u64,
}

/// What the server says about a column of an answer.
#[derive(Clone, Debug)]
pub struct Told {
    pub name: String,
    pub kind: &'static str,
    /// Bytes that are no text.
    pub binary: bool,
}

/// Reads a packet from the front.
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (a, b) = self.0.split_at(n.min(self.0.len()));
        self.0 = b;
        a
    }
    fn number(&mut self, bytes: usize) -> u64 {
        self.take(bytes).iter().rev().fold(0, |n, b| n << 8 | u64::from(*b))
    }
    fn until_zero(&mut self) -> &'a [u8] {
        let n = self.0.iter().position(|b| *b == 0).unwrap_or(self.0.len());
        let found = self.take(n);
        self.take(1);
        found
    }
    /// A number that takes as many bytes as it needs. `None` stands for NULL.
    fn length(&mut self) -> Option<u64> {
        match self.number(1) {
            0xfb => None,
            0xfc => Some(self.number(2)),
            0xfd => Some(self.number(3)),
            0xfe => Some(self.number(8)),
            n => Some(n),
        }
    }
    fn text(&mut self) -> Cell<'a> {
        self.length().map(|n| self.take(n as usize))
    }
}

fn kind_of(number: u64, flags: u64, binary: bool) -> &'static str {
    let unsigned = flags & 32 != 0;
    match number {
        1 => "tinyint",
        2 => "smallint",
        3 if unsigned => "int unsigned",
        3 => "int",
        8 => "bigint",
        9 => "mediumint",
        4 => "float",
        5 => "double",
        0 | 246 => "decimal",
        7 => "timestamp",
        10 => "date",
        11 => "time",
        12 => "datetime",
        13 => "year",
        16 => "bit",
        245 => "json",
        255 => "geometry",
        249..=252 if binary => "blob",
        _ if binary => "binary",
        _ => "text",
    }
}

fn mix(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.iter().zip(b.iter().cycle()).map(|(x, y)| x ^ y).collect()
}
/// What proves that we know the password, without sending it.
fn proof(plugin: &str, password: &str, seed: &[u8]) -> Result<Vec<u8>> {
    if password.is_empty() {
        return Ok(vec![]);
    }
    match plugin {
        "mysql_native_password" => {
            let hash = |b: &[u8]| digest(&SHA1_FOR_LEGACY_USE_ONLY, b);
            let one = hash(password.as_bytes());
            Ok(mix(one.as_ref(), hash(&[seed, hash(one.as_ref()).as_ref()].concat()).as_ref()))
        }
        "caching_sha2_password" => {
            let hash = |b: &[u8]| digest(&SHA256, b);
            let one = hash(password.as_bytes());
            Ok(mix(one.as_ref(), hash(&[hash(hash(one.as_ref()).as_ref()).as_ref(), seed].concat()).as_ref()))
        }
        other => Err(format!("The server wants a way to log in that Rowcomb doesn't know: {other}")),
    }
}

impl Line {
    pub fn connect(address: &Address, way: &Way, user: &str, password: &str, database: &str) -> Result<Line> {
        let (wire, need) = Wire::open(address, way, &["/var/run/mysqld/mysqld.sock", "/tmp/mysql.sock", "/run/mysqld/mysqld.sock"])?;
        wire.patience(Some(Duration::from_secs(15)));
        let mut l = Line {
            wire: BufReader::with_capacity(64 << 10, wire),
            next: 0,
            packet: vec![],
            version: String::new(),
            broken: false,
            found: 0,
        };
        l.read()?;
        if l.packet.first() == Some(&0xff) {
            return Err(l.error());
        }
        let hello = std::mem::take(&mut l.packet);
        let mut r = Reader(&hello);
        if r.number(1) != 10 {
            return Err("This server doesn't speak MySQL's protocol".into());
        }
        l.version = String::from_utf8_lossy(r.until_zero()).into_owned();
        r.take(4);
        let mut seed = r.take(8).to_vec();
        r.take(1);
        let mut can = r.number(2);
        r.take(3);
        can |= r.number(2) << 16;
        let long = r.number(1) as usize;
        r.take(10);
        seed.extend_from_slice(r.take(long.saturating_sub(8).max(13)));
        seed.truncate(20);
        let plugin = String::from_utf8_lossy(r.until_zero()).into_owned();

        let mut flags = LONG_PASSWORD | FOUND_ROWS | LONG_FLAG | PROTOCOL_41 | TRANSACTIONS | SECURE_LOGIN | OTHER_LOGINS;
        if !database.is_empty() {
            flags |= WITH_DATABASE;
        }
        let head = |flags: u32| [&flags.to_le_bytes()[..], &(64u32 << 20).to_le_bytes(), &[45], &[0; 23]].concat();
        if need != Need::No {
            if can as u32 & SECURE != 0 {
                flags |= SECURE;
                l.write(&head(flags))?;
                let roots = address.setting("ssl-ca").or(address.setting("sslrootcert")).or(address.setting("sslcert").filter(|_| {
                    // With a key beside it, it is the user's own.
                    address.setting("sslkey").is_none()
                }));
                l.wire.get_mut().secure(address, way, roots.as_deref())?;
            } else if need == Need::Yes {
                return Err(Wire::is_open(way));
            }
        }
        // MariaDB names its own kind first, and takes the others as well.
        let plugin = if ["mysql_native_password", "caching_sha2_password"].contains(&plugin.as_str()) {
            plugin
        } else {
            "mysql_native_password".into()
        };
        let own = proof(&plugin, password, &seed)?;
        let mut login = head(flags);
        login.extend_from_slice(user.as_bytes());
        login.push(0);
        login.push(own.len() as u8);
        login.extend_from_slice(&own);
        if !database.is_empty() {
            login.extend_from_slice(database.as_bytes());
            login.push(0);
        }
        login.extend_from_slice(plugin.as_bytes());
        login.push(0);
        l.write(&login)?;
        l.log_in(password, seed)?;
        Ok(l)
    }

    fn log_in(&mut self, password: &str, mut seed: Vec<u8>) -> Result<()> {
        loop {
            self.read()?;
            let said = std::mem::take(&mut self.packet);
            match said.first() {
                Some(0) => return Ok(()),
                Some(0xfe) => {
                    let mut r = Reader(&said[1..]);
                    let plugin = String::from_utf8_lossy(r.until_zero()).into_owned();
                    seed = r.until_zero().to_vec();
                    if plugin == "mysql_clear_password" {
                        if !self.wire.get_ref().is_private() {
                            return Err("The server wants the password as it is, over a connection that others can read".into());
                        }
                        self.write(&[password.as_bytes(), &[0]].concat())?;
                    } else {
                        self.write(&proof(&plugin, password, &seed)?)?;
                    }
                }
                // It knows us already, and says yes in the next packet.
                Some(1) if said.get(1) == Some(&3) => {}
                // It wants the password itself. Where others could read it, only the server's own key can open it.
                Some(1) if said.get(1) == Some(&4) => {
                    let plain = [password.as_bytes(), &[0]].concat();
                    if self.wire.get_ref().is_private() {
                        self.write(&plain)?;
                    } else {
                        self.write(&[2])?;
                        self.read()?;
                        let key = self.packet.get(1..).unwrap_or_default();
                        let odd = |_| "The server's key for passwords can't be read".to_string();
                        let der = SubjectPublicKeyInfoDer::from_pem_slice(key).map_err(|e| odd(e.to_string()))?;
                        let key = PublicEncryptingKey::from_der(&der).map_err(|e| odd(e.to_string()))?;
                        let key = OaepPublicEncryptingKey::new(key).map_err(|e| odd(e.to_string()))?;
                        let mut locked = vec![0; key.ciphertext_size()];
                        let done =
                            key.encrypt(&OAEP_SHA1_MGF1SHA1, &mix(&plain, &seed), &mut locked, None).map_err(|e| odd(e.to_string()))?;
                        let done = done.to_vec();
                        self.write(&done)?;
                    }
                }
                Some(0xff) => {
                    self.packet = said;
                    return Err(self.error());
                }
                _ => return Err("The server answers in a way that Rowcomb doesn't know".into()),
            }
        }
    }

    fn read(&mut self) -> Result<()> {
        self.packet.clear();
        loop {
            let mut head = [0; 4];
            let lost = |e: std::io::Error| match e.kind() {
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "It took too long and was stopped".to_string(),
                _ => format!("The connection to the server broke: {e}"),
            };
            self.broken = true;
            self.wire.read_exact(&mut head).map_err(lost)?;
            let n = u32::from_le_bytes([head[0], head[1], head[2], 0]) as usize;
            self.next = head[3].wrapping_add(1);
            let from = self.packet.len();
            self.packet.resize(from + n, 0);
            self.wire.read_exact(&mut self.packet[from..]).map_err(lost)?;
            self.broken = false;
            // A packet of the largest size goes on in the next one.
            if n < 0xff_ffff {
                return Ok(());
            }
        }
    }
    fn write(&mut self, body: &[u8]) -> Result<()> {
        let mut all = Vec::with_capacity(body.len() + 8);
        let mut parts = body.chunks(0xff_ffff).peekable();
        let mut last = 0xff_ffff;
        while last == 0xff_ffff {
            let part = parts.next().unwrap_or_default();
            last = part.len();
            all.extend_from_slice(&(last as u32).to_le_bytes()[..3]);
            all.push(self.next);
            self.next = self.next.wrapping_add(1);
            all.extend_from_slice(part);
        }
        let to = self.wire.get_mut();
        to.write_all(&all).and_then(|_| to.flush()).map_err(|e| {
            self.broken = true;
            format!("The connection to the server broke: {e}")
        })
    }
    fn error(&self) -> String {
        let mut r = Reader(self.packet.get(1..).unwrap_or_default());
        let number = r.number(2);
        let text = r.0.strip_prefix(b"#").map_or(r.0, |t| t.get(5..).unwrap_or_default());
        format!("The server says: {} ({number})", String::from_utf8_lossy(text).trim_end_matches('.'))
    }
    /// Whether the server is still there, without asking it.
    pub fn is_alive(&self) -> bool {
        self.wire.get_ref().is_alive()
    }
    pub fn is_broken(&self) -> bool {
        self.broken
    }
    pub fn patience(&self, time: Duration) {
        self.wire.get_ref().patience(Some(time));
    }

    fn command(&mut self, number: u8, body: &[u8]) -> Result<()> {
        self.next = 0;
        self.write(&[&[number], body].concat())
    }
    fn is_end(&self) -> bool {
        self.packet.first() == Some(&0xfe) && self.packet.len() < 9
    }
    fn columns(&mut self, n: u64) -> Result<Vec<Told>> {
        let mut all = vec![];
        for _ in 0..n {
            self.read()?;
            let mut r = Reader(&self.packet);
            for _ in 0..4 {
                r.text();
            }
            let name = String::from_utf8_lossy(r.text().unwrap_or_default()).into_owned();
            r.text();
            r.length();
            let binary = r.number(2) == 63;
            r.take(4);
            let (kind, flags) = (r.number(1), r.number(2));
            let of_bytes = matches!(kind, 15 | 249..=254) && binary || kind == 255;
            all.push(Told { name, kind: kind_of(kind, flags, binary), binary: of_bytes });
        }
        if n > 0 {
            self.read()?;
        }
        Ok(all)
    }

    /// Sends one statement and hands over its rows. If `row` fails, the rest is read and thrown away, so the connection stays usable.
    pub fn ask(&mut self, sql: &str, row: Each) -> Result<Vec<Told>> {
        self.command(3, sql.as_bytes())?;
        self.answer(row)
    }
    /// The same for a statement that can hold any bytes, and that has no rows to give. Returns how many rows it has found.
    pub fn ask_bytes(&mut self, sql: &[u8]) -> Result<u64> {
        self.command(3, sql)?;
        self.found = 0;
        self.answer(&mut |_, _| Ok(())).map(|_| self.found)
    }
    fn answer(&mut self, row: Each) -> Result<Vec<Told>> {
        self.read()?;
        match self.packet.first() {
            Some(0) => {
                self.found = Reader(&self.packet[1..]).length().unwrap_or(0);
                return Ok(vec![]);
            }
            Some(0xff) => return Err(self.error()),
            // The server asks for a file of this computer. It never gets one.
            Some(0xfb) => {
                self.write(&[])?;
                self.read()?;
                return Err("The server asked for a file of this computer, and got none".into());
            }
            _ => {}
        }
        let n = Reader(&self.packet).length().unwrap_or(0);
        let told = self.columns(n)?;
        let mut done = Ok(());
        loop {
            self.read()?;
            if self.is_end() {
                return done.map(|_| told);
            }
            if self.packet.first() == Some(&0xff) {
                return Err(self.error());
            }
            if done.is_ok() {
                let mut r = Reader(&self.packet);
                let cells: Vec<Cell> = (0..told.len()).map(|_| r.text()).collect();
                done = row(&told, &cells);
            }
        }
    }

    /// Lets the server read a statement without running it, and returns how many columns its answer would have.
    pub fn read_only_check(&mut self, sql: &str) -> std::result::Result<u64, (u64, String)> {
        let odd = |e: String| (0, e);
        self.command(0x16, sql.as_bytes()).map_err(odd)?;
        self.read().map_err(odd)?;
        let mut r = Reader(&self.packet);
        if r.number(1) == 0xff {
            return Err((r.number(2), self.error()));
        }
        let (id, columns, given) = (r.number(4) as u32, r.number(2), r.number(2));
        self.columns(given).map_err(odd)?;
        self.columns(columns).map_err(odd)?;
        self.command(0x19, &id.to_le_bytes()).map_err(odd)?;
        if given > 0 { Err((0, "A question can't have places to fill in".into())) } else { Ok(columns) }
    }

    /// Forgets variables, locks and everything else that a session has.
    pub fn reset(&mut self) -> Result<()> {
        self.command(0x1f, &[])?;
        self.read()?;
        if self.packet.first() == Some(&0xff) { Err(self.error()) } else { Ok(()) }
    }
}
