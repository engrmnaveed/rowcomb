//! Settings that belong to no known tool: files of a project's own in TOML, INI, YAML or JSON, and addresses that stand in its code. They are
//! only read where their names say that they are settings, because an address in a test or in a text for people leads nowhere.
use crate::{
    address::{Address, At, Kind, is_this_computer},
    code::{Entry, SOMETIMES, UNREAD, entries},
    project::{Find, Project, Tool, databases_in, stage_of, without_comments, words as semicolons},
    text::{ASKS, Node, Vars, code_value, env_file, fill, without_texts, yaml},
};
use std::collections::BTreeMap;

type Pairs = Vec<(String, String)>;

/// Words in the path of a setting that say that it is about a database.
const ABOUT: [&str; 23] = [
    "database",
    "databases",
    "db",
    "dbs",
    "datasource",
    "datasources",
    "sql",
    "sqlx",
    "postgres",
    "postgresql",
    "pg",
    "psql",
    "mysql",
    "mariadb",
    "mongo",
    "mongodb",
    "redis",
    "valkey",
    "sqlite",
    "sqlite3",
    "clickhouse",
    "duckdb",
    "mssql",
];
/// Settings that say which kind of database is meant.
const SAY_KIND: [&str; 14] = [
    "type",
    "dbtype",
    "driver",
    "dbdriver",
    "dialect",
    "client",
    "connector",
    "adapter",
    "provider",
    "engine",
    "backend",
    "vendor",
    "scheme",
    "model",
];
const SCHEMES: [&str; 18] = [
    "jdbc:",
    "r2dbc:",
    "asyncpg://",
    "postgres://",
    "postgresql://",
    "postgresql+",
    "postgres+",
    "mysql://",
    "mysql+",
    "mysql2://",
    "mariadb://",
    "mongodb://",
    "mongodb+srv://",
    "redis://",
    "rediss://",
    "sqlite://",
    "clickhouse://",
    "duckdb://",
];

