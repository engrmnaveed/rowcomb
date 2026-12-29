//! Reading the address of a database.
//!
//! Programs disagree about odd addresses, and an address that is read wrongly could make a production server look local.
//! So this reads what is plain, and calls everything else unclear. It never guesses.
use std::{fmt, net::IpAddr};

/// The families of databases, by the language they speak.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Kind {
    Postgres,
    MySql,
    Sqlite,
    Redis,
    Mongo,
    SqlServer,
    ClickHouse,
    DuckDb,
    /// The project says that there is a database, but not which kind.
    Unknown,
}

impl Kind {
    /// The word used in answers and in addresses.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Postgres => "postgresql",
            Kind::MySql => "mysql",
            Kind::Sqlite => "sqlite",
            Kind::Redis => "redis",
            Kind::Mongo => "mongodb",
            Kind::SqlServer => "sqlserver",
            Kind::ClickHouse => "clickhouse",
            Kind::DuckDb => "duckdb",
            Kind::Unknown => "unknown",
        }
    }

    pub fn port(self) -> u16 {
        match self {
            Kind::Postgres => 5432,
            Kind::MySql => 3306,
            Kind::Redis => 6379,
            Kind::Mongo => 27017,
            Kind::SqlServer => 1433,
            Kind::ClickHouse => 8123,
            Kind::Sqlite | Kind::DuckDb | Kind::Unknown => 0,
        }
    }

    /// Whether its databases are files and not servers.
    pub fn is_file(self) -> bool {
        matches!(self, Kind::Sqlite | Kind::DuckDb)
    }

    /// From a word that a project uses, such as the start of an address, a driver's name or a container's image.
    pub fn from_word(word: &str) -> Option<Kind> {
        let word = word.to_ascii_lowercase();
        // `postgresql+asyncpg`, `mysql2`, `django.db.backends.postgresql`, `Npgsql.EntityFrameworkCore`
        let has = |all: &[&str]| all.iter().any(|w| word.contains(w));
        Some(match () {
            _ if has(&["postg", "pgsql", "psycopg", "npgsql", "asyncpg", "cockroach", "timescale", "pgvector", "neon"])
                || word == "pg"
                || word == "ecto" =>
            {
                Kind::Postgres
            }
            _ if has(&["mysql", "mariadb", "percona", "tidb", "trilogy"]) => Kind::MySql,
            _ if has(&["sqlite", "libsql"]) => Kind::Sqlite,
            _ if has(&["redis", "valkey", "garnet", "dragonfly"]) => Kind::Redis,
            _ if has(&["mongo"]) => Kind::Mongo,
            _ if has(&["sqlserver", "sqlsrv", "mssql"]) => Kind::SqlServer,
            _ if has(&["clickhouse"]) => Kind::ClickHouse,
            _ if has(&["duckdb"]) => Kind::DuckDb,
            _ => return None,
        })
    }
}

/// Text that may hold a password. It can't be printed by accident.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Secret(String);
impl Secret {
    pub fn new(text: impl Into<String>) -> Secret {
        Secret(text.into())
    }
    /// Only for connecting. Never for an answer, a log or an error message.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Secret")
    }
}

