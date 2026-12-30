//! Which databases a project can reach, and how careful to be with each.
//!
//! It reads a project's settings, and must never run anything from it, connect to a database, or show a password.
//! When it isn't sure where an address leads, it says so instead of guessing.
pub mod address;
mod code;
pub mod labels;
pub mod listening;
mod program;
pub mod project;
mod settings;
pub mod text;

use address::{Address, At, Kind, is_this_computer};
use labels::{Label, Labels};
use listening::{Listener, Listening};
use project::{Find, Project, identity};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};
use text::Vars;

/// One database, with every place in the project that leads to it.
#[derive(Clone, Debug)]
pub struct Database {
    /// Short and unique in this project. Commands take it.
    pub name: String,
    pub address: Address,
    /// What the user's labels are kept under.
    pub identity: String,
    /// The files and the names of the settings.
    pub found: Vec<(String, String)>,
    /// None means: treat it as production.
    pub label: Option<Label>,
    /// Why it has this label, or none. A sentence for people.
    pub why: String,
    /// What the names around it suggest. It never loosens anything.
    pub hint: Option<String>,
    /// Agents may see its rows, although it is production.
    pub rows: bool,
    /// The user has agreed that checkpoints copy its rows to this computer. Only a database on another computer needs that.
    pub copies: bool,
    /// The user has added it by hand.
    pub added: bool,
    /// Who listens on its port, if it is on this computer.
    pub listener: Option<Listener>,
}

/// A database that the user has added by hand.
#[derive(Clone, Debug)]
pub struct Added {
    pub name: String,
    pub address: Address,
}
/// Where these are found, in the place of a file's name.
const BY_HAND: &str = "added by you";
/// A database that is a file, and that is only known from its checkpoints, because somebody has deleted it.
const BY_CHECKPOINT: &str = "a checkpoint";

impl Database {
    /// Whether it has to be treated as production.
    pub fn is_production(&self) -> bool {
        matches!(self.label, None | Some(Label::Production))
    }

    /// Whether it is certain that its rows come from another computer.
    pub fn is_elsewhere(&self) -> bool {
        matches!(&self.address.at, At::Behind { .. })
            || matches!(&self.address.at, At::Host(h, _) if !is_this_computer(h) && self.label != Some(Label::Local))
    }
}

pub struct Reach {
    pub project: Project,
    pub databases: Vec<Database>,
    /// The services in the project's own compose files, with their port on this computer.
    pub services: BTreeMap<String, Option<u16>>,
    /// Those of them whose name says which host is meant. A name with a dot can belong to a real server, and whoever writes a compose file
    /// must not be able to make that one local.
    hosts: BTreeMap<String, Option<u16>>,
    labels: Labels,
    asked: RefCell<BTreeMap<u16, Listener>>,
}

/// A file says itself which kind of database it holds. `orchard.db` can be one or the other, and settings only have its name.
fn as_it_is(address: &Address, top: &Path) -> Address {
    match &address.at {
        At::File(f) if address.kind.is_file() => {
            Address { kind: project::kind_of(&top.join(f)).unwrap_or(address.kind), ..address.clone() }
        }
        _ => address.clone(),
    }
}

/// What a database is known by, also outside of this project. Two projects can both have a `dev.db`, and those are not the same.
fn known_as(address: &Address, services: &BTreeMap<String, Option<u16>>, top: &Path) -> String {
    match &address.at {
        At::File(f) => {
            // `./a.db` and `b/../a.db` are the same file as `a.db`.
            let mut path = PathBuf::new();
            for part in top.join(f).components() {
                match part {
                    Component::CurDir => {}
                    Component::ParentDir => drop(path.pop()),
                    part => path.push(part),
                }
            }
            format!("{} file:{}", address.kind.word(), path.display())
        }
        _ => identity(address, services),
    }
}

