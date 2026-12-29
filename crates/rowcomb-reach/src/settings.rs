//! Settings that belong to no known tool: files of a project's own in TOML, INI, YAML or JSON, and addresses that stand in its code. They are
//! only read where their names say that they are settings, because an address in a test or in a text for people leads nowhere.
use crate::{
    address::{Address, At, Kind},
    project::{Project, Tool, braces, databases_in, stage_of, without_comments},
    text::{ASKS, Node, Vars, code_value, fill, in_code, without_texts, written_in_code, yaml},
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
const SCHEMES: [&str; 15] = [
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
        // Looser kinds of JSON. Only what stands there as a whole address is read.
        "hjson" | "json5" | "jsonc" => Shape::Code,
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
    let deep = folders.matches('/').count();
    // Deeper down, a file with such a name belongs to a library, or is about databases in general.
    let near = deep == 0 || deep == 1 && ["lib", "db", "server", "utils", "database"].contains(&folder.as_str());
    let short = ["db", "mongo", "mongodb", "redis", "env", "connect"].contains(&first) && near;
    let loose = ["hjson", "json5", "jsonc"].contains(&end) && (in_folder || folder == "docker" || usual.contains(&first));
    let named = about.iter().any(|w| first.contains(w)) || short || loose || in_folder;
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

/// A setting in code whose value stands there: a text, a number, or a variable with or without one behind it. What a schema says about a
/// setting, as in `database: { type: "string" }`, is no value.
fn plain_in(code: &str, name: &str) -> Option<String> {
    code.match_indices(name).find_map(|(i, _)| {
        if code[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }
        let after = code[i + name.len()..].trim_start_matches(['"', '\'']).trim_start();
        let value = after.strip_prefix(':').or(after.strip_prefix('='))?.trim_start();
        let is_one = value.starts_with(['"', '\'', '`'])
            || value.starts_with(|c: char| c.is_ascii_digit())
            || ASKS.iter().any(|a| value.starts_with(a));
        if is_one { in_code(&code[i..], name) } else { None }
    })
}
/// The kind of database that code names in a setting, and where that stands.
fn kind_in(text: &str) -> Option<(Kind, usize)> {
    ["type", "dialect", "client", "driver"].iter().find_map(|n| {
        text.match_indices(n).find_map(|(i, _)| {
            let has_value = text[i + n.len()..].trim_start_matches(['"', '\'']).trim_start().starts_with([':', '=']);
            Some((Kind::from_word(&plain_in(&text[i..], n).filter(|_| has_value)?)?, i))
        })
    })
}
/// What stands in the same braces as this place.
fn around(text: &str, at: usize) -> Option<&str> {
    let mut deep = 0;
    let start = text[..at].char_indices().rev().find(|(_, c)| {
        deep += i32::from(*c == '}') - i32::from(*c == '{');
        deep < 0
    });
    braces(&text[start?.0..])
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
        || ["host", "hostname", "server", "your-host", "example.com", ""].contains(&host)
            && !address.starts_with("sqlite")
            && !address.starts_with("duckdb")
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
        let dir = file.rsplit_once('/').map_or("", |f| f.0);

        // Whole addresses, whatever they are called.
        let mut whole = vec![];
        for (path, value) in &all {
            let value = asked(value);
            let is_one = SCHEMES.iter().any(|s| value.contains(s)) || value.starts_with("jdbc:");
            if is_one && !is_for_people(value.split(":-").last().unwrap_or("").trim_end_matches('}')) {
                let stage = tool.stage.clone().or(stage_of(path).map(String::from));
                self.clear(Tool { url: Some(value), stage, ..tool.clone() }, path);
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
            if kind.is_some_and(Kind::is_file) {
                let at = of(&["path", "file", "filename", "storage", "dbpath", "database", "dbname", "name"])
                    .filter(|f| !f.contains(":memory:"));
                if let Some(database) = at.filter(|_| named || path.is_empty()) {
                    self.clear(Tool { kind, database: Some(database), ..tool.clone() }, path);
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
            let stage = tool.stage.clone().or(stage_of(path).map(String::from));
            self.clear(Tool { kind: Some(kind), host: Some(host), port, database, user, password, stage, ..tool.clone() }, path);
        }
        // Names that say all of it, one beside the other: `db_host`, `redis_port`.
        for path in groups.keys().filter(|p| !whole.contains(p)) {
            let own = all.iter().filter(|(p, _)| p.rsplit_once('.').map_or("", |p| p.0) == path.as_str());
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
        let marks = if [".py", ".rb", ".hjson"].iter().any(|e| file.ends_with(e)) { "#" } else { "//" };
        let text = &without_texts(text, marks);
        let tool = Tool { tool: "settings", file: file.into(), ..Tool::default() };
        let mut found = false;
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
                self.clear(Tool { url: Some(url), ..tool.clone() }, "address");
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
        let small =
            file.rsplit('/').next().is_some_and(|n| ["app.", "server.", "index.", "main.", "__init__."].iter().any(|s| n.starts_with(s)));
        let Some((kind, at)) = kind_in(text).filter(|_| !found && !small) else { return };
        // The web server beside it has a host as well.
        let own = around(text, at).filter(|b| ["database", "storage", "filename"].iter().any(|n| written_in_code(b, n).is_some()));
        let of = |names: &[&str]| names.iter().find_map(|n| plain_in(own.unwrap_or(text), n)).filter(|v| !v.is_empty());
        let given = text.split_once("new Sequelize(").and_then(|(_, t)| code_value(t.split(',').next()?));
        let database = if kind.is_file() { of(&["database", "storage", "filename"]) } else { of(&["database"]).or(given) };
        if database.as_ref().is_none_or(|d| d.contains(":memory:")) {
            return;
        }
        // One that is said, but not in a way that can be read, isn't this computer.
        let is_said = written_in_code(own.unwrap_or(text), "host").is_some_and(|w| !["", "undefined", "null", "None"].contains(&w.trim()));
        let host = of(&["host"]).or(is_said.then(|| "${}".into())).or(Some("localhost".into())).filter(|_| !kind.is_file());
        let (user, password) = (of(&["username", "user"]), of(&["password"]));
        self.clear(Tool { kind: Some(kind), host, port: of(&["port"]), database, user, password, ..tool }, "database");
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
