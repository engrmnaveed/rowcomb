//! A name server for tests, on this computer only. It knows what it is told, and nothing else.
use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpListener, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

#[derive(Clone)]
pub struct Record {
    name: String,
    kind: u16,
    data: Data,
}
#[derive(Clone)]
enum Data {
    Server(String, u16),
    Text(Vec<String>),
}
/// The server that offers something.
pub fn srv(name: &str, server: &str, port: u16) -> Record {
    Record { name: name.into(), kind: 33, data: Data::Server(server.into(), port) }
}
/// A text, in the parts in which the DNS holds it.
pub fn txt(name: &str, parts: &[&str]) -> Record {
    Record { name: name.into(), kind: 16, data: Data::Text(parts.iter().map(|p| p.to_string()).collect()) }
}

pub struct Dns {
    pub at: SocketAddr,
    over: Arc<AtomicBool>,
}
impl Drop for Dns {
    fn drop(&mut self) {
        self.over.store(true, Relaxed);
    }
}
impl Dns {
    pub fn new(records: Vec<Record>) -> Dns {
        // Both need the same port, and somebody else may have one of them.
        let (udp, tcp) = (0..50)
            .find_map(|_| {
                let udp = UdpSocket::bind("127.0.0.1:0").ok()?;
                let tcp = TcpListener::bind(udp.local_addr().ok()?).ok()?;
                Some((udp, tcp))
            })
            .expect("a port for names");
        let dns = Dns { at: udp.local_addr().unwrap(), over: Arc::default() };
        udp.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        tcp.set_nonblocking(true).unwrap();
        let over = dns.over.clone();
        std::thread::spawn(move || {
            let mut q = [0; 1500];
            while !over.load(Relaxed) {
                if let Ok((n, from)) = udp.recv_from(&mut q) {
                    let a = answer(&q[..n], &records, false);
                    let a = if a.len() > 1232 { answer(&q[..n], &records, true) } else { a };
                    let _ = udp.send_to(&a, from);
                }
                if let Ok((mut s, _)) = tcp.accept() {
                    let _ = s.set_nonblocking(false);
                    let mut long = [0; 2];
                    if s.read_exact(&mut long).is_ok() {
                        let mut q = vec![0; u16::from_be_bytes(long).into()];
                        let _ = s.read_exact(&mut q);
                        let a = answer(&q, &records, false);
                        let _ = s.write_all(&[&(a.len() as u16).to_be_bytes(), &a[..]].concat());
                    }
                }
            }
        });
        dns
    }
}

/// The answer to a question. `cut` leaves the records out and says that there are more of them than fit.
pub fn answer(q: &[u8], records: &[Record], cut: bool) -> Vec<u8> {
    let (mut at, mut parts) = (12, vec![]);
    while q[at] != 0 {
        let n = usize::from(q[at]);
        // Where each part of the name begins, because a later name can lead back there.
        parts.push((at, String::from_utf8_lossy(&q[at + 1..at + 1 + n]).to_lowercase()));
        at += n + 1;
    }
    let kind = u16::from_be_bytes([q[at + 1], q[at + 2]]);
    let whole = |from: usize| parts[from..].iter().map(|p| p.1.as_str()).collect::<Vec<_>>().join(".");
    let named: Vec<&Record> = records.iter().filter(|r| r.name.to_lowercase() == whole(0)).collect();
    let found: Vec<&&Record> = named.iter().filter(|r| r.kind == kind && !cut).collect();
    let mut a = q[..2].to_vec();
    a.extend_from_slice(&[if cut { 0x83 } else { 0x81 }, if named.is_empty() { 0x83 } else { 0x80 }, 0, 1]);
    a.extend_from_slice(&(found.len() as u16).to_be_bytes());
    a.extend_from_slice(&[0; 4]);
    a.extend_from_slice(&q[12..at + 5]);
    for r in found {
        a.extend_from_slice(&[0xc0, 12]);
        a.extend_from_slice(&r.kind.to_be_bytes());
        a.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
        let mut data = vec![];
        match &r.data {
            Data::Server(server, port) => {
                data.extend_from_slice(&[0, 0, 0, 0]);
                data.extend_from_slice(&port.to_be_bytes());
                let mut rest = server.as_str();
                loop {
                    // As real ones do, the end of a name that was written already isn't written again.
                    if let Some((there, _)) = parts.iter().enumerate().find(|(i, _)| whole(*i) == rest).map(|(i, _)| &parts[i]) {
                        data.extend_from_slice(&(0xc000 | *there as u16).to_be_bytes());
                        break;
                    }
                    let (part, more) = rest.split_once('.').unwrap_or((rest, ""));
                    data.push(part.len() as u8);
                    data.extend_from_slice(part.as_bytes());
                    if more.is_empty() {
                        data.push(0);
                        break;
                    }
                    rest = more;
                }
            }
            Data::Text(parts) => {
                for p in parts {
                    data.push(p.len() as u8);
                    data.extend_from_slice(p.as_bytes());
                }
            }
        }
        a.extend_from_slice(&(data.len() as u16).to_be_bytes());
        a.extend_from_slice(&data);
    }
    a
}
