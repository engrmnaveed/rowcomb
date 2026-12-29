//! Throwaway servers in containers, for Rowcomb's own tests.
//!
//! Every container is called `rowcomb-test-…`, has a limit on its memory, and goes when the test ends, also when it fails.
//! It must never touch a container that it didn't start.
pub mod dns;

use std::{
    process::{Command, Stdio},
    sync::{
        Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// DuckDB's own program, for tests whose names begin with `with_duckdb`. `scripts/duckdb.sh` fetches it into this folder.
pub fn duckdb() -> std::path::PathBuf {
    let own = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/duckdb").join(if cfg!(windows) {
        "duckdb.exe"
    } else {
        "duckdb"
    });
    let program = std::env::var_os("ROWCOMB_DUCKDB").map_or(own, Into::into);
    assert!(program.is_file(), "these tests need DuckDB's own program: scripts/duckdb.sh");
    program
}
/// Runs statements on a file with that program, as any other program would, and returns what it prints. An error is an error.
pub fn duck(file: &std::path::Path, sql: &str) -> Result<String, String> {
    use std::io::Write as _;
    let mut c = Command::new(duckdb());
    c.args(["-no-init", "-batch", "-no-agent", "-bail", "-list", "-noheader"]).arg(file).env("TZ", "UTC");
    let mut c = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut input = c.stdin.take().unwrap();
    let sql = sql.to_string();
    let told = std::thread::spawn(move || drop(input.write_all(sql.as_bytes())));
    let out = c.wait_with_output().unwrap();
    told.join().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim_end().to_string();
    if out.status.success() { Ok(text(&out.stdout)) } else { Err(text(&out.stderr)) }
}