/// Where an address leads, as far as its text says. It can name several servers, and then this is the one that is furthest away. Everybody who
/// decides something has to look at all of them, with [`Address::servers`].
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum At {
    /// A database that is a file.
    File(String),
    /// A socket in the file system, or the one that the database's own library picks when the address names no host.
    Socket(String),
    Host(String, u16),
    /// Through a server that the user reaches with `ssh`. The host is a name on that server's side.
    Behind {
        ssh: String,
        host: String,
        port: u16,
    },
    /// The text doesn't say it with certainty. The reason is a sentence for people.
    Unclear(String),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Address {
    pub kind: Kind,
    pub at: At,
    /// The name of the database. Empty if the address names none.
    pub database: String,
    pub user: Option<String>,
    /// The address as it was written, with everything that is needed to connect.
    pub whole: Secret,
}

impl Address {
    /// Reads an address such as `postgres://user:password@host:5432/name`. `None` if the text isn't an address of a database.
    pub fn read(text: &str) -> Option<Address> {
        let text = text.trim();
        // `r2dbc:pool:postgresql://…` is the same for programs that don't wait.
        let java = text.strip_prefix("jdbc:").or_else(|| text.strip_prefix("r2dbc:").map(|t| t.strip_prefix("pool:").unwrap_or(t)));
        let (scheme, rest) = match java {
            Some(java) => java.split_once(':')?,
            None => text.split_once(':')?,
        };
        if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return None;
        }
        let whole = Secret::new(text);
        let plain = scheme.to_ascii_lowercase();
        let hosted = |kind| Address {
            kind,
            at: At::Unclear("Its maker's own service decides where it leads".into()),
            database: String::new(),
            user: None,
            whole: whole.clone(),
        };
        match plain.as_str() {
            "file" => return Some(Address { kind: Kind::Sqlite, at: file(rest), database: String::new(), user: None, whole }),
            "prisma" | "prisma+postgres" => return Some(hosted(Kind::Postgres)),
            "libsql" => return Some(hosted(Kind::Sqlite)),
            "http" | "https" | "ws" | "wss" | "tcp" | "ssh" => return None,
            _ => {}
        }
        let kind = Kind::from_word(&plain).filter(|_| {
            // `redis-cache:6379` is a host and a port, and `mysql:8` an image. An address has slashes.
            rest.starts_with("//") || text.starts_with("jdbc:") || plain.starts_with("sqlite") || plain == "duckdb"
        })?;
        if kind.is_file() {
            return Some(Address { kind, at: file(rest), database: String::new(), user: None, whole });
        }
        let rest = rest.strip_prefix("//")?;
        if kind == Kind::SqlServer {
            return Some(semicolons(rest, whole));
        }
        Some(Address::with_slashes(kind, plain.ends_with("+srv"), rest, whole))
    }

    fn with_slashes(kind: Kind, looked_up: bool, rest: &str, whole: Secret) -> Address {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (front, tail) = rest.split_at(end);
        let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
        let database = decode(path.trim_start_matches('/').split('#').next().unwrap_or("")).unwrap_or_default();
        let unclear =
            |why: &str| Address { kind, at: At::Unclear(why.into()), database: database.clone(), user: None, whole: whole.clone() };

        // Libraries disagree about which @ ends the password, so more than one could mean two different servers. What looks like the name of
        // the database can then be a part of the password, so nobody may see it.
        if front.matches('@').count() > 1 || tail.contains('@') {
            let why = "Its password holds a character that programs read differently, such as @, / or #";
            return Address { database: String::new(), ..unclear(why) };
        }
        let (user, hosts) = match front.split_once('@') {
            Some((who, hosts)) => (decode(who.split(':').next().unwrap_or("")).filter(|u| !u.is_empty()), hosts),
            None => (None, front),
        };
        let mut at = match read_hosts(kind, looked_up, hosts) {
            Ok(at) => at,
            Err(why) => return Address { database: String::new(), ..unclear(&why) },
        };

        // What stands after the question mark can lead somewhere else than the host in front of it.
        for (name, value) in query.split('#').next().unwrap_or("").split('&').filter_map(|p| p.split_once('=')) {
            let value = decode(value).unwrap_or_else(|| value.to_string());
            match name.to_ascii_lowercase().as_str() {
                "host" | "socket" | "unixsocket" | "unix_socket" | "unix_sock" if value.starts_with('/') => {
                    if value.contains("cloudsql") {
                        return unclear("It goes through a cloud provider's proxy");
                    }
                    if value.contains(',') {
                        return unclear(SEVERAL_WAYS);
                    }
                    at = At::Socket(value);
                }
                "host" | "hostaddr" if matches!(&at, At::Host(h, _) if *h == value.to_ascii_lowercase()) => {}
                "host" | "hostaddr" | "service" | "servicefile" | "port" | "dbname" | "database" if !value.is_empty() => {
                    return unclear("What stands after its question mark can lead somewhere else than its host");
                }
                _ => {}
            }
        }
        Address { kind, at, database, user, whole }
    }

    /// From single settings, such as `DB_HOST` and `DB_PORT`.
    pub fn from_parts(kind: Kind, host: &str, port: Option<&str>, database: &str, user: Option<&str>, password: Option<&str>) -> Address {
        // `tcp:server\\name,1433`, as SQL Server's own programs take it. There, a comma never means a second server.
        let (host, port) = match host.trim().strip_prefix("tcp:").unwrap_or(host.trim()).split_once(',') {
            Some((h, p)) if kind == Kind::SqlServer => (h.split('\\').next().unwrap_or(h), Some(p)),
            _ => (host, port),
        };
        let port = port.map(str::trim).filter(|p| !p.is_empty());
        let mut hosts = String::new();
        let at = match host.trim() {
            "" => At::Socket(String::new()),
            h if h.starts_with('/') && h.contains("cloudsql") => At::Unclear("It goes through a cloud provider's proxy".into()),
            h if h.starts_with('/') && h.contains(',') => At::Unclear(SEVERAL_WAYS.into()),
            h if h.starts_with('/') => At::Socket(h.to_string()),
            h if h.contains(['@', '/', '?']) => At::Unclear("Its host holds more than a name".into()),
            h => match with_ports(h, port).and_then(|all| Ok((read_hosts(kind, false, &all)?, all))) {
                Ok((at, all)) => {
                    hosts = all;
                    at
                }
                Err(why) => At::Unclear(why),
            },
        };
        let who = user.filter(|u| !u.is_empty()).map(|u| match password {
            Some(p) if !p.is_empty() => format!("{}:{}@", escape(u), escape(p)),
            _ => format!("{}@", escape(u)),
        });
        let place = match &at {
            // All of them stay, because a client can go to any.
            At::Host(..) if hosts.contains(',') => places(&all_of(kind, &hosts)),
            At::Host(h, p) => place(h, *p),
            _ => String::new(),
        };
        let query = if let At::Socket(s) = &at
            && !s.is_empty()
        {
            format!("?host={}", escape(s))
        } else {
            String::new()
        };
        let whole = format!("{}://{}{place}/{}{query}", kind.word(), who.unwrap_or_default(), escape(database));
        Address { kind, at, database: database.to_string(), user: user.map(String::from), whole: Secret::new(whole) }
    }

    /// A file whose name says which kind of database it is, as far as a name can.
    pub fn file(path: &str) -> Address {
        let ends = [".duckdb", ".ddb"].iter().any(|e| path.to_ascii_lowercase().ends_with(e));
        Address::file_of(if ends { Kind::DuckDb } else { Kind::Sqlite }, path)
    }
    pub fn file_of(kind: Kind, path: &str) -> Address {
        Address { kind, at: file(path), database: String::new(), user: None, whole: Secret::new(path) }
    }

    /// Whether the network says which servers it means, as with `mongodb+srv`.
    pub fn is_looked_up(&self) -> bool {
        self.whole.reveal().split_once("://").is_some_and(|w| w.0.to_ascii_lowercase().ends_with("+srv"))
    }

    /// Every server that it names. A library goes on to the next one when the first doesn't answer.
    pub fn servers(&self) -> Vec<(String, u16)> {
        let one = match &self.at {
            At::Host(h, p) => (h.clone(), *p),
            At::Behind { host, port, .. } => (host.clone(), *port),
            _ => return vec![],
        };
        let whole = self.whole.reveal();
        let front = whole.split_once("://").map_or("", |w| w.1).split(['/', '?', '#']).next().unwrap_or("");
        let hosts = front.rsplit('@').next().unwrap_or("");
        // Of SQL Server's own way to write it, nothing but the first part is a host.
        if !hosts.contains(',') || self.kind == Kind::SqlServer {
            return vec![one];
        }
        let all = all_of(self.kind, hosts);
        if all.is_empty() { vec![one] } else { all }
    }

    /// The same database on exactly these servers, with everything else that the address says. `more` are settings that count where it says
    /// nothing itself.
    pub fn on(&self, servers: &[(String, u16)], more: &[(String, String)]) -> Address {
        let whole = self.whole.reveal();
        let rest = whole.split_once("://").map_or("", |w| w.1);
        let (front, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        let who = front.rsplit_once('@').map_or(String::new(), |f| format!("{}@", f.0));
        let mut tail = tail.split('#').next().unwrap_or("").to_string();
        for (name, value) in more.iter().filter(|m| self.setting(&m.0).is_none()) {
            tail += &format!("{}{name}={}", if tail.contains('?') { "&" } else { "?" }, escape(value));
        }
        let hosts: Vec<String> = servers.iter().map(|(h, p)| place(h, *p)).collect();
        let at = read_hosts(self.kind, false, &hosts.join(",")).unwrap_or_else(At::Unclear);
        let whole = Secret::new(format!("{}://{who}{}{tail}", self.kind.word(), hosts.join(",")));
        let one = Address { at, whole, ..self.clone() };
        if let At::Behind { ssh, .. } = &self.at { one.behind(ssh) } else { one }
    }

    /// The same address, with this port if it names none. PostgreSQL's library takes it from the shell, but only for a single server. With
    /// several, those without a port have the usual one.
    pub fn with_usual_port(&self, port: &str) -> Address {
        let whole = self.whole.reveal();
        let Some((scheme, rest)) = whole.split_once("://") else { return self.clone() };
        let (front, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        let (who, hosts) = front.rsplit_once('@').map_or((String::new(), front), |f| (format!("{}@", f.0), f.1));
        if hosts.is_empty() || hosts.contains(',') || !matches!(self.at, At::Host(..)) {
            return self.clone();
        }
        let read = with_ports(hosts, Some(port)).ok().and_then(|h| Address::read(&format!("{scheme}://{who}{h}{tail}")));
        read.unwrap_or_else(|| Address { at: At::Unclear("Its port can't be read".into()), ..self.clone() })
    }

    /// The same servers, and another database there.
    pub fn naming(&self, database: &str) -> Address {
        let whole = self.whole.reveal();
        let Some((scheme, rest)) = whole.split_once("://") else { return self.clone() };
        let (front, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        let query = tail.split_once('?').map_or(String::new(), |q| format!("?{}", q.1));
        Address::read(&format!("{scheme}://{front}/{}{query}", escape(database))).unwrap_or_else(|| self.clone())
    }

    /// The name and the password for connecting.
    pub fn login(&self) -> (Option<String>, Option<Secret>) {
        let whole = self.whole.reveal();
        let front = whole.split_once("://").map_or("", |w| w.1).split(['/', '?', '#']).next().unwrap_or("");
        let password = front.split_once('@').and_then(|f| f.0.split_once(':')).and_then(|p| decode(p.1));
        (self.user.clone(), password.filter(|p| !p.is_empty()).map(Secret))
    }

    /// The same address as seen from a server that is reached with `ssh`.
    pub fn behind(self, ssh: &str) -> Address {
        match self.at {
            At::Host(host, port) => Address { at: At::Behind { ssh: ssh.into(), host, port }, ..self },
            _ => self,
        }
    }

    /// The same address without its password. `None` if one stands at a place where it can't be taken out for certain.
    pub fn without_password(&self) -> Option<Address> {
        let whole = self.whole.reveal();
        let lower = whole.to_ascii_lowercase();
        if ["password=", "pwd=", "pass=", "passwd="].iter().any(|p| lower.contains(p)) {
            return None;
        }
        let plain = match whole.split_once("://") {
            Some((scheme, rest)) => {
                let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
                let (front, more) = rest.split_at(end);
                match front.rsplit_once('@') {
                    Some((who, host)) => format!("{scheme}://{}@{host}{more}", who.split(':').next().unwrap_or("")),
                    None => whole.to_string(),
                }
            }
            None => whole.to_string(),
        };
        Some(Address { whole: Secret::new(plain), ..self.clone() }).filter(|a| a.login().1.is_none())
    }

    /// One of the settings after the question mark, such as `sslrootcert`.
    pub fn setting(&self, name: &str) -> Option<String> {
        let query = self.whole.reveal().split_once('?')?.1.split('#').next()?;
        query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == name).and_then(|p| decode(p.1)).filter(|v| !v.is_empty())
    }

    /// The same database under another host, for a service that only Docker knows by its name.
    pub fn moved(&self, host: &str, port: u16) -> Address {
        let (user, password) = self.login();
        let password = password.as_ref().map(Secret::reveal);
        Address::from_parts(self.kind, host, Some(&port.to_string()), &self.database, user.as_deref(), password)
    }

    /// The address for people and agents. It never holds a password, and no name of a user either.
    pub fn shown(&self) -> String {
        let name = if self.database.is_empty() { String::new() } else { format!("/{}", self.database) };
        match &self.at {
            At::File(path) => path.clone(),
            At::Socket(path) if path.is_empty() => format!("{}://{name}", self.kind.word()),
            At::Socket(path) => format!("{}://{path}{name}", self.kind.word()),
            At::Host(..) => format!("{}://{}{name}", self.kind.word(), places(&self.servers())),
            At::Behind { ssh, .. } => format!("{}://{}{name} through {ssh}", self.kind.word(), places(&self.servers())),
            At::Unclear(_) => format!("{}://…{name}", self.kind.word()),
        }
    }
}

fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
/// A host as somebody has written it, without its port: `localhost` of `localhost:27017`, and `::1` of `[::1]:27017`.
pub fn bare(host: &str) -> &str {
    match host.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((ip, _)) => ip,
        None if host.matches(':').count() == 1 => host.split(':').next().unwrap_or(host),
        None => host,
    }
}
/// A host and its port, as addresses write them.
pub fn place(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}
pub fn places(all: &[(String, u16)]) -> String {
    all.iter().map(|(h, p)| place(h, *p)).collect::<Vec<_>>().join(",")
}

/// Whether this name always means the computer that Rowcomb runs on. Odd spellings of the same address are not on the list, on purpose.
pub fn is_this_computer(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unspecified() || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback()),
        Err(_) => host == "localhost" || host.ends_with(".localhost") || host == "host.docker.internal",
    }
}