/// Folders that hold tests, examples and texts for people.
fn is_aside(file: &str) -> bool {
    let aside = [
        "test",
        "tests",
        "__tests__",
        "spec",
        "specs",
        "e2e",
        "example",
        "examples",
        "docs",
        "doc",
        "samples",
        "locales",
        "locale",
        "lang",
        "langs",
        "translations",
        "i18n",
        "migrations",
        "commands",
        "experimental",
    ];
    let (folders, name) = file.rsplit_once('/').unwrap_or(("", file));
    let part = |w: &str| name.to_lowercase().split('.').any(|p| p == w);
    // `config_test.go`, `test_config.py`, `config-spec.rb`
    let own = name.to_lowercase();
    let stem = own.split('.').next().unwrap_or("");
    let is_test = ["_test", "-test", "_spec", "-spec", "_example", "-example", "_sample", "-sample"].iter().any(|e| stem.ends_with(e))
        || stem.starts_with("test_");
    is_test
        || folders.split('/').any(|d| aside.contains(&d.to_lowercase().as_str()))
        || ["example", "sample", "template", "dist", "test", "spec", "d", "stories", "schema", "defaults"].iter().any(|w| part(w))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Shape {
    Sections,
    Yaml,
    Json,
    Code,
    Xml,
    /// Names and values as in a `.env` file, among other lines.
    Names,
}
/// Tools with a `….config.js` of their own that has nothing to do with databases.
const TOOLS: [&str; 22] = [
    "vite",
    "vitest",
    "lint",
    "jest",
    "playwright",
    "tailwind",
    "postcss",
    "webpack",
    "rollup",
    "babel",
    "tsup",
    "tsdown",
    "prettier",
    "turbo",
    "karma",
    "cypress",
    "metro",
    "storybook",
    "svelte",
    "astro",
    "rspack",
    "rolldown",
];
/// Files near the top of a project that have settings in sections, and never those of a database.
const NEVER: [&str; 22] = [
    "cargo",
    "pyproject",
    "setup",
    "tox",
    "mypy",
    "pytest",
    "poetry",
    "uv",
    "rustfmt",
    "clippy",
    "deny",
    "nginx",
    "gradle",
    "gradle-wrapper",
    "netlify",
    "vercel",
    "fly",
    "railway",
    "render",
    "book",
    "pylintrc",
    "local",
];
/// Whether a file with this path holds settings, and in which shape.
pub(crate) fn shape(file: &str) -> Option<Shape> {
    let (folders, name) = file.rsplit_once('/').unwrap_or(("", file));
    let name = name.to_lowercase();
    if name == ".envrc" {
        return Some(Shape::Names);
    }
    if is_aside(file) {
        return None;
    }
    if ["makefile", "gnumakefile", "justfile", ".justfile"].contains(&name.as_str()) {
        return (folders.matches('/').count() == 0).then_some(Shape::Names);
    }
    // `.mise.toml`
    let (stem, end) = name.trim_start_matches('.').rsplit_once('.')?;
    let first = stem.split('.').next().unwrap_or(stem);
    // `vite.config.ts` is about a tool that builds, tests or checks.
    if stem.contains(".config") && TOOLS.iter().any(|t| first.contains(t)) {
        return None;
    }
    let folder = folders.rsplit('/').next().unwrap_or("").to_lowercase();
    let in_folder = ["config", "configs", "conf", "etc", "settings", "cfg"].contains(&folder.as_str());
    let deep = if folders.is_empty() { 0 } else { folders.matches('/').count() + 1 };
    let shape = match end {
        "toml" | "ini" | "cfg" | "conf" | "properties" => Shape::Sections,
        "yaml" | "yml" => Shape::Yaml,
        "json" => Shape::Json,
        // `app.env`, `local.env`
        "env" => return Some(Shape::Names),
        "xml" | "config" => Shape::Xml,
        // Looser kinds of JSON. Only what stands there as a whole address is read.
        "hjson" | "json5" | "jsonc" => Shape::Code,
        "ts" | "js" | "mjs" | "cjs" | "mts" | "cts" | "py" | "php" | "rb" | "go" | "rs" | "java" | "kt" | "cs" | "swift" | "scala"
        | "ex" | "groovy" | "gradle" | "kts" | "hcl" => Shape::Code,
        _ => return None,
    };
    let usual = [
        "config",
        "settings",
        "database",
        "databases",
        "db",
        "app",
        "application",
        "default",
        "development",
        "dev",
        "production",
        "prod",
        "local",
        "staging",
        "server",
        "conf",
        "secrets",
        "ormconfig",
        "sqlc",
        "datasource",
        "datasources",
        "profiles",
        "dbconfig",
        "parameters",
        "wrangler",
        "mise",
        "devbox",
        "devcontainer",
    ];
    if shape == Shape::Xml {
        let about = ["persistence", "hibernate", "context", "datasource", "-ds", "beans", "web", "app", "database", "jdbc", "mybatis"];
        return about.iter().any(|w| first.contains(w)).then_some(shape);
    }
    if shape != Shape::Code {
        // Near the top, every file of this shape can be the settings of the project's own program: `odoo.conf`, `flyway.conf`, `Rocket.toml`.
        let own = shape == Shape::Sections && deep <= 1 && !NEVER.contains(&first);
        return (in_folder || own || usual.contains(&first) || first.contains("config")).then_some(shape);
    }
    if ["gradle", "kts", "hcl"].contains(&end) {
        return (deep <= 2).then_some(shape);
    }
    let about = [
        "config",
        "database",
        "datasource",
        "data-source",
        "data_source",
        "settings",
        "connection",
        "sequelize",
        "mongoose",
        "orm",
        "datastore",
        "jdbc",
        "dbutil",
        "dbconn",
        "dbcontext",
    ];
    // Small projects often have everything in one file near the top.
    let small = deep <= 1
        && ["app", "server", "index", "main", "__init__", "keystone", "program", "startup"].contains(&first)
        && ["", "src", "app", "server", "api", "backend"].contains(&folders);
    // Deeper down, a file with such a name belongs to a library, or is about databases in general.
    let places = [
        "lib",
        "db",
        "server",
        "utils",
        "database",
        "src",
        "app",
        "models",
        "storage",
        "store",
        "persistence",
        "data",
        "includes",
        "include",
        "inc",
        "core",
        "backend",
        "api",
    ];
    let near = deep <= 1 || deep <= 3 && places.contains(&folder.as_str());
    let short = [
        "db",
        "mongo",
        "mongodb",
        "redis",
        "env",
        "connect",
        "conn",
        "postgres",
        "postgresql",
        "mysql",
        "sqlite",
        "pg",
        "pool",
        "client",
        "dao",
    ];
    let short = short.contains(&first) && near || first == "index" && near && ["db", "database", "models"].contains(&folder.as_str());
    let loose = ["hjson", "json5", "jsonc"].contains(&end) && (in_folder || folder == "docker" || usual.contains(&first));
    let named = about.iter().any(|w| stem.contains(w)) || short || loose || in_folder;
    (named || small).then_some(shape)
}

/// TOML and INI, as far as settings go: sections, and names with plain values.
fn sections(text: &str) -> Pairs {
    let plain = |v: &str| {
        let v = v.trim();
        match v.chars().next().filter(|c| ['"', '\''].contains(c)) {
            Some(q) => v.trim_start_matches(q).split(q).next().unwrap_or("").to_string(),
            None => v.split(" #").next().and_then(|v| v.split(" ;").next()).unwrap_or("").trim().to_string(),
        }
    };
    let (mut all, mut here): (Pairs, String) = (vec![], String::new());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', ';'])) {
        if let Some(name) = line.strip_prefix('[') {
            here = name.trim_start_matches('[').split(']').next().unwrap_or("").replace(['"', '\''], "").trim().to_lowercase() + ".";
            continue;
        }
        let Some((k, v)) = line.split_once(['=', ':']) else { continue };
        let k = format!("{here}{}", k.trim().trim_matches(['"', '\'']));
        match v.trim().strip_prefix('{').and_then(|v| v.split_once('}')) {
            Some((inside, _)) => {
                all.extend(inside.split(',').filter_map(|p| p.split_once('=')).map(|(n, v)| (format!("{k}.{}", n.trim()), plain(v))))
            }
            None => all.push((k, plain(v))),
        }
    }
    all
}
fn from_json(v: &serde_json::Value) -> Node {
    use serde_json::Value;
    match v {
        Value::Object(o) => Node::Map(o.iter().map(|(k, v)| (k.clone(), from_json(v))).collect()),
        Value::Array(a) => Node::List(a.iter().map(from_json).collect()),
        Value::String(s) => Node::Text(s.clone()),
        Value::Null => Node::Text(String::new()),
        v => Node::Text(v.to_string()),
    }
}

