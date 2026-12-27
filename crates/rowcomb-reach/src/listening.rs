//! Who listens on a port of this computer.
//!
//! `localhost` can be the end of a tunnel to a production server. So an address on this computer only counts as local when a database,
//! or a container with one, is seen listening. Whoever can't be recognised is unknown, never local.
use crate::address::Kind;
use std::{
    net::{IpAddr, SocketAddr, TcpStream},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listener {
    Nobody,
    /// A database's own program, or a container made from a database's image.
    Database(String),
    /// Something that passes everything on to another computer.
    Tunnel(String),
    /// Somebody listens. The name is empty if this system doesn't tell.
    Unknown(String),
}

/// Asks who listens. Tests bring their own answers.
pub trait Listening {
    fn who(&self, port: u16) -> Listener;
    /// Whether we run in a container ourselves, as in a development container. There, the names of a compose file's services work.
    fn in_container(&self) -> bool {
        false
    }
}

/// This computer, as it is now.
pub struct Here;

const TUNNELS: [&str; 26] = [
    "autossh",
    "aws",
    "boundary",
    "chisel",
    "cloud-sql-proxy",
    "cloud_sql_proxy",
    "cloudflared",
    "flyctl",
    "frpc",
    "gcloud",
    "haproxy",
    "kubectl",
    "kubefwd",
    "ngrok",
    "pgbouncer",
    "pgcat",
    "plink",
    "session-manager-plugin",
    "socat",
    "ssh",
    "sshuttle",
    "stunnel",
    "tailscaled",
    "teleport",
    "tsh",
    "twingate",
];
const DATABASES: [&str; 14] = [
    "postgres",
    "postmaster",
    "mysqld",
    "mariadbd",
    "redis-server",
    "redis-stack-server",
    "valkey-server",
    "garnetserver",
    "mongod",
    "sqlservr",
    "clickhouse",
    "clickhouse-server",
    "cockroach",
    "dragonfly",
];
/// Programs that pass a port on to a container. Which container it is, only they know.
const CONTAINERS: [&str; 8] = ["docker", "orbstack", "podman", "gvproxy", "rootlessport", "vpnkit", "wslrelay", "conmon"];

fn judge(name: &str) -> Option<Listener> {
    let plain = name.trim_end_matches(".exe").to_ascii_lowercase();
    // Some systems cut names off after 15 characters.
    let is = |all: &[&str]| all.iter().any(|w| plain == *w || plain.len() >= 15 && w.starts_with(&plain));
    if is(&TUNNELS) {
        Some(Listener::Tunnel(name.to_string()))
    } else if is(&DATABASES) || plain.starts_with("postgres") {
        Some(Listener::Database(name.to_string()))
    } else {
        None
    }
}

/// What an image is, by the last part of its name.
fn judge_image(image: &str) -> Listener {
    let name = image.split('@').next().unwrap_or("").to_ascii_lowercase();
    if ["proxy", "tunnel", "bouncer", "bastion", "ssh", "socat", "haproxy", "pgcat", "proxysql"].iter().any(|w| name.contains(w)) {
        return Listener::Tunnel(format!("a container from {image}"));
    }
    match Kind::from_word(&name) {
        Some(_) => Listener::Database(format!("a container from {image}")),
        None => Listener::Unknown(format!("a container from {image}")),
    }
}

impl Listening for Here {
    fn in_container(&self) -> bool {
        static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *KNOWN.get_or_init(|| ["/.dockerenv", "/run/.containerenv"].iter().any(|f| std::path::Path::new(f).exists()))
    }
    fn who(&self, port: u16) -> Listener {
        let all = listeners::get_all().unwrap_or_default();
        let mut names: Vec<String> = all
            .into_iter()
            .filter(|l| l.socket.port() == port && l.protocol == listeners::Protocol::TCP && l.state == listeners::SocketState::Listen)
            .map(|l| l.process.name)
            .collect();
        names.sort();
        names.dedup();
        // `localhost` can mean two addresses with a listener each. The worst one counts.
        let mut worst: Option<Listener> = None;
        let rank = |l: &Listener| match l {
            Listener::Nobody => 0,
            Listener::Database(_) => 1,
            Listener::Unknown(_) => 2,
            Listener::Tunnel(_) => 3,
        };
        let mut add = |l: Listener| {
            if worst.as_ref().is_none_or(|w| rank(&l) > rank(w)) {
                worst = Some(l)
            }
        };
        for name in &names {
            let plain = name.to_ascii_lowercase();
            match judge(name) {
                Some(l) => add(l),
                None if CONTAINERS.iter().any(|c| plain.contains(c)) || "com.docker.backend".starts_with(&plain) && plain.len() > 8 => {
                    add(container(port).unwrap_or(Listener::Unknown(name.clone())))
                }
                None => add(Listener::Unknown(name.clone())),
            }
        }
        if let Some(l) = worst {
            return l;
        }
        if !answers(port) {
            return Listener::Nobody;
        }
        // Somebody listens whom this system doesn't show to us, because it runs as another user.
        container(port).or_else(|| owner(port)).unwrap_or(Listener::Unknown(String::new()))
    }
}

fn answers(port: u16) -> bool {
    let at = |ip: &str| SocketAddr::new(ip.parse::<IpAddr>().unwrap(), port);
    ["127.0.0.1", "::1"].iter().any(|ip| TcpStream::connect_timeout(&at(ip), Duration::from_millis(300)).is_ok())
}

/// Asks the container programs which image is behind a port. Only they know it.
fn container(port: u16) -> Option<Listener> {
    ["docker", "podman"].iter().find_map(|program| {
        // Docker can filter by port itself, but then it misses the ports that it has picked on its own.
        let args = ["ps", "--format", "{{.Image}}\t{{.Ports}}"];
        let begin =
            |p: &std::path::Path| Command::new(p).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok();
        // The program of a coding agent or of a desktop often has a shorter PATH than a terminal, and then the program isn't on it.
        let mut child =
            begin(std::path::Path::new(program)).or_else(|| usual_places(program).iter().filter(|p| p.is_file()).find_map(|p| begin(p)))?;
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(3)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        let out = child.wait_with_output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines().filter_map(|l| l.split_once('\t')).find(|(_, ports)| publishes(ports, port)).map(|(image, _)| judge_image(image))
    })
}

/// Where the installers of Docker, OrbStack, Rancher Desktop and Podman put their programs.
fn usual_places(program: &str) -> Vec<std::path::PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("ProgramFiles")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| {
                vec![
                    p.join(r"Docker\Docker\resources\bin").join(format!("{program}.exe")),
                    p.join(r"RedHat\Podman").join(format!("{program}.exe")),
                ]
            })
            .unwrap_or_default();
    }
    let own = std::env::var_os("HOME").map(std::path::PathBuf::from).filter(|h| h.is_absolute());
    ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/opt/podman/bin", "/Applications/Docker.app/Contents/Resources/bin", "/snap/bin"]
        .iter()
        .map(std::path::PathBuf::from)
        .chain(own.iter().flat_map(|h| [".docker/bin", ".orbstack/bin", ".rd/bin"].map(|d| h.join(d))))
        .map(|d| d.join(program))
        .collect()
}

