//! Where a command that destroys something would land.
use super::{Aim, Around, Asks, Hit, clients::UNSEEN, covers, file_of, plain_path, read_file};
use crate::Landing;
use rowcomb_reach::{
    Database, Reach,
    address::{Address, At, Kind, bare, is_this_computer},
    labels::Label,
    listening::{Listener, Listening},
    project::{Find, Project, Tool, address_of, databases_in, kind_of, stage_of},
    text::{Vars, env_file, fill},
};
use std::{
    cell::Cell,
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// The variables that the databases' own programs read, without anybody writing them out.
pub(super) const UNSAID: [&str; 7] = ["PGHOST", "PGHOSTADDR", "PGPORT", "PGSERVICE", "PGDATABASE", "MYSQL_HOST", "MYSQL_TCP_PORT"];

/// `orchard/a:27017,b:27017`: MongoDB's programs take the name of the group in front.
fn without_group(kind: Kind, host: &str) -> &str {
    match host.split_once('/') {
        Some((group, hosts)) if kind == Kind::Mongo && !group.is_empty() => hosts,
        _ => host,
    }
}

/// Tools that take their place from the project's own code.
const BY_CODE: [&str; 5] = ["typeorm", "sequelize", "mikro-orm", "payload", "dotnet"];
/// Tools whose settings stand in files of these names, beside the ones that `Tool` knows.
const HOMES: [(&str, &[&str]); 4] = [
    // Its `env.py` can connect by itself, whatever `alembic.ini` says.
    ("alembic", &["env.py"]),
    ("flyway", &["flyway.conf", "flyway.toml", "build.gradle", "build.gradle.kts", "pom.xml"]),
    ("liquibase", &["liquibase.properties", "build.gradle", "build.gradle.kts", "pom.xml"]),
    ("doctrine", &["doctrine.yaml", "doctrine.yml"]),
];
/// What the names of variables have in them that say a place.
const PLACE: [&str; 5] = ["URL", "URI", "HOST", "DSN", "SERVER"];
/// The usual variables that say a place.
const PLACES: [&str; 11] = [
    "DATABASE_URL",
    "DB_URL",
    "DIRECT_URL",
    "POSTGRES_URL",
    "MYSQL_URL",
    "DB_HOST",
    "DATABASE_HOST",
    "POSTGRES_HOST",
    "MYSQL_HOST",
    "POSTGRES_SERVER",
    "DB_SERVER",
];

/// The value of a variable, for a folder and a part of the settings such as `production`.
type Lookup<'a> = dyn Fn(&str, &str, Option<&str>) -> Option<String> + 'a;

impl Hit {
    pub(crate) fn unseen(what: String) -> Hit {
        Hit { what, aim: Aim::Nothing(String::new()), around: Around::default() }
    }

    /// Every database that this command could land on.
    pub fn lands(&self, reach: &Reach, here: &dyn Listening) -> Vec<Landing> {
        let all = self.targets(reach, here);
        if self.around.tunnels.is_empty() {
            return all;
        }
        // Nobody listens yet on a port that the same line is about to open, so it can't be judged by who does.
        let through = |l: Landing| match &l {
            Landing::On(d) if matches!(d.address.at, At::Host(..)) => {
                let ports: Vec<String> = d.address.servers().iter().filter(|s| is_this_computer(&s.0)).map(|s| s.1.to_string()).collect();
                let opens = |t: &&(Vec<String>, String)| !ports.is_empty() && (t.0.is_empty() || t.0.iter().any(|p| ports.contains(p)));
                match self.around.tunnels.iter().find(opens) {
                    Some((_, name)) => Landing::Hidden(format!("{name} in the same line opens a way to another computer.")),
                    None => l,
                }
            }
            _ => l,
        };
        all.into_iter().map(through).collect()
    }

    fn targets(&self, reach: &Reach, here: &dyn Listening) -> Vec<Landing> {
        let a = &self.around;
        let on = |address: &Address| vec![Landing::On(Box::new(reach.of(address, here, a.container.is_some())))];
        if let Aim::Hidden(why) = &self.aim {
            return vec![Landing::Hidden(why.clone())];
        }
        if let Aim::Mentions(text) = &self.aim {
            return self.mentioned(text, reach, here);
        }
        // On another computer, the files, the ports and the variables are others than here.
        if let Some(why) = &a.elsewhere {
            let far = |h: &str| !h.contains(['$', '/']) && !is_this_computer(bare(h));
            let named = match &self.aim {
                Aim::Address(t) => {
                    Address::read(t).is_some_and(|a| matches!(a.at, At::Host(..)) && a.servers().iter().all(|(h, _)| far(h)))
                }
                Aim::Parts { kind, host: Some(h), .. } => !kind.is_file() && without_group(*kind, h).split(',').all(|h| far(h.trim())),
                Aim::Files(gone) => {
                    let is_one =
                        |g: &PathBuf| g.extension().is_some_and(|e| ["db", "sqlite", "sqlite3", "duckdb", "ddb"].iter().any(|x| e == *x));
                    if !gone.iter().any(is_one) {
                        return vec![];
                    }
                    false
                }
                _ => false,
            };
            if !named {
                return vec![Landing::Hidden(format!("{why}."))];
            }
        }
        // An address in the command counts, whoever brings the other settings.
        if let Aim::Address(text) = &self.aim {
            let text = self.shell(text, reach);
            return match Address::read(&text) {
                // PostgreSQL's library takes from the shell what an address leaves out, and one variable even counts more than its host.
                Some(address) if address.kind == Kind::Postgres && a.elsewhere.is_none() => self.completed(address, reach, here),
                Some(address) if !matches!(address.at, At::Unclear(_)) => on(&address),
                None if let Some(address) = address_of(&text).filter(|a| !matches!(a.at, At::Unclear(_))) => on(&address),
                _ if text.contains('$') => vec![Landing::Hidden("The address comes from a variable that isn't set here.".into())],
                _ => vec![Landing::Hidden("The address in it can't be read with certainty.".into())],
            };
        }
        if let Aim::Parts { kind, host, port, database } = &self.aim {
            if kind.is_file() {
                return on(&file_of(Path::new(database), reach));
            }
            return self.client(*kind, host.clone(), port.clone(), &self.shell(database, reach), reach, here);
        }
        if let Aim::Files(gone) = &self.aim {
            let top = &reach.project.top;
            let known = reach
                .databases
                .iter()
                .filter_map(|d| if let At::File(f) = &d.address.at { Some((d, plain_path(&top.join(f)))) } else { None });
            let known: Vec<_> = known.filter(|(_, f)| gone.iter().any(|g| covers(&plain_path(g), f))).collect();
            // One that no setting names is a database all the same.
            let others = gone.iter().filter(|g| kind_of(g).is_some() && !known.iter().any(|(_, f)| *f == plain_path(g)));
            let others = others.map(|g| Landing::On(Box::new(reach.of(&file_of(g, reach), here, false))));
            return known.iter().map(|(d, _)| Landing::On(Box::new((*d).clone()))).chain(others).collect();
        }
        match &self.aim {
            Aim::Volumes => {
                let is_own = |found: &(String, String)| found.1.strip_prefix("services.").is_some_and(|s| reach.services.contains_key(s));
                let own = reach.databases.iter().filter(|d| d.found.iter().any(is_own)).map(|d| reach.from_inside(d, here));
                let all: Vec<_> = own.map(|d| Landing::On(Box::new(d))).collect();
                // They are on this computer, whatever their label says about where they lead.
                all.into_iter().filter(|l| matches!(l, Landing::On(d) if d.label.is_some())).collect()
            }
            Aim::Nothing(why) => vec![Landing::Unknown(why.clone())],
            // Doctrine, dbmate and others can be told which variable holds the address.
            Aim::Named(name) => {
                let own = || self.env_file(name).or_else(|| reach.project.variable(&self.dir_in(reach), name, None));
                match a.set.get(name).cloned().or_else(own).as_deref().and_then(Address::read) {
                    Some(address) if !matches!(address.at, At::Unclear(_)) => on(&address),
                    _ => vec![Landing::Hidden(format!("The address stands in {name}, which can't be read."))],
                }
            }
            Aim::Tool { tool, file, stage, asks } => match &a.unseen {
                Some(why) => vec![Landing::Hidden(format!("{why}."))],
                None => self.tool(tool, file.as_deref(), stage.as_deref(), asks.as_ref(), reach, here),
            },
            _ => vec![],
        }
    }

    /// The second look: databases that are treated as production and that the command names in any way.
    fn mentioned(&self, text: &str, reach: &Reach, here: &dyn Listening) -> Vec<Landing> {
        let text = self.shell(text, reach);
        let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || "\"'`;()<>|&,=".contains(c)).collect();
        // `db.orchard.example` isn't named by `staging-db.orchard.example`.
        let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '.');
        let names = |w: &str, h: &str| {
            let w = w.to_lowercase();
            w.match_indices(h).any(|(i, _)| !part(w[..i].chars().next_back()) && !part(w[i + h.len()..].chars().next()))
        };
        let named = |d: &&Database| {
            let host = matches!(d.address.at, At::Host(..))
                && d.address.servers().iter().any(|(h, _)| !is_this_computer(h) && words.iter().any(|w| names(w, h)));
            // A file with settings for production.
            let file = |f: &(String, String)| {
                let own = f.0.rsplit('/').next().unwrap_or(&f.0);
                own.starts_with(".env.") && words.iter().any(|w| w.rsplit('/').next() == Some(own))
            };
            host || d.found.iter().any(file)
        };
        let mut all: Vec<Database> = reach.databases.iter().filter(|d| d.is_production()).filter(named).cloned().collect();
        // One that no file of the project mentions.
        for a in text.split(|c: char| c.is_whitespace() || "\"'`".contains(c)).filter_map(Address::read) {
            if matches!(&a.at, At::Host(h, _) if !is_this_computer(h)) {
                let d = reach.of(&a, here, self.around.container.is_some());
                if d.is_production() && !all.iter().any(|o| o.identity == d.identity) {
                    all.push(d);
                }
            }
        }
        all.into_iter().map(|d| Landing::On(Box::new(d))).collect()
    }

    /// The folder in which the command runs, as the project names it.
    fn dir_in(&self, reach: &Reach) -> String {
        let dir = self.around.dir.canonicalize().unwrap_or(self.around.dir.clone());
        dir.strip_prefix(&reach.project.top).unwrap_or(Path::new("")).to_string_lossy().replace('\\', "/")
    }

    /// A variable from the files with settings that the command brings.
    fn env_file(&self, name: &str) -> Option<String> {
        self.value_in(&self.around.env_files, name)
    }
    fn value_in(&self, files: &[PathBuf], name: &str) -> Option<String> {
        let one = |f: &PathBuf| self.around.text_of(f).and_then(|t| env_file(&t, &self.around.set).into_iter().find(|v| v.name == name));
        files.iter().rev().find_map(one).map(|v| v.value)
    }

    /// The folder whose project this is about. A command can go to the project next door, or name a file there.
    pub fn folder(&self) -> PathBuf {
        let named = match &self.aim {
            Aim::Tool { file: Some(f), .. } => Some(self.around.dir.join(f)).filter(|p| p.is_file()),
            _ => None,
        };
        named.and_then(|p| Some(plain_path(&p).parent()?.to_path_buf())).unwrap_or(self.around.dir.clone())
    }

    /// Fills in what the command itself, the commands before it and the shell have set.
    fn shell(&self, text: &str, reach: &Reach) -> String {
        let outside = |n: &str| reach.project.outside.get(n).filter(|_| self.around.elsewhere.is_none());
        fill(text, &|n| self.around.set.get(n).or_else(|| outside(n)).cloned())
    }

    /// What the command has set, or the shell.
    fn known(&self, names: &[&str], reach: &Reach) -> Option<String> {
        let a = &self.around;
        // A container only knows what it is given, and another computer nothing of this shell.
        let value = |n: &&str| match &a.container {
            Some(_) => a.given.get(*n).cloned().or_else(|| self.value_in(&a.handed, n)),
            // What `dotenv -e` and others load is there as well, but it doesn't replace what is there already.
            None => {
                let outside = || reach.project.outside.get(*n).filter(|_| a.elsewhere.is_none()).cloned();
                a.set.get(*n).cloned().or_else(outside).or_else(|| self.env_file(n))
            }
        };
        // An empty one is as good as none.
        names.iter().filter_map(value).find(|v| !v.is_empty())
    }

    /// Where an address for PostgreSQL leads, with everything that its library adds.
    fn completed(&self, address: Address, reach: &Reach, here: &dyn Listening) -> Vec<Landing> {
        let inside = self.around.container.is_some();
        if matches!(&address.at, At::Socket(s) if s.is_empty()) && !inside {
            return self.client(Kind::Postgres, None, None, &address.database, reach, here);
        }
        if let At::Unclear(_) = &address.at {
            return vec![Landing::Hidden("The address in it can't be read with certainty.".into())];
        }
        let address = match self.known(&["PGPORT"], reach) {
            Some(port) => address.with_usual_port(&port),
            None => address,
        };
        if let At::Unclear(why) = &address.at {
            return vec![Landing::Hidden(format!("{why}."))];
        }
        let port = address.servers().first().map(|s| s.1.to_string());
        let mut all = self.besides(port.as_deref(), &address.database, reach, here);
        all.push(Landing::On(Box::new(reach.of(&address, here, inside))));
        all
    }

    /// Where two of PostgreSQL's variables lead, although the command names a host itself.
    fn besides(&self, port: Option<&str>, database: &str, reach: &Reach, here: &dyn Listening) -> Vec<Landing> {
        if self.known(&["PGSERVICE"], reach).is_some() {
            return vec![Landing::Hidden("It uses a service that is defined somewhere else.".into())];
        }
        let Some(host) = self.known(&["PGHOSTADDR"], reach) else { return vec![] };
        let address = Address::from_parts(Kind::Postgres, &host, port, database, None, None);
        match &address.at {
            At::Unclear(why) => vec![Landing::Hidden(format!("{why}."))],
            _ => vec![Landing::On(Box::new(reach.of(&address, here, self.around.container.is_some())))],
        }
    }

    /// The container itself. If it is a service of the project, its database has a name, and can be remembered.
    fn within(&self, container: &str, kind: Kind, database: &str, reach: &Reach, here: &dyn Listening) -> Landing {
        let service = container.strip_prefix("service ").filter(|s| reach.services.contains_key(*s));
        let known = service.map(|s| reach.of(&Address::from_parts(kind, s, None, database, None, None), here, true));
        // Who holds its port on this computer makes no difference in here. With Colima, for example, that is `ssh`.
        match known.filter(|d| d.label.is_some()) {
            Some(d) => Landing::On(Box::new(d)),
            None => Landing::Container(container.to_string()),
        }
    }

    fn client(
        &self,
        kind: Kind,
        host: Option<String>,
        port: Option<String>,
        database: &str,
        reach: &Reach,
        here: &dyn Listening,
    ) -> Vec<Landing> {
        let a = &self.around;
        let set = |names: &[&str]| self.known(names, reach);
        let (hosts, ports, names): (&[&str], &[&str], &[&str]) = match kind {
            Kind::Postgres => (&["PGHOSTADDR", "PGHOST"], &["PGPORT"], &["PGDATABASE"]),
            Kind::MySql => (&["MYSQL_HOST"], &["MYSQL_TCP_PORT"], &[]),
            _ => (&[], &[], &[]),
        };
        let Some(host) = host.map(|h| self.shell(&h, reach)).or_else(|| set(hosts)) else {
            // Without a host, a program talks to the computer or the container that it runs on.
            if let Some(why) = &a.unseen {
                return vec![Landing::Hidden(format!("{why}."))];
            }
            if kind == Kind::Postgres && set(&["PGSERVICE"]).is_some() {
                return vec![Landing::Hidden("It uses a service that is defined somewhere else.".into())];
            }
            // What a container is given can name a server.
            if a.container.is_some()
                && !hosts.is_empty()
                && let Some(f) = a.handed.iter().find(|f| a.text_of(f).is_none())
            {
                return vec![Landing::Hidden(format!("The server may stand in {}, which can't be read.", f.display()))];
            }
            if let Some(c) = &a.container {
                return vec![self.within(c, kind, database, reach, here)];
            }
            if kind == Kind::MySql
                && set(&["HOME"])
                    .and_then(|h| read_file(&Path::new(&h).join(".my.cnf")))
                    .is_some_and(|t| t.lines().any(|l| l.trim().starts_with("host")))
            {
                return vec![Landing::Hidden("The host comes from the user's own .my.cnf.".into())];
            }
            let host = if kind == Kind::Postgres { "" } else { "localhost" };
            let port = port.or_else(|| set(ports));
            let database = if database.is_empty() { set(names).unwrap_or_default() } else { database.to_string() };
            // PostgreSQL's own socket has a port too, and what listens there is worth a look.
            let host = if port.is_some() { "localhost" } else { host };
            return vec![Landing::On(Box::new(reach.of(
                &Address::from_parts(kind, host, port.as_deref(), &database, None, None),
                here,
                false,
            )))];
        };
        let host = without_group(kind, &host).to_string();
        let port = port.map(|p| self.shell(&p, reach)).or_else(|| set(ports));
        let mut all = if kind == Kind::Postgres { self.besides(port.as_deref(), database, reach, here) } else { vec![] };
        // The container itself is one place, and whoever else is named beside it is another one.
        let itself = |h: &str| is_this_computer(bare(h)) && bare(h) != "host.docker.internal";
        // SQL Server's comma stands before a port.
        let hosts: Vec<&str> = if kind == Kind::SqlServer { vec![&host] } else { host.split(',').map(str::trim).collect() };
        let itself = |h: &str| itself(if kind == Kind::SqlServer { h.split(',').next().unwrap_or(h) } else { h });
        let (mut host, mut port) = (host.clone(), port);
        if let Some(c) = &a.container
            && hosts.iter().any(|h| itself(h))
        {
            all.push(self.within(c, kind, database, reach, here));
            let given: Vec<String> = port.as_deref().map_or(vec![], |p| p.split(',').map(String::from).collect());
            let others: Vec<usize> = (0..hosts.len()).filter(|i| !itself(hosts[*i])).collect();
            if others.is_empty() {
                return all;
            }
            host = others.iter().map(|i| hosts[*i]).collect::<Vec<_>>().join(",");
            if given.len() == hosts.len() && given.len() > 1 {
                port = Some(others.iter().map(|i| given[*i].clone()).collect::<Vec<_>>().join(","));
            }
        }
        let address = Address::from_parts(kind, &host, port.as_deref(), database, None, None);
        all.push(match &address.at {
            At::Unclear(why) => Landing::Hidden(format!("{why}.")),
            _ => Landing::On(Box::new(reach.of(&address, here, a.container.is_some()))),
        });
        all
    }

    fn tool(
        &self,
        tool: &str,
        file: Option<&str>,
        stage: Option<&str>,
        asks: Option<&Asks>,
        reach: &Reach,
        here: &dyn Listening,
    ) -> Vec<Landing> {
        let a = &self.around;
        let p = &reach.project;
        let dir = self.dir_in(reach);
        // The command sets the address itself, and to something that can't be seen here. Then no other address counts.
        let about = |n: &str| {
            let any = |all: &[&str]| all.iter().any(|w| n.contains(w));
            any(&["DATABASE", "DB_", "POSTGRES", "PG", "MYSQL", "MONGO", "REDIS", "DSN"]) && !any(&["PASS", "PWD", "USER", "SECRET", "KEY"])
        };
        if let Some((n, _)) = a.set.iter().find(|(n, v)| v.starts_with('$') && about(n)) {
            return vec![Landing::Hidden(format!("{n} is set to something that can't be seen here."))];
        }
        // The last one that was named counts most.
        let texts: Vec<Option<String>> = a.env_files.iter().rev().map(|f| a.text_of(f)).collect();
        let settings = |t: &String| env_file(t, &p.outside).into_iter().map(|v| (v.name, v.value)).collect::<Vars>();
        let loaded: Vec<Vars> = texts.iter().flatten().map(settings).collect();
        // These take their place from the project's own code. For them, a variable only counts if the code names it.
        let unread = |t: &Tool| t.tool == "alembic" && t.url.as_deref() == Some("${}");
        let of_ini = || p.tools.iter().any(|t| t.tool == "alembic") && !p.tools.iter().any(unread);
        let by_code = BY_CODE.contains(&tool) || tool == "alembic" && !of_ini();
        // Two of them have a file of their own that nobody has to name.
        let usual: &[&str] = match tool {
            "payload" => &["payload.config.ts", "src/payload.config.ts", "payload.config.js"],
            "mikro-orm" => &["src/mikro-orm.config.ts", "mikro-orm.config.ts", "mikro-orm.config.js"],
            _ => &[],
        };
        let files = file.map_or(usual.to_vec(), |f| vec![f]);
        let named = files.iter().filter(|_| by_code).find_map(|f| p.code_file(&a.dir.join(f)));
        // Those that the tools ask for by themselves.
        let own_names = |n: &str| match tool {
            "typeorm" => n.starts_with("TYPEORM_"),
            "mikro-orm" => n.starts_with("MIKRO_ORM_"),
            "flyway" => n.starts_with("FLYWAY_"),
            "liquibase" => n.starts_with("LIQUIBASE_"),
            _ => false,
        };
        // If the command names the file and that asks for a place, no other file can vouch for a variable.
        let alone = named.as_ref().filter(|x| !x.finds.is_empty() || x.asked.iter().any(|n| PLACE.iter().any(|w| n.contains(w))));
        let asks_for = |n: &str| own_names(n) || alone.map_or(&p.asked, |x| &x.asked).contains(n);
        // Whether the command, the shell or a file that the command names has said the place, in a variable that the tool really asks.
        let (said, said_to_code) = (Cell::new(false), Cell::new(false));
        let place = |n: &str| about(n) && ["URL", "URI", "HOST", "DSN"].iter().any(|w| n.contains(w));
        // Those of the tool itself, and the one of FastAPI's template
        let place_of_tool = |n: &str| (own_names(n) || about(n)) && PLACE.iter().any(|w| n.contains(w));
        let says = |n: &str, v: Option<String>| {
            let v = v.filter(|v| !v.is_empty());
            said.set(said.get() || v.is_some() && place(n));
            said_to_code.set(said_to_code.get() || v.is_some() && place_of_tool(n) && asks_for(n));
            v
        };
        let from_files = |n: &str| says(n, loaded.iter().find_map(|v| v.get(n)).cloned());
        let lost = texts.iter().any(|t| t.as_ref().is_none_or(|t| t.contains(UNSEEN)));
        if lost && loaded.iter().all(|l| l.is_empty()) {
            return vec![Landing::Hidden("The file with its settings can't be read.".into())];
        }
        // One that `unset` has emptied is as good as none. A container knows what it is given, and what its compose file says.
        let service = a.service.as_ref().and_then(|s| p.given.get(s));
        let given = |n: &str| match &a.container {
            Some(_) => {
                let own = a.given.get(n).cloned().or_else(|| self.value_in(&a.handed, n));
                says(n, own).or_else(|| service.and_then(|s| s.get(n)).filter(|v| !v.is_empty()).cloned())
            }
            None => says(n, a.set.get(n).cloned()),
        };
        let shell = |n: &str| says(n, p.outside.get(n).filter(|_| a.container.is_none()).cloned());
        // Helpers disagree about what counts more, the shell or the file they load. So both ways are looked at.
        let ways: [Box<Lookup>; 2] = [
            Box::new(|d, n, s| given(n).or_else(|| from_files(n)).or_else(|| shell(n)).or_else(|| p.in_files(d, n, s))),
            Box::new(|d, n, s| given(n).or_else(|| shell(n)).or_else(|| from_files(n)).or_else(|| p.in_files(d, n, s))),
        ];
        // `manage.py` names the settings that count if nobody names others, and they can take the databases from further ones.
        let modules = if tool == "django" { modules(p, stage, &dir) } else { vec![] };
        let far = stage.and_then(stage_of).filter(|s| ["production", "staging"].contains(s));
        let mut found: Vec<Address> = vec![];
        let mut open: Vec<String> = vec![];
        for known in &ways {
            let at = |t: &Tool| t.file.rsplit_once('/').map_or("", |(d, _)| d).to_string();
            let within = |a: &str, b: &str| b.is_empty() || a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'));
            // In a project with several parts, the one that the command runs in counts, and then its neighbours.
            let near = |t: &&&Tool| within(&at(t), &dir) || within(&dir, &at(t)) && !at(t).is_empty();
            let beside = |t: &&&Tool| at(t).split('/').next() == dir.split('/').next();
            let fits = |t: &&Tool| {
                t.tool == tool
                    && file.is_none_or(|f| t.file.ends_with(f.trim_start_matches("./")) || f.ends_with(&t.file))
                    && match (tool, stage, &t.stage) {
                        // In development, Rails drops the test database as well.
                        ("rails", Some("development"), Some(s)) => s == "development" || s == "test",
                        ("django", _, _) => modules.is_empty() || modules.contains(&t.file),
                        // Its settings can say one thing for production and another for the rest.
                        ("drizzle", _, Some(s)) => (s == "production") == asks.is_some(),
                        (_, Some(want), Some(s)) => s == want,
                        _ => true,
                    }
            };
            let all: Vec<&Tool> = p.tools.iter().filter(fits).collect();
            let some = |by: &dyn Fn(&&&Tool) -> bool| all.iter().filter(|t| by(t)).copied().collect::<Vec<_>>();
            let tools = [some(&near), some(&beside), all.clone()].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
            // A file that the command names, and that Rowcomb doesn't know.
            if let Some(f) = file.filter(|_| tools.is_empty()) {
                let text = a.text_of(&a.dir.join(f)).unwrap_or_default();
                let own = |w: &str| w.find("://").and_then(|_| Address::read(w.rsplit_once(['=', ' ']).map_or(w, |x| x.1)));
                let named: Vec<Address> = text.split(|c: char| c.is_whitespace() || "\"'`".contains(c)).filter_map(own).collect();
                if named.is_empty() && matches!(stage_of(f), Some("production" | "staging")) {
                    return vec![Landing::Hidden(format!("{f} decides it, and Rowcomb can't read an address there."))];
                }
                found.extend(named);
            }
            for t in &tools {
                let at = t.file.rsplit_once('/').map_or("", |(d, _)| d);
                let own = t.env_file.as_ref().and_then(|f| {
                    // Several folders can have one of that name. If one of them leads away, that one counts.
                    let away = |vars: &Vars| databases_in(vars).iter().any(|(_, a)| a.servers().iter().any(|(h, _)| !is_this_computer(h)));
                    let named = || p.env_files.iter().filter(|(path, _)| path.ends_with(f)).map(|f| f.1);
                    let known = named().find(|v| away(v)).or(named().next()).cloned();
                    // It can lie in a folder that Rowcomb doesn't look into.
                    let text = || [p.top.join(at).join(f), p.top.join(f)].iter().find_map(|f| a.text_of(f));
                    known.or_else(|| Some(settings(&text()?)))
                });
                // `php artisan … --env=production` takes `.env.production`.
                let part = t.stage.as_deref().or(stage.filter(|_| tool == "laravel"));
                let value = |n: &str| {
                    given(n)
                        .or_else(|| own.as_ref().and_then(|v| v.get(n)).cloned())
                        .or_else(|| known(at, n, part))
                        .or_else(|| known(&dir, n, part))
                };
                // Settings of the project's own, as FastAPI's have them, mostly take the usual variables.
                let by_code = tool == "alembic" && t.url.as_deref() == Some("${}");
                let usual = if by_code { self.usual(tool, stage, &dir, reach, known.as_ref()) } else { vec![] };
                if !usual.is_empty() {
                    found.extend(usual);
                } else if let Some(mut address) = t.address(&value) {
                    if let At::File(path) = &address.at {
                        address.at = At::File(p.settle(&t.file, path));
                    }
                    found.push(address);
                } else if let Some(name) = t.unset(&value) {
                    open.push(name);
                }
                // Laravel's usual variables count as well, whatever its settings ask for beside them.
                if tool == "laravel" {
                    found.extend(self.usual(tool, stage, &dir, reach, known.as_ref()));
                }
                // Rails puts `DATABASE_URL` over what its settings say. Phoenix may do so, if somebody has set it on purpose.
                if (tool == "rails" || tool == "ecto" && given("DATABASE_URL").is_some())
                    && let Some(address) = value("DATABASE_URL").as_deref().and_then(Address::read)
                {
                    found.push(address);
                }
            }
            // Tools without settings of their own, or whose settings Rowcomb doesn't read, mostly take the usual variables.
            if tools.is_empty() || found.is_empty() {
                found.extend(self.usual(tool, stage, &dir, reach, known.as_ref()));
            }
        }
        let mut seen: Vec<String> = vec![];
        let mut lands: Vec<Landing> = vec![];
        // If the code names a place elsewhere, or one that can't be read, an `.env` proves nothing.
        // Only what the lookups above have really asked for. The questions below don't count.
        let (said, said_to_code) = (said.get(), said_to_code.get());
        if by_code || HOMES.iter().any(|h| h.0 == tool) {
            // What only the wider list knows never answers for tools that read their place in code.
            let answered = said_to_code && (said || !BY_CODE.contains(&tool));
            // A usual variable that the code asks for, and that is set here.
            let proves = |n: &&&str| asks_for(n) && ways[0](&dir, n, stage).is_some_and(|v| !v.is_empty());
            // .NET asks for none of them.
            let proven = tool != "dotnet" && PLACES.iter().any(|n| proves(&n));
            // Alembic's own code is `env.py`, and what stands elsewhere is only a hint.
            let hints = tool == "alembic" && proven;
            let own = |x: &Find| {
                let name = x.file.rsplit('/').next().unwrap_or(&x.file);
                let now = x.stage.as_deref().is_none_or(|s| s == "development" || stage.and_then(stage_of) == Some(s));
                // `ormconfig.json` is as good as code here.
                let settings = by_code && now && (name.ends_with(".json") || name.starts_with("ormconfig."));
                let home = HOMES.iter().any(|h| h.0 == tool && h.1.contains(&name));
                let asked = || now && !proven && p.env_files.contains_key(&x.file) && asks_for(&x.name);
                home || settings || !hints && (by_code && x.code || asked())
            };
            let leads_away = |d: &Database| {
                let kind = !matches!(d.address.kind, Kind::Redis) && !d.address.kind.is_file();
                let servers = d.address.servers();
                let tunnel = || servers.iter().any(|s| matches!(here.who(s.1), Listener::Tunnel(_)));
                let near = matches!(d.address.at, At::Socket(_)) || !servers.is_empty() && servers.iter().all(|(h, _)| is_this_computer(h));
                kind && (!near || tunnel()) && !matches!(d.label, Some(Label::Local | Label::Development))
            };
            let is_own = |d: &&Database| d.found.iter().any(|f| p.finds.iter().any(|x| own(x) && x.file == f.0 && x.name == f.1));
            let listed = || reach.databases.iter().filter(is_own).find(|d| leads_away(d)).cloned();
            let in_file = || alone?.finds.iter().map(|f| reach.of(&f.address, here, false)).find(|d| leads_away(d));
            // What the command itself says leaves no doubt, unless `env.py` chooses between several places.
            let doubt = || match tool {
                "alembic" => p.doubts.iter().find(|d| d.contains("env.py says")),
                _ if !by_code || said => None,
                _ => p.doubts.first().or_else(|| named.as_ref()?.doubts.first()),
            };
            // Nobody has read that the code asks for what the `.env` says.
            let open = || by_code && !said && !found.is_empty() && !p.tools.iter().any(|t| t.tool == tool && !unread(t));
            let away = if answered { None } else { listed().or_else(in_file) };
            if let Some(d) = away {
                lands.push(match &d.address.at {
                    At::Unclear(why) => Landing::Hidden(format!("{why}.")),
                    _ => Landing::On(Box::new(d)),
                });
            } else if let Some(why) = doubt() {
                lands.push(Landing::Hidden(format!("{why}.")));
            } else if open() && !proven {
                lands.push(Landing::Unknown("Its own code says where that is, and doesn't name the variables that are set here.".into()));
            }
        }
        // `MIKRO_ORM_HOST=… npx mikro-orm`, `ConnectionStrings__Default=… dotnet ef`: these tools take them as they are.
        for (n, v) in a.set.iter().filter(|(n, _)| by_code && own_names(n) || tool == "dotnet" && n.starts_with("ConnectionStrings__")) {
            let place = || n.ends_with("HOST").then(|| Address::from_parts(Kind::Unknown, v, None, "", None, None));
            if let Some(address) = address_of(v).or_else(place) {
                let d = reach.of(&address, here, false);
                // One that is here says nothing about the others.
                if !matches!(d.label, Some(Label::Local | Label::Development)) {
                    lands.push(Landing::On(Box::new(d)));
                }
            }
        }
        if let Some(name) = open.first() {
            lands.push(Landing::Hidden(format!("The variable {name} says where it is, and it isn't set here.")));
        }
        for address in found {
            let d = reach.of(&address, here, a.container.is_some());
            if !seen.contains(&d.identity) {
                seen.push(d.identity.clone());
                lands.push(match &d.address.at {
                    At::Unclear(why) => Landing::Hidden(format!("{why}.")),
                    _ => Landing::On(Box::new(d)),
                });
            }
        }
        if lands.is_empty() {
            // Code that connects to a server which nobody can place could be what this command is about.
            lands.push(match &p.unplaced {
                Some(file) => Landing::Hidden(format!("Its settings don't say it, and {file} connects to a server that can't be told.")),
                None => Landing::Unknown("Its settings don't say it.".into()),
            });
        }
        // Somebody asks for production or staging, and all that can be read leads to this computer. Then something decides that can't be read.
        // Unless the settings for it say themselves that it is here, or the command does, or the shell.
        let word = asks.map(|a| a.word.as_str()).or(far);
        if let Some(word) = word.filter(|_| !said) {
            let local = |l: &Landing| matches!(l, Landing::On(d) if matches!(d.label, Some(Label::Local | Label::Development)));
            let own = |l: &Landing| matches!(l, Landing::On(d) if matches!(d.hint.as_deref(), Some("production" | "staging")));
            let unknown = |l: &Landing| matches!(l, Landing::Unknown(_));
            // Tools without parts of their own go where they always go, whatever `NODE_ENV` says.
            let cares = far.is_some() || asks.is_some_and(|a| !a.only_around);
            if lands.iter().all(|l| unknown(l) || cares && local(l) && !own(l)) {
                lands.push(Landing::Hidden(format!("It asks for {word}, and nothing that can be read here says where that is.")));
            } else if lands.iter().all(local) && cares {
                lands.push(Landing::Unknown(format!("It asks for {word}, and other settings could say where that is.")));
            }
        }
        lands
    }

    /// `DATABASE_URL`, `DB_HOST` and their like, as they would be when the command runs.
    fn usual(&self, tool: &str, stage: Option<&str>, dir: &str, reach: &Reach, known: &Lookup) -> Vec<Address> {
        let p = &reach.project;
        let mut names: Vec<String> = ["DATABASE_URL", "DB_URL", "DIRECT_URL", "POSTGRES_URL", "GOOSE_DBSTRING", "MYSQL_URL", "FLYWAY_URL"]
            .map(String::from)
            .to_vec();
        for front in ["DB_", "DATABASE_", "POSTGRES_", "MYSQL_"] {
            names.extend(["HOST", "PORT", "DATABASE", "NAME", "CONNECTION", "DB"].map(|e| format!("{front}{e}")));
        }
        let vars: Vars = names.iter().filter_map(|n| Some((n.clone(), known(dir, n, stage)?))).collect();
        let mut found: Vec<Address> = databases_in(&vars).into_iter().map(|f| f.1).filter(|a| a.kind != Kind::Redis).collect();
        if tool == "laravel" && vars.get("DB_CONNECTION").is_some_and(|c| c == "sqlite") {
            let path = vars.get("DB_DATABASE").cloned().unwrap_or("database/database.sqlite".into());
            found = vec![Address::file(&p.settle(".env", &path))];
        }
        for a in &mut found {
            // `DB_HOST` alone doesn't say which kind it is.
            if a.kind == Kind::Unknown
                && let Some(d) = reach.databases.iter().find(|d| d.address.at == a.at && d.address.kind != Kind::Unknown)
            {
                a.kind = d.address.kind;
            }
        }
        found
    }
}

/// The files with settings of Django that count: those that the command or `manage.py` names, or else those that they take everything from.
fn modules(p: &Project, named: Option<&str>, dir: &str) -> Vec<String> {
    let Some(module) = named.or_else(|| p.modules.get(dir).or(p.modules.values().next()).map(String::as_str)) else { return vec![] };
    let files = |path: &str| {
        let ends = [format!("{path}.py"), format!("{path}/__init__.py")];
        let is_it = |f: &str| ends.iter().any(|e| f == e || f.ends_with(&format!("/{e}")));
        let known = p.tools.iter().map(|t| &t.file).chain(p.takes.keys()).filter(|f| is_it(f));
        known.cloned().collect::<BTreeSet<_>>()
    };
    let mut now = files(&module.trim_end_matches(".py").replace('.', "/"));
    for _ in 0..5 {
        if p.tools.iter().any(|t| t.tool == "django" && now.contains(&t.file)) {
            break;
        }
        now = now.iter().filter_map(|f| p.takes.get(f)).flatten().flat_map(|path| files(path)).collect();
    }
    now.into_iter().collect()
}
