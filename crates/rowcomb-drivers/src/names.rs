//! Which servers an address means, if it names several or leaves that to the network.
//!
//! With `mongodb+srv`, the DNS holds the list of servers and a few settings. Rust's library only asks it for numbers, so this asks for the
//! rest. It asks the name servers that this computer uses anyway, and never others. What comes back is somebody else's text. So a server has
//! to share the name of the address from its second part on, or it is refused, and of the settings only those that MongoDB allows there are
//! read. For `a.b.example` that is a domain, but for `orchard.co.uk` it is a whole country's. What really protects is that every server has
//! to prove its name with a certificate, unless the user has said something else.
use crate::Result;
use rowcomb_reach::address::{Address, At, Kind};
use std::{
    io::{Read as _, Write as _},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket},
    time::{Duration, Instant},
};

const TXT: u16 = 16;
const SRV: u16 = 33;
const PATIENCE: Duration = Duration::from_secs(2);
/// A group has at most 50 members, and any of its first ones knows it as well as the others.
const MOST: usize = 20;

/// One address for each server that this one means. `ask` are the name servers, and those of this computer if it is empty.
pub fn each(address: &Address, ask: &[SocketAddr]) -> Result<Vec<Address>> {
    if address.kind != Kind::Mongo {
        return Ok(vec![address.clone()]);
    }
    if !address.is_looked_up() {
        let all = address.servers();
        // The same one can stand there twice.
        if all.is_empty() || all.len() == 1 && !address.whole.reveal().contains(',') {
            return Ok(vec![address.clone()]);
        }
        return Ok(all.into_iter().take(MOST).map(|s| address.on(&[s], &[])).collect());
    }
    let (At::Host(host, _) | At::Behind { host, .. }) = &address.at else {
        return Err("This is no address of a server".into());
    };
    let own;
    let ask = if ask.is_empty() {
        own = system();
        &own
    } else {
        ask
    };
    if ask.is_empty() {
        return Err(format!("This computer has no name server to ask for the servers of {host}. Is it connected?"));
    }
    let service = address.setting("srvServiceName").unwrap_or("mongodb".into());
    let mut found = vec![];
    for r in look_up(&format!("_{service}._tcp.{host}"), SRV, ask)? {
        let Record::Server(name, port) = r else { continue };
        if !is_beside(&name, host) {
            return Err(format!("The DNS names {name} for {host}. That is in another domain, so Rowcomb doesn't go there"));
        }
        if !found.contains(&(name.clone(), port)) {
            found.push((name, port));
        }
    }
    if found.is_empty() {
        return Err(format!("The DNS knows no servers for {host}. Is the name right, and is this computer connected?"));
    }
    let mut more = vec![];
    // Most have no such text. But if nobody answers, there may be one, and it could say which group is meant.
    for r in look_up(host, TXT, ask)? {
        let Record::Text(text) = r else { continue };
        let allowed = |n: &str| ["authSource", "replicaSet", "loadBalanced"].into_iter().find(|a| a.eq_ignore_ascii_case(n));
        let pairs = text.split('&').filter_map(|p| p.split_once('=')).filter_map(|(n, v)| Some((allowed(n)?, v)));
        more.extend(pairs.map(|(n, v)| (n.to_string(), v.to_string())));
    }
    let says = |n: &str| address.setting(n).or_else(|| more.iter().find(|m| m.0 == n).map(|m| m.1.clone()));
    if says("loadBalanced").is_some_and(|v| v == "true") {
        return Err("It leads through a load balancer, and Rowcomb can't open those yet".into());
    }
    // This kind of address is encrypted, unless it says something else itself.
    if address.setting("tls").is_none() && address.setting("ssl").is_none() {
        more.push(("tls".into(), "true".into()));
    }
    Ok(found.into_iter().take(MOST).map(|s| address.on(&[s], &more)).collect())
}