/// Reads `127.0.0.1:5433->5432/tcp, [::]:8000-8010->8000-8010/tcp`.
fn publishes(ports: &str, port: u16) -> bool {
    ports.split(", ").filter_map(|p| p.split_once("->")).any(|(outside, _)| {
        let range = outside.rsplit(':').next().unwrap_or("");
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        matches!((first.parse::<u16>(), last.parse::<u16>()), (Ok(a), Ok(b)) if (a..=b).contains(&port))
    })
}

/// On Linux, the user a port belongs to can be seen even when the program can't. Databases that came with the system have a user of their own.
#[cfg(target_os = "linux")]
fn owner(port: u16) -> Option<Listener> {
    let mut found = None;
    for file in ["/proc/net/tcp", "/proc/net/tcp6"] {
        for line in std::fs::read_to_string(file).unwrap_or_default().lines().skip(1) {
            let part: Vec<&str> = line.split_whitespace().collect();
            let (Some(local), Some(&"0A"), Some(uid)) = (part.get(1), part.get(3), part.get(7)) else { continue };
            if local.rsplit(':').next().and_then(|p| u16::from_str_radix(p, 16).ok()) != Some(port) {
                continue;
            }
            let users = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
            let name = users.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|u| u.get(2) == Some(uid)).map(|u| u[0].to_string());
            match name {
                Some(n) if ["postgres", "mysql", "redis", "valkey", "mongodb", "mongod", "mssql", "clickhouse"].contains(&n.as_str()) => {
                    found = found.or(Some(Listener::Database(format!("a program of the user {n}"))))
                }
                other => return Some(Listener::Unknown(other.map(|n| format!("a program of the user {n}")).unwrap_or_default())),
            }
        }
    }
    found
}
#[cfg(not(target_os = "linux"))]
fn owner(_: u16) -> Option<Listener> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn programs_are_only_looked_for_where_installers_put_them() {
        let all = super::usual_places("docker");
        // Never beside the project, or opening one could run something from it.
        assert!(all.iter().all(|p| p.is_absolute()), "{all:?}");
        assert!(all.len() >= if cfg!(windows) { 2 } else { 6 });
    }

    #[test]
    fn names_are_judged_strictly() {
        assert!(matches!(judge("postgres"), Some(Listener::Database(_))));
        assert!(matches!(judge("postgres.exe"), Some(Listener::Database(_))));
        for tunnel in ["ssh", "ssh.exe", "kubectl", "cloud_sql_proxy", "cloud-sql-proxy", "session-manager", "pgbouncer"] {
            assert!(!matches!(judge(tunnel), Some(Listener::Database(_))), "{tunnel}");
        }
        assert!(matches!(judge("session-manager-p"), Some(Listener::Tunnel(_))), "a name that was cut off");
        assert_eq!(judge("node"), None);
        assert!(matches!(judge_image("postgres:17-alpine"), Listener::Database(_)));
        assert!(matches!(judge_image("ghcr.io/x/pgvector:pg17"), Listener::Database(_)));
        for proxy in
            ["gcr.io/cloud-sql-connectors/cloud-sql-proxy:2", "edoburu/pgbouncer", "registry.example/postgres-tunnel", "alpine/socat"]
        {
            assert!(matches!(judge_image(proxy), Listener::Tunnel(_)), "{proxy}");
        }
        assert!(matches!(judge_image("orchard/app"), Listener::Unknown(_)));
        let ports = "127.0.0.1:5433->5432/tcp, [::]:8000-8010->8000-8010/tcp, 9000/tcp";
        assert_eq!([5433, 8005, 5432, 9000, 543].map(|p| publishes(ports, p)), [true, true, false, false, false]);
    }

    /// This test's own program is no database, so it must never be taken for one.
    #[test]
    fn a_program_nobody_knows_is_unknown() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(matches!(Here.who(port), Listener::Unknown(_)), "{:?}", Here.who(port));
        drop(l);
        assert_eq!(Here.who(port), Listener::Nobody);
    }
}
