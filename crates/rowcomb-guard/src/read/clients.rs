//! The databases' own programs: which options they take, what they are asked to do, and where.
use super::{Aim, Around, Options, Walk};
use crate::sql::{self, Brought, Move};
use rowcomb_reach::address::{Address, At, Kind};
use std::collections::BTreeMap;

/// Something that the guard has no text of.
pub(super) const UNSEEN: &str = "$(…)";
pub(super) const CANT_SEE: &str = "run something that can't be seen here";

const POSTGRES: [&str; 14] = [
    "--host",
    "--port",
    "--username",
    "--dbname",
    "--command",
    "--file",
    "--pset",
    "--variable",
    "--set",
    "--output",
    "--log-file",
    "--field-separator",
    "--record-separator",
    "--table-attr",
];
const RESTORE: [&str; 18] = [
    "--host",
    "--port",
    "--username",
    "--dbname",
    "--role",
    "--file",
    "--format",
    "--index",
    "--jobs",
    "--use-list",
    "--schema",
    "--exclude-schema",
    "--function",
    "--superuser",
    "--table",
    "--trigger",
    "--section",
    "--filter",
];
const MYSQL: [&str; 25] = [
    "--dns-srv-name",
    "--host",
    "--port",
    "--user",
    "--database",
    "--execute",
    "--socket",
    "--protocol",
    "--init-command",
    "--default-character-set",
    "--defaults-file",
    "--defaults-extra-file",
    "--defaults-group-suffix",
    "--login-path",
    "--delimiter",
    "--pager",
    "--tee",
    "--prompt",
    "--connect-timeout",
    "--max-allowed-packet",
    "--ssl-ca",
    "--ssl-cert",
    "--ssl-key",
    "--ssl-mode",
    "--default-auth",
];
const REDIS: [&str; 15] = [
    "--cluster",
    "--host",
    "--port",
    "--user",
    "--pass",
    "--sni",
    "--cacert",
    "--cacertdir",
    "--cert",
    "--key",
    "--pattern",
    "--eval",
    "--rdb",
    "--functions-rdb",
    "--show-pushes",
];
const MONGO: [&str; 12] = [
    "--host",
    "--port",
    "--username",
    "--password",
    "--authenticationDatabase",
    "--authenticationMechanism",
    "--eval",
    "--file",
    "--tlsCAFile",
    "--tlsCertificateKeyFile",
    "--apiVersion",
    "--db",
];

/// Whether this is a program that talks to a database directly.
pub(super) fn is_client(name: &str) -> bool {
    read(name, &[]).is_some()
}

fn read(name: &str, all: &[String]) -> Option<(Kind, Options)> {
    let with = |short: &[&'static str], long: &[&'static str]| Options::read(all, &[short, long].concat());
    Some(match name {
        "psql" => (Kind::Postgres, with(&["-c", "-d", "-f", "-F", "-h", "-L", "-o", "-p", "-P", "-R", "-T", "-U", "-v"], &POSTGRES)),
        "pgcli" => (Kind::Postgres, with(&["-h", "-p", "-U", "-u", "-v", "-d", "-D", "-l"], &POSTGRES)),
        "pg_restore" => {
            (Kind::Postgres, with(&["-d", "-f", "-F", "-h", "-I", "-j", "-L", "-n", "-N", "-p", "-P", "-S", "-t", "-T", "-U"], &RESTORE))
        }
        "cockroach" => (Kind::Postgres, with(&["-e", "-d", "-u"], &["--execute", "--url", "--host", "--database", "--user", "--file"])),
        "usql" => (Kind::Unknown, with(&["-c", "-f", "-o", "-v", "-P"], &["--command", "--file", "--set", "--variable", "--pset"])),
        "mysql" | "mariadb" | "mycli" => {
            // Its password only counts if it is attached: `-ps3cret`. Without this, its letters would be taken for options.
            let plain = |w: &String| !(w.starts_with("-p") && !w.starts_with("-p=") && w.len() > 2);
            let all: Vec<String> = all.iter().filter(|w| plain(w)).cloned().collect();
            (Kind::MySql, Options::read(&all, &[&["-h", "-P", "-u", "-D", "-e", "-S"][..], &MYSQL].concat()))
        }
        "mysqlsh" => {
            let plain = |w: &String| !(w.starts_with("-p") && w.len() > 2);
            let all: Vec<String> = all.iter().filter(|w| plain(w)).cloned().collect();
            let long = ["--host", "--port", "--user", "--schema", "--execute", "--file", "--uri", "--socket"];
            (Kind::MySql, Options::read(&all, &[&["-h", "-P", "-u", "-D", "-e", "-f", "-S"][..], &long].concat()))
        }
        "sqlite3" | "litecli" => {
            (Kind::Sqlite, Options::plain(all, &["-cmd", "-init", "-separator", "-newline", "-nullvalue", "-maxsize", "-mmap", "-vfs"]))
        }
        "duckdb" => {
            let valued =
                ["-cmd", "-c", "-s", "-f", "-init", "-separator", "-newline", "-nullvalue", "-storage-version", "-format-file", "-manual"];
            (Kind::DuckDb, Options::plain(all, &valued))
        }
        "redis-cli" | "valkey-cli" => (Kind::Redis, with(&["-h", "-p", "-s", "-u", "-n", "-a", "-r", "-i", "-d", "-D"], &REDIS)),
        "mongosh" | "mongo" => (Kind::Mongo, with(&["-u", "-p", "-f"], &MONGO)),
        "sqlcmd" => (
            Kind::SqlServer,
            with(&["-S", "-d", "-U", "-P", "-Q", "-q", "-i", "-o", "-v", "-w", "-h", "-s", "-l", "-t", "-a", "-H", "-K"], &[]),
        ),
        "clickhouse-client" | "clickhouse" => (
            Kind::ClickHouse,
            with(&["-q", "-u", "-h", "-d"], &["--query", "--user", "--password", "--host", "--port", "--database", "--queries-file"]),
        ),
        _ => return None,
    })
}