/// `host=localhost user=ann dbname=orchard`, and `ann:s3cret@tcp(localhost:3306)/orchard`, as programs in Go have them.
fn without_scheme(text: &str) -> Option<Address> {
    // `mysql:host=localhost;dbname=orchard`, as PHP writes it.
    if let Some((kind, rest)) = text.split_once(':').filter(|(k, r)| k.chars().all(char::is_alphanumeric) && r.contains('='))
        && let Some(kind) = Kind::from_word(kind).filter(|k| !k.is_file())
    {
        let all: BTreeMap<String, &str> =
            rest.split(';').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.trim().to_lowercase(), v.trim())).collect();
        let of = |n: &[&str]| n.iter().find_map(|n| all.get(*n)).copied();
        let host = of(&["host", "server", "unix_socket"])?;
        let (host, port) = host.split_once(',').map_or((host, of(&["port"])), |(h, p)| (h, Some(p)));
        return Some(Address::from_parts(kind, host, port, of(&["dbname", "database"])?, of(&["user"]), of(&["password"])));
    }
    if let Some((login, rest)) = text.split_once("@tcp(") {
        let (at, tail) = rest.split_once(")/")?;
        let (host, port) = at.split_once(':').map_or((at, None), |(h, p)| (h, Some(p)));
        let (user, password) = login.split_once(':').map_or((login, None), |(u, p)| (u, Some(p)));
        return Some(Address::from_parts(Kind::MySql, host, port, tail.split('?').next()?, Some(user), password));
    }
    let all: BTreeMap<&str, &str> = text.split_whitespace().filter_map(|p| p.split_once('=')).collect();
    let of = |n: &str| all.get(n).map(|v| v.trim_matches('\''));
    let (host, database) = (of("host")?, of("dbname").or(of("database"))?);
    Some(Address::from_parts(Kind::Postgres, host, of("port"), database, of("user"), of("password")))
}
/// What an address in an example for people has in the place of a server.
fn is_for_people(address: &str) -> bool {
    // Celery keeps its messages there, and nobody else's.
    if address.starts_with("sqla+") || address.starts_with("db+") {
        return true;
    }
    let host = address.split("://").nth(1).unwrap_or("").rsplit('@').next().unwrap_or("").split([':', '/', '?']).next().unwrap_or("");
    address.contains(['<', '>', '*', ' '])
        || address.contains("...")
        || ["host", "hostname", "server", "your-host", "example.com", ""].contains(&host)
            && !address.starts_with("sqlite")
            && !address.starts_with("duckdb")
}

impl Project {
    /// Settings that a project has given a shape of its own.
    pub(crate) fn own_settings(&mut self, file: &str, text: &str, shape: Shape) {
        let all = match shape {
            Shape::Code => return self.own_code(file, text),
            Shape::Xml => return self.xml(file, text),
            Shape::Names => {
                // A Makefile has other lines as well, and its variables have other signs.
                let lines = text.lines().map(|l| l.trim().trim_start_matches("export ")).filter(|l| {
                    let name = l.split(['=', ':', '?']).next().unwrap_or("").trim();
                    !name.is_empty() && l.contains('=') && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                });
                let plain = lines.map(|l| l.replacen(":=", "=", 1).replacen("?=", "=", 1)).collect::<Vec<_>>().join("\n");
                let vars: Vars = env_file(&plain, &self.outside).into_iter().map(|v| (v.name, v.value)).collect();
                if file.ends_with(".envrc") {
                    self.env_files.insert(file.into(), vars.clone());
                }
                // What a Makefile says in parts is for a container of its own, and often one for tests.
                let whole = |name: &str| !file.to_lowercase().ends_with("file") || vars.get(name).is_some_and(|v| v.contains("://"));
                for (name, a) in databases_in(&vars) {
                    if whole(&name) && !name.starts_with("TEST_") && !a.shown().contains(['$', '…']) {
                        self.add(a, file.into(), &name, None);
                    }
                }
                return;
            }
            Shape::Sections => sections(text),
            Shape::Yaml => {
                let mut all = vec![];
                yaml(text).iter().for_each(|d| d.flat("", &mut all));
                all
            }
            Shape::Json => {
                let text = without_comments(text, "//");
                let Ok(v) = serde_json::from_str(text.trim_start_matches('\u{feff}')) else { return };
                let mut all = vec![];
                from_json(&v).flat("", &mut all);
                all
            }
        };
        self.pairs(file, &all, None);
    }