/// Runs Docker and returns what it prints. A test can't go on without it, so a failure ends it.
pub fn docker(args: &[&str]) -> String {
    let out = Command::new("docker").args(args).stdin(Stdio::null()).output().expect("these tests need Docker");
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// So many large servers run at once, at most. The computer has other containers as well, and those must not run out of memory because of us.
/// A test must not wait for a second one on the same thread while it holds the first, except where there are few.
const LARGE: usize = 3;
static RUNNING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
struct Place;
impl Place {
    fn new() -> Place {
        let mut n = RUNNING.1.wait_while(RUNNING.0.lock().unwrap(), |n| *n >= LARGE).unwrap();
        *n += 1;
        Place
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        *RUNNING.0.lock().unwrap() -= 1;
        RUNNING.1.notify_one();
    }
}

/// A container that goes when this value does.
pub struct Container {
    pub name: String,
    /// The port on this computer that leads to it.
    pub port: u16,
    /// Given back after the container is gone.
    place: Option<Place>,
}
impl Drop for Container {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", "-v", &self.name]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// A network in which containers find each other by name.
pub struct Network(pub String);
impl Network {
    pub fn new() -> Network {
        let n = Network(name("net"));
        docker(&["network", "create", &n.0]);
        n
    }
}
impl Default for Network {
    fn default() -> Self {
        Network::new()
    }
}
impl Drop for Network {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["network", "rm", &self.0]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

fn name(what: &str) -> String {
    format!("rowcomb-test-{what}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Waits until something is true, for half a minute at most.
pub fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(30), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl Container {
    /// Starts an image. `inside` is the port that the server listens on in its container.
    pub fn start(what: &str, image: &str, inside: u16, options: &[&str], command: &[&str]) -> Container {
        let name = name(what);
        let publish = format!("127.0.0.1::{inside}");
        let front = ["run", "-d", "--name", &name, "--memory", "512m", "-p", &publish];
        docker(&[&front[..], options, &[image], command].concat());
        // From here on it goes by itself, whatever happens.
        let mut c = Container { name, port: 0, place: None };
        let shown = docker(&["port", &c.name, &inside.to_string()]);
        c.port = shown.lines().next().and_then(|l| l.rsplit(':').next()).and_then(|p| p.parse().ok()).expect("a port");
        c
    }

    /// Runs a program in the container.
    pub fn run(&self, args: &[&str]) -> String {
        docker(&[&["exec", &self.name], args].concat())
    }

    /// PostgreSQL with an empty database, and `postgres` as a login without a password.
    pub fn postgres(database: &str, options: &[&str]) -> Container {
        let named = format!("POSTGRES_DB={database}");
        let own = ["-e", "POSTGRES_HOST_AUTH_METHOD=trust", "-e", &named, "--tmpfs", "/var/lib/postgresql/data"];
        let c = Container::start("postgres", "postgres:17-alpine", 5432, &[&own[..], options].concat(), &["-c", "fsync=off"]);
        // It starts once to set itself up, and only the second time does it listen on the network.
        wait_for("PostgreSQL", || {
            let ask = ["exec", &c.name, "pg_isready", "-q", "-h", "127.0.0.1", "-d", database];
            Command::new("docker").args(ask).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        });
        c
    }

    /// Asks through the server's own program, so that a test doesn't have to trust ours.
    pub fn psql(&self, database: &str, sql: &str) -> String {
        self.run(&["psql", "-h", "127.0.0.1", "-U", "postgres", "-d", database, "-v", "ON_ERROR_STOP=1", "-qAtX", "-c", sql])
    }

    /// MySQL or MariaDB with an empty database. The login is `root` with the password `s3cret`.
    pub fn mysql(image: &str, database: &str, options: &[&str]) -> Container {
        let named = format!("MYSQL_DATABASE={database}");
        let own = ["--memory", "1g", "-e", "MYSQL_ROOT_PASSWORD=s3cret", "-e", &named, "-e", "MARIADB_AUTO_UPGRADE=0"];
        // It is thrown away, so it doesn't have to survive anything.
        let quick = ["--innodb-flush-log-at-trx-commit=0", "--innodb-doublewrite=0", "--skip-log-bin", "--innodb-buffer-pool-size=128M"];
        let place = Place::new();
        let mut c = Container::start("mysql", image, 3306, &[&own[..], options].concat(), &quick);
        c.place = Some(place);
        // While it sets itself up, it doesn't listen on the network.
        wait_for("MySQL", || c.try_mysql(database, "select 1").is_ok());
        c
    }

    /// Asks through the server's own program. Every row is a line, with tabs between its values.
    pub fn mysql_ask(&self, database: &str, sql: &str) -> String {
        self.try_mysql(database, sql).unwrap_or_else(|e| panic!("{sql}: {e}"))
    }
    pub fn try_mysql(&self, database: &str, sql: &str) -> Result<String, String> {
        // The program has another name in MariaDB's image.
        let ask = "exec $(command -v mysql || command -v mariadb) -uroot -h127.0.0.1 --protocol=tcp --default-character-set=utf8mb4 --batch --raw -N \"$1\" -e \"$2\"";
        let out = Command::new("docker")
            .args(["exec", "-e", "MYSQL_PWD=s3cret", &self.name, "sh", "-c", ask, "sh", database, sql])
            .stdin(Stdio::null())
            .output()
            .expect("these tests need Docker");
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim_end_matches('\n').to_string();
        if out.status.success() { Ok(text(&out.stdout)) } else { Err(text(&out.stderr)) }
    }
    /// The structure of a database, as the server's own program writes it. What it can't read any more is in there as an error.
    pub fn mysql_structure(&self, database: &str) -> String {
        let dump = "$(command -v mysqldump || command -v mariadb-dump) -uroot -h127.0.0.1 --protocol=tcp --no-data --routines --triggers --events --skip-comments --no-tablespaces --skip-lock-tables --force \"$1\" 2>&1; true";
        docker(&["exec", "-e", "MYSQL_PWD=s3cret", &self.name, "sh", "-c", dump, "sh", database])
    }

    /// MongoDB, alone or as a replica set of one. `more` are options of the server itself.
    pub fn mongo(image: &str, set: bool, options: &[&str], more: &[&str]) -> Container {
        let own = ["--memory", "1g", "--tmpfs", "/data/db"];
        let quick = ["mongod", "--bind_ip_all", "--wiredTigerCacheSizeGB", "0.25"];
        let group = if set { &["--replSet", "orchard"][..] } else { &[] };
        let place = Place::new();
        let mut c = Container::start("mongo", image, 27017, &[&own[..], options].concat(), &[&quick[..], group, more].concat());
        c.place = Some(place);
        let ready = if set {
            // Nobody but the server itself has to know it by this name.
            "try { rs.status() } catch (e) { rs.initiate({_id: 'orchard', members: [{_id: 0, host: 'localhost:27017'}]}) }; db.hello().isWritablePrimary"
        } else {
            "db.hello().isWritablePrimary"
        };
        wait_for("MongoDB", || c.try_mongo("admin", ready).is_ok_and(|t| t.ends_with("true")));
        c
    }
    /// Three servers of MongoDB that belong together, in one container. They know each other as `a`, `b` and `c.orchard.example`, and stand
    /// at the ports 27017 to 27019. The first one is written to. The ports on this computer come in the same order. `before` is done before
    /// they start, and `more` are options of the servers themselves.
    pub fn mongo_group(image: &str, options: &[&str], before: &str, more: &str) -> (Container, [u16; 3]) {
        let names = ["a", "b", "c"].map(|n| format!("{n}.orchard.example:127.0.0.1"));
        let hosts = names.iter().flat_map(|n| ["--add-host", n]);
        let ports = ["-p", "127.0.0.1::27018", "-p", "127.0.0.1::27019", "--memory", "1500m", "--tmpfs", "/data/db"];
        let all: Vec<&str> = hosts.chain(ports).chain(options.iter().copied()).collect();
        let run = format!(
            "{before} for p in 27017 27018 27019; do mkdir /data/db/$p; mongod --port $p --dbpath /data/db/$p --bind_ip_all --replSet orchard --wiredTigerCacheSizeGB 0.25 {more} --logpath /tmp/$p.log & done; sleep 100000"
        );
        let place = Place::new();
        let mut c = Container::start("group", image, 27017, &all, &["bash", "-c", &run]);
        c.place = Some(place);
        let make = "try { rs.status() } catch (e) { rs.initiate({_id: 'orchard', settings: {electionTimeoutMillis: 2000}, members: [{_id: 0, host: 'a.orchard.example:27017', priority: 2}, {_id: 1, host: 'b.orchard.example:27018'}, {_id: 2, host: 'c.orchard.example:27019'}]}) }; db.hello().isWritablePrimary && rs.status().members.every((m) => m.state < 3)";
        wait_for("a group of MongoDB", || c.try_mongo("admin", make).is_ok_and(|t| t.ends_with("true")));
        let port = |inside: &str| docker(&["port", &c.name, inside]).lines().next().unwrap().rsplit(':').next().unwrap().parse().unwrap();
        let ports = [c.port, port("27018"), port("27019")];
        (c, ports)
    }
    /// The same as `mongo_ask`, at one of the servers of a group.
    pub fn mongo_at(&self, inside: u16, database: &str, script: &str) -> Result<String, String> {
        let port = inside.to_string();
        let ask = ["exec", &self.name, "mongosh", "--quiet", "--norc", "--port", &port, database, "--eval", script];
        let out = Command::new("docker").args(ask).stdin(Stdio::null()).output().expect("these tests need Docker");
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim_end_matches('\n').to_string();
        if out.status.success() { Ok(text(&out.stdout)) } else { Err(text(&out.stdout) + &text(&out.stderr)) }
    }
    /// Runs a program in the server's own shell, and returns what it prints.
    pub fn mongo_ask(&self, database: &str, script: &str) -> String {
        self.try_mongo(database, script).unwrap_or_else(|e| panic!("{script}: {e}"))
    }
    pub fn try_mongo(&self, database: &str, script: &str) -> Result<String, String> {
        let out = Command::new("docker")
            .args(["exec", &self.name, "mongosh", "--quiet", "--norc", database, "--eval", script])
            .stdin(Stdio::null())
            .output()
            .expect("these tests need Docker");
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim_end_matches('\n').to_string();
        if out.status.success() { Ok(text(&out.stdout)) } else { Err(text(&out.stdout) + &text(&out.stderr)) }
    }

    /// Redis or Valkey, without a password and without writing anything to a disk.
    /// ClickHouse with the login `ann` and the password `s3cret`, who may do everything.
    pub fn clickhouse(options: &[&str]) -> Container {
        let own = [
            "--memory",
            "2g",
            "--tmpfs",
            "/var/lib/clickhouse",
            "-e",
            "CLICKHOUSE_USER=ann",
            "-e",
            "CLICKHOUSE_PASSWORD=s3cret",
            "-e",
            "CLICKHOUSE_DEFAULT_ACCESS_MANAGEMENT=1",
            "-e",
            "CLICKHOUSE_DB=orchard",
        ];
        let place = Place::new();
        let mut c = Container::start("clickhouse", "clickhouse/clickhouse-server:25.8", 8123, &[&own[..], options].concat(), &[]);
        c.place = Some(place);
        // While it sets itself up, it listens to nobody outside.
        wait_for("ClickHouse", || {
            std::net::TcpStream::connect(("127.0.0.1", c.port)).is_ok() && c.try_clickhouse("select 1").is_ok_and(|t| t == "1")
        });
        c
    }
    pub fn clickhouse_ask(&self, sql: &str) -> String {
        self.try_clickhouse(sql).unwrap_or_else(|e| panic!("{sql}: {e}"))
    }
    pub fn try_clickhouse(&self, sql: &str) -> Result<String, String> {
        let out = Command::new("docker")
            .args([
                "exec",
                &self.name,
                "clickhouse-client",
                "--host",
                "127.0.0.1",
                "-u",
                "ann",
                "--password",
                "s3cret",
                "-d",
                "orchard",
                "--multiquery",
                "-q",
                sql,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }

    pub fn redis(image: &str, options: &[&str]) -> Container {
        let program = if image.contains("valkey") { "valkey-server" } else { "redis-server" };
        let c = Container::start("redis", image, 6379, options, &[program, "--save", "", "--appendonly", "no"]);
        wait_for("Redis", || {
            Command::new("docker").args(["exec", &c.name, "redis-cli", "ping"]).output().is_ok_and(|o| o.stdout.starts_with(b"PONG"))
        });
        c
    }
    /// Asks through the server's own program.
    pub fn redis_ask(&self, database: &str, words: &[&str]) -> String {
        self.run(&[&["redis-cli", "-n", database], words].concat())
    }
}