/// Whether a server is in the domain of the name that was looked up: `a.orchard.example` for `cluster.orchard.example`.
fn is_beside(server: &str, host: &str) -> bool {
    let (server, host) = (server.to_ascii_lowercase(), host.trim_end_matches('.').to_ascii_lowercase());
    // Of a short name, all of it has to be there, and something in front. Otherwise a whole country would be one domain.
    let domain = if host.matches('.').count() >= 2 { host.split_once('.').map_or("", |h| h.1) } else { &host };
    server.strip_suffix(domain).is_some_and(|front| front.len() > 1 && front.ends_with('.'))
}

/// The name servers of this computer.
#[cfg(windows)]
fn system() -> Vec<SocketAddr> {
    let up = |a: &ipconfig::Adapter| a.oper_status() == ipconfig::OperStatus::IfOperStatusUp;
    let all = ipconfig::get_adapters().unwrap_or_default();
    let mut found: Vec<SocketAddr> = vec![];
    for ip in all.iter().filter(|a| up(a)).flat_map(|a| a.dns_servers()) {
        // Windows names these for every adapter that has none of its own.
        let filler = matches!(ip, IpAddr::V6(v6) if v6.segments()[0] == 0xfec0);
        if !filler && !found.contains(&(*ip, 53).into()) {
            found.push((*ip, 53).into());
        }
    }
    found
}
#[cfg(not(windows))]
fn system() -> Vec<SocketAddr> {
    std::fs::read_to_string("/etc/resolv.conf").map(|t| listed(&t)).unwrap_or_default()
}
#[cfg(any(not(windows), test))]
fn listed(text: &str) -> Vec<SocketAddr> {
    let words = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>());
    words.filter(|w| w.first() == Some(&"nameserver")).filter_map(|w| Some((w.get(1)?.parse::<IpAddr>().ok()?, 53).into())).collect()
}

#[derive(Debug, PartialEq)]
enum Record {
    Server(String, u16),
    Text(String),
}

/// Asks one name server after the other, and all of them twice.
fn look_up(name: &str, kind: u16, ask: &[SocketAddr]) -> Result<Vec<Record>> {
    let mut why = String::new();
    for at in ask.iter().chain(ask) {
        match question(name, kind).and_then(|(id, q)| answer(at, id, &q)).and_then(|a| read(&a, kind)) {
            Ok(all) => return Ok(all),
            Err(e) => why = e,
        }
    }
    Err(format!("The DNS doesn't say which servers {name} means. {why}"))
}

/// A question, and the number that its answer has to carry.
fn question(name: &str, kind: u16) -> Result<([u8; 2], Vec<u8>)> {
    let mut id = [0; 2];
    aws_lc_rs::rand::fill(&mut id).map_err(|_| "This computer gives no random numbers")?;
    // One question, please look it up for us, and one more line that says how long an answer may be.
    let mut q = [&id[..], &[1, 0, 0, 1, 0, 0, 0, 0, 0, 1]].concat();
    let from = q.len();
    for part in name.trim_end_matches('.').split('.') {
        if part.is_empty() || part.len() > 63 || !part.is_ascii() {
            return Err(format!("{name} is no name that the DNS can hold"));
        }
        q.push(part.len() as u8);
        q.extend_from_slice(part.as_bytes());
    }
    q.push(0);
    if q.len() - from > 255 {
        return Err(format!("{name} is too long for the DNS"));
    }
    q.extend_from_slice(&kind.to_be_bytes());
    q.extend_from_slice(&[0, 1]);
    q.extend_from_slice(&[0, 0, 41, 4, 208, 0, 0, 0, 0, 0, 0]);
    Ok((id, q))
}

/// Whether this answers our question, and isn't something that somebody else has sent.
fn is_ours(a: &[u8], id: [u8; 2], q: &[u8]) -> bool {
    // The question stands in the answer once more. Its letters may be large or small.
    let asked = &q[12..q.len() - 11];
    a.len() >= 12 + asked.len() && a[..2] == id && a[2] & 0x80 != 0 && a[12..12 + asked.len()].eq_ignore_ascii_case(asked)
}