fn file(rest: &str) -> At {
    let path = rest.split(['?', '#']).next().unwrap_or("");
    // Three slashes and a relative path, as Python's libraries write it. Four slashes mean an absolute one.
    let path = path.strip_prefix("///").or_else(|| path.strip_prefix("//")).unwrap_or(path);
    match path {
        "" | ":memory:" | "/:memory:" => At::Unclear("It only exists in the memory of the program that opens it".into()),
        p if p.contains(['$', '{', '<', '%']) => At::Unclear("A part of its path is filled in later".into()),
        p => At::File(p.to_string()),
    }
}

/// `server:1433;database=orchard;user=…`, as Java and Prisma write it for SQL Server.
fn semicolons(rest: &str, whole: Secret) -> Address {
    let mut parts = rest.split(';');
    let mut hosts = parts.next().unwrap_or("").to_string();
    let (mut database, mut user) = (String::new(), None);
    for (name, value) in parts.filter_map(|p| p.split_once('=')) {
        match name.trim().to_ascii_lowercase().replace(' ', "").as_str() {
            "database" | "databasename" | "initialcatalog" => database = value.trim().to_string(),
            "user" | "username" | "uid" | "userid" => user = Some(value.trim().to_string()),
            "server" | "servername" if hosts.is_empty() => hosts = value.trim().to_string(),
            "server" | "servername" => hosts.push('?'),
            _ => {}
        }
    }
    let hosts = hosts.split(['/', '\\']).next().unwrap_or("").to_string();
    let at = read_hosts(Kind::SqlServer, false, &hosts).unwrap_or_else(At::Unclear);
    Address { kind: Kind::SqlServer, at, database, user, whole }
}

