//! A way to a database through the user's own `ssh`.
//!
//! `ssh -W` hands one connection through its input and output. So no port stays open that other programs could use, a login that may
//! only pass connections on is enough, and `ssh` ends when Rowcomb does, also when Rowcomb is killed. Keys, names and known servers are
//! those of the user's own settings for `ssh`. Rowcomb never sees them.
use crate::Result;
use rowcomb_reach::text::Vars;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub struct Tunnel {
    /// This end. It takes a single connection.
    pub at: SocketAddr,
    ssh: Arc<Mutex<Child>>,
    said: Arc<Mutex<String>>,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Ok(mut c) = self.ssh.lock() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// What `ssh` says when it got through itself, and then couldn't reach the server behind.
pub const BEYOND: &str = "open failed";

/// Whether `ssh` can take this as the name of a server. A name that begins with a dash would be an option, and some options run programs.
pub fn is_server(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "@.-_:[]".contains(c))
}

fn pass(mut from: impl Read, mut to: impl Write) {
    let mut part = vec![0; 32 << 10];
    while let Ok(n) = from.read(&mut part) {
        if n == 0 || to.write_all(&part[..n]).and_then(|_| to.flush()).is_err() {
            return;
        }
    }
}

impl Tunnel {
    pub fn open(server: &str, host: &str, port: u16, shell: &Vars) -> Result<Tunnel> {
        if !is_server(server) || !is_server(host) {
            return Err("This is no name of a server".into());
        }
        let failed = |e: io::Error| format!("The tunnel can't be opened: {e}");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let at = listener.local_addr().map_err(failed)?;
        let to = if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
        let mut c = Command::new("ssh");
        // It can't ask anything, because nobody may be there to answer.
        c.args(["-W", &to, "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=15", "--", server]);
        if let Some(p) = shell.get("PATH") {
            c.env("PATH", p);
        }
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ssh can't be started: {e}"))?;
        let (Some(to_ssh), Some(from_ssh), Some(mut errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err("ssh can't be started".into());
        };
        let (ssh, said) = (Arc::new(Mutex::new(child)), Arc::new(Mutex::new(String::new())));
        let heard = said.clone();
        std::thread::spawn(move || {
            let mut part = [0; 1024];
            while let Ok(n @ 1..) = errors.read(&mut part) {
                let mut all = heard.lock().unwrap();
                if all.len() < 4000 {
                    all.push_str(&String::from_utf8_lossy(&part[..n]));
                }
            }
        });
        std::thread::spawn(move || {
            let start = Instant::now();
            let stream: TcpStream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    // Ours comes at once. Dropping the pipes ends ssh.
                    Err(_) if start.elapsed() > Duration::from_secs(5) => return,
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            };
            // Nobody else gets in after this one.
            drop(listener);
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_nodelay(true);
            let (Ok(a), Ok(b)) = (stream.try_clone(), stream.try_clone()) else { return };
            let there = std::thread::spawn(move || pass(a, to_ssh));
            pass(from_ssh, b);
            let _ = stream.shutdown(Shutdown::Both);
            let _ = there.join();
        });
        Ok(Tunnel { at, ssh, said })
    }

    /// What `ssh` had to say, if something went wrong.
    pub fn complaint(&self, server: &str) -> Option<String> {
        // Its last words can come a moment after the connection broke.
        let start = Instant::now();
        let mut failed = false;
        while start.elapsed() < Duration::from_millis(500) {
            if let Some(end) = self.ssh.lock().ok().and_then(|mut c| c.try_wait().ok().flatten()) {
                failed = !end.success();
                std::thread::sleep(Duration::from_millis(20));
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let said = self.said.lock().ok()?.trim().to_string();
        // If the server behind it is the trouble, the last line only says that nothing was passed on, and the one before says why.
        let beyond = said.lines().map(str::trim).rfind(|l| l.contains(BEYOND));
        // It also prints greetings and advice while all is well. Those are no reason for anything.
        let last = beyond.or_else(|| said.lines().map(str::trim).rfind(|l| failed && !l.is_empty()))?.to_string();
        let more = if said.contains("Host key verification failed") || said.contains("Permission denied") {
            format!(". Try it once yourself: ssh {server}")
        } else {
            String::new()
        };
        Some(format!("ssh says: {}{more}", last.trim_end_matches('.')))
    }
}