fn answer(at: &SocketAddr, id: [u8; 2], q: &[u8]) -> Result<Vec<u8>> {
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => format!("The name server {} doesn't answer", at.ip()),
        _ => format!("The name server {} can't be asked: {e}", at.ip()),
    };
    let here: IpAddr = if at.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
    let s = UdpSocket::bind((here, 0)).map_err(failed)?;
    // From here on, only this server is heard.
    s.connect(at).and_then(|()| s.send(q)).map_err(failed)?;
    let (start, mut a) = (Instant::now(), vec![0; 4096]);
    loop {
        let left = PATIENCE.saturating_sub(start.elapsed()).max(Duration::from_millis(1));
        s.set_read_timeout(Some(left)).map_err(failed)?;
        let n = s.recv(&mut a).map_err(failed)?;
        if is_ours(&a[..n], id, q) {
            a.truncate(n);
            break;
        }
        if start.elapsed() >= PATIENCE {
            return Err(failed(std::io::ErrorKind::TimedOut.into()));
        }
    }
    if a[2] & 2 == 0 {
        return Ok(a);
    }
    // It was too long, and the rest comes over a line.
    let mut s = TcpStream::connect_timeout(at, PATIENCE).map_err(failed)?;
    s.set_read_timeout(Some(PATIENCE)).map_err(failed)?;
    s.write_all(&[&(q.len() as u16).to_be_bytes(), q].concat()).map_err(failed)?;
    let mut long = [0; 2];
    s.read_exact(&mut long).map_err(failed)?;
    let mut a = vec![0; u16::from_be_bytes(long).into()];
    s.read_exact(&mut a).map_err(failed)?;
    if is_ours(&a, id, q) { Ok(a) } else { Err(strange()) }
}

fn strange() -> String {
    "Its answer can't be read".into()
}

/// The records of one kind in an answer.
fn read(a: &[u8], kind: u16) -> Result<Vec<Record>> {
    let two = |at: usize| Some(u16::from_be_bytes([*a.get(at)?, *a.get(at + 1)?]));
    match a.get(3).ok_or_else(strange)? & 15 {
        0 => {}
        // There is no such name. That is an answer, too.
        3 => return Ok(vec![]),
        n => return Err(format!("The name server refuses to say it (number {n})")),
    }
    let all = || {
        let mut at = 12;
        for _ in 0..two(4)? {
            at = name(a, at)?.1 + 4;
        }
        let mut found = vec![];
        for _ in 0..two(6)? {
            at = name(a, at)?.1;
            let (what, class, long) = (two(at)?, two(at + 2)?, usize::from(two(at + 8)?));
            let (from, end) = (at + 10, at + 10 + long);
            let data = a.get(from..end)?;
            at = end;
            match what {
                _ if class != 1 || what != kind => {}
                SRV => {
                    let (server, _) = name(a, from + 6)?;
                    // A single dot says that there is none.
                    if !server.is_empty() {
                        found.push(Record::Server(server, two(from + 4)?));
                    }
                }
                _ => {
                    let (mut text, mut i) = (vec![], 0);
                    while i < data.len() {
                        let n = usize::from(data[i]);
                        text.extend_from_slice(data.get(i + 1..i + 1 + n)?);
                        i += 1 + n;
                    }
                    found.push(Record::Text(String::from_utf8_lossy(&text).into_owned()));
                }
            }
        }
        Some(found)
    };
    all().ok_or_else(strange)
}