impl Walk<'_> {
    pub(super) fn clients(&mut self, name: &str, rest: &[String], input: Option<String>, around: &Around) {
        let all: Vec<String> = rest.iter().map(|w| self.word(w, around)).collect();
        let Some((kind, o)) = read(name, &all) else { return };
        // `"$@"` in a function, whose words come from somewhere else.
        let passed_on = all.iter().any(|w| w == "$@" || w == "$*");
        let file = |f: &str| self.file(&self.path(f, around), around).unwrap_or(UNSEEN.into());
        let mut alone = o.alone.clone();
        // `redis-cli --cluster call host:port FLUSHALL`
        let mut cluster = None;
        if o.value(&["--cluster"]).is_some() && !alone.is_empty() {
            cluster = Some(alone.remove(0));
        }
        // What it is asked to do: in the command, in files, or on its input.
        let mut texts = if name == "pg_restore" {
            // What stands alone is the backup, and without a database it only prints.
            alone.clear();
            if o.value(&["-d", "--dbname"]).is_none() {
                return;
            }
            vec![]
        } else {
            let names = ["-c", "--command", "-e", "--execute", "-Q", "-q", "--query", "-cmd", "--init-command"];
            let mut texts = o.values(&names);
            if kind == Kind::DuckDb {
                texts.extend(o.values(&["-s"]));
            }
            texts.extend(o.values(&["--eval"]).into_iter().map(|t| if kind == Kind::Redis { file(&t) } else { t }));
            for f in o.values(&["-f", "--file", "-i", "-init", "--queries-file"]) {
                texts.push(if f == "-" { input.clone().unwrap_or_default() } else { file(&f) });
            }
            texts
        };
        match kind {
            k if k.is_file() && !alone.is_empty() => texts.extend(alone.drain(1..)),
            Kind::Redis => texts.push(std::mem::take(&mut alone).join(" ")),
            Kind::Mongo => {
                let (files, others): (Vec<_>, Vec<_>) = alone.into_iter().partition(|w| w.ends_with(".js"));
                texts.extend(files.iter().map(|f| file(f)));
                alone = others;
            }
            _ => {}
        }
        if texts.iter().all(|t| t.trim().is_empty()) {
            texts.extend(input);
        }
        // `\i file` and its like read another file.
        let calls = ["\\i ", "\\ir ", "\\include ", "\\include_relative ", ".read ", "source ", "\\. "];
        for t in texts.clone() {
            let called = |l: &str| calls.iter().find_map(|c| l.trim().strip_prefix(c)).map(|f| file(f.trim().trim_end_matches(';')));
            texts.extend(t.lines().filter_map(called));
        }
        let other = matches!(kind, Kind::Redis | Kind::Mongo);
        let mut what = texts.iter().find_map(|t| match kind {
            _ if other => sql::destroys_other(t),
            Kind::SqlServer => sql::destroys_there(t),
            _ => sql::destroys(t),
        });
        if name == "pg_restore" {
            what = o.has(&["-c", "--clean"]).then(|| "drop everything that the backup holds and put the backup in its place".into());
        }
        // The names of the keys come from somewhere else, usually from a list of all of them.
        if kind == Kind::Redis
            && what.is_none()
            && texts.last().is_some_and(|t| {
                let t = t.trim().to_lowercase();
                ["del", "unlink"].contains(&t.as_str()) || t.starts_with("del $(") || t.starts_with("unlink $(")
            })
        {
            what = Some("delete many keys".into());
        }
        // `destroys` finds nothing in a text that nobody can see. Then the target decides whether that is fine.
        if what.is_none() && (passed_on || texts.iter().any(|t| sql::begins_unseen(t))) {
            what = Some(CANT_SEE.into());
        }
        let Some(what) = what else { return };
        if kind.is_file() {
            return self.on_files(what, alone.first(), &texts, around);
        }

        let given = o
            .value(&["-d", "--dbname", "--database", "-D", "--url", "--uri", "--schema"])
            .filter(|_| kind != Kind::Mongo && kind != Kind::Redis)
            .or(alone.first().cloned())
            .or(o.value(&["-u"]).filter(|_| kind == Kind::Redis));
        let mut host = o.value(&["-h", "--host", "-S", "--socket", "-s"]).filter(|_| !kind.is_file());
        let mut port = o.value(if kind == Kind::MySql { &["-P", "--port"] } else { &["-p", "--port"] });
        if let Some((h, p)) = cluster.as_deref().and_then(|c| c.rsplit_once(':')) {
            (host, port) = (Some(h.to_string()), Some(p.to_string()));
        }
        if kind == Kind::MySql {
            // These files hold what the options would say.
            if o.value(&["--login-path"]).is_some() {
                return self.hit(what, Aim::Hidden("The server stands in the user's own login path.".into()), around);
            }
            if o.value(&["--dns-srv-name"]).is_some() {
                return self.hit(what, Aim::Hidden(LOOKED_UP.into()), around);
            }
            if let Some(f) = o.value(&["--defaults-extra-file", "--defaults-file"]) {
                let Some(text) = self.file(&self.path(&f, around), around) else {
                    return self.hit(what, Aim::Hidden(format!("The server may stand in {f}, which can't be read.")), around);
                };
                let of = |n: &str| {
                    let mut all = text.lines().filter_map(|l| l.split_once('='));
                    all.find(|(k, _)| k.trim() == n).map(|(_, v)| v.trim().trim_matches(['"', '\'']).to_string())
                };
                (host, port) = (host.or(of("host")), port.or(of("port")));
            }
        }
        let aim = match given {
            Some(a) if a.contains("://") => Aim::Address(a),
            // `mongosh host:port/database`, and `mysqlsh user@host:port/database`
            // A name alone is a database for MongoDB's shell. With a port behind it, it is a server.
            Some(a) if host.is_none() && (kind == Kind::Mongo && a.contains(['/', '.', ':']) || name == "mysqlsh" && a.contains('@')) => {
                let word = if kind == Kind::Mongo { "mongodb" } else { "mysql" };
                Aim::Address(format!("{word}://{a}"))
            }
            Some(a) if kind == Kind::Postgres && a.contains('=') => conninfo(&a, host, port),
            Some(a) if a.contains('$') => Aim::Address(a),
            Some(a) => Aim::Parts { kind, host, port, database: a },
            // Redis has numbers instead of names.
            None if kind == Kind::Redis => Aim::Parts { kind, host, port, database: o.value(&["-n"]).unwrap_or_default() },
            None => Aim::Parts { kind, host, port, database: String::new() },
        };
        // The text itself can move on. Both places count, because it isn't clear what happens where.
        let moved = if kind == Kind::Redis {
            texts.iter().filter_map(|t| sql::selects(t)).next_back().map(Move::Database)
        } else {
            texts.iter().filter_map(|t| sql::moves_on(t)).next_back()
        };
        match moved {
            Some(Move::Address(a)) if a.contains("://") => self.hit(what.clone(), Aim::Address(a), around),
            Some(Move::Address(a)) => self.hit(what.clone(), conninfo(&a, None, None), around),
            Some(Move::Server(host, port, database)) => {
                self.hit(what.clone(), Aim::Parts { kind, host: Some(host), port, database }, around)
            }
            Some(Move::Database(name)) => {
                for aim in with_database(&aim, name) {
                    self.hit(what.clone(), aim, around);
                }
            }
            None => {}
        }
        self.hit(what, aim, around);
    }

    /// SQLite and DuckDB work on a file, and on whatever else their text brings in. Which of them it is about isn't clear, so each of them counts.
    fn on_files(&mut self, what: String, file: Option<&String>, texts: &[String], around: &Around) {
        for b in texts.iter().flat_map(|t| sql::brings_in(t)) {
            let aim = match b {
                Brought::Named(t, is) => self.brought(&t, is.as_deref(), around),
                Brought::Unseen => Some(Aim::Hidden("What it attaches can't be seen here.".into())),
            };
            if let Some(aim) = aim {
                self.hit(what.clone(), aim, around);
            }
        }
        match file.and_then(|f| self.brought(f, None, around)) {
            Some(aim) => self.hit(what, aim, around),
            // What is only in the memory is gone with the program. But a text that nobody can see could bring in anything.
            None if what == CANT_SEE => self.hit(what, Aim::Nothing("It names no file.".into()), around),
            None => {}
        }
    }

    /// Where something leads that DuckDB or SQLite can open. `None` if it is only in the memory.
    fn brought(&self, text: &str, is: Option<&str>, around: &Around) -> Option<Aim> {
        let server = |rest: &str, mysql: bool| match conninfo(rest, None, None) {
            Aim::Parts { host, port, database, .. } if mysql => Aim::Parts { kind: Kind::MySql, host, port, database },
            aim => aim,
        };
        if text.contains("://") || text.contains('$') && is.is_some() {
            return Some(Aim::Address(text.to_string()));
        }
        // `md:orchard`, but not `C:\orchard.db`
        let (before, rest) = text.split_once(':').filter(|(b, _)| b.len() != 1 && !b.contains(['/', '\\', '.', '='])).unwrap_or(("", text));
        match (before.to_ascii_lowercase().as_str(), is.unwrap_or("")) {
            ("md" | "motherduck", _) => Some(Aim::Hidden("MotherDuck keeps it on servers of its own.".into())),
            ("", _) if text.starts_with(":memory:") || text.is_empty() && is.is_none() => None,
            ("postgres" | "postgresql", _) | ("", "POSTGRES" | "POSTGRES_SCANNER") => Some(server(rest, false)),
            ("mysql", _) | ("", "MYSQL" | "MYSQL_SCANNER") => Some(server(rest, true)),
            ("" | "sqlite" | "duckdb" | "file", "" | "SQLITE" | "SQLITE_SCANNER" | "DUCKDB") => {
                let file = self.path(rest.split('?').next().unwrap_or(rest), around);
                Some(Aim::Parts { kind: Kind::DuckDb, host: None, port: None, database: file.to_string_lossy().into_owned() })
            }
            _ => Some(Aim::Hidden(format!("Where {text} leads can't be told from here."))),
        }
    }
}

