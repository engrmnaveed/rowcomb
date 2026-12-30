//! Settings that belong to no known tool: files of a project's own in TOML, INI, YAML or JSON, and addresses that stand in its code. They are
//! only read where their names say that they are settings, because an address in a test or in a text for people leads nowhere.
use crate::{
    address::{Address, At, Kind},
    code::UNREAD,
    project::{Project, Tool, databases_in, stage_of, without_comments, words as semicolons},
    text::{Node, Vars, code_value, fill, yaml},
};
use std::collections::BTreeMap;

type Pairs = Vec<(String, String)>;

/// Words in the path of a setting that say that it is about a database.
pub(crate) const ABOUT: [&str; 23] = [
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
pub(crate) const SAY_KIND: [&str; 14] = [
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
pub(crate) const SCHEMES: [&str; 18] = [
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
    let aside = ["test", "tests", "__tests__", "spec", "specs", "e2e", "example", "examples", "docs", "doc", "samples", "locales", "i18n"];
    let (folders, name) = file.rsplit_once('/').unwrap_or(("", file));
    // `lang/de/form.php`, `lang/pt-BR/settings.php`: translations.
    let is_language = |d: &str| {
        let main = d.split(['-', '_']).next().unwrap_or("");
        (2..=3).contains(&main.len()) && d.len() <= 7 && d.chars().all(|c| c.is_ascii_alphabetic() || c == '-' || c == '_')
    };
    let mut parts = folders.split('/');
    let is_config = ["config.", "database.", "settings."].iter().any(|w| name.starts_with(w));
    if parts.any(|d| d == "lang") && parts.next().is_some_and(is_language) && name.ends_with(".php") && !is_config {
        return true;
    }
    let part = |w: &str| name.to_lowercase().split('.').any(|p| p == w);
    // `config_test.go`, `test_config.py`, `config-spec.rb`
    let own = name.to_lowercase();
    let stem = own.split('.').next().unwrap_or("");
    let is_test = ["_test", "-test", "_spec", "-spec"].iter().any(|e| stem.ends_with(e)) || stem.starts_with("test_");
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
        "doctrine",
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
        let about =
            ["pom", "persistence", "hibernate", "context", "datasource", "-ds", "beans", "web", "app", "database", "jdbc", "mybatis"];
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
pub(crate) fn without_scheme(text: &str) -> Option<Address> {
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
pub(crate) fn is_for_people(address: &str) -> bool {
    // Celery keeps its messages there, and nobody else's.
    if address.starts_with("sqla+") || address.starts_with("db+") {
        return true;
    }
    let host = address.split("://").nth(1).unwrap_or("").rsplit('@').next().unwrap_or("").split([':', '/', '?']).next().unwrap_or("");
    // `mongodb://` alone is only the word for it.
    let only_word = address.split_once("://").is_some_and(|(k, r)| r.is_empty() && !k.contains("sqlite") && !k.contains("duckdb"));
    only_word
        || address.contains(['<', '>', '*', ' '])
        || address.contains("...")
        || ["host", "hostname", "server", "your-host", "example.com", ""].contains(&host)
            && !address.starts_with("sqlite")
            && !address.starts_with("duckdb")
}

impl Project {
    /// Settings that a project has given a shape of its own.
    pub(crate) fn own_settings(&mut self, file: &str, text: &str, shape: Shape) {
        match shape {
            Shape::Code => self.own_code(file, text),
            Shape::Xml => self.xml(file, text),
            Shape::Names => self.names_among_lines(file, text),
            Shape::Sections => self.pairs(file, &sections(text)),
            // Each document in a file is for itself.
            Shape::Yaml => {
                // `%env(resolve:ORCHARD_URL)%`
                if text.contains("%env(") {
                    self.asked.extend(super::program::variables(text).map(String::from));
                }
                for one in yaml(text).iter().take(5_000) {
                    let mut all = vec![];
                    one.flat("", &mut all);
                    self.pairs(file, &all);
                }
            }
            Shape::Json => {
                let text = without_comments(text, "//");
                let Ok(v) = serde_json::from_str(text.trim_start_matches('\u{feff}')) else { return };
                let mut all = vec![];
                from_json(&v).flat("", &mut all);
                self.pairs(file, &all);
            }
        }
    }

    /// Everything that names and values say about databases.
    pub(crate) fn pairs(&mut self, file: &str, all: &Pairs) {
        let stem = file.rsplit('/').next().unwrap_or(file);
        let stage = stem.split('.').rev().skip(1).chain([stem]).find_map(stage_of).map(String::from);
        let tool = Tool { tool: "settings", file: file.into(), stage, ..Tool::default() };
        let dir = file.rsplit_once('/').map_or("", |f| f.0);

        // Whole addresses, whatever they are called.
        let mut whole = std::collections::BTreeSet::new();
        for (path, value) in all {
            let value = asked(value);
            let is_one = SCHEMES.iter().any(|s| value.contains(s));
            if is_one && !is_for_people(value.split(":-").last().unwrap_or("").trim_end_matches('}')) {
                let stage = tool.stage.clone().or(stage_of(path).map(String::from));
                self.clear(Tool { url: Some(value), stage, ..tool.clone() }, path);
                whole.insert(path.rsplit_once('.').map_or("", |p| p.0).to_string());
            } else if ["dsn", "connection", "connectionstring", "datasourcename", "datasource"].iter().any(|e| plain(path).ends_with(e))
                && let Some(a) = without_scheme(&value)
            {
                self.add(a, file.into(), path, tool.stage.as_deref().and_then(stage_of));
                whole.insert(path.rsplit_once('.').map_or("", |p| p.0).to_string());
            }
        }
        // `sqlite_path: "./orchard.sqlite"`: the end of its name says what it is.
        for (path, value) in all.iter().filter(|(_, v)| !v.contains("://") && !v.contains([' ', '$', '{', '%', '*', ':'])) {
            let kind = match value.rsplit_once('.').map_or("", |v| v.1) {
                "sqlite" | "sqlite3" => Kind::Sqlite,
                "duckdb" => Kind::DuckDb,
                _ => continue,
            };
            self.clear(Tool { kind: Some(kind), database: Some(value.clone()), ..tool.clone() }, path);
        }
        // And those that stand there in parts.
        let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (path, value) in all {
            let (group, name) = path.rsplit_once('.').unwrap_or(("", path));
            groups.entry(group.to_string()).or_default().entry(plain(name)).or_insert_with(|| asked(value));
        }
        for (path, own) in groups.iter().filter(|(p, _)| !whole.contains(*p)) {
            let words = |p: &str| p.to_lowercase().split(['.', '_', '-']).map(String::from).collect::<Vec<_>>();
            let named = words(path).iter().any(|w| ABOUT.contains(&w.as_str()));
            let of = |names: &[&str]| names.iter().find_map(|n| own.get(*n)).filter(|v| !v.is_empty() && *v != "null").cloned();
            let says = |g: &BTreeMap<String, String>| SAY_KIND.iter().find_map(|n| Kind::from_word(g.get(*n)?));
            let above = path.rsplit_once('.').map_or("", |p| p.0);
            let by_name = |p: &str| words(p).iter().rev().find_map(|w| Kind::from_word(w).filter(|_| ABOUT.contains(&w.as_str())));
            let kind = says(own).or_else(|| by_name(path)).or_else(|| groups.get(above).filter(|_| named).and_then(says));
            if kind.is_some_and(Kind::is_file) {
                let at = of(&["path", "file", "filename", "storage", "dbpath", "database", "dbname", "name"])
                    .filter(|f| !f.contains(":memory:"));
                if let Some(database) = at.filter(|_| named || path.is_empty()) {
                    self.clear(Tool { kind, database: Some(database), ..tool.clone() }, path);
                }
                continue;
            }
            let database = of(&["database", "dbname", "databasename", "name", "db"]);
            let Some(host) = of(&HOSTS) else { continue };
            let small = matches!(kind, Some(Kind::Redis | Kind::Mongo));
            if !named && says(own).is_none() || database.is_none() && !small {
                continue;
            }
            // `127.0.0.1:5432`
            let split = host.rsplit_once(':').filter(|(h, p)| !h.is_empty() && !h.contains(':') && p.bytes().all(|b| b.is_ascii_digit()));
            let (host, port) = split.map_or((host.clone(), of(&["port", "dbport"])), |(h, p)| (h.into(), Some(p.into())));
            let by_port =
                || [Kind::Postgres, Kind::MySql, Kind::SqlServer].into_iter().find(|k| port.as_deref() == Some(&k.port().to_string()));
            let kind = kind.or_else(by_port).unwrap_or(Kind::Unknown);
            let user = of(&["user", "username", "dbuser"]);
            let password = of(&["password", "passwd", "pass", "dbpassword"]);
            let stage = tool.stage.clone().or(stage_of(path).map(String::from));
            self.clear(Tool { kind: Some(kind), host: Some(host), port, database, user, password, stage, ..tool.clone() }, path);
        }
        // Names that say all of it, one beside the other: `db_host`, `redis_port`.
        let mut beside: BTreeMap<&str, Vec<&(String, String)>> = BTreeMap::new();
        for one in all {
            beside.entry(one.0.rsplit_once('.').map_or("", |p| p.0)).or_default().push(one);
        }
        for path in groups.keys().filter(|p| !whole.contains(*p)) {
            let own = beside.get(path.as_str()).into_iter().flatten().copied();
            let known = |n: &str| self.variable(dir, n, tool.stage.as_deref());
            let vars: Vars = own
                .map(|(p, v)| (upper(p.rsplit('.').next().unwrap_or(p)), fill(&asked(v), &known)))
                .filter(|(_, v)| !v.contains('$'))
                .collect();
            // `host` alone was looked at above, together with its section.
            let says = |n: &str, a: &Address| !["HOST", "HOSTNAME", "SERVER"].contains(&n) && !matches!(a.at, At::Unclear(_));
            let found: Vec<_> = databases_in(&vars).into_iter().filter(|(n, a)| says(n, a)).collect();
            for (name, a) in found {
                self.add(a, file.into(), &name.to_lowercase(), tool.stage.as_deref().and_then(stage_of));
            }
        }
    }
    /// The same as `tool`, but only if it leads somewhere. What is filled in by a program of the project's own says nothing.
    /// Notes that a file connects to something that can't be read.
    pub(crate) fn doubt(&mut self, file: &str) {
        let text = format!("The code in {file} says where its database is, and Rowcomb doesn't run that");
        if !self.doubts.contains(&text) && self.doubts.len() < 20 {
            self.doubts.push(text);
        }
    }
    pub(crate) fn clear(&mut self, tool: Tool, name: &str) {
        let dir = tool.file.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        let leads = tool.address(&|n| self.variable(&dir, n, tool.stage.as_deref()));
        // With a name of its own, it is worth to be shown although nobody can say where it is.
        let named = |a: &Address| !a.database.is_empty() && !tool.database.as_deref().unwrap_or("").contains("${");
        let open = |a: &Address| matches!(a.at, At::Unclear(_)) && !named(a) || a.shown().contains(['$', '{', '%']);
        match leads {
            Some(a) if !open(&a) => self.tool(tool, name),
            // Nothing that could be shown, but the guard has to know that there is something.
            Some(a) if matches!(a.at, At::Unclear(_)) && !a.kind.is_file() && a.kind != Kind::Redis => self.doubt(&tool.file),
            _ => {}
        }
    }

    /// Settings in XML: addresses in the text of a part or in one of its values, and what .NET calls a connection string.
    fn xml(&mut self, file: &str, text: &str) {
        let stage = file.rsplit('/').next().and_then(stage_of).map(String::from);
        let tool = Tool { tool: "settings", file: file.into(), stage, ..Tool::default() };
        let mut parts = text.split("<!--");
        let first = parts.next().unwrap_or("").to_string();
        let text = parts.fold(first, |all, p| all + p.split_once("-->").map_or("", |r| r.1));
        // `${db.host:localhost}`: other files say what that is.
        let open = |v: &str| {
            let mut parts = v.split("${");
            let first = parts.next().unwrap_or("").to_string();
            parts.fold(first, |all, p| all + "${}" + p.split_once('}').map_or("", |r| r.1))
        };
        for value in text.split(['"', '\'', '<', '>']) {
            let value = open(&value.trim().replace("&amp;", "&"));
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
        // `define( 'DB_HOST', … )`, `Define ("DB_HOST", …)`
        let starts: Vec<usize> = text.to_ascii_lowercase().match_indices("define").map(|(i, w)| i + w.len()).take(500).collect();
        let all_of = |name: &str| {
            let value = |i: &usize| {
                let inside = text[*i..].trim_start().strip_prefix('(')?.trim_start();
                let rest = inside.strip_prefix(['\'', '"'])?.strip_prefix(name)?.strip_prefix(['\'', '"'])?;
                let code = rest.trim_start().strip_prefix(',')?.split([';', '\n']).next()?.trim();
                let known = code_value(code.trim_end_matches(')')).or_else(|| code_value(code.strip_suffix(')')?));
                Some(known.unwrap_or(UNREAD.into()))
            };
            let mut all: Vec<String> = starts.iter().filter_map(value).collect();
            all.dedup();
            all
        };
        let of = |name: &str| all_of(name).into_iter().find(|v| !v.is_empty() && v != UNREAD);
        // As it comes, before somebody has filled it in.
        if of("DB_NAME").is_some_and(|n| n == "database_name_here") {
            return;
        }
        let database = of("DB_NAME").unwrap_or_default();
        let mut hosts = all_of("DB_HOST");
        // Another file can have said it before: `require 'local.php'`, `defined('DB_HOST') || define(…)`.
        let elsewhere =
            text.lines().any(|l| (l.contains("require") || l.contains("include")) && l.contains(".php") && !l.contains("wp-settings.php"));
        if hosts.is_empty() && (text.contains("DB_HOST") || elsewhere || !database.is_empty()) {
            hosts.push(if text.contains("DB_HOST") || elsewhere { UNREAD.into() } else { "localhost".into() });
        } else if text.contains("defined") && elsewhere && !hosts.iter().any(|h| h == UNREAD) {
            hosts.push(UNREAD.into());
        }
        for host in hosts {
            // `localhost:3307`, or the path of a socket behind the colon.
            let (host, port) =
                host.split_once(':').filter(|h| !h.0.contains('$')).map_or((host.clone(), None), |(h, p)| (h.into(), Some(p.to_string())));
            let port = port.filter(|p| p.bytes().all(|b| b.is_ascii_digit()));
            let (user, password) = (of("DB_USER"), of("DB_PASSWORD"));
            let (kind, host, database) = (Some(Kind::MySql), Some(host), Some(database.clone()));
            self.tool(
                Tool { tool: "wordpress", file: file.into(), kind, host, port, database, user, password, ..Tool::default() },
                "DB_NAME",
            );
        }
    }

    /// What `supabase start` runs on this computer. Its login and its password are always the same.
    pub(crate) fn supabase(&mut self, file: &str, text: &str) {
        let all = sections(text);
        let port = all.iter().find(|(k, _)| k == "db.port").map_or("54322", |(_, v)| v);
        let url = format!("postgresql://postgres:postgres@127.0.0.1:{port}/postgres");
        self.tool(Tool { tool: "supabase", file: file.into(), url: Some(url), ..Tool::default() }, "db.port");
    }
}

/// How settings call the place.
pub(crate) const HOSTS: [&str; 6] = ["host", "hostname", "dbhost", "server", "address", "addr"];
/// `DB_HOST` and `dbHost` as `dbhost`.
pub(crate) fn plain(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}
/// `databaseUrl` as `DATABASE_URL`.
pub(crate) fn upper(name: &str) -> String {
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
        let inside = value.trim().strip_prefix("{{").and_then(|v| v.strip_suffix("}}")).unwrap_or(value);
        let inside = inside.split('|').next().unwrap_or("").replace("env_var(", "getenv(");
        return code_value(&inside).unwrap_or(UNREAD.into());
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