const SEVERAL_WAYS: &str = "It names several ways to a server";

/// `a,b` and a port, as PostgreSQL's own programs take them: one port for all of them, or one for each.
fn with_ports(hosts: &str, port: Option<&str>) -> Result<String, String> {
    let hosts: Vec<&str> = hosts.split(',').map(str::trim).collect();
    let ports: Vec<&str> = port.map_or(vec![], |p| p.split(',').map(str::trim).collect());
    if ports.len() > 1 && ports.len() != hosts.len() {
        return Err("It doesn't name as many ports as servers".into());
    }
    let one = |(i, h): (usize, &&str)| match ports.get(if ports.len() == 1 { 0 } else { i }).filter(|p| !p.is_empty()) {
        Some(p) if !h.starts_with('[') && h.matches(':').count() > 1 => format!("[{h}]:{p}"),
        Some(p) if !h.ends_with(|c: char| c.is_ascii_digit()) || !h.contains(':') => format!("{h}:{p}"),
        _ => h.to_string(),
    };
    Ok(hosts.iter().enumerate().map(one).collect::<Vec<_>>().join(","))
}

/// Every host of a list that can be read already, each once.
fn all_of(kind: Kind, hosts: &str) -> Vec<(String, u16)> {
    let mut all: Vec<(String, u16)> = vec![];
    for h in hosts.split(',') {
        if let Ok(At::Host(h, p)) = read_hosts(kind, false, h)
            && !all.contains(&(h.clone(), p))
        {
            all.push((h, p));
        }
    }
    all
}

