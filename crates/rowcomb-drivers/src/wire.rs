//! A connection to a server for the protocols that we speak ourselves, with the same encryption for all of them.
use crate::{Refused, Result, Way, tls};
use rowcomb_reach::address::{Address, At, is_this_computer};
use rustls::{ClientConnection, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs as _},
    time::Duration,
};

pub enum Wire {
    Tcp(TcpStream),
    #[cfg(unix)]
    Socket(std::os::unix::net::UnixStream),
    Secure(Box<StreamOwned<ClientConnection, TcpStream>>),
    /// Only while one kind becomes another.
    Gone,
}

/// Whether a connection has to be encrypted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    /// It stays on this computer.
    No,
    /// Take it if the server offers it. The way is safe already, or the user has said that it may be unsafe.
    IfOffered,
    Yes,
}

impl Read for Wire {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        match self {
            Wire::Tcp(s) => s.read(to),
            #[cfg(unix)]
            Wire::Socket(s) => s.read(to),
            Wire::Secure(s) => s.read(to),
            Wire::Gone => Err(io::ErrorKind::NotConnected.into()),
        }
    }
}
impl Write for Wire {
    fn write(&mut self, from: &[u8]) -> io::Result<usize> {
        match self {
            Wire::Tcp(s) => s.write(from),
            #[cfg(unix)]
            Wire::Socket(s) => s.write(from),
            Wire::Secure(s) => s.write(from),
            Wire::Gone => Err(io::ErrorKind::NotConnected.into()),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Wire::Tcp(s) => s.flush(),
            #[cfg(unix)]
            Wire::Socket(s) => s.flush(),
            Wire::Secure(s) => s.flush(),
            Wire::Gone => Ok(()),
        }
    }
}

const PATIENCE: Duration = Duration::from_secs(10);

impl Wire {
    /// Connects, without encryption at first. `sockets` are the usual places of the server's own socket on this computer.
    pub fn open(address: &Address, way: &Way, sockets: &[&str]) -> Result<(Wire, Need)> {
        let failed = |e: io::Error| format!("The connection failed: {e}");
        let (host, port, need) = match &address.at {
            At::Host(h, p) if is_this_computer(h) => (h.as_str(), *p, Need::No),
            At::Host(h, p) => (h.as_str(), *p, if way.unencrypted { Need::IfOffered } else { Need::Yes }),
            At::Behind { host, port, .. } => (host.as_str(), *port, Need::IfOffered),
            #[cfg(unix)]
            At::Socket(path) => {
                let usual = sockets.iter().find(|s| std::path::Path::new(s).exists()).or(sockets.first()).copied().unwrap_or("");
                let path = if path.is_empty() { usual } else { path };
                let s = std::os::unix::net::UnixStream::connect(path).map_err(|e| format!("The socket {path} can't be opened: {e}"))?;
                return Ok((Wire::Socket(s), Need::No));
            }
            At::Unclear(why) => return Err(why.clone()),
            _ => return Err("This is no address of a server".into()),
        };
        let _ = sockets;
        let all: Vec<_> = match way.at {
            Some(at) => vec![at],
            // `localhost` can be two addresses, and a server may listen on only one of them.
            None => (host, port).to_socket_addrs().map_err(|e| format!("{host} can't be found: {e}"))?.collect(),
        };
        let mut last = io::ErrorKind::NotFound.into();
        for a in all {
            match TcpStream::connect_timeout(&a, PATIENCE) {
                Ok(s) => {
                    s.set_nodelay(true).map_err(failed)?;
                    return Ok((Wire::Tcp(s), need));
                }
                Err(e) => last = e,
            }
        }
        Err(failed(last))
    }

    /// How long to wait for an answer.
    pub fn patience(&self, time: Option<Duration>) {
        let _ = match self {
            Wire::Tcp(s) => s.set_read_timeout(time),
            #[cfg(unix)]
            Wire::Socket(s) => s.set_read_timeout(time),
            Wire::Secure(s) => s.sock.set_read_timeout(time),
            Wire::Gone => Ok(()),
        };
    }

    /// Whether nobody on the way can read what is sent.
    pub fn is_private(&self) -> bool {
        !matches!(self, Wire::Tcp(_))
    }

    /// Encrypts everything from here on. The server must prove its name first.
    pub fn secure(&mut self, address: &Address, way: &Way, roots: Option<&str>) -> Result<()> {
        let (At::Host(host, _) | At::Behind { host, .. }) = &address.at else { return Ok(()) };
        let Wire::Tcp(mut tcp) = std::mem::replace(self, Wire::Gone) else { return Ok(()) };
        let config = tls::config(address, way, roots.map(|r| way.folder.join(r)).as_deref())?;
        let name = ServerName::try_from(host.clone()).map_err(|_| format!("{host} is no name that a certificate can be made for"))?;
        let mut c = ClientConnection::new(config.into(), name).map_err(|e| e.to_string())?;
        while c.is_handshaking() {
            if let Err(e) = c.complete_io(&mut tcp) {
                let refused = way.refused.lock().unwrap();
                return Err(match &*refused {
                    Some(Refused::Certificate { why, .. }) => format!("Its certificate is refused. {why}"),
                    _ => format!("The encryption failed: {e}"),
                });
            }
        }
        *self = Wire::Secure(Box::new(StreamOwned::new(c, tcp)));
        Ok(())
    }

    /// Notes that a server offers no encryption, and says so.
    pub fn is_open(way: &Way) -> String {
        *way.refused.lock().unwrap() = Some(Refused::Unencrypted);
        "It offers no encryption".into()
    }
}
