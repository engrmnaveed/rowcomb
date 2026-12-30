//! Databases that a program's own code names: whole addresses, and groups of host, port and name.
//!
//! Two rules hold for all of it. What only code says never proves that a database is on this computer, because code can change it while it runs:
//! `Find::code` says so, and the label is decided with that in mind. And a server elsewhere that stands there plainly is always shown, whatever
//! stands around it, because the worst fault would be to overlook it.
use crate::{
    address::{Address, At, Kind, is_this_computer},
    code::{Code, Entry, REST, SOMETIMES, UNREAD, read},
    project::{Find, Project, Tool, databases_in, stage_of, words as semicolons},
    settings::{ABOUT, HOSTS, SAY_KIND, SCHEMES, is_for_people, plain, upper, without_scheme},
    text::{ASKS, Vars, code_value, fill, without_texts},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
};

/// Settings whose text is there to be read.
const FOR_PEOPLE: [&str; 6] = ["example", "placeholder", "description", "help", "hint", "label"];
/// Settings that name the place as a whole, so that a host beside them says nothing.
const WHOLE: [&str; 7] = ["url", "uri", "connectionstring", "dsn", "socketpath", "unixsocket", "servers"];
const NAMES: [&str; 3] = ["database", "dbname", "databasename"];

/// Settings that stand in the same bracket and have the same path.
struct Group<'a> {
    block: usize,
    path: Vec<&'a str>,
    own: BTreeMap<String, Vec<&'a Entry>>,
}
impl Group<'_> {
    /// The first value among these names that can be read.
    fn of(&self, names: &[&str]) -> Option<String> {
        let all = names.iter().filter_map(|n| self.own.get(*n)).flatten().map(|e| &e.value);
        all.into_iter().find(|v| !v.is_empty() && *v != UNREAD && *v != "null").cloned()
    }
    fn has(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.own.contains_key(*n))
    }
    fn is_unread(&self, names: &[&str]) -> bool {
        names.iter().filter_map(|n| self.own.get(*n)).flatten().any(|e| e.value == UNREAD)
    }
    /// The kind of database that its own settings say: `type: "postgres"`, `driver: PostgreSqlDriver`.
    fn says(&self) -> Option<Kind> {
        let word = |e: &&Entry| Kind::from_word(if e.value == UNREAD && !e.raw.contains(['(', '[']) { &e.raw } else { &e.value });
        SAY_KIND.iter().filter_map(|n| self.own.get(*n)).flatten().find_map(word)
    }
    fn name(&self) -> String {
        self.path.join(".")
    }
}