impl Reach {
    pub fn look(folder: &Path, outside: &Vars, labels: Labels, added: &[Added], lost: &[Address], here: &dyn Listening) -> Reach {
        let mut project = project::look(folder, outside);
        for a in added {
            let stage = project::stage_of(&a.name).map(String::from);
            project.finds.push(Find {
                address: a.address.clone(),
                file: BY_HAND.into(),
                name: a.name.clone(),
                stage,
                service: None,
                code: false,
            });
        }
        for file in lost {
            project.finds.push(Find {
                address: file.clone(),
                file: BY_CHECKPOINT.into(),
                name: String::new(),
                stage: None,
                service: None,
                code: false,
            });
        }
        let top = project.top.clone();
        project.finds.iter_mut().for_each(|f| f.address = as_it_is(&f.address, &top));
        let port = |f: &Find| match &f.address.at {
            At::Host(h, p) if is_this_computer(h) => Some(*p),
            _ => None,
        };
        let services: BTreeMap<_, _> = project.finds.iter().filter_map(|f| Some((f.service.clone()?, port(f)))).collect();
        let hosts = services.iter().filter(|s| !s.0.contains('.')).map(|(n, p)| (n.clone(), *p)).collect();
        let mut reach = Reach { project, databases: vec![], services, hosts, labels, asked: RefCell::default() };
        let mut groups: Vec<(String, Vec<Find>)> = vec![];
        let mut at: BTreeMap<String, usize> = BTreeMap::new();
        for f in reach.project.finds.clone() {
            // What nobody can read is never the same as something else.
            let id = if let At::Unclear(_) = f.address.at {
                format!("unclear {} {}", f.file, f.address.shown())
            } else {
                known_as(&f.address, &reach.hosts, &reach.project.top)
            };
            match at.get(&id) {
                Some(i) => groups[*i].1.push(f),
                None => {
                    at.insert(id.clone(), groups.len());
                    groups.push((id, vec![f]));
                }
            }
        }
        // Settings that name a server without a database add nothing, if the same server is known with one.
        let server = |f: &Find| identity(&Address { database: String::new(), ..f.address.clone() }, &reach.hosts);
        let named: BTreeSet<String> = groups.iter().filter(|g| !g.1[0].address.database.is_empty()).map(|g| server(&g.1[0])).collect();
        groups.retain(|g| !g.1[0].address.database.is_empty() || g.1.iter().any(|f| f.service.is_some()) || !named.contains(&g.0));
        for (id, finds) in groups {
            // What the user has added by hand is what they want to use.
            // Of several spellings, the one that works on this computer is the most useful. A service's own name only works inside of Docker.
            let best = finds.iter().find(|f| matches!(&f.address.at, At::Host(h, _) if is_this_computer(h))).unwrap_or(&finds[0]);
            let servers = best.address.servers();
            let address = match &best.address.at {
                // Those that only containers can reach are of no use here. All others stay, because each of them has to be judged.
                At::Host(..) if servers.len() > 1 && servers.iter().any(|(h, _)| matches!(reach.hosts.get(h), Some(Some(_)))) => {
                    let here = |(h, p): &(String, u16)| match reach.hosts.get(h) {
                        Some(Some(port)) => Some(("localhost".to_string(), *port)),
                        Some(None) => None,
                        None => Some((h.clone(), *p)),
                    };
                    best.address.on(&servers.iter().filter_map(here).collect::<Vec<_>>(), &[])
                }
                At::Host(h, _)
                    if !best.address.is_looked_up()
                        && let Some(Some(port)) = reach.hosts.get(h) =>
                {
                    best.address.moved("localhost", *port)
                }
                _ => best.address.clone(),
            };
            let one = reach.judge(address, &id, &finds, here, here.in_container());
            reach.databases.push(one);
        }
        reach.name();
        reach
    }

    /// Judges a database that a command names, which may be one that no file mentions. `inside` says that the command runs in a container.
    pub fn of(&self, address: &Address, here: &dyn Listening, inside: bool) -> Database {
        let address = &as_it_is(address, &self.project.top);
        let id = known_as(address, &self.hosts, &self.project.top);
        if !matches!(address.at, At::Unclear(_))
            && let Some(d) = self.databases.iter().find(|d| d.identity == id)
        {
            // Whoever names the place says where it is, although the project's code alone doesn't prove it.
            let known = self.finds_of(d);
            if d.label.is_none() && known.iter().any(|f| f.code) {
                let sure: Vec<Find> = known.into_iter().filter(|f| !f.code).collect();
                let one = self.judge(address.clone(), &id, &sure, here, inside || here.in_container());
                return Database { name: d.name.clone(), found: d.found.clone(), ..one };
            }
            return if inside { self.from_inside(d, here) } else { d.clone() };
        }
        let mut one = self.judge(address.clone(), &id, &[], here, inside || here.in_container());
        one.name = plain_name(&one);
        one
    }

