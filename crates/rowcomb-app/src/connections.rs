//! Databases that the user has added by hand, and servers whose certificate they have accepted.
use crate::data::Who;
use crate::{
    Answer, App, Result, VERSION,
    labels::{Person, confirm},
    list::describe,
    tunnel::is_server,
    vault,
};
use rowcomb_drivers::{Refused, names};
use rowcomb_reach::{
    Added, Database,
    address::{Address, At, Kind, is_this_computer},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Connection {
    name: String,
    /// The top of the project that it belongs to.
    folder: String,
    /// Without a password.
    address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh: Option<String>,
}

/// What the user has accepted for one server.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Trusted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate: Option<String>,
    /// It offers no encryption, and the user knows.
    #[serde(default)]
    pub unencrypted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct All {
    version: u32,
    connections: Vec<Connection>,
    trusted: BTreeMap<String, Trusted>,
}

/// Only a person in their own terminal, because the next command goes where this says.
fn only_a_person(command: &str) -> String {
    format!("Only a person can do this, in their own terminal: {command}")
}

impl App {
    fn connections(&self) -> Result<All> {
        let file = self.places.settings.join("connections.json");
        match fs::read(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(All { version: 1, connections: vec![], trusted: BTreeMap::new() }),
            Err(e) => Err(format!("{} can't be read: {e}", file.display())),
            Ok(text) => match serde_json::from_slice::<All>(&text) {
                Ok(all) if all.version == 1 => Ok(all),
                Ok(_) => Err(format!("{} was written by another version of Rowcomb", file.display())),
                Err(e) => Err(format!("{} can't be read: {e}", file.display())),
            },
        }
    }
    fn write_connections(&self, all: &All) -> Result<()> {
        let dir = &self.places.settings;
        let next = dir.join(format!(".connections-{}", std::process::id()));
        fs::create_dir_all(dir)
            .and_then(|_| fs::write(&next, serde_json::to_string_pretty(all)? + "\n"))
            .and_then(|_| fs::rename(&next, dir.join("connections.json")))
            .map_err(|e| format!("This can't be saved: {e}"))
    }
    fn top(&self) -> String {
        rowcomb_reach::project::top_of(&self.folder).to_string_lossy().into_owned()
    }

    /// The connections of this project, for finding databases.
    pub(crate) fn added(&self) -> Result<Vec<Added>> {
        let top = self.top();
        let of = |c: Connection| {
            let a = Address::read(&c.address)?;
            Some(Added {
                name: c.name,
                address: match c.ssh {
                    Some(s) => a.behind(&s),
                    None => a,
                },
            })
        };
        Ok(self.connections()?.connections.into_iter().filter(|c| Path::new(&c.folder) == Path::new(&top)).filter_map(of).collect())
    }

    /// Which server an address means, for what was accepted. The database on it makes no difference.
    fn server(a: &Address) -> String {
        match &a.at {
            At::Host(h, p) => format!("{h}:{p}"),
            At::Behind { ssh, host, port } => format!("{host}:{port} through {ssh}"),
            _ => String::new(),
        }
    }
    pub(crate) fn trusted(&self, a: &Address) -> Result<Trusted> {
        Ok(self.connections()?.trusted.get(&Self::server(a)).cloned().unwrap_or_default())
    }
    pub(crate) fn account(d: &Database) -> String {
        format!("{} {}", d.identity, d.address.user.as_deref().unwrap_or(""))
    }

    pub fn connect(&self, name: &str, address: &str, ssh: Option<&str>, person: &mut dyn Person) -> Result<Answer> {
        if !person.is_there() {
            return Err(only_a_person(&format!("rowcomb connect {name} <address>")));
        }
        let (d, text, _) = self.add(name, address, ssh, &mut |q| person.secret(q), false)?;
        Ok(Answer { json: json!({"version": VERSION, "database": describe(&d)}), text })
    }

    /// The same from the page, and only from one that a person has opened. If the database can't be opened, it isn't added, unless that is
    /// wanted anyway.
    pub fn connect_on_page(&self, name: &str, address: &str, ssh: Option<&str>, password: &str, anyway: bool, who: Who) -> Result<Value> {
        if who != Who::Person {
            return Err(only_a_person(&format!("rowcomb connect {name} <address>")));
        }
        let (d, text, opened) = self.add(name, address, ssh, &mut |_| Some(password.to_string()), !anyway)?;
        Ok(json!({"version": VERSION, "database": describe(&d), "added": opened || anyway, "text": text}))
    }

    /// Adds a database, and says whether it could be opened. `must_open` takes it out again if it couldn't.
    fn add(
        &self,
        name: &str,
        address: &str,
        ssh: Option<&str>,
        secret: &mut dyn FnMut(&str) -> Option<String>,
        must_open: bool,
    ) -> Result<(Database, String, bool)> {
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) || name.starts_with('-') {
            return Err("A name can have letters, digits, and - _ .".into());
        }
        let a =
            Address::read(address).ok_or("This is no address of a database. It looks like postgres://ann@db.orchard.example/orchard")?;
        match &a.at {
            At::Unclear(why) => return Err(format!("It isn't clear where this leads. {why}")),
            At::Host(h, _) if h.contains(|c: char| c.is_whitespace() || c.is_control()) => {
                return Err("Its host is no name of a server".into());
            }
            At::Host(..) => {}
            _ if ssh.is_some() => {
                return Err("Through ssh, the address needs a host. If the database runs on that server itself, it is localhost".into());
            }
            _ => {}
        }
        if let Some(s) = ssh.filter(|s| !is_server(s)) {
            return Err(format!("\"{s}\" is no name of a server for ssh"));
        }
        let plain = a.without_password().ok_or("Put the password in front of the host, or leave it out, and Rowcomb asks for it")?;
        if self.reach()?.databases.iter().any(|d| d.name == name) {
            return Err(format!(
                "{name} is the name of another database here. Take another one, or remove it first: rowcomb disconnect {name}"
            ));
        }
        let one = Connection { name: name.into(), folder: self.top(), address: plain.whole.reveal().into(), ssh: ssh.map(String::from) };
        let given = a.login().1;
        let password = match given {
            Some(p) => Some(p),
            None if a.kind == Kind::Sqlite => None,
            None => {
                let who = a.user.clone().map_or(String::new(), |u| format!(" of {u}"));
                secret(&format!("Password{who} for {} (Enter if there is none): ", a.shown()))
                    .filter(|p| !p.is_empty())
                    .map(rowcomb_reach::address::Secret::new)
            }
        };
        // Read as late as possible, because a terminal and a page can be at it at the same time.
        let mut all = self.connections()?;
        all.connections.push(one);
        self.write_connections(&all)?;
        let d = self.fresh(name)?;
        // Only a password that has opened something goes into the keychain, or one that the user wants to keep all the same.
        let remember = |p: Option<rowcomb_reach::address::Secret>| {
            if let Ok(mut typed) = self.typed.lock() {
                match p {
                    Some(p) => typed.insert(Self::account(&d), p),
                    None => typed.remove(&Self::account(&d)),
                };
            }
        };
        remember(password.clone());
        let mut opened = true;
        let mut text = format!(
            "{name} is added. {}",
            if d.label.is_none() {
                // Never one label alone. Whoever copies this for a production database would call it something looser.
                format!(
                    "It has no label, so it is treated as production. To say what it is: rowcomb label {name} <production, staging or development>"
                )
            } else {
                format!("It is {}", d.label.map_or("", |l| l.word()))
            }
        );
        if a.kind == Kind::Sqlite || crate::data::OPENED.contains(&a.kind) {
            // It stays added when it can't be opened now. A server may be off, or its certificate not accepted yet.
            match self.open(&d) {
                Ok(mut db) => {
                    text += &db.lack().map_or("\nIt can be opened.".to_string(), |l| format!("\n{l}"));
                    // What the login may do is worth knowing at once, but not worth failing for.
                    if let Some(r) = db.tables().and_then(|t| db.rights(&t)).ok().flatten() {
                        if a.kind != Kind::Redis {
                            text += &format!(" {}.", r.told(if a.kind == Kind::Mongo { "collections" } else { "tables" }));
                        }
                        if d.is_production() && (r.all || r.changes > 0) {
                            text += &format!("\n{}.", crate::data::too_much(&d));
                        }
                    }
                }
                Err(why) if must_open => {
                    remember(None);
                    // Trying can take a while. Whatever the user has added, trusted or removed meanwhile stays as it is.
                    let (mut now, top) = (self.connections()?, self.top());
                    now.connections.retain(|c| !(c.name == name && c.folder == top));
                    self.write_connections(&now)?;
                    return Ok((d, why, false));
                }
                Err(why) => {
                    opened = false;
                    text += &format!("\n{why}");
                }
            }
        }
        if let Some(p) = &password {
            match vault::set(&self.places, &Self::account(&d), p) {
                Ok(()) => remember(None),
                Err(why) => text += &format!("\n{why}"),
            }
        }
        self.note("connected", Some(name), None, &d.address.shown());
        Ok((d, text, opened))
    }

    pub fn disconnect(&self, name: &str, person: &mut dyn Person) -> Result<Answer> {
        let d = self.database(name)?;
        let mut all = self.connections()?;
        let (top, before) = (self.top(), all.connections.len());
        all.connections.retain(|c| !(c.name == name && c.folder == top));
        if all.connections.len() == before {
            return Err(format!("{name} comes from the project's own files, and wasn't added by hand"));
        }
        confirm(
            person,
            &format!("Remove {name} at {}, and its password. The database itself isn't touched.", d.address.shown()),
            &d,
            &format!("rowcomb disconnect {name}"),
        )?;
        vault::remove(&self.places, &Self::account(&d));
        self.write_connections(&all)?;
        self.note("disconnected", Some(name), None, "");
        Ok(Answer { json: json!({"version": VERSION, "removed": name}), text: format!("{name} is removed") })
    }

    /// Accepts the certificate that a server shows now, or that it has none.
    pub fn trust(&self, name: &str, person: &mut dyn Person) -> Result<Answer> {
        let d = self.fresh(name)?;
        let command = format!("rowcomb trust {name}");
        if !person.is_there() {
            return Err(only_a_person(&command));
        }
        if !matches!(&d.address.at, At::Host(h, _) if !is_this_computer(h)) {
            return Err(format!("{name} is reached without a certificate of its own, so there is nothing to accept"));
        }
        // Of several servers, each shows a certificate of its own, and is asked about on its own.
        let servers = names::each(&d.address, &self.names)?;
        let (many, mut accepted, mut silent) = (servers.len(), vec![], vec![]);
        for address in servers {
            let one = Database { address, ..d.clone() };
            let (refused, why) = self.try_out(&one);
            let server = Self::server(&one.address);
            let (what, now) = match refused {
                None => {
                    silent.extend(why);
                    continue;
                }
                Some(Refused::Certificate { why, print }) => (
                    format!(
                        "{server} shows this certificate, and Rowcomb refuses it. {why}.\n  SHA-256 {print}\nCompare it with what the server's owner says. From now on only this one is accepted for this server."
                    ),
                    Trusted { certificate: Some(print), unencrypted: false },
                ),
                Some(Refused::Unencrypted) => (
                    format!("{server} offers no encryption. Everybody on the way can read and change what is sent, also the password."),
                    Trusted { certificate: None, unencrypted: true },
                ),
            };
            confirm(person, &what, &d, &command)?;
            let mut all = self.connections()?;
            self.note("trusted", Some(name), None, now.certificate.as_deref().unwrap_or("no encryption"));
            all.trusted.insert(server.clone(), now);
            self.write_connections(&all)?;
            accepted.push(server);
        }
        let mut text = match (accepted.is_empty(), silent.is_empty()) {
            (false, _) => format!("Accepted, for {}", accepted.join(" and ")),
            (true, true) => format!("The certificate of {name} is fine, and nothing has to be accepted"),
            (true, false) if silent.len() == many => return Err(silent.swap_remove(0)),
            (true, false) => "The other certificates are fine".to_string(),
        };
        if !silent.is_empty() {
            text += &format!(".\nNot every server could be looked at. {}", silent.join("\n"));
        }
        Ok(Answer { json: json!({"version": VERSION, "database": name, "accepted": !accepted.is_empty()}), text })
    }
}