/// MySQL's own way to let the network say which servers are meant.
pub(super) const LOOKED_UP: &str = "The network says which servers it means.";

/// `host=… dbname = '…'`, as PostgreSQL's own programs take it. A value can stand in quotes, and spaces around the sign don't count.
fn settings(text: &str) -> Option<BTreeMap<String, String>> {
    let (mut all, mut left) = (BTreeMap::new(), text.trim_start());
    while !left.is_empty() {
        let (name, rest) = left.split_once('=')?;
        let name = name.trim_end();
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        let quoted = rest.starts_with('\'');
        let (mut value, mut end, mut escaped, mut closed) = (String::new(), rest.len(), false, !quoted);
        for (i, c) in rest.char_indices().skip(usize::from(quoted)) {
            match c {
                _ if escaped => {
                    value.push(c);
                    escaped = false;
                }
                '\\' => escaped = true,
                '\'' if quoted => {
                    (end, closed) = (i + 1, true);
                    break;
                }
                c if !quoted && c.is_whitespace() => {
                    end = i;
                    break;
                }
                c => value.push(c),
            }
        }
        if !closed {
            return None;
        }
        all.insert(name.to_string(), value);
        left = rest[end..].trim_start();
    }
    Some(all)
}

/// The same as an aim. The host and the port are those that stand beside it.
pub(super) fn conninfo(text: &str, host: Option<String>, port: Option<String>) -> Aim {
    let Some(parts) = settings(text) else { return Aim::Hidden("The address in it can't be read with certainty.".into()) };
    let of = |n: &str| parts.get(n).filter(|v| !v.is_empty()).cloned();
    if parts.contains_key("service") {
        return Aim::Hidden("It uses a service that is defined somewhere else.".into());
    }
    Aim::Parts {
        kind: Kind::Postgres,
        host: of("hostaddr").or(of("host")).or(host),
        port: of("port").or(port),
        database: of("dbname").unwrap_or_default(),
    }
}

/// The same server, and another database on it. With several servers, that is one on each.
fn with_database(aim: &Aim, name: String) -> Vec<Aim> {
    let on = |kind, host, port| Aim::Parts { kind, host, port, database: name.clone() };
    match aim {
        Aim::Parts { kind, host, port, .. } => vec![on(*kind, host.clone(), port.clone())],
        Aim::Address(a) => match Address::read(a) {
            Some(a) => match &a.at {
                At::Host(..) => a.servers().into_iter().map(|(h, p)| on(a.kind, Some(h), Some(p.to_string()))).collect(),
                At::Socket(s) => vec![on(a.kind, Some(s.clone()).filter(|s| !s.is_empty()), None)],
                _ => vec![],
            },
            None => vec![],
        },
        _ => vec![],
    }
}