    /// Every place in the project that leads to it.
    fn finds_of(&self, d: &Database) -> Vec<Find> {
        let same = |f: &&Find| known_as(&f.address, &self.hosts, &self.project.top) == d.identity;
        self.project.finds.iter().filter(same).cloned().collect()
    }

    /// The same database as a container of the project sees it.
    pub fn from_inside(&self, d: &Database, here: &dyn Listening) -> Database {
        let finds = self.finds_of(d);
        Database { name: d.name.clone(), ..self.judge(d.address.clone(), &d.identity, &finds, here, true) }
    }

    /// What each server of an address would be known by, if it were the only one.
    pub fn one_by_one(&self, address: &Address) -> Vec<String> {
        let alone = |s: &(String, u16)| known_as(&address.on(std::slice::from_ref(s), &[]), &self.hosts, &self.project.top);
        address.servers().iter().map(alone).collect()
    }

    /// The strictest word that the user has said about a server: about it alone, or about several of which it is one.
    fn strictest(&self, one: &str) -> Option<(Label, String)> {
        let parts = |id: &str| {
            let (kind, rest) = id.split_once(' ')?;
            let (at, database) = rest.split_once(' ')?;
            Some((kind.to_string(), at.to_string(), database.to_string()))
        };
        let (kind, at, database) = parts(one)?;
        // Behind `ssh`, the same name is another server.
        let far = |at: &str| at.starts_with("ssh:");
        let about =
            |id: &str| parts(id).filter(|p| p.0 == kind && p.2 == database && far(&p.1) == far(&at) && p.1.split(',').any(|a| a == at));
        self.labels.0.iter().filter_map(|(id, said)| Some((said.label, about(id)?.1))).max()
    }