/// All groups of a file, and how they lie inside of each other.
struct Groups<'a> {
    all: Vec<Group<'a>>,
    at: HashMap<(usize, Vec<&'a str>), usize>,
    by_path: HashMap<Vec<&'a str>, usize>,
    above: &'a [usize],
    roots: RefCell<HashMap<String, Option<Kind>>>,
}
impl<'a> Groups<'a> {
    fn new(code: &'a Code) -> Groups<'a> {
        let mut groups = Groups { all: vec![], at: HashMap::new(), by_path: HashMap::new(), above: &code.above, roots: RefCell::default() };
        // Settings of one bracket come one after the other, and share their path.
        let mut last: Option<(&'a Entry, usize)> = None;
        for e in &code.entries {
            if let Some((before, i)) = last.filter(|(b, _)| b.block == e.block && std::rc::Rc::ptr_eq(&b.path, &e.path))
                && !(e.name.bytes().all(|b| b.is_ascii_digit()) || before.name.bytes().all(|b| b.is_ascii_digit()))
            {
                groups.all[i].own.entry(plain(&e.name)).or_default().push(e);
                continue;
            }
            let path: Vec<&str> = e.path.iter().map(String::as_str).filter(|p| *p != SOMETIMES).collect();
            // `'host' => ['db.orchard.example']`: a list of hosts belongs to what it stands in.
            let is_place = !e.name.is_empty() && e.name.bytes().all(|b| b.is_ascii_digit());
            let list = path.last().map(|p| plain(p)).filter(|p| is_place && (HOSTS.contains(&p.as_str()) || p == "hosts"));
            let (block, path) = match &list {
                Some(_) => (code.above[e.block], path[..path.len() - 1].to_vec()),
                None => (e.block, path),
            };
            let i = *groups.at.entry((block, path.clone())).or_insert(groups.all.len());
            if i == groups.all.len() {
                groups.by_path.entry(path.clone()).or_insert(i);
                groups.all.push(Group { block, path, own: BTreeMap::new() });
            }
            groups.all[i].own.entry(list.map_or(plain(&e.name), |_| "host".into())).or_default().push(e);
            last = Some((e, i));
        }
        groups
    }
    /// The kind that anything with the same first name says: `cfg := mysql.Config{…}` for a later `cfg.Addr = …`.
    fn of_root(&self, root: &str) -> Option<Kind> {
        let known = self.roots.borrow().get(root).copied();
        known.unwrap_or_else(|| {
            let same = self.all.iter().filter(|g| root != "default" && g.path.first() == Some(&root));
            let kind = same.into_iter().find_map(|g| g.says().or_else(|| g.path.iter().find_map(|p| Kind::from_word(p))));
            self.roots.borrow_mut().insert(root.to_string(), kind);
            kind
        })
    }
    /// The groups that this one lies in, the nearest first.
    fn around(&self, i: usize) -> Vec<usize> {
        let g = &self.all[i];
        let (mut found, mut block) = (vec![], g.block);
        for up in 0..4 {
            let most = if up == 0 { g.path.len().saturating_sub(1) } else { g.path.len() };
            // The names at the top of a file belong to nothing.
            found.extend((1..=most).rev().filter_map(|n| self.at.get(&(block, g.path[..n].to_vec()))).copied().filter(|a| *a != i));
            if block == 0 {
                break;
            }
            block = self.above[block];
        }
        found
    }
}

/// Whether this is the name of a server that isn't this computer, and not only of a service that a compose file could have.
fn is_elsewhere(host: &str) -> bool {
    let name = crate::address::bare(host);
    let is_name = name.contains('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    is_name && !is_this_computer(name) && !["0.0.0.0", "example.com"].contains(&name) && !name.starts_with('.') && !name.ends_with('.')
}
/// The same for a whole address.
fn leads_elsewhere(url: &str) -> bool {
    Address::read(url).is_some_and(|a| a.servers().iter().any(|(h, _)| is_elsewhere(h)))
}

impl Project {
    pub(crate) fn own_code(&mut self, file: &str, text: &str) {
        let marks = if [".py", ".rb", ".hjson", ".ex", ".hcl"].iter().any(|e| file.ends_with(e)) { "#" } else { "//" };
        let new = |p: &Self, text: &str| variables(text).filter(|v| !p.asked.contains(*v)).map(String::from).collect::<Vec<_>>();
        let asks = !new(self, text).is_empty();
        // Most code isn't about databases, and then nothing in it has to be taken apart.
        let speaks = speaks_of_databases(text);
        if !asks && !speaks {
            return;
        }
        let text = without_texts(text, marks);
        if asks {
            let found = new(self, &text);
            self.asked.extend(found);
        }
        if !speaks {
            // `src/env.ts` often does nothing but load an `.env` file, for everybody who takes it in.
            if ["dotenv", "loadEnvFile("].iter().any(|w| text.contains(w))
                && self.env_file_of(&text, file).and_then(|f| stage_of(&f)).is_some_and(|s| ["production", "staging"].contains(&s))
            {
                self.doubt(file);
            }
            return;
        }
        let text = if file.ends_with(".rs") { without_tests(&text) } else { text };
        let (from, code) = (self.finds.len(), read(&text));
        if code.cut {
            self.doubt(file);
        }
        self.addresses_in_code(file, &text, &code);
        self.groups_in_code(file, &text, &code);
        self.chosen(from, file, &code.entries);
        // Looser kinds of JSON hold settings and do nothing.
        let program = ![".hjson", ".json5", ".jsonc"].iter().any(|e| file.ends_with(e));
        self.finds[from..].iter_mut().for_each(|f| f.code = program);
    }

    /// Addresses of servers elsewhere in the settings of a tool, whatever stands around them, if its own reader hasn't seen them.
    pub(crate) fn far_addresses(&mut self, file: &str, text: &str) {
        let (from, doubts) = (self.finds.len(), self.doubts.clone());
        let text = without_texts(text, "//");
        self.addresses_in_code(file, &text, &read(&text));
        let known: Vec<Address> = self.finds[..from].iter().map(|f| f.address.clone()).collect();
        let is_new = |a: &Address| {
            a.servers().iter().any(|(h, _)| is_elsewhere(h)) && !known.iter().any(|k| k.at == a.at && k.database == a.database)
        };
        let mut i = 0;
        self.finds.retain(|f| {
            i += 1;
            i <= from || is_new(&f.address)
        });
        // The tool's own reader has judged the rest.
        self.doubts = doubts;
    }

    /// Addresses in code that sets up a database. A variable that the code asks for first counts more than the address behind it.
    pub(crate) fn addresses_in_code(&mut self, file: &str, text: &str, code: &Code) {
        let first = self.finds.len();
        let tool = Tool { tool: "settings", file: file.into(), ..Tool::default() };
        // Those that only stand in for a variable, however the code asks for it.
        let behind: HashMap<&str, &str> =
            code.entries.iter().filter_map(|e| Some((e.value.strip_suffix('}')?.split_once(":-")?.1, e.value.as_str()))).collect();
        let unread: BTreeSet<&str> = code.entries.iter().filter(|e| e.value == UNREAD).map(|e| e.name.as_str()).collect();
        // The same address under the same name says nothing new.
        let mut seen: BTreeSet<(&str, String)> = BTreeSet::new();
        let mut starts: Vec<usize> = SCHEMES.iter().flat_map(|s| text.match_indices(s).map(|(i, _)| i)).collect();
        starts.sort();
        starts.dedup();
        for i in starts {
            let Some(quote) = text[..i].chars().next_back().filter(|c| ['"', '\'', '`'].contains(c)) else { continue };
            let Some(literal) = text[i..].split(quote).next().filter(|l| !is_for_people(l)) else { continue };
            // An address that a program puts together, in Python or in Go.
            if quote != '`' && literal.contains(['{', '%']) && !literal.contains("%2") && !literal.contains("%4") {
                continue;
            }
            // Without the closing quote, if the file ends before it.
            let end = (i + literal.len() + 1).min(text.len());
            // `"jdbc:mysql://localhost:" + port`
            let next = text[end..].trim_start_matches([' ', '\n', '\t']);
            let joined = next.starts_with(['+', '%', '~']) || next.starts_with("<>") || next.starts_with(". ") || next.starts_with(".$");
            // If the host stands there as a whole, it is known, whatever comes behind the name.
            let whole = literal.split_once("://").is_some_and(|(_, r)| r.contains('/')) && leads_elsewhere(literal);
            if joined && !whole {
                // `"postgres://ann@db.orchard.example" + domain`
                if leads_elsewhere(literal) {
                    self.unplaced.get_or_insert(file.to_string());
                }
                self.doubt(file);
                continue;
            }
            let mut from = i.saturating_sub(160);
            while !text.is_char_boundary(from) {
                from += 1;
            }
            let before = text[from..i].rsplit([';', '}']).next().unwrap_or("");
            let asks = ASKS.iter().filter_map(|a| before.rfind(a)).max().filter(|_| before.matches('\n').count() < 4);
            let line = before.rsplit('\n').next().unwrap_or("").trim_end_matches(quote).trim_end().trim_end_matches(['=', ':', '(']);
            let own = line.trim_end().trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_').split([':', '=']).next().unwrap_or("");
            let own =
                own.trim().trim_matches(['"', '\'', ']', ')']).rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
            // What stands there for people to read.
            if FOR_PEOPLE.contains(&own.to_lowercase().as_str()) {
                continue;
            }
            // `let url = "…"; if (isProd) url = urlOf(region)`
            if !own.is_empty() && unread.contains(own) {
                self.doubt(file);
            }
            let asked = asks.and_then(|at| {
                // The question can go over several lines.
                let asked = text[i - before.len() + at..end].split_whitespace().collect::<Vec<_>>().join(" ");
                code_value(&asked.replace("( ", "(")).filter(|v| v.contains(literal))
            });
            let url = match asked.or_else(|| behind.get(literal).map(|w| w.to_string())) {
                Some(asked) => asked,
                // Templates bring their own variables.
                None if quote == '`' && literal.contains("${") => code_value(&text[i - 1..end]).unwrap_or_default(),
                // `database_url: str = "…"` takes the variable of that name, if there is one.
                None if own.len() > 3 => {
                    // A constant can have the name of a variable without having anything to do with it.
                    if leads_elsewhere(literal) {
                        self.clear(Tool { url: Some(literal.to_string()), ..tool.clone() }, "address");
                    }
                    format!("${{{}:-{literal}}}", upper(own))
                }
                None => literal.to_string(),
            };
            if !seen.insert((literal, url.clone())) {
                continue;
            }
            // What only the running program knows, such as `${host}`.
            if url.contains("://") && !url.split("${").skip(1).any(|v| v.starts_with(|c: char| !c.is_ascii_uppercase())) {
                self.clear(Tool { url: Some(url), ..tool.clone() }, "address");
            }
        }
        for quoted in text.split(['"', '`', '\'']).skip(1).step_by(2) {
            let is_one = quoted.contains("dbname=")
                || quoted.contains("@tcp(")
                || ["Server=", "Host="].iter().any(|h| quoted.contains(h)) && quoted.contains("Database=");
            if is_one
                && !quoted.contains(['%', '$', '{'])
                && let Some(a) = without_scheme(quoted).or_else(|| semicolons(quoted, None))
            {
                self.add(a, file.into(), "address", None);
            }
        }
        self.finds[first..].iter_mut().for_each(|f| f.code = true);
    }

    /// Whether the code connects to a database whose place it says in a way that can't be read, beside one that can or without any.
    fn has_doubts(&self, file: &str, text: &str, groups: &Groups) -> bool {
        let dir = file.rsplit_once('/').map_or("", |f| f.0);
        let is_open = |e: &&Entry| fill(&e.value, &|n| self.variable(dir, n, None)).contains('$');
        let is_server = |g: &Group| g.says().is_some_and(|k| !k.is_file() && k != Kind::Redis);
        // Everything that is about a server for a database: `db`, and later `db.host = …`.
        let about: BTreeSet<&[&str]> = groups.all.iter().filter(|g| g.has(&NAMES) || is_server(g)).map(|g| &g.path[..]).collect();
        let roots: BTreeSet<&str> = about.iter().filter_map(|p| p.first().copied()).filter(|r| *r != "default").collect();
        let place = |g: &Group| {
            let own = |names: &[&str]| names.iter().filter_map(|n| g.own.get(*n)).flatten().any(is_open);
            let ports = || g.own.get("port").is_some_and(|p| p.iter().any(|e| e.value != p[0].value || e.value == UNREAD));
            let rest = || g.has(&[""]) && (is_server(g) || g.has(&NAMES) && g.has(&HOSTS));
            // `db.port = 6543`, later than the rest.
            let changed = || !g.has(&NAMES) && !is_server(g) && g.has(&["port"]) && about.contains(&g.path[..]);
            own(&HOSTS) || own(&WHOLE) || ports() || rest() || changed()
        };
        // What takes an object and changes it, or decides a value only when somebody asks for it.
        let changes = ["Object.assign(", ".setOptions(", "get host(", "get port("].iter().any(|w| text.contains(w));
        let same_root = |g: &Group| g.path.len() == 1 && roots.contains(g.path[0]) && g.has(&HOSTS);
        // `config({ path: ".env.live" })`
        let other_file = self.env_file_of(text, file).is_some_and(|f| ![".env", "./.env", ".env.local"].contains(&f.as_str()));
        let later = |g: &&Group| same_root(g) || about.contains(&g.path[..]) && !g.path.is_empty() && g.path != ["default"] || is_server(g);
        groups.all.iter().filter(later).any(place) || (changes || other_file) && !about.is_empty()
    }

    fn groups_in_code(&mut self, file: &str, text: &str, code: &Code) {
        let groups = Groups::new(code);
        if self.has_doubts(file, text, &groups) {
            self.doubt(file);
        }
        let by_file = taken_in(text).or(file.ends_with(".php").then_some(Kind::MySql));
        // What lies inside of a group: `{ client: "mssql", connection: { host: …, options: { database: … } } }`
        let mut below: HashMap<usize, String> = HashMap::new();
        let mut hosts_below: BTreeSet<usize> = BTreeSet::new();
        for (i, g) in groups.all.iter().enumerate() {
            let (name, has_host) = (g.of(&NAMES), g.has(&HOSTS));
            if name.is_some() || has_host {
                for a in groups.around(i) {
                    if let Some(n) = &name {
                        below.entry(a).or_insert(n.clone());
                    }
                    if has_host {
                        hosts_below.insert(a);
                    }
                }
            }
        }
        for i in 0..groups.all.len() {
            self.group(file, &groups, i, by_file, &below, hosts_below.contains(&i));
        }
        self.names_in_code(file, &groups);
        self.laravel(file, &groups);
    }

    /// One group of settings: `{ type: "postgres", host: "localhost", database: "orchard" }`, `mysqli_connect("localhost", "ann", "", "orchard")`.
    fn group(&mut self, file: &str, groups: &Groups, i: usize, by_file: Option<Kind>, below: &HashMap<usize, String>, hosts_below: bool) {
        let g = &groups.all[i];
        // Of the code's many settings, few are about databases.
        let has_host = g.has(&HOSTS);
        let call = g.path.last().map(|c| c.to_lowercase()).unwrap_or_default();
        let opens = ["mysqli", "connect", "sequelize", "database", "databasesync"].iter().any(|w| call.ends_with(w));
        let says_file = || SAY_KIND.iter().any(|n| g.own.contains_key(*n)) && g.says().is_some_and(Kind::is_file);
        if !has_host && !g.has(&NAMES) && !(opens && g.own.contains_key("0")) && !says_file() {
            return;
        }
        let (path, stem) = (g.name(), file.rsplit('/').next().unwrap_or(file));
        let stage = stem.split('.').rev().skip(1).chain([stem]).find_map(stage_of).or_else(|| stage_of(&path)).map(String::from);
        let tool = Tool { tool: "settings", file: file.into(), stage, ..Tool::default() };
        if let Some(first) = g.own.get("0").and_then(|e| e.first()) {
            let at = |n: &str| g.own.get(n).and_then(|e| e.first()).map(|e| e.value.clone());
            if ["mysqli_connect", "mysqli", "real_connect"].contains(&call.as_str()) {
                let (host, port) = (Some(first.value.clone()), at("4"));
                let tool = Tool { kind: Some(Kind::MySql), host, port, database: at("3"), user: at("1"), password: at("2"), ..tool };
                return self.clear(tool, "address");
            }
            let opens = ["sqlitedatabase", "database", "databasesync"].contains(&call.as_str()) || path.ends_with("sqlite3.connect");
            if opens && [".db", ".sqlite", ".sqlite3", ".db3"].iter().any(|x| first.value.ends_with(x)) {
                return self.clear(Tool { kind: Some(Kind::Sqlite), database: Some(first.value.clone()), ..tool }, "address");
            }
        }
        // `new Pool("…", { … })`: the object, and what stands beside it in the same call.
        let outer = groups.at.get(&(groups.above[g.block], g.path.clone())).map(|a| &groups.all[*a]).filter(|o| o.block != g.block);
        let words: Vec<String> = path.to_lowercase().split(['.', '_', '-']).map(String::from).collect();
        // A call says it by its own name: `mysql.createPool`, `PostgresqlDatabase`.
        let called = g.path.iter().rev().take(3).find_map(|p| Kind::from_word(p));
        let named = called.is_some() || words.iter().any(|w| ABOUT.contains(&w.as_str()));
        let around = || groups.around(i).into_iter().find_map(|a| groups.all[a].says());
        let connects =
            ["pool", "client", "connect", "connection", "database", "createconnection", "createpool"].iter().any(|w| call.ends_with(w));
        let kind = g.says().or(called);
        let kind = kind.or_else(|| words.iter().rev().filter(|w| ABOUT.contains(&w.as_str())).find_map(|w| Kind::from_word(w)));
        let near = kind.or_else(|| if named || connects { around().or(by_file) } else { None });

        if near.is_some_and(Kind::is_file) {
            let at =
                g.of(&["path", "file", "filename", "storage", "dbpath", "database", "dbname", "name"]).filter(|f| !f.contains(":memory:"));
            // A file that nobody has made yet is only known if the code that names it stands near the top.
            let is_near = |f: &String| file.matches('/').count() <= 2 || self.top.join(self.settle(file, f)).is_file();
            if let Some(database) = at.filter(|f| (named || path.is_empty() || path == "default") && is_near(f)) {
                self.clear(Tool { kind: near, database: Some(database), ..tool }, &path);
            }
            return;
        }
        let database = || {
            let all = g.of(&NAMES).or_else(|| if has_host { g.of(&["name", "db"]) } else { None });
            // `new Sequelize("orchard", …)`, `PostgresqlDatabase("orchard", …)`
            let first =
                || g.of(&["0"]).or_else(|| outer?.of(&["0"])).filter(|_| ["Sequelize", "Database"].iter().any(|w| path.ends_with(w)));
            all.or_else(first).or_else(|| below.get(&i).cloned())
        };
        let further = || groups.around(i).into_iter().find_map(|a| groups.all[a].of(&NAMES));
        let (user, password) =
            (g.of(&["user", "username", "dbuser"]), g.of(&["password", "passwd", "pass", "dbpassword"]).filter(|p| !p.contains("${")));
        let port = if g.is_unread(&["port", "dbport"]) { Some(UNREAD.to_string()) } else { g.of(&["port", "dbport"]) };
        // An address beside it counts more than the host, and nobody can read this one.
        let hidden = g.is_unread(&WHOLE);
        // `{ …, ...far }` takes what the object of that name holds.
        let filled =
            g.own.get("").into_iter().flatten().filter_map(|e| groups.by_path.get(&vec![e.raw.trim_start_matches(['.', '*', '$'])]));
        let filled: Vec<&Entry> = filled.flat_map(|a| HOSTS.iter().filter_map(|h| groups.all[*a].own.get(*h))).flatten().copied().collect();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for e in HOSTS.iter().filter_map(|h| g.own.get(*h)).flatten().copied().chain(filled) {
            if e.value.is_empty() || e.value == "null" || !seen.insert(&e.value) {
                continue;
            }
            if seen.len() > 200 {
                self.doubt(file);
                break;
            }
            // `127.0.0.1:5432`
            let split =
                e.value.rsplit_once(':').filter(|(h, p)| !h.is_empty() && !h.contains([':', '$']) && p.bytes().all(|b| b.is_ascii_digit()));
            let (host, port) = split.map_or((e.value.clone(), port.clone()), |(h, p)| (h.into(), Some(p.into())));
            let far = is_elsewhere(&host);
            let kind = near.or_else(|| {
                // What is somewhere else is shown, as soon as anything around it says that it is a database.
                let about = || g.has(&NAMES) || user.is_some() || password.is_some() || g.path.iter().any(|p| groups_name(p));
                let root = || groups.of_root(g.path.first()?);
                if far {
                    around().or_else(root).or(by_file.filter(|_| about()))
                } else {
                    around().filter(|_| database().or_else(further).is_some())
                }
            });
            let database = database().or_else(further).filter(|_| kind.is_some() || named);
            let small = matches!(kind, Some(Kind::Redis | Kind::Mongo));
            let proven = kind.is_some() || named && database.is_some();
            // `host: "required"` is a rule for a form, and the database that every server has says nothing about one that can't be read.
            let same = ["required", "string", "nullable", "host", "hostname"].contains(&host.to_lowercase().as_str());
            let usual = host.contains('$') && database.as_deref().is_some_and(|d| ["postgres", "mysql", "master"].contains(&d));
            if !proven || database.is_none() && !small && !far || same || usual {
                if usual && kind.is_some_and(|k| k != Kind::Redis) {
                    self.unplaced.get_or_insert(file.to_string());
                    self.doubt(file);
                }
                continue;
            }
            // Many things have a `server`. One for a database has a name, a login or a port beside it, or says what it is.
            if far
                && database.is_none()
                && !(user.is_some() || password.is_some() || port.is_some() || g.says().is_some() || hosts_only(g) || !named)
            {
                self.doubt(file);
                continue;
            }
            let by_port =
                || [Kind::Postgres, Kind::MySql, Kind::SqlServer].into_iter().find(|k| port.as_deref() == Some(&k.port().to_string()));
            let kind = kind.or_else(by_port).unwrap_or(Kind::Unknown);
            // Neither the kind nor the place is known. That is a doubt, and nothing to show.
            if kind == Kind::Unknown && host.contains('$') {
                self.doubt(file);
                continue;
            }
            let host = Some(if hidden && !far { UNREAD.to_string() } else { host });
            let stage = tool.stage.clone().or(e.stage.map(String::from));
            let (user, password) = (user.clone(), password.clone());
            // A port that can't be read doesn't hide a server that is somewhere else.
            let port = port.filter(|p| !far || p != UNREAD);
            self.clear(Tool { kind: Some(kind), host, port, database, user, password, stage, ..tool.clone() }, &path);
        }
        if has_host || hosts_below || near.is_none() {
            return;
        }
        // Whoever connects, and names a database and no place at all, means this computer, or says the place where nobody can read it.
        let says_who = g.has(&["user", "username", "dbuser", "password", "port", "0"]);
        let plain_name = |d: &String| d.chars().all(|c| c.is_alphanumeric() || "_-.${}:".contains(c));
        let whole = WHOLE.iter().chain(&["replication", "hosts"]).any(|w| g.own.contains_key(*w));
        if let Some(database) = database().filter(|d| says_who && !whole && plain_name(d)) {
            let place = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            let unread = |g: &Group| g.of(&["0"]).is_none() && g.own.iter().any(|(n, e)| place(n) && e[0].value == UNREAD);
            let is_open = g.has(&[&plain(REST)]) || unread(g) || outer.is_some_and(unread);
            let host = Some(if is_open { UNREAD.to_string() } else { "localhost".into() });
            self.clear(Tool { kind: near, host, port, database: Some(database), user, password, ..tool }, &path);
        }
    }

    /// Names that say all of it, one beside the other: `DB_HOST = …`, `$db_name = …`, `define('DB_HOST', …)`.
    fn names_in_code(&mut self, file: &str, groups: &Groups) {
        let dir = file.rsplit_once('/').map_or("", |f| f.0);
        let stage = file.rsplit('/').next().and_then(stage_of);
        let mut sets: BTreeMap<(usize, String), Vec<(String, &str)>> = BTreeMap::new();
        for g in &groups.all {
            // Two calls of `define` belong together, because they stand in the same file.
            if g.path.last() == Some(&"define") {
                if let (Some(n), Some(v)) = (g.own.get("0"), g.own.get("1")) {
                    sets.entry((0, "define".into())).or_default().push((n[0].value.clone(), &v[0].value));
                }
                continue;
            }
            // Conditions have brackets of their own, and what they say is about the same names.
            let place = if g.path.is_empty() { 0 } else { g.block };
            let own = g.own.values().flatten().filter(|e| !e.name.bytes().all(|b| b.is_ascii_digit()));
            sets.entry((place, g.name())).or_default().extend(own.map(|e| (upper(&e.name), e.value.as_str())));
        }
        for own in sets.values().filter(|own| own.iter().any(|(n, v)| is_host(n) || v.contains(':'))) {
            let mut vars = Vars::new();
            let mut others: Vec<(String, String)> = vec![];
            for (name, value) in own {
                // `MONGO_SCHEME = "mongodb://"` is only the word for it.
                let is_word = value.ends_with("://");
                if is_word || FOR_PEOPLE.contains(&name.to_lowercase().as_str()) || value.starts_with("sqla+") || value.starts_with("db+") {
                    continue;
                }
                // A setting takes the variable of its own name, if there is one. But it can also have nothing to do with it.
                let set = self.variable(dir, name, stage);
                let said = fill(value, &|n| self.variable(dir, n, stage));
                for value in set.into_iter().chain([said]).filter(|v| !v.contains('$')) {
                    match vars.get(name) {
                        Some(before) if *before != value => {
                            if is_host(name) && is_elsewhere(&value) || leads_elsewhere(&value) {
                                others.push((name.clone(), value));
                            }
                        }
                        _ => drop(vars.insert(name.clone(), value)),
                    }
                }
            }
            let mut found = databases_in(&vars);
            for (name, value) in others.into_iter().take(20) {
                let other: Vars = vars.clone().into_iter().chain([(name.clone(), value)]).collect();
                found.extend(databases_in(&other).into_iter().filter(|f| f.0 == name));
            }
            // `host` alone was looked at above, together with its group.
            for (name, a) in found {
                if !["HOST", "HOSTNAME", "SERVER"].contains(&name.as_str()) && !matches!(a.at, At::Unclear(_)) {
                    self.add(a, file.into(), &name.to_lowercase(), stage);
                }
            }
        }
    }

    /// Laravel lists every kind that it could take, and its `.env` says which of them it does.
    fn laravel(&mut self, file: &str, groups: &Groups) {
        let Some(dir) = file.strip_suffix("config/database.php").map(|d| d.trim_end_matches('/')) else { return };
        if !self.top.join(dir).join("artisan").exists() {
            return;
        }
        let written = groups.all.iter().find_map(|g| g.own.get("default")?.first()).map(|e| e.value.clone());
        let written = written.map(|w| fill(&w, &|n| self.variable(dir, n, None))).filter(|w| !w.contains('$'));
        let connection = written.or_else(|| self.variable(dir, "DB_CONNECTION", None));
        let usual = ["sqlite", "mysql", "mariadb", "pgsql", "sqlsrv"];
        for g in &groups.all {
            let Some(at) = g.path.iter().position(|p| *p == "connections") else { continue };
            let Some(name) = g.path.get(at + 1).filter(|n| connection.as_ref().map_or(usual.contains(n), |c| c == *n)) else { continue };
            // Its place can be asked from other variables than the usual ones, or stand there as it is.
            let first = |n: &str| g.own.get(n).and_then(|e| e.first()).map(|e| e.value.clone()).filter(|v| !v.is_empty());
            // `env('DB_HOST_READ', env('DB_HOST', '127.0.0.1'))`: one stands in for the other.
            fn nested(raw: &str) -> Option<String> {
                let (asked, default) = raw.trim().strip_prefix("env(")?.strip_suffix(')')?.split_once(',')?;
                let name = asked.trim().trim_matches(['"', '\'']);
                let is_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                let default = default.trim();
                let plain = ["'", "\""]
                    .iter()
                    .find_map(|q| default.strip_prefix(q)?.strip_suffix(q).filter(|d| !d.contains(['\'', '"', '$', '{'])));
                let alone = default.strip_prefix("env(").and_then(|d| d.strip_suffix(')')).map(|d| d.trim().trim_matches(['"', '\'']));
                let alone = alone.filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
                let default = plain.map(String::from).or(alone.map(|d| format!("${{{d}}}"))).or_else(|| nested(default))?;
                is_name.then(|| format!("${{{name}:-{default}}}"))
            }
            let first = |n: &str| {
                let own = || nested(&g.own.get(n)?.first()?.raw).filter(|v| v.matches("${").count() > 1);
                own().or_else(|| first(n))
            };
            let is_usual = |v: &Option<String>, names: &[&str]| {
                let asks = |v: &str| v.strip_prefix("${").is_some_and(|v| names.contains(&v.split([':', '}']).next().unwrap_or(v)));
                v.as_deref().is_none_or(|v| asks(v) && v.matches("${").count() == 1)
            };
            let (url, port, socket) = (first("url"), first("port"), first("unixsocket"));
            // `'host' => ['192.0.2.1', '192.0.2.2']`: any of them can be taken.
            let each = |e: &&Entry| nested(&e.raw).filter(|v| v.matches("${").count() > 1).unwrap_or(e.value.clone());
            let mut hosts: Vec<Option<String>> =
                g.own.get("host").map_or(vec![], |all| all.iter().map(each).filter(|v| !v.is_empty()).map(Some).collect());
            if hosts.is_empty() {
                hosts.push(None);
            }
            if let Some(socket) = socket.filter(|s| s.starts_with('/')) {
                hosts = vec![Some(socket)];
            }
            let plain = |p: &Option<String>| p.as_ref().is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()));
            let usual_host = hosts.iter().all(|h| is_usual(h, &["DB_HOST"]) || h.as_deref().is_some_and(is_this_computer));
            if !(usual_host && is_usual(&url, &["DATABASE_URL", "DB_URL"]) && (is_usual(&port, &["DB_PORT"]) || plain(&port))) {
                let kind = g.says().or_else(|| Kind::from_word(name)).or(Some(Kind::MySql));
                let database = first("database").filter(|d| d != UNREAD);
                // Without `DATABASE_URL`, Laravel takes the parts.
                let url = url.map(|u| match u.as_str() {
                    "${DATABASE_URL}" | "${DB_URL}" => u.replace('}', ":-}"),
                    _ => u,
                });
                for host in hosts {
                    let (url, port, database) = (url.clone(), port.clone(), database.clone());
                    self.tools.push(Tool { tool: "laravel", file: file.into(), kind, url, host, port, database, ..Tool::default() });
                }
                continue;
            }
            // A host that isn't asked from `.env` counts for its commands, whatever `.env` says.
            for e in ["host", "read", "write"].iter().filter_map(|h| g.own.get(*h)).flatten() {
                let default = e.value.split_once(":-").map_or("", |v| v.1.trim_end_matches('}'));
                let host = if is_elsewhere(default) && self.variable(dir, "DB_HOST", None).is_none() { default } else { &e.value };
                if host == UNREAD || is_elsewhere(host) {
                    let kind = g.says().or_else(|| Kind::from_word(name)).or(Some(Kind::MySql));
                    let host = Some(host.to_string());
                    self.tools.push(Tool { tool: "laravel", file: file.into(), kind, host, database: g.of(&NAMES), ..Tool::default() });
                }
            }
        }
    }

    /// A file that has settings for several kinds of databases offers a choice, and says above them which one it is.
    fn chosen(&mut self, from: usize, file: &str, all: &[Entry]) {
        let dir = file.rsplit_once('/').map_or("", |f| f.0);
        let sql = [Kind::Postgres, Kind::MySql, Kind::SqlServer, Kind::Sqlite];
        // Each use can have a kind of its own: SQLite for tests, and PostgreSQL in production.
        let choice = |f: &Find| sql.contains(&f.address.kind) && stage_of(&f.name).is_none() && f.stage.is_none();
        let choices: Vec<&Find> = self.finds[from..].iter().filter(|f| choice(f)).collect();
        let kinds: BTreeSet<Kind> = choices.iter().map(|f| f.address.kind).collect();
        // Laravel's `.env` has said it already.
        let laravel = file.rsplit_once("config/").filter(|_| file.ends_with(".php")).is_some_and(|(d, _)| {
            let env = self.env_files.get(&format!("{d}.env"));
            self.top.join(d).join("artisan").exists() && env.is_some_and(|v| v.keys().any(|k| k.starts_with("DB_") || k == "DATABASE_URL"))
        });
        let known: BTreeSet<Vec<(String, u16)>> =
            self.finds[..from].iter().map(|f| f.address.servers()).filter(|s| !s.is_empty()).collect();
        let says = all.iter().find_map(|e| {
            let name = plain(&e.name);
            let is_word = SAY_KIND.contains(&name.as_str()) || ["default", "connection", "databasetype"].contains(&name.as_str());
            let place: Vec<&str> = e.path.iter().map(String::as_str).filter(|p| *p != SOMETIMES).collect();
            let place = place.join(".");
            let is_above = |f: &&Find| f.name.strip_prefix(&place).is_some_and(|r| place.is_empty() || r.starts_with('.'));
            if !is_word || kinds.len() < 2 || !choices.iter().all(is_above) {
                return None;
            }
            let word = fill(&e.value, &|n| self.variable(dir, n, None));
            let by_name = choices.iter().any(|f| f.name.split('.').any(|p| p == word));
            let kind = Kind::from_word(&word).filter(|k| !by_name && kinds.contains(k));
            (by_name || kind.is_some()).then_some((word, kind))
        });
        if says.is_none() && !laravel {
            return;
        }
        let mut i = 0;
        self.finds.retain(|f| {
            i += 1;
            // What may lead to another computer stays, because nobody should overlook it.
            let here = f.address.kind.is_file() || f.address.servers().iter().any(|(h, _)| is_this_computer(h));
            let taken = says.as_ref().is_some_and(|(word, kind)| {
                f.name.split('.').any(|p| p == word) && kind.is_none() || kind.is_some_and(|k| k == f.address.kind)
            });
            let usual = ["sqlite", "mysql", "mariadb", "pgsql", "sqlsrv", "redis", "stores"];
            let offered = if laravel { f.name.split('.').any(|p| usual.contains(&p)) } else { choice(f) && !taken };
            // Where `.env` leads is known already.
            let again = laravel && known.iter().any(|s| s.iter().map(|x| &x.0).eq(f.address.servers().iter().map(|x| &x.0)));
            i <= from || !(here || again) || !offered
        });
    }

    /// Makefiles and `.envrc`: names and values as in a `.env` file, among lines that do something. They are programs as well.
    pub(crate) fn names_among_lines(&mut self, file: &str, text: &str) {
        let mut all: Vec<(String, String)> = vec![];
        for line in text.lines() {
            let line = line.trim().trim_start_matches("export ");
            // `live: DATABASE_URL = …` sets it for one target.
            let line =
                line.split_once(": ").filter(|(t, _)| t.chars().all(|c| c.is_alphanumeric() || "-_ ".contains(c))).map_or(line, |l| l.1);
            let Some((name, value)) = line.trim().split_once('=') else { continue };
            let name = name.trim().trim_end_matches([':', '?', '+']).trim_end();
            if !name.is_empty()
                && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && !name.starts_with("TEST_")
            {
                let value = crate::text::env_file(&format!("{name}={value}"), &self.outside).pop().map(|v| v.value).unwrap_or_default();
                all.push((name.to_string(), value));
            }
        }
        let vars: Vars = all.iter().cloned().collect();
        let own = file.rsplit('/').next().unwrap_or(file);
        // One that only sets variables is as good as an `.env`. What else it does, such as `source_env far`, can change all of them.
        let plain = |l: &str| {
            // A remark behind the value
            let l = l.split_once(" #").map_or(l, |c| c.0.trim_end());
            let is_name = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            // One single word or text. Everything else can be another command, or another variable.
            let is_value = |v: &str| {
                let inside = ["\"", "'"].iter().find_map(|q| v.strip_prefix(q)?.strip_suffix(q).filter(|i| !i.contains(q)));
                match inside {
                    Some(i) => !i.contains(['`', '\\', '$']),
                    None => !v.contains(|c: char| c.is_whitespace() || "\"'`;|&<>()\\$".contains(c)),
                }
            };
            // Without `export`, nobody else gets to see it.
            let is_set = l.strip_prefix("export ").and_then(|l| l.split_once('=')).is_some_and(|(n, v)| is_name(n) && is_value(v));
            let known = ["layout python", "layout node", "layout ruby", "layout go"]
                .iter()
                .any(|w| l == *w || l.strip_prefix(w).is_some_and(|r| is_value(r.trim())));
            let adds = ["PATH_add ", "watch_file "].iter().any(|w| l.strip_prefix(w).is_some_and(is_value));
            l.is_empty() || l.starts_with('#') || is_set || adds || known
        };
        if own == ".envrc" && all.len() == vars.len() && text.lines().all(|l| plain(l.trim())) {
            self.env_files.insert(file.into(), vars.clone());
        } else if own == ".envrc" {
            // It can still warn: what leads away counts, and what is here proves nothing.
            let away: Vars =
                vars.iter().filter(|(_, v)| leads_elsewhere(v) || is_elsewhere(v)).map(|(n, v)| (n.clone(), v.clone())).collect();
            if !away.is_empty() {
                self.env_files.insert(file.into(), away);
            }
            let words =
                text.split(|c: char| c.is_whitespace() || "\"'`".contains(c)).map(|w| w.split_once('=').map_or(w, |v| v.1)).take(5_000);
            for a in words.filter(|w| leads_elsewhere(w)).filter_map(Address::read).take(20) {
                self.add(a, file.into(), "address", None);
            }
        }
        let from = self.finds.len();
        // What a Makefile says in parts is for a container of its own, and often one for tests.
        let whole = |v: &str| !own.to_lowercase().ends_with("file") || v.contains("://");
        let mut found = databases_in(&vars);
        found.retain(|(n, _)| vars.get(n).is_some_and(|v| whole(v)));
        // The last value of a name counts, but one that leads elsewhere is never hidden behind it.
        let hidden = all.iter().filter(|(n, v)| vars.get(n) != Some(v) && (leads_elsewhere(v) || is_elsewhere(v)) && whole(v));
        for (name, value) in hidden.take(20) {
            let set: Vars = vars.clone().into_iter().chain([(name.clone(), value.clone())]).collect();
            found.extend(databases_in(&set).into_iter().filter(|(n, _)| n == name));
        }
        for (name, a) in found.into_iter().filter(|(_, a)| !a.shown().contains(['$', '…'])) {
            self.add(a, file.into(), &name, None);
        }
        // A file that only holds values is no program.
        let program = !own.ends_with(".env") || all.len() != vars.len();
        self.finds[from..].iter_mut().for_each(|f| f.code = program);
    }
}

/// Whether it says only a place, as `db.host = …` does later.
fn hosts_only(g: &Group) -> bool {
    g.own.len() == 1 && !g.has(&["server"])
}
fn groups_name(part: &str) -> bool {
    part.to_lowercase().split('_').any(|w| ABOUT.contains(&w))
}
fn is_host(name: &str) -> bool {
    ["HOST", "HOSTNAME", "SERVER"].iter().any(|e| name.ends_with(e))
}

/// Names such as `DATABASE_URL`, wherever they stand in code.
pub(crate) fn variables(text: &str) -> impl Iterator<Item = &str> {
    let is_one = |w: &&str| {
        (4..80).contains(&w.len())
            && w.starts_with(|c: char| c.is_ascii_uppercase())
            && w.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            && ["URL", "URI", "HOST", "DSN", "DATABASE", "DB", "SERVER", "CONNECTION", "ADDR"].iter().any(|e| w.contains(e))
    };
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(is_one)
}

/// Code in Rust without its modules of tests. Everything else stays, also what stands behind them.
fn without_tests(text: &str) -> String {
    let (mut out, mut rest, mut whole) = (String::new(), text, true);
    while let Some(at) = rest.find("#[cfg(test)]") {
        let (before, behind) = rest.split_at(at);
        out += before;
        rest = &behind["#[cfg(test)]".len()..];
        // `mod tests {` ends with the first bracket that stands as far in as the module itself.
        let line = before.rsplit('\n').next().unwrap_or("");
        let head = rest.trim_start().split(['{', ';']).next().unwrap_or("");
        let is_module = head.split_whitespace().any(|w| w == "mod") && rest.trim_start()[head.len()..].starts_with('{');
        // If one has no end, the file is half written, and nothing is left out any more.
        if whole && line.trim().is_empty() && is_module {
            match rest.split_once(&format!("\n{line}}}")) {
                Some((_, after)) => rest = after,
                None => whole = false,
            }
        }
    }
    out + rest
}

fn speaks_of_databases(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let words = [
        "postg",
        "pgsql",
        "psycopg",
        "asyncpg",
        "mysql",
        "mariadb",
        "sqlite",
        "redis",
        "valkey",
        "mongo",
        "mssql",
        "sqlserver",
        "sqlsrv",
        "sqlclient",
        "clickhouse",
        "duckdb",
        "jdbc",
        "database",
        "dbname",
        "dsn",
    ];
    // `db_host`, `DB::connect`, and not `feedback`.
    let db = || text.match_indices("db").any(|(i, _)| !text[..i].ends_with(|c: char| c.is_ascii_alphanumeric()));
    let place = || ["host", "server", "addr", "connect", "://", "path", "file", "url", "uri"].iter().any(|w| text.contains(w));
    (words.iter().any(|w| text.contains(w)) || db()) && place()
}
/// The kind of database that a file is about, by the libraries that it takes in. Two of them say nothing.
fn taken_in(text: &str) -> Option<Kind> {
    let takes = |l: &&str| {
        let l = l.trim_start();
        l.starts_with("import ") || l.starts_with("from ") || l.contains("require(") || l.contains(" from ") || l.starts_with("use ")
    };
    let names = text.lines().filter(takes).flat_map(|l| l.split(|c: char| !c.is_alphanumeric() && c != '_')).filter_map(Kind::from_word);
    let all: BTreeSet<Kind> = names.filter(|k| !k.is_file()).collect();
    if all.len() == 1 { all.into_iter().next() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_tests_of_a_rust_file_are_left_out() {
        let far = "const URL: &str = \"far\";\n";
        assert_eq!(without_tests(&format!("a\n#[cfg(test)]\nmod tests {{\n    b\n}}\n{far}")), format!("a\n\n{far}"));
        let kept = ["mod tests;", "use a::b;", "fn help() {\n}"].map(|w| format!("#[cfg(test)]\n{w}\n{far}"));
        for text in kept {
            assert!(without_tests(&text).ends_with(far), "{text}");
        }
        let inside = format!("mod a {{\n    #[cfg(test)]\n    mod tests {{\n        b\n    }}\n    {far}}}\n");
        assert!(without_tests(&inside).contains(far) && !without_tests(&inside).contains("  b\n"));
    }
}