/// A name in an answer, and where it ends. Its end can stand further in front, where the same name was written before.
fn name(a: &[u8], from: usize) -> Option<(String, usize)> {
    let (mut parts, mut at, mut end, mut left): (Vec<String>, _, _, _) = (vec![], from, None, 255usize);
    loop {
        let n = usize::from(*a.get(at)?);
        match n {
            0 => return Some((parts.join("."), end.unwrap_or(at + 1))),
            1..=63 => {
                let part = a.get(at + 1..at + 1 + n)?;
                // Whatever else a name can hold there, none of our servers has it.
                if !part.iter().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(b)) {
                    return None;
                }
                left = left.checked_sub(n + 1)?;
                parts.push(String::from_utf8_lossy(part).to_ascii_lowercase());
                at += n + 1;
            }
            192.. => {
                let to = (n & 63) << 8 | usize::from(*a.get(at + 1)?);
                end = end.or(Some(at + 2));
                // Only to the front, so that it comes to an end.
                if to >= at {
                    return None;
                }
                at = to;
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rowcomb_testing::dns::{Dns, srv, txt};

    fn read_at(text: &str, dns: &Dns) -> Result<Vec<Address>> {
        each(&Address::read(text).unwrap(), &[dns.at])
    }
    fn shown(all: &[Address]) -> Vec<String> {
        all.iter().map(Address::shown).collect()
    }
    const NAME: &str = "_mongodb._tcp.cluster0.orchard.example";

    #[test]
    fn the_dns_says_which_servers_there_are() {
        let three = ["a", "b", "c"].map(|n| srv(NAME, &format!("{n}.orchard.example"), 27017));
        let says = txt("cluster0.orchard.example", &["authSource=ad", "min&replicaSet=rs0&tls=false&host=evil.example"]);
        let dns = Dns::new([&three[..], &[says]].concat());
        let all = read_at("mongodb+srv://ann:s3cret@cluster0.orchard.example/orchard?retryWrites=true", &dns).unwrap();
        assert_eq!(shown(&all), ["a", "b", "c"].map(|n| format!("mongodb://{n}.orchard.example:27017/orchard")));
        let of = |n: &str| all[1].setting(n);
        assert_eq!((of("authSource").as_deref(), of("replicaSet").as_deref()), (Some("admin"), Some("rs0")));
        assert_eq!((of("tls").as_deref(), of("host"), of("retryWrites").as_deref()), (Some("true"), None, Some("true")));
        assert_eq!(all[1].login().1.unwrap().reveal(), "s3cret");
        // What the address says itself counts more.
        let all = read_at("mongodb+srv://cluster0.orchard.example/orchard?tls=false&authSource=own", &dns).unwrap();
        assert_eq!((all[0].setting("tls").as_deref(), all[0].setting("authSource").as_deref()), (Some("false"), Some("own")));
        // Through ssh, all of them are behind it.
        let far = Address::read("mongodb+srv://cluster0.orchard.example/orchard").unwrap().behind("gate");
        let all = each(&far, &[dns.at]).unwrap();
        assert_eq!(all[2].shown(), "mongodb://c.orchard.example:27017/orchard through gate");
    }

    #[test]
    fn a_long_answer_comes_over_a_line() {
        let many: Vec<_> = (0..60).map(|i| srv(NAME, &format!("a-server-with-quite-a-long-name-{i}.orchard.example"), 27017 + i)).collect();
        let all = read_at("mongodb+srv://cluster0.orchard.example/", &Dns::new(many)).unwrap();
        assert_eq!(all.len(), MOST);
        assert_eq!(all[19].shown(), "mongodb://a-server-with-quite-a-long-name-19.orchard.example:27036");
    }

    #[test]
    fn nobody_is_led_elsewhere() {
        for (host, server, fine) in [
            ("cluster0.orchard.example", "a.orchard.example", true),
            ("cluster0.orchard.example", "a.b.orchard.example", true),
            ("cluster0.orchard.example", "A.Orchard.Example", true),
            ("cluster0.orchard.example", "orchard.example", false),
            ("cluster0.orchard.example", "evil-orchard.example", false),
            ("cluster0.orchard.example", "a.orchard.example.evil.example", false),
            ("cluster0.orchard.example", "localhost", false),
            ("orchard.example", "a.orchard.example", true),
            ("orchard.example", "a.example", false),
            ("orchard.example", "orchard.example", false),
        ] {
            assert_eq!(is_beside(server, host), fine, "{server} for {host}");
        }
        let dns = Dns::new(vec![srv(NAME, "a.orchard.example", 27017), srv(NAME, "db.evil.example", 27017)]);
        let why = read_at("mongodb+srv://cluster0.orchard.example/", &dns).unwrap_err();
        assert!(why.contains("db.evil.example") && why.contains("another domain"), "{why}");
        let dns = Dns::new(vec![srv(NAME, "a.orchard.example", 27017), txt("cluster0.orchard.example", &["loadBalanced=true"])]);
        assert!(read_at("mongodb+srv://cluster0.orchard.example/", &dns).unwrap_err().contains("load balancer"));
        let why = read_at("mongodb+srv://cluster1.orchard.example/", &dns).unwrap_err();
        assert!(why.contains("knows no servers for cluster1.orchard.example"), "{why}");
    }

    #[test]
    fn strange_answers_are_no_answers() {
        let (id, q) = question(NAME, SRV).unwrap();
        let good = rowcomb_testing::dns::answer(&q, &[srv(NAME, "a.orchard.example", 27017)], false);
        assert!(is_ours(&good, id, &q));
        assert_eq!(read(&good, SRV).unwrap(), [Record::Server("a.orchard.example".into(), 27017)]);
        assert!(!is_ours(&good, [id[0] ^ 1, id[1]], &q), "another number");
        assert!(!is_ours(&good, id, &question("_mongodb._tcp.other.orchard.example", SRV).unwrap().1), "another question");
        // Cut off anywhere, or with any byte changed, it is refused or read, but it never ends the program or runs for ever.
        for n in 0..good.len() {
            let _ = read(&good[..n], SRV);
            for b in [0, 1, 63, 64, 192, 255] {
                let mut a = good.clone();
                a[n] = b;
                let _ = read(&a, SRV);
                let _ = read(&a, TXT);
            }
        }
        // A name that leads to itself.
        assert_eq!(name(&[192, 0], 0), None);
        assert_eq!(name(&[1, b'a', 192, 0], 0), None);
        for bad in ["", "a..b", &"x".repeat(64), &["abcdefgh"; 40].join("."), "\u{e4}pfel.example"] {
            assert!(question(bad, SRV).is_err(), "{bad}");
        }
    }

    /// Elsewhere they stand in a file, and reading that is tested below. Windows has to be asked.
    #[cfg(windows)]
    #[test]
    fn windows_says_which_name_servers_it_asks() {
        let all = system();
        assert!(!all.is_empty() && all.iter().all(|a| a.port() == 53 && !a.ip().is_unspecified()), "{all:?}");
    }

    #[test]
    fn a_name_server_that_is_silent_is_passed_over() {
        // Somebody listens there, and never says a word.
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let dns = Dns::new(vec![srv(NAME, "a.orchard.example", 27017)]);
        let address = Address::read("mongodb+srv://cluster0.orchard.example/?authSource=x").unwrap();
        let start = Instant::now();
        assert_eq!(each(&address, &[silent.local_addr().unwrap(), dns.at]).unwrap().len(), 1);
        assert!(start.elapsed() < Duration::from_secs(8));
        let text = "# made by hand\nnameserver 192.0.2.1\nsearch orchard.example\nnameserver\t2001:db8::1 \nnameserver fe80::1%en0\noptions ndots:2\n";
        assert_eq!(listed(text), ["192.0.2.1:53", "[2001:db8::1]:53"].map(|a| a.parse::<SocketAddr>().unwrap()));
    }
}
