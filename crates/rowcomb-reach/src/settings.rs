//! Settings that belong to no known tool: files of a project's own in TOML, INI, YAML or JSON, and addresses that stand in its code. They are
//! only read where their names say that they are settings, because an address in a test or in a text for people leads nowhere.
use crate::{
    address::{Address, Kind},
    project::{Project, Tool, stage_of, without_comments},
    text::{ASKS, Node, code_value, in_code, yaml},
};
use std::collections::BTreeMap;

type Pairs = Vec<(String, String)>;

/// Words in the path of a setting that say that it is about a database.
const ABOUT: [&str; 22] = [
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
    "mssql",
];
const SCHEMES: [&str; 14] = [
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
];

/// Folders that hold tests, examples and texts for people.
fn is_aside(file: &str) -> bool {
    let aside = ["test", "tests", "__tests__", "spec", "specs", "e2e", "example", "examples", "docs", "doc", "samples", "locales", "i18n"];
    let (folders, name) = file.rsplit_once('/').unwrap_or(("", file));
    let part = |w: &str| name.to_lowercase().split('.').any(|p| p == w);
    folders.split('/').any(|d| aside.contains(&d.to_lowercase().as_str()))
        || ["example", "sample", "template", "dist", "test", "spec", "d", "stories", "schema", "defaults"].iter().any(|w| part(w))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Shape {
    Sections,
    Yaml,
    Json,
    Code,
}
/// Whether a file with this path holds settings, and in which shape.
pub(crate) fn shape(file: &str) -> Option<Shape> {
    if is_aside(file) {
        return None;
    }
    let (folders, name) = file.rsplit_once('/').unwrap_or(("", file));
    let name = name.to_lowercase();
    let (stem, end) = name.rsplit_once('.')?;
    let first = stem.split('.').next().unwrap_or(stem);
    let folder = folders.rsplit('/').next().unwrap_or("").to_lowercase();
    let in_folder = ["config", "configs", "conf", "etc", "settings", "cfg"].contains(&folder.as_str());
    let shape = match end {
        "toml" | "ini" | "cfg" | "conf" => Shape::Sections,
        "yaml" | "yml" => Shape::Yaml,
        "json" => Shape::Json,
        "ts" | "js" | "mjs" | "cjs" | "mts" | "cts" | "py" | "php" | "rb" | "go" | "rs" | "java" | "kt" => Shape::Code,
        _ => return None,
    };
    let usual = [
        "config",
        "settings",
        "database",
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
    ];
    if shape != Shape::Code {
        return (in_folder || usual.contains(&first) || first.contains("config")).then_some(shape);
    }
    let about =
        ["config", "database", "datasource", "data-source", "data_source", "settings", "connection", "sequelize", "mongoose", "orm"];
    // Small projects often have everything in one file near the top.
    let small = folders.matches('/').count() == 0
        && ["app", "server", "index", "main", "__init__"].contains(&first)
        && (folders.is_empty() || ["src", "app", "server", "api", "backend"].contains(&folders));
    let named = about.iter().any(|w| first.contains(w)) || ["db", "mongo", "mongodb", "redis", "env", "connect"].contains(&first);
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
    let host = address.split("://").nth(1).unwrap_or("").rsplit('@').next().unwrap_or("").split([':', '/', '?']).next().unwrap_or("");
    address.contains(['<', '>', '*', ' '])
        || address.contains("...")
        || ["host", "hostname", "server", "your-host", "example.com", ""].contains(&host) && !address.starts_with("sqlite")
}

impl Project {
    /// Settings that a project has given a shape of its own.
    pub(crate) fn own_settings(&mut self, file: &str, text: &str, shape: Shape) {
        let all = match shape {
            Shape::Code => return self.own_code(file, text),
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
        let stem = file.rsplit('/').next().unwrap_or(file);
        let stage = stem.split('.').rev().skip(1).chain([stem]).find_map(stage_of).map(String::from);
        let tool = Tool { tool: "settings", file: file.into(), stage, ..Tool::default() };

        // Whole addresses, whatever they are called.
        let mut whole = vec![];
        for (path, value) in &all {
            let value = asked(value);
            let is_one = SCHEMES.iter().any(|s| value.contains(s)) || value.starts_with("jdbc:");
            if is_one && !is_for_people(value.split(":-").last().unwrap_or("").trim_end_matches('}')) {
                self.tool(Tool { url: Some(value), ..tool.clone() }, path);
                whole.push(path.rsplit_once('.').map_or("", |p| p.0).to_string());
            } else if ["dsn", "connection", "connectionstring", "datasourcename"].iter().any(|e| plain(path).ends_with(e))
                && let Some(a) = without_scheme(&value)
            {
                self.add(a, file.into(), path, tool.stage.as_deref().and_then(stage_of));
                whole.push(path.rsplit_once('.').map_or("", |p| p.0).to_string());
            }
        }
        // And those that stand there in parts.
        let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (path, value) in &all {
            let (group, name) = path.rsplit_once('.').unwrap_or(("", path));
            groups.entry(group.to_string()).or_default().entry(plain(name)).or_insert_with(|| asked(value));
        }
        for (path, own) in groups.iter().filter(|(p, _)| !whole.contains(p)) {
            let words = |p: &str| p.to_lowercase().split(['.', '_', '-']).map(String::from).collect::<Vec<_>>();
            let named = words(path).iter().any(|w| ABOUT.contains(&w.as_str()));
            let of = |names: &[&str]| names.iter().find_map(|n| own.get(*n)).filter(|v| !v.is_empty() && *v != "null").cloned();
            let says = |g: &BTreeMap<String, String>| {
                let all = ["type", "dbtype", "driver", "dialect", "client", "engine", "adapter", "provider", "backend", "vendor", "scheme"];
                all.iter().find_map(|n| Kind::from_word(g.get(*n)?))
            };
            let above = path.rsplit_once('.').map_or("", |p| p.0);
            let by_name = |p: &str| words(p).iter().rev().find_map(|w| Kind::from_word(w).filter(|_| ABOUT.contains(&w.as_str())));
            let kind = says(own).or_else(|| by_name(path)).or_else(|| groups.get(above).filter(|_| named).and_then(says));
            if kind == Some(Kind::Sqlite) {
                let at = of(&["path", "file", "filename", "storage", "dbpath", "database", "dbname", "name"])
                    .filter(|f| !f.contains(":memory:"));
                if let Some(database) = at.filter(|_| named || path.is_empty()) {
                    self.tool(Tool { kind, database: Some(database), ..tool.clone() }, path);
                }
                continue;
            }
            let database = of(&["database", "dbname", "databasename", "name", "db"]);
            let Some(host) = of(&["host", "hostname", "dbhost", "server", "address", "addr"]) else { continue };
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
            self.tool(Tool { kind: Some(kind), host: Some(host), port, database, user, password, ..tool.clone() }, path);
        }
    }

    /// Addresses in code that sets up a database. A variable that the code asks for first counts more than the address behind it.
    fn own_code(&mut self, file: &str, text: &str) {
        let marks = if file.ends_with(".py") || file.ends_with(".rb") { "#" } else { "//" };
        let text = &without_comments(text, marks);
        let tool = Tool { tool: "settings", file: file.into(), ..Tool::default() };
        let mut found = false;
        let mut starts: Vec<usize> = SCHEMES.iter().flat_map(|s| text.match_indices(s).map(|(i, _)| i)).collect();
        starts.sort();
        starts.dedup();
        for i in starts {
            let Some(quote) = text[..i].chars().next_back().filter(|c| ['"', '\'', '`'].contains(c)) else { continue };
            let Some(literal) = text[i..].split(quote).next().filter(|l| !is_for_people(l)) else { continue };
            let mut from = i.saturating_sub(160);
            while !text.is_char_boundary(from) {
                from += 1;
            }
            let before = text[from..i].rsplit([';', '}']).next().unwrap_or("");
            let asks = ASKS.iter().filter_map(|a| before.rfind(a)).max().filter(|_| before.matches('\n').count() < 4);
            let end = i + literal.len() + 1;
            let url = match asks {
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
                    Some(if own.len() > 3 { format!("${{{}:-{literal}}}", upper(own)) } else { literal.to_string() })
                }
            };
            // What only the running program knows, such as `${host}`.
            let known = |u: &String| u.contains("://") && !u.split("${").skip(1).any(|v| v.starts_with(|c: char| !c.is_ascii_uppercase()));
            if let Some(url) = url.filter(known) {
                self.tool(Tool { url: Some(url), ..tool.clone() }, "address");
                found = true;
            }
        }
        if found {
            return;
        }
        for quoted in text.split(['"', '`', '\'']).skip(1).step_by(2).filter(|t| t.contains("dbname=") || t.contains("@tcp(")) {
            if !quoted.contains(['%', '$', '{'])
                && let Some(a) = without_scheme(quoted)
            {
                self.add(a, file.into(), "address", None);
                found = true;
            }
        }
        // `{ type: "postgres", host: "localhost", database: "orchard" }`
        let kind = ["type", "dialect", "client", "driver"].iter().find_map(|n| Kind::from_word(&in_code(text, n)?));
        let small =
            file.rsplit('/').next().is_some_and(|n| ["app.", "server.", "index.", "main.", "__init__."].iter().any(|s| n.starts_with(s)));
        if let Some(kind) = kind.filter(|_| !found && !small) {
            let of = |names: &[&str]| names.iter().find_map(|n| in_code(text, n)).filter(|v| !v.is_empty());
            let given = text.split_once("new Sequelize(").and_then(|(_, t)| code_value(t.split(',').next()?));
            let database = if kind == Kind::Sqlite { of(&["database", "storage", "filename"]) } else { of(&["database"]).or(given) };
            let host = of(&["host"]).filter(|_| kind != Kind::Sqlite);
            if database.as_ref().is_some_and(|d| !d.contains(":memory:")) {
                let (user, password) = (of(&["username", "user"]), of(&["password"]));
                let host = host.or((kind != Kind::Sqlite).then(|| "localhost".into()));
                self.tool(Tool { kind: Some(kind), host, port: of(&["port"]), database, user, password, ..tool }, "database");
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