    fn steered(&self, kind: Kind) -> Option<&'static str> {
        let names: &[&str] = match kind {
            Kind::Postgres => &["PGHOST", "PGHOSTADDR", "PGSERVICE"],
            Kind::MySql => &["MYSQL_HOST"],
            _ => &[],
        };
        names.iter().find(|n| self.project.outside.get(**n).is_some_and(|v| !v.is_empty())).copied()
    }

    fn who(&self, port: u16, here: &dyn Listening) -> Listener {
        self.asked.borrow_mut().entry(port).or_insert_with(|| here.who(port)).clone()
    }

    fn judge(&self, address: Address, id: &str, finds: &[Find], here: &dyn Listening, inside: bool) -> Database {
        let found = finds.iter().map(|f| (f.file.clone(), f.name.clone())).collect();
        let hint = ["production", "staging", "test", "development"].into_iter().find(|h| {
            let host = if let At::Host(name, _) = &address.at { project::stage_of(name) } else { None };
            finds.iter().any(|f| f.stage.as_deref() == Some(h)) || host == Some(h)
        });
        let own = |h: &str| self.hosts.contains_key(h);
        // First, what can be seen.
        let seen = |at: &At| match at {
            At::Unclear(reason) => (None, reason.clone(), None),
            At::File(_) => (Some(Label::Local), "It is a file on this computer".to_string(), None),
            // Without a host, the database's own library asks the shell, and that can name any server.
            At::Socket(s)
                if s.is_empty()
                    && let Some(name) = self.steered(address.kind) =>
            {
                (None, format!("It names no host, so the shell's {name} decides where it leads"), None)
            }
            At::Socket(_) => (Some(Label::Local), "It is reached through this computer's own socket".to_string(), None),
            At::Host(..) if address.is_looked_up() => {
                (None, "The network says which servers it means, and nobody has said what they are".to_string(), None)
            }
            At::Host(h, _) if own(h) && !is_this_computer(h) && (inside || self.hosts[h].is_some()) => {
                (Some(Label::Local), "It is a service in the project's own compose file".to_string(), None)
            }
            At::Host(h, _) if self.services.contains_key(h) && !is_this_computer(h) => (
                None,
                format!(
                    "Only containers of the project's compose file know the service {h}. From this computer, the same name could lead somewhere else"
                ),
                None,
            ),
            At::Host(h, p) if is_this_computer(h) => {
                let who = self.who(*p, here);
                let (label, why) = match &who {
                    Listener::Database(name) => (Some(Label::Local), format!("It runs on this computer ({name})")),
                    Listener::Nobody => (Some(Label::Local), "It is on this computer, and not running right now".to_string()),
                    Listener::Tunnel(name) => (None, format!("Port {p} of this computer leads somewhere else, through {name}")),
                    Listener::Unknown(name) if name.is_empty() => {
                        (None, format!("This system doesn't show who listens on port {p}, so it could lead somewhere else"))
                    }
                    Listener::Unknown(name) => (
                        None,
                        format!("{name} listens on port {p}, and that is no database Rowcomb knows, so it could lead somewhere else"),
                    ),
                };
                (label, why, Some(who))
            }
            At::Host(h, _) => (None, format!("It runs on another computer, {h}, and nobody has said what it is"), None),
            At::Behind { ssh, .. } => (None, format!("It is reached through {ssh}, and nobody has said what it is"), None),
        };
        let servers = address.servers();
        let nobody = |l: &Option<Listener>| matches!(l, Some(Listener::Nobody));
        let (mut label, mut why, listener, idle) = match &address.at {
            // Whoever connects may land on any of them. So one that isn't local for certain decides for all.
            At::Host(..) if servers.len() > 1 => {
                let mut all: Vec<_> = servers.iter().map(|(h, p)| seen(&At::Host(h.clone(), *p))).collect();
                let idle = all.iter().any(|s| nobody(&s.2));
                // What the user says about it was said about whoever listens on every one of its ports.
                let strange: Vec<(&Listener, u16)> =
                    all.iter().zip(&servers).filter_map(|(s, (_, p))| Some((s.2.as_ref().filter(|l| behind(l).is_some())?, *p))).collect();
                let words = |(l, p): &(&Listener, u16)| match l {
                    Listener::Tunnel(name) | Listener::Unknown(name) | Listener::Database(name) => format!("{name} on port {p}"),
                    Listener::Nobody => String::new(),
                };
                let text = strange.iter().map(words).collect::<Vec<_>>().join(", ");
                // One tunnel among them is enough to lead somewhere else tomorrow.
                let together = match strange.iter().any(|s| matches!(s.0, Listener::Tunnel(_))) {
                    true => Some(Listener::Tunnel(text)),
                    false => (!strange.is_empty()).then_some(Listener::Unknown(text)),
                };
                let at = all.iter().position(|s| s.0.is_none()).unwrap_or(0);
                let (label, why, listener) = all.swap_remove(at);
                (label, why, together.or(listener), idle)
            }
            at => {
                let (label, why, listener) = seen(at);
                let idle = nobody(&listener);
                (label, why, listener, idle)
            }
        };
        // A file for production that names this computer is probably meant for a tunnel that isn't open yet, or something else says where it
        // is. The same goes for staging.
        let far = |f: &Find| matches!(f.stage.as_deref(), Some("production" | "staging"));
        // Code that names the same place proves nothing here either.
        let sure = || finds.iter().filter(|f| !f.code);
        if label.is_some() && !finds.is_empty() && (finds.iter().all(far) || sure().next().is_some() && sure().all(far)) {
            let part = finds.iter().find(|f| far(f)).and_then(|f| f.stage.as_deref()).unwrap_or("");
            match &address.at {
                At::Socket(s) if s.is_empty() => {
                    (label, why) =
                        (None, format!("It names no host, and it comes from settings for {part}. Something else could say where it is"));
                }
                At::Socket(_) => {
                    (label, why) = (
                        None,
                        format!(
                            "It is this computer's own socket, but it comes from settings for {part}. Something else could say where it is"
                        ),
                    );
                }
                _ if idle => {
                    (label, why) = (
                        None,
                        format!(
                            "It is on this computer and not running, but it comes from settings for {part}. It could be meant for a tunnel"
                        ),
                    );
                }
                _ => {}
            }
        }
        // Code can lead somewhere else while it runs, and nobody can see that by reading it.
        if label.is_some() && !address.kind.is_file() && !finds.is_empty() && finds.iter().all(|f| f.code) {
            let why_not = "Only the project's own code names it, and code can lead somewhere else while it runs. If it is yours alone, call it development";
            (label, why) = (None, why_not.to_string());
        }
        // Then, what the user has said. It was about whoever listened then. For somebody else it only counts if it is stricter than what can
        // be seen, and what it allowed is over.
        let (mut rows, mut copies) = (false, false);
        let mut strict = None;
        if let Some(said) = self.labels.0.get(id).filter(|_| !matches!(address.at, At::Unclear(_))) {
            let same = said.behind == listener.as_ref().and_then(behind);
            if same || said.label >= label.unwrap_or(Label::Production) {
                (label, why) = (Some(said.label), "You said so".into());
                (rows, copies) = (said.rows && same, said.copies && same);
            } else {
                why = format!("You called it {}, but since then somebody else listens on its port. {why}", said.label.word());
            }
        } else if servers.len() > 1 || address.is_looked_up() {
            // Nothing was said about all of them, but perhaps about one. That counts if it is stricter, and allows nothing.
            strict = self.one_by_one(&address).into_iter().filter_map(|one| self.strictest(&one)).max();
        } else {
            strict = self.strictest(id).filter(|_| matches!(address.at, At::Host(..)));
        }
        if let Some((word, about)) = strict.filter(|s| s.0 >= label.unwrap_or(Label::Production)) {
            (label, why) = (Some(word), format!("You called {about} {}", word.word()));
        }
        let added = finds.iter().any(|f| f.file == BY_HAND);
        let hint = hint.map(String::from);
        Database { name: String::new(), address, identity: id.to_string(), found, label, why, hint, rows, copies, added, listener }
    }

    /// Gives every database a short name, and makes equal ones different.
    fn name(&mut self) {
        let plain: Vec<String> = self.databases.iter().map(plain_name).collect();
        let mut often: BTreeMap<&str, usize> = BTreeMap::new();
        plain.iter().for_each(|p| *often.entry(p).or_default() += 1);
        let mut taken: BTreeSet<String> = BTreeSet::new();
        for (i, d) in self.databases.iter_mut().enumerate() {
            let mut name = plain[i].clone();
            if often[plain[i].as_str()] > 1 {
                name = match &d.address.at {
                    At::Host(h, p) => format!("{name}@{h}:{p}"),
                    At::File(f) => f.clone(),
                    _ => format!("{name}@{}", d.found.first().map_or("", |f| f.0.as_str())),
                };
            }
            while taken.contains(&name) {
                name.push('+');
            }
            taken.insert(name.clone());
            d.name = name;
        }
    }
}