    /// Everything that names and values say about databases, whatever language they come from. `code` is what a program's own code says besides.
    pub(crate) fn pairs(&mut self, file: &str, all: &Pairs, code: Option<Option<Kind>>) {
        let stem = file.rsplit('/').next().unwrap_or(file);
        let stage = stem.split('.').rev().skip(1).chain([stem]).find_map(stage_of).map(String::from);
        let tool = Tool { tool: "settings", file: file.into(), stage, ..Tool::default() };
        let dir = file.rsplit_once('/').map_or("", |f| f.0);

        // Whole addresses, whatever they are called.
        let mut whole = vec![];
        for (path, value) in all {
            // Addresses in code were read with what stands around them.
            if code.is_some() {
                break;
            }
            let value = asked(value);
            let is_one = SCHEMES.iter().any(|s| value.contains(s));
            if is_one && !is_for_people(value.split(":-").last().unwrap_or("").trim_end_matches('}')) {
                let stage = tool.stage.clone().or(stage_of(path).map(String::from));
                self.clear(Tool { url: Some(value), stage, ..tool.clone() }, path);
                whole.push(path.rsplit_once('.').map_or("", |p| p.0).to_string());
            } else if ["dsn", "connection", "connectionstring", "datasourcename", "datasource"].iter().any(|e| plain(path).ends_with(e))
                && let Some(a) = without_scheme(&value)
            {
                self.add(a, file.into(), path, tool.stage.as_deref().and_then(stage_of));
                whole.push(path.rsplit_once('.').map_or("", |p| p.0).to_string());
            }
        }
        // And those that stand there in parts.
        let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (path, value) in all {
            let (group, name) = path.rsplit_once('.').unwrap_or(("", path));
            groups.entry(group.to_string()).or_default().entry(plain(name)).or_insert_with(|| asked(value));
        }
        // Code can say another place later, or only sometimes: `if (isProd) db.host = …`
        let mut more: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (path, value) in all.iter().filter(|(p, _)| code.is_some() && HOSTS.contains(&plain(p).as_str())) {
            let group = path.rsplit_once('.').map_or("", |p| p.0);
            let base = without_conditions(group);
            let Some((base, own)) = groups
                .get_key_value(group)
                .filter(|g| HOSTS.iter().any(|h| g.1.contains_key(*h)) && has_name(g.1))
                .or_else(|| groups.get_key_value(&base))
            else {
                continue;
            };
            if HOSTS.iter().find_map(|h| own.get(*h)) != Some(value) {
                more.entry(base.as_str()).or_default().push(value.clone());
            }
        }
        // Without a place and without a name, a group is about something else.
        let files = ["path", "file", "filename", "storage", "dbpath"];
        let says_something =
            |own: &BTreeMap<String, String>| has_name(own) || HOSTS.iter().chain(&files).chain(&["0"]).any(|n| own.contains_key(*n));
        for (path, own) in groups.iter().filter(|(p, own)| says_something(own) && !whole.contains(p)) {
            let words = |p: &str| p.to_lowercase().split(['.', '_', '-']).map(String::from).collect::<Vec<_>>();
            // A call says it by its own name: `mysql.createPool`, `PostgresqlDatabase`.
            let called = code.and_then(|_| path.split('.').rev().find_map(Kind::from_word));
            // In a long piece of code, something above can have such a name for many reasons. Close by, it says something.
            let called = called.filter(|_| path.rsplit('.').take(3).any(|p| Kind::from_word(p).is_some()));
            let named = called.is_some() || words(path).iter().any(|w| ABOUT.contains(&w.as_str()));
            let of = |names: &[&str]| names.iter().find_map(|n| own.get(*n)).filter(|v| !v.is_empty() && *v != "null").cloned();
            let says = |g: &BTreeMap<String, String>| SAY_KIND.iter().find_map(|n| Kind::from_word(g.get(*n)?));
            let above = path.rsplit_once('.').map_or("", |p| p.0);
            let by_name = |p: &str| words(p).iter().rev().find_map(|w| Kind::from_word(w).filter(|_| ABOUT.contains(&w.as_str())));
            let kind = says(own)
                .or(called)
                .or_else(|| by_name(path))
                .or_else(|| groups.get(above).filter(|_| named || code.is_some() && path.ends_with(".connection")).and_then(says));
            // The file says it as a whole, for example by what it takes in.
            let connects = || {
                ["pool", "client", "connect", "connection", "database", "createconnection", "createpool"]
                    .iter()
                    .any(|w| path.to_lowercase().ends_with(w))
            };
            let kind = kind.or_else(|| code.flatten().filter(|_| named || connects()));
            if kind.is_some_and(Kind::is_file) {
                let at = of(&["path", "file", "filename", "storage", "dbpath", "database", "dbname", "name"])
                    .filter(|f| !f.contains(":memory:"));
                // A file that nobody has made yet is only known if the code that names it stands near the top.
                let is_near =
                    |f: &String| code.is_none() || file.matches('/').count() <= 2 || self.top.join(self.settle(file, f)).is_file();
                if let Some(database) = at.filter(|f| (named || path.is_empty() || path == "default") && is_near(f)) {
                    self.clear(Tool { kind, database: Some(database), ..tool.clone() }, path);
                }
                continue;
            }
            // `new Sequelize("orchard", …)`, `PostgresqlDatabase("orchard", …)`
            let first = || of(&["0"]).filter(|_| ["Sequelize", "Database"].iter().any(|w| path.ends_with(w)));
            let has_host = HOSTS.iter().any(|h| own.contains_key(*h));
            // In code, everything has a `name`, and most of them aren't those of a database.
            let database = of(&["database", "dbname", "databasename"])
                .or_else(|| of(&["name", "db"]).filter(|_| code.is_none() || has_host))
                .or_else(first)
                .filter(|d| d != UNREAD && (code.is_none() || d.chars().all(|c| c.is_alphanumeric() || "_-.${}:".contains(c))));
            // Whoever names a database in code and no place at all means this computer. One that names an address, or a place that can't be read,
            // says something else.
            let others = ["url", "uri", "connectionstring", "dsn", "socketpath", "unixsocket", "replication", "hosts", "servers"];
            // Somebody who connects says who they are, or calls something whose name says the rest.
            let connects = ["user", "username", "dbuser", "password", "port", "0"].iter().any(|n| own.contains_key(*n));
            // What comes from elsewhere can name the place: `...rest`, or a value in front that can't be read.
            let is_open = own.contains_key("") || first().is_none() && own.iter().any(|(n, v)| at_place(n) && v == UNREAD);
            let says_nothing = connects && !has_host && !others.iter().any(|h| own.contains_key(*h));
            let here = || {
                (code.is_some() && kind.is_some() && database.is_some() && says_nothing)
                    .then(|| if is_open { UNREAD.to_string() } else { "localhost".to_string() })
            };
            let said = HOSTS.iter().find_map(|n| own.get(*n)).filter(|v| !v.is_empty() && *v != "null").cloned();
            let Some(host) = said.or_else(here) else { continue };
            let small = matches!(kind, Some(Kind::Redis | Kind::Mongo));
            let proven = named || says(own).is_some() || code.is_some() && kind.is_some();
            if !proven || database.is_none() && !small {
                continue;
            }
            // An address beside it counts more than the host.
            let beside = others.iter().any(|o| own.get(*o).is_some_and(|v| v == UNREAD));
            for host in std::iter::once(host).chain(more.get(path.as_str()).into_iter().flatten().cloned()) {
                let host = if beside { UNREAD.to_string() } else { host };
                // `127.0.0.1:5432`
                let split =
                    host.rsplit_once(':').filter(|(h, p)| !h.is_empty() && !h.contains(':') && p.bytes().all(|b| b.is_ascii_digit()));
                let (host, port) = split.map_or((host.clone(), of(&["port", "dbport"])), |(h, p)| (h.into(), Some(p.into())));
                let by_port =
                    || [Kind::Postgres, Kind::MySql, Kind::SqlServer].into_iter().find(|k| port.as_deref() == Some(&k.port().to_string()));
                let kind = kind.or_else(by_port).unwrap_or(Kind::Unknown);
                let user = of(&["user", "username", "dbuser"]);
                let password = of(&["password", "passwd", "pass", "dbpassword"]);
                let stage = tool.stage.clone().or(stage_of(path).map(String::from));
                let tool =
                    Tool { kind: Some(kind), host: Some(host), port, database: database.clone(), user, password, stage, ..tool.clone() };
                self.clear(tool, &without_conditions(path));
            }
        }
        // Names that say all of it, one beside the other: `db_host`, `redis_port`.
        let mut beside: BTreeMap<&str, Pairs> = BTreeMap::new();
        for (path, value) in all {
            let (group, name) = path.rsplit_once('.').unwrap_or(("", path));
            beside.entry(group).or_default().push((name.to_string(), value.clone()));
        }
        // Only where something is called a host, or holds an address, there is something to find.
        let speaks = |own: &Pairs| {
            own.iter().any(|(n, v)| {
                let n = n.to_ascii_lowercase();
                n.ends_with("host") || n.ends_with("hostname") || n.ends_with("server") || v.contains(':')
            })
        };
        for (_, own) in beside.into_iter().filter(|(p, own)| !whole.iter().any(|w| w == p) && speaks(own)) {
            let own = own.iter().filter(|(n, _)| !at_place(n));
            let known = |n: &str| self.variable(dir, n, tool.stage.as_deref());
            let own: Vec<(String, String)> = own
                .map(|(p, v)| {
                    let name = upper(p);
                    // In code, a setting takes the variable of its own name, if there is one.
                    let set = code.and_then(|_| known(&name));
                    (name, set.unwrap_or_else(|| fill(&asked(v), &known)))
                })
                .collect();
            // Two values for one name are two places, if the name is that of a host.
            let mut sets: Vec<Vars> = vec![Vars::new()];
            for (name, value) in own.iter().filter(|(_, v)| !v.contains('$')) {
                if FOR_PEOPLE.contains(&name.to_lowercase().as_str()) || value.starts_with("sqla+") || value.starts_with("db+") {
                    continue;
                }
                match sets[0].get(name) {
                    Some(before) if code.is_some() && before != value => {
                        if ["HOST", "HOSTNAME", "SERVER"].iter().any(|e| name.ends_with(e)) {
                            let other = sets[0].clone().into_iter().chain([(name.clone(), value.clone())]).collect();
                            sets.push(other);
                        }
                    }
                    _ => sets.iter_mut().for_each(|s| drop(s.insert(name.clone(), value.clone()))),
                }
            }
            // `host` alone was looked at above, together with its section.
            let says = |n: &str, a: &Address| !["HOST", "HOSTNAME", "SERVER"].contains(&n) && !matches!(a.at, At::Unclear(_));
            let mut found: Vec<(String, Address)> = vec![];
            for (name, mut a) in sets.iter().flat_map(databases_in).filter(|(n, a)| says(n, a)) {
                let front = ["HOSTNAME", "HOST", "SERVER"].iter().find_map(|e| name.strip_suffix(e));
                if front.is_some_and(|f| own.iter().any(|(n, v)| v == UNREAD && *n == format!("{f}PORT"))) {
                    a.at = At::Unclear("The project's own code says which port it has, and Rowcomb doesn't run that".into());
                }
                if !found.iter().any(|f| f.1 == a) {
                    found.push((name, a));
                }
            }
            for (name, a) in found {
                self.add(a, file.into(), &name.to_lowercase(), tool.stage.as_deref().and_then(stage_of));
            }
        }
    }
    /// The same as `tool`, but only if it leads somewhere. What is filled in by a program of the project's own says nothing.
    fn clear(&mut self, tool: Tool, name: &str) {
        let dir = tool.file.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        let leads = tool.address(&|n| self.variable(&dir, n, tool.stage.as_deref()));
        // With a name of its own, it is worth to be shown although nobody can say where it is.
        let named = |a: &Address| !a.database.is_empty() && !tool.database.as_deref().unwrap_or("").contains("${");
        let open = |a: &Address| matches!(a.at, At::Unclear(_)) && !named(a) || a.shown().contains(['$', '{', '%']);
        if leads.is_some_and(|a| !open(&a)) {
            self.tool(tool, name);
        }
    }