/// One host or several. With several, the one furthest away counts.
fn read_hosts(kind: Kind, looked_up: bool, hosts: &str) -> Result<At, String> {
    let mut found: Option<(String, u16)> = None;
    for one in hosts.split(',') {
        let one = decode(one).ok_or("Its host can't be read")?;
        if one.starts_with('/') {
            return if hosts.contains(',') || one.contains("cloudsql") { Err(SEVERAL_WAYS.into()) } else { Ok(At::Socket(one)) };
        }
        let (name, port) = match one.strip_prefix('[').and_then(|r| r.split_once(']')) {
            Some((ip, port)) => (ip.to_string(), port.strip_prefix(':').unwrap_or(port).to_string()),
            None if one.matches(':').count() > 1 => (one.clone(), String::new()),
            None => one.split_once(':').map(|(h, p)| (h.to_string(), p.to_string())).unwrap_or((one.clone(), String::new())),
        };
        if name.is_empty() {
            if !hosts.contains(',') && port.is_empty() {
                return Ok(At::Socket(String::new()));
            }
            return Err("It names no host".into());
        }
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)) {
            return Err("A part of its host is filled in later, or can't be read".into());
        }
        let port = if port.is_empty() { kind.port() } else { port.parse().map_err(|_| "Its port is filled in later, or can't be read")? };
        if found.as_ref().is_none_or(|(h, _)| is_this_computer(h) && !is_this_computer(&name)) {
            found = Some((name.to_ascii_lowercase(), port));
        }
    }
    let (name, port) = found.ok_or("It names no host")?;
    if looked_up && is_this_computer(&name) {
        return Err("Its hosts are looked up on the network".into());
    }
    if looked_up && (hosts.contains(',') || port != kind.port()) {
        return Err("With mongodb+srv it has to name a single host, and no port".into());
    }
    Ok(At::Host(name, port))
}