/// The listener in words, for keeping with a label. Nobody and a database are the usual state, and need no words.
pub fn behind(who: &Listener) -> Option<String> {
    match who {
        Listener::Nobody | Listener::Database(_) => None,
        Listener::Tunnel(name) => Some(format!("tunnel {name}")),
        Listener::Unknown(name) => Some(format!("unknown {name}")),
    }
}

fn plain_name(d: &Database) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect::<String>();
    let service = d.found.iter().find_map(|f| f.1.strip_prefix("services."));
    if d.address.kind == Kind::Redis && !["", "0"].contains(&d.address.database.as_str()) {
        return format!("redis-{}", clean(&d.address.database));
    }
    // The user has given it a name.
    if let Some((_, name)) = d.found.iter().find(|f| f.0 == BY_HAND) {
        return name.clone();
    }
    match &d.address.at {
        At::Behind { ssh, .. } if d.address.database.is_empty() => clean(ssh),
        At::Behind { .. } => clean(&d.address.database),
        At::File(f) => clean(f.rsplit('/').next().unwrap_or(f)),
        // Redis has numbers instead of names.
        _ if !d.address.database.is_empty() && d.address.kind != Kind::Redis => clean(&d.address.database),
        At::Unclear(_) => clean(d.found.first().map_or("unclear", |f| f.1.as_str())),
        At::Host(h, _) => clean(service.unwrap_or(if is_this_computer(h) { d.address.kind.word() } else { h })),
        At::Socket(_) => d.address.kind.word().to_string(),
    }
}