    /// Addresses in code that sets up a database. A variable that the code asks for first counts more than the address behind it.
    fn own_code(&mut self, file: &str, text: &str) {
        let marks = if [".py", ".rb", ".hjson", ".ex", ".hcl"].iter().any(|e| file.ends_with(e)) { "#" } else { "//" };
        let text = &without_texts(text, marks);
        // Most code isn't about databases, and then nothing in it has to be taken apart.
        if !speaks_of_databases(text) {
            return;
        }
        let all = entries(text);
        self.addresses_in_code(file, text, &all);
        self.settings_in_code(file, text, &all);
    }
    pub(crate) fn addresses_in_code(&mut self, file: &str, text: &str, all: &[Entry]) {
        let tool = Tool { tool: "settings", file: file.into(), ..Tool::default() };
        // Those that only stand in for a variable, however the code asks for it.
        let behind = |literal: &str| {
            all.iter().find(|e| e.value.strip_suffix('}').is_some_and(|v| v.ends_with(&format!(":-{literal}")))).map(|e| e.value.clone())
        };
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
            let mut from = i.saturating_sub(160);
            while !text.is_char_boundary(from) {
                from += 1;
            }
            let before = text[from..i].rsplit([';', '}']).next().unwrap_or("");
            let asks = ASKS.iter().filter_map(|a| before.rfind(a)).max().filter(|_| before.matches('\n').count() < 4);
            // Without the closing quote, if the file ends before it.
            let end = (i + literal.len() + 1).min(text.len());
            let url = match asks {
                _ if let Some(whole) = behind(literal) => Some(whole),
                // The question can go over several lines.
                Some(at) => {
                    let asked = text[i - before.len() + at..end].split_whitespace().collect::<Vec<_>>().join(" ");
                    code_value(&asked.replace("( ", "("))
                }
                // `database_url: str = "…"` takes the variable of that name, if there is one. Templates bring their own.
                None if quote == '`' && literal.contains("${") => code_value(&text[i - 1..end]),
                None => {
                    let line =
                        before.rsplit('\n').next().unwrap_or("").trim_end_matches(quote).trim_end().trim_end_matches(['=', ':', '(']);
                    let own =
                        line.trim_end().trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_').split([':', '=']).next().unwrap_or("");
                    let own = own
                        .trim()
                        .trim_matches(['"', '\'', ']', ')'])
                        .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("");
                    // What stands there for people to read.
                    if FOR_PEOPLE.contains(&own.to_lowercase().as_str()) {
                        continue;
                    }
                    Some(if own.len() > 3 { format!("${{{}:-{literal}}}", upper(own)) } else { literal.to_string() })
                }
            };
            // What only the running program knows, such as `${host}`.
            let known = |u: &String| u.contains("://") && !u.split("${").skip(1).any(|v| v.starts_with(|c: char| !c.is_ascii_uppercase()));
            if let Some(url) = url.filter(known) {
                self.clear(Tool { url: Some(url), ..tool.clone() }, "address");
            }
        }
        for quoted in text.split(['"', '`', '\'']).skip(1).step_by(2) {
            let is_one =
                quoted.contains("dbname=") || quoted.contains("@tcp(") || quoted.contains("Server=") && quoted.contains("Database=");
            if is_one
                && !quoted.contains(['%', '$', '{'])
                && let Some(a) = without_scheme(quoted).or_else(|| semicolons(quoted, None))
            {
                self.add(a, file.into(), "address", None);
            }
        }
    }
    fn settings_in_code(&mut self, file: &str, text: &str, all: &[Entry]) {
        let from = self.finds.len();
        self.pairs_in_code(file, text, all);
        // Laravel lists every kind that it could take, and its `.env` says which of them it does.
        let up = file.rsplit_once("config/").map(|(d, _)| d.trim_end_matches('/').to_string());
        let laravel = up.filter(|d| file.ends_with(".php") && self.top.join(d).join("artisan").exists());
        if let Some(d) = &laravel {
            let own = if d.is_empty() { ".env".to_string() } else { format!("{d}/.env") };
            let says = self.env_files.get(&own).is_some_and(|v| v.keys().any(|k| k.starts_with("DB_") || k == "DATABASE_URL"));
            let mut i = 0;
            self.finds.retain(|f| {
                i += 1;
                // What isn't on Laravel's own list was written for a reason.
                let usual = ["sqlite", "mysql", "mariadb", "pgsql", "sqlsrv", "redis", "stores", "default"];
                let is_usual = f.name.split('.').skip(1).any(|p| usual.contains(&p)) || f.name.starts_with("redis");
                i <= from || !is_usual || !says && f.address.kind != Kind::Redis
            });
        }
        self.chosen(from, file, all);
    }
    /// A file that has settings for several kinds of databases offers a choice, and says elsewhere which one it is.
    fn chosen(&mut self, from: usize, file: &str, all: &[Entry]) {
        let sql = [Kind::Postgres, Kind::MySql, Kind::SqlServer, Kind::Sqlite];
        // Each use can have a kind of its own: SQLite for tests, and PostgreSQL in production.
        let choice = |f: &Find| sql.contains(&f.address.kind) && stage_of(&f.name).is_none() && f.stage.is_none();
        let mut kinds: Vec<Kind> = self.finds[from..].iter().filter(|f| choice(f)).map(|f| f.address.kind).collect();
        kinds.sort();
        kinds.dedup();
        if kinds.len() < 2 {
            return;
        }
        let dir = file.rsplit_once('/').map_or("", |f| f.0);
        let own: Vec<String> = self.finds[from..].iter().map(|f| f.name.clone()).collect();
        let is_one = |e: &&Entry| {
            let name = plain(&e.name);
            (SAY_KIND.contains(&name.as_str()) || ["default", "connection", "databasetype"].contains(&name.as_str()))
                && !own.contains(&e.path.join("."))
        };
        let says =
            all.iter().filter(is_one).map(|e| fill(&e.value, &|n| self.variable(dir, n, None))).find(|v| !v.is_empty() && !v.contains('$'));
        let by_name = |f: &Find| says.as_ref().is_some_and(|s| f.name.split('.').any(|p| p == s));
        let any_by_name = self.finds[from..].iter().any(by_name);
        let kind = says.as_deref().and_then(Kind::from_word).filter(|_| !any_by_name);
        let mut i = 0;
        self.finds.retain(|f| {
            i += 1;
            // What leads to another computer stays, because nobody should overlook it.
            let far = || f.address.servers().iter().any(|(h, _)| !is_this_computer(h));
            // Without a word about which one it is, all of them count.
            i <= from || says.is_none() || !choice(f) || by_name(f) || kind == Some(f.address.kind) || far()
        });
    }
    fn pairs_in_code(&mut self, file: &str, text: &str, all: &[Entry]) {
        self.called(file, all);
        // `define('DB_HOST', 'localhost')`
        let mut pairs: Pairs = vec![];
        let mut staged: BTreeMap<&str, Pairs> = BTreeMap::new();
        for (i, e) in all.iter().enumerate() {
            let is_define = e.path.last().is_some_and(|p| p == "define");
            if is_define {
                if e.name == "0"
                    && let Some(v) = all.get(i + 1).filter(|n| n.name == "1" && n.path == e.path)
                {
                    pairs.push((e.value.clone(), v.value.clone()));
                }
                continue;
            }
            let path = [e.path.join("."), e.name.replace('.', "_")].iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(".");
            // `driver: PostgreSqlDriver` says it without quotes.
            let is_word = || SAY_KIND.contains(&plain(&e.name).as_str()) && !e.raw.contains(['(', '[']);
            let value = if e.value == UNREAD && is_word() { &e.raw } else { &e.value };
            match e.stage {
                Some(stage) => staged.entry(stage).or_default().push((path, value.clone())),
                None => pairs.push((path, value.clone())),
            }
        }
        let by_file = taken_in(text).or(file.ends_with(".php").then_some(Kind::MySql));
        if staged.is_empty() {
            return self.pairs(file, &pairs, Some(by_file));
        }
        // What the code decides by itself has one set of settings for each use.
        for (_, more) in staged {
            let whole: Pairs = more.into_iter().chain(pairs.iter().cloned()).collect();
            self.pairs(file, &whole, Some(by_file));
        }
    }

    /// Calls that say by the place of a value what it is: `mysqli_connect("localhost", "ann", "", "orchard")`.
    fn called(&mut self, file: &str, all: &[Entry]) {
        for (i, e) in all.iter().enumerate().filter(|(_, e)| e.name == "0") {
            let Some(call) = e.path.last().map(|c| c.to_lowercase()) else { continue };
            let at = |n: usize| all.get(i + n).filter(|x| x.path == e.path && x.name == n.to_string()).map(|x| x.value.clone());
            let tool = Tool { tool: "settings", file: file.into(), ..Tool::default() };
            if ["mysqli_connect", "mysqli", "real_connect"].contains(&call.as_str()) {
                let (database, port) = (at(3), at(4));
                let tool =
                    Tool { kind: Some(Kind::MySql), host: Some(e.value.clone()), port, database, user: at(1), password: at(2), ..tool };
                self.clear(tool, "address");
            } else if ["SqliteDatabase", "Database", "DatabaseSync", "sqlite3.connect"].iter().any(|c| e.path.join(".").ends_with(c))
                && [".db", ".sqlite", ".sqlite3", ".db3"].iter().any(|x| e.value.ends_with(x))
            {
                self.clear(Tool { kind: Some(Kind::Sqlite), database: Some(e.value.clone()), ..tool }, "address");
            }
        }
    }

    /// Settings in XML: addresses in the text of a part or in one of its values, and what .NET calls a connection string.
    fn xml(&mut self, file: &str, text: &str) {
        let stage = file.rsplit('/').next().and_then(stage_of).map(String::from);
        let tool = Tool { tool: "settings", file: file.into(), stage, ..Tool::default() };
        let mut text = text.to_string();
        while let Some((before, rest)) = text.split_once("<!--") {
            let after = rest.split_once("-->").map_or("", |r| r.1);
            text = format!("{before}{after}");
        }
        for value in text.split(['"', '\'', '<', '>']) {
            let value = value.trim().replace("&amp;", "&");
            if value.starts_with("jdbc:") && !is_for_people(&value) {
                self.clear(Tool { url: Some(value), ..tool.clone() }, "address");
            }
        }
        for one in text.split("connectionString=").skip(1) {
            let Some(quote) = one.chars().next().filter(|c| ['"', '\''].contains(c)) else { continue };
            let value = one[1..].split(quote).next().unwrap_or("");
            // Which kind it is stands beside it.
            let kind = one.split("providerName=").nth(1).and_then(|p| match p.split(['"', '\'']).nth(1)? {
                p if p.contains("SqlClient") && !p.to_lowercase().contains("mysql") => Some(Kind::SqlServer),
                p => Kind::from_word(p),
            });
            if let Some(a) = semicolons(value, kind).filter(|a| !a.shown().contains(['$', '{', '%'])) {
                self.add(a, file.into(), "connectionString", tool.stage.as_deref().and_then(stage_of));
            }
        }
    }

    /// `config/mongoid.yml`: a database, and beside it a list of servers.
    pub(crate) fn mongoid(&mut self, file: &str, text: &str) {
        for (stage, one) in yaml(text).iter().flat_map(|d| d.map().to_vec()) {
            for (name, client) in one.get("clients").or(one.get("sessions")).map(|c| c.map().to_vec()).unwrap_or_default() {
                let mut hosts = vec![];
                client.get("hosts").into_iter().for_each(|h| h.flat("", &mut hosts));
                let hosts = hosts.into_iter().map(|h| h.1).collect::<Vec<_>>().join(",");
                let whole = |d: &str| format!("mongodb://{hosts}/{d}");
                let url = client.at("uri").map(String::from).or_else(|| client.at("database").map(whole));
                if let Some(url) = url.filter(|u| !u.contains("<%") && !u.contains(":///")) {
                    self.clear(
                        Tool { tool: "settings", file: file.into(), stage: Some(stage.clone()), url: Some(url), ..Tool::default() },
                        &name,
                    );
                }
            }
        }
    }

    /// `define( 'DB_NAME', 'orchard' );`
    pub(crate) fn wordpress(&mut self, file: &str, text: &str) {
        let of = |name: &str| {
            let after = ['\'', '"'].iter().find_map(|q| text.split_once(&format!("{q}{name}{q}")))?.1;
            let value = after.trim_start().strip_prefix(',')?.split([';', '\n']).next()?;
            code_value(value.trim().trim_end_matches(')')).filter(|v| !v.is_empty())
        };
        // As it comes, before somebody has filled it in.
        let Some(database) = of("DB_NAME").filter(|n| n != "database_name_here") else { return };
        let host = of("DB_HOST").unwrap_or("localhost".into());
        // `localhost:3307`, or the path of a socket behind the colon.
        let (host, port) = host.split_once(':').map_or((host.clone(), None), |(h, p)| (h.into(), Some(p.to_string())));
        let port = port.filter(|p| p.bytes().all(|b| b.is_ascii_digit()));
        let (user, password) = (of("DB_USER"), of("DB_PASSWORD"));
        let kind = Some(Kind::MySql);
        let tool = Tool {
            tool: "wordpress",
            file: file.into(),
            kind,
            host: Some(host),
            port,
            database: Some(database),
            user,
            password,
            ..Tool::default()
        };
        self.tool(tool, "DB_NAME");
    }

    /// What `supabase start` runs on this computer. Its login and its password are always the same.
    pub(crate) fn supabase(&mut self, file: &str, text: &str) {
        let all = sections(text);
        let port = all.iter().find(|(k, _)| k == "db.port").map_or("54322", |(_, v)| v);
        let url = format!("postgresql://postgres:postgres@127.0.0.1:{port}/postgres");
        self.tool(Tool { tool: "supabase", file: file.into(), url: Some(url), ..Tool::default() }, "db.port");
    }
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
    let mut all: Vec<Kind> = names.filter(|k| !k.is_file()).collect();
    all.sort();
    all.dedup();
    if let [one] = all[..] { Some(one) } else { None }
}
/// Settings whose text is there to be read.
const FOR_PEOPLE: [&str; 6] = ["example", "placeholder", "description", "help", "hint", "label"];
/// How settings call the place.
const HOSTS: [&str; 6] = ["host", "hostname", "dbhost", "server", "address", "addr"];
fn has_name(group: &BTreeMap<String, String>) -> bool {
    ["database", "dbname", "databasename", "name", "db"].iter().any(|n| group.contains_key(*n))
}
/// Whether a setting has no name, but a place in a call.
fn at_place(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit())
}
fn without_conditions(path: &str) -> String {
    path.split('.').filter(|p| *p != SOMETIMES).collect::<Vec<_>>().join(".")
}
/// `DB_HOST` and `dbHost` as `dbhost`.
fn plain(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}
/// `databaseUrl` as `DATABASE_URL`.
fn upper(name: &str) -> String {
    let mut all = String::new();
    for c in name.chars() {
        if c.is_uppercase() && all.chars().next_back().is_some_and(|b| b.is_lowercase()) {
            all.push('_');
        }
        all.push(c);
    }
    all.to_uppercase()
}
/// `{{ get_env(name="DATABASE_URL", default="postgres://…") }}` as `${DATABASE_URL:-postgres://…}`. Everything else as it is.
fn asked(value: &str) -> String {
    // `{{ env_var('DB_HOST', 'localhost') }}`, as dbt has it.
    if value.contains("env_var(") {
        return code_value(&value.replace("env_var(", "getenv(")).unwrap_or_else(|| value.to_string());
    }
    let Some((_, inside)) = value.split_once("get_env(") else { return value.to_string() };
    let of = |n: &str| {
        inside
            .split_once(&format!("{n}="))
            .and_then(|(_, r)| r.trim_start().strip_prefix(['"', '\'']).map(|r| r.split(['"', '\'']).next().unwrap_or("")))
    };
    match (of("name"), of("default")) {
        (Some(n), Some(d)) => format!("${{{n}:-{d}}}"),
        (Some(n), None) => format!("${{{n}}}"),
        _ => value.to_string(),
    }
}