/// `%40` becomes `@`. `None` if that doesn't work out.
fn decode(text: &str) -> Option<String> {
    let (mut out, mut from) = (vec![], text.bytes());
    while let Some(b) = from.next() {
        if b == b'%' {
            let pair = [from.next()?, from.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> At {
        Address::read(text).unwrap_or_else(|| panic!("{text} is an address")).at
    }
    fn host(name: &str, port: u16) -> At {
        At::Host(name.into(), port)
    }

    #[test]
    fn plain_addresses_are_read() {
        let a = Address::read("postgres://ann:s3cret@DB.Orchard.example:6000/orchard?sslmode=require").unwrap();
        assert_eq!(
            (a.kind, a.at.clone(), a.database.as_str(), a.user.as_deref()),
            (Kind::Postgres, host("db.orchard.example", 6000), "orchard", Some("ann"))
        );
        assert_eq!(a.shown(), "postgresql://db.orchard.example:6000/orchard");
        for (text, kind, port) in [
            ("postgresql+asyncpg://localhost/orchard", Kind::Postgres, 5432),
            ("mysql2://localhost/orchard", Kind::MySql, 3306),
            ("mariadb://localhost/orchard", Kind::MySql, 3306),
            ("rediss://localhost/0", Kind::Redis, 6379),
            ("mongodb://localhost/orchard", Kind::Mongo, 27017),
            ("jdbc:postgresql://localhost/orchard", Kind::Postgres, 5432),
            ("jdbc:sqlserver://localhost;databaseName=orchard;encrypt=true", Kind::SqlServer, 1433),
            ("sqlserver://localhost:1433;database=orchard;user=SA;password=x;", Kind::SqlServer, 1433),
        ] {
            let a = Address::read(text).unwrap();
            assert_eq!((a.kind, a.at), (kind, host("localhost", port)), "{text}");
        }
        assert_eq!(at("postgres://u:p@[::1]:5433/x"), host("::1", 5433));
        assert_eq!(at("postgres:///orchard"), At::Socket(String::new()));
        assert_eq!(at("postgres://u@%2Fvar%2Frun%2Fpostgresql/x"), At::Socket("/var/run/postgresql".into()));
        assert_eq!(at("postgres://u@localhost/x?host=/tmp"), At::Socket("/tmp".into()));
        assert_eq!(at("file:./dev.db"), At::File("./dev.db".into()));
        assert_eq!(at("sqlite:///orchard.db"), At::File("orchard.db".into()));
        assert_eq!(at("sqlite:////srv/orchard.db"), At::File("/srv/orchard.db".into()));
    }

    /// Each of these can make a server on another computer look like this one, if it is read carelessly.
    #[test]
    fn an_address_that_could_mislead_is_never_this_computer() {
        for text in [
            "postgres://localhost/orchard?host=db.orchard.example",
            "postgres://localhost/orchard?hostaddr=203.0.113.7",
            "postgres://localhost/orchard?service=live",
            "postgres://localhost,db.orchard.example/orchard",
            "postgres://db.orchard.example,localhost/orchard",
            "postgres://user:p@localhost@db.orchard.example/orchard",
            "postgres://user:p@db.orchard.example@localhost/orchard",
            "postgres://localhost:pa/ss@db.orchard.example/orchard",
            "postgres://localhost#@db.orchard.example/orchard",
            "postgres://localhost?x@db.orchard.example/orchard",
            "postgres://${DB_HOST}/orchard",
            "postgres://$DB_HOST/orchard",
            "postgres://<host>/orchard",
            "postgres://localhost:${PORT}/orchard",
            "postgres://localhost.orchard.example/orchard",
            "postgres://127.0.0.1.orchard.example/orchard",
            "postgres://2130706433/orchard",
            "postgres://user@/orchard?host=/cloudsql/orchard:europe:live",
            "mongodb+srv://localhost/orchard",
            "mongodb://localhost,db.orchard.example:27017/orchard",
            "prisma://accelerate.example/?api_key=x",
            "libsql://orchard.example",
        ] {
            match at(text) {
                At::Unclear(_) => {}
                At::Host(h, _) => assert!(!is_this_computer(&h), "{text} was read as {h}"),
                other => panic!("{text} was read as {other:?}"),
            }
        }
    }

    #[test]
    fn hosts_are_read_as_each_program_writes_them() {
        for (text, is) in
            [("localhost", "localhost"), ("localhost:27017", "localhost"), ("[::1]:27017", "::1"), ("[::1]", "::1"), ("::1", "::1")]
        {
            assert_eq!(bare(text), is);
        }
        let parts = |kind, host, port| Address::from_parts(kind, host, port, "orchard", None, None);
        let several = parts(Kind::Postgres, "localhost, db.orchard.example,::1", Some("5433"));
        assert_eq!(several.servers(), [("localhost", 5433), ("db.orchard.example", 5433), ("::1", 5433)].map(|(h, p)| (h.to_string(), p)));
        assert_eq!(parts(Kind::Postgres, "a,b", Some("1,2")).shown(), "postgresql://a:1,b:2/orchard");
        for (host, port) in [("a,b,c", "1,2"), ("a,,b", "1"), ("/tmp,a", "1"), ("a,/tmp", "1")] {
            assert!(matches!(parts(Kind::Postgres, host, Some(port)).at, At::Unclear(_)), "{host} {port}");
        }
        // SQL Server's comma stands before a port.
        for (text, port) in [("localhost,1500", 1500), ("tcp:localhost,1500", 1500), ("localhost\\\\EXPRESS,1500", 1500)] {
            assert_eq!(parts(Kind::SqlServer, text, None).at, host("localhost", port), "{text}");
        }
        let with = |text: &str| Address::read(text).unwrap().with_usual_port("5499").shown();
        assert_eq!(with("postgres://ann@a/orchard"), "postgresql://a:5499/orchard");
        assert_eq!(with("postgres://ann@a:5433/orchard"), "postgresql://a:5433/orchard");
        assert_eq!(with("postgres://ann@a,b:5433/orchard"), "postgresql://a:5432,b:5433/orchard", "as PostgreSQL's library does it");
        let other = Address::read("postgres://ann:s3cret@a,b:5433/orchard?sslmode=require").unwrap().naming("a b/c");
        assert_eq!((other.database.as_str(), other.servers().len()), ("a b/c", 2));
        assert_eq!((other.login().1.unwrap().reveal(), other.setting("sslmode").as_deref()), ("s3cret", Some("require")));
        assert_eq!(with("postgres://ann@[::1]/orchard"), "postgresql://[::1]:5499/orchard");
        assert_eq!(with("postgres:///orchard"), "postgresql:///orchard");
    }

    #[test]
    fn several_servers_are_all_kept() {
        let read = |t: &str| Address::read(t).unwrap();
        let three =
            read("mongodb://ann:s3cr%40t@A.orchard.example,b.orchard.example:27018,[::1]:27019,a.orchard.example/orchard?replicaSet=rs0");
        let want = [("a.orchard.example", 27017), ("b.orchard.example", 27018), ("::1", 27019)].map(|(h, p)| (h.to_string(), p));
        assert_eq!(three.servers(), want);
        assert_eq!(three.shown(), "mongodb://a.orchard.example:27017,b.orchard.example:27018,[::1]:27019/orchard");
        // One of them, with the login and the settings of the whole.
        let more = [("authSource", "admin"), ("replicaSet", "other")].map(|(n, v)| (n.to_string(), v.to_string()));
        let one = three.on(&want[1..2], &more);
        assert_eq!((one.at.clone(), one.servers()), (host("b.orchard.example", 27018), want[1..2].to_vec()));
        assert_eq!(one.login().1.unwrap().reveal(), "s3cr@t");
        assert_eq!((one.setting("replicaSet").as_deref(), one.setting("authSource").as_deref()), (Some("rs0"), Some("admin")));
        assert_eq!((one.database.as_str(), one.whole.reveal().contains("other")), ("orchard", false));
        let far = three.clone().behind("gate").on(&want[..1], &[]);
        assert_eq!(far.at, At::Behind { ssh: "gate".into(), host: "a.orchard.example".into(), port: 27017 });
        // The network says where this leads.
        let found = read("mongodb+srv://ann@cluster0.orchard.example/orchard?retryWrites=true");
        assert!(found.is_looked_up() && !three.is_looked_up());
        let on = found.on(&want[..2], &more);
        assert!(!on.is_looked_up() && on.servers().len() == 2 && on.setting("retryWrites").as_deref() == Some("true"));
        for bad in ["mongodb+srv://a.orchard.example,b.orchard.example/orchard", "mongodb+srv://a.orchard.example:27018/orchard"] {
            assert!(matches!(at(bad), At::Unclear(_)), "{bad}");
        }
    }

    #[test]
    fn what_is_no_address_is_left_alone() {
        for text in [
            "",
            "orchard",
            "https://orchard.example",
            "redis-cache:6379",
            "mysql:8.4",
            "postgres",
            "C:\\orchard",
            "smtp://mail.example",
            "note: postgres://x",
        ] {
            assert_eq!(Address::read(text), None, "{text}");
        }
    }

    #[test]
    fn a_password_never_shows() {
        for text in [
            "postgres://ann:s3cret@db.example/x",
            "postgres://ann:s3cret@${HOST}/x",
            "postgres://ann:s3cr@et@db.example/x",
            "postgres://ann:pw/s3cret@db.example/x",
            "postgres://ann:pw/s3cret/more@db.example:5432/x?sslmode=require",
            "postgres://ann:pw?s3cret@db.example/x",
            "postgres://ann:pw#s3cret@db.example/x",
            "mysql://ann:p@pw/s3cret@db.example/x",
            "mysql://ann:p@pw?s3cret@db.example/x",
            "sqlserver://db;user=ann;password=s3cret",
        ] {
            let a = Address::read(text).unwrap();
            for shown in [a.shown(), format!("{a:?}")] {
                assert!(!shown.contains("s3cr"), "{shown}");
            }
        }
        let a = Address::from_parts(Kind::Postgres, "db.example", Some("5432"), "x", Some("ann"), Some("s3cr/@et"));
        assert!(!format!("{a:?} {}", a.shown()).contains("s3cr"));
        assert_eq!(Address::read(a.whole.reveal()).unwrap().at, host("db.example", 5432), "what connects must lead to the same place");
    }

    #[test]
    fn a_login_is_read_and_can_move() {
        let a = Address::read("postgres://ann:s3cr%40t@db:5432/orchard").unwrap().moved("localhost", 5433);
        let (user, password) = a.login();
        assert_eq!((a.shown().as_str(), user.as_deref()), ("postgresql://localhost:5433/orchard", Some("ann")));
        assert_eq!(password.unwrap().reveal(), "s3cr@t");
        assert_eq!(Address::read("redis://:s3cret@localhost").unwrap().login().1.unwrap().reveal(), "s3cret");
    }

    #[test]
    fn single_settings_are_read() {
        let parts = |h, p| Address::from_parts(Kind::MySql, h, p, "orchard", None, None).at;
        assert_eq!(parts("127.0.0.1", None), host("127.0.0.1", 3306));
        assert_eq!(parts("localhost", Some("3307")), host("localhost", 3307));
        assert_eq!(parts("localhost:3308", None), host("localhost", 3308));
        assert_eq!(parts("::1", Some("3307")), host("::1", 3307));
        assert_eq!(parts("/tmp/mysql.sock", None), At::Socket("/tmp/mysql.sock".into()));
        assert_eq!(parts("", None), At::Socket(String::new()));
        assert!(matches!(parts("${HOST}", None), At::Unclear(_)));
        assert!(matches!(parts("localhost@db.example", None), At::Unclear(_)));
    }
}
