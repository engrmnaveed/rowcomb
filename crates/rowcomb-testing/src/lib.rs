//! Throwaway servers in containers, for Rowcomb's own tests.
//!
//! Every container is called `rowcomb-test-…`, has a limit on its memory, and goes when the test ends, also when it fails.
//! It must never touch a container that it didn't start.
use std::{
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Runs Docker and returns what it prints. A test can't go on without it, so a failure ends it.
pub fn docker(args: &[&str]) -> String {
    let out = Command::new("docker").args(args).stdin(Stdio::null()).output().expect("these tests need Docker");
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A container that goes when this value does.
pub struct Container {
    pub name: String,
    /// The port on this computer that leads to it.
    pub port: u16,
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
        let mut c = Container { name, port: 0 };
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
        let c = Container::start("mysql", image, 3306, &[&own[..], options].concat(), &quick);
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

    /// Redis or Valkey, without a password and without writing anything to a disk.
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
