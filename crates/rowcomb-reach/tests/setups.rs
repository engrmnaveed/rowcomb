//! What is found in the usual setups, and what is said about places that only the project's own code knows.
use rowcomb_reach::{
    Reach,
    labels::{Label, Labels},
    listening::{Listener, Listening},
};
use std::fs;

struct Nobody;
impl Listening for Nobody {
    fn who(&self, _: u16) -> Listener {
        Listener::Nobody
    }
}

/// Every database with its label, in a project that consists of these files.
fn look(files: &[(&str, &str)]) -> Vec<(String, Option<Label>)> {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let r = Reach::look(dir.path(), &Default::default(), Labels::default(), &[], &[], &Nobody);
    r.databases.iter().map(|d| (d.address.shown(), d.label)).collect()
}

/// The same address in other words.
fn plain(address: &str) -> String {
    let a = address.replace("127.0.0.1", "localhost");
    let a = a.strip_suffix("/0").filter(|_| a.starts_with("redis:")).unwrap_or(&a);
    a.trim_end_matches('/').to_string()
}

#[test]
fn the_usual_setups_are_understood() {
    // Git on Windows can give the lines another end.
    let all = include_str!("setups.txt").replace("\r\n", "\n");
    let (mut wrong, mut count) = (vec![], 0);
    for setup in all.split("\n=== ").skip(1) {
        let mut parts = setup.split("\n--- ");
        let (name, want) = parts.next().unwrap().split_once("\nwants ").unwrap();
        let files: Vec<(&str, &str)> = parts.map(|p| p.split_once('\n').unwrap()).collect();
        let mut want: Vec<String> = want.split_whitespace().map(plain).collect();
        let mut got: Vec<String> = look(&files).iter().map(|f| plain(&f.0)).collect();
        want.sort();
        got.sort();
        count += 1;
        if want != got {
            wrong.push(format!("{name}: wanted {want:?}, got {got:?}"));
        }
    }
    assert!(count > 80, "{count}");
    assert!(wrong.is_empty(), "{} of {count}:\n{}", wrong.len(), wrong.join("\n"));
}

/// Where the code works out a place by itself, or takes it from elsewhere, nobody can say that it is this computer. Also not in a file whose
/// name says that it is for development.
#[test]
fn a_place_that_only_the_code_knows_is_never_this_computer() {
    let object = |settings: &str| format!("export default {{ type: 'postgres', {settings}, username: 'ann', database: 'orchard' }};\n");
    let pool = |before: &str, inside: &str| format!("import {{ Pool }} from 'pg';\n{before}\nexport const pool = new Pool({inside});\n");
    let mut cases: Vec<(String, String)> = vec![];
    for file in ["src/config/database.ts", "config/local.ts", "config/development.ts", "config/database.test.ts"] {
        let mut add = |text: String| cases.push((file.to_string(), text));
        for host in [
            "hostOf(region)",
            "'db-' + region",
            "places.main",
            "process.env.DB_HOST",
            "isDev ? hostOf(region) : 'db.orchard.example'",
            "config.get('database.host')",
            "hosts.get('ORCHARD', 'localhost')",
        ] {
            add(object(&format!("host: {host}, port: 5432")));
        }
        for settings in ["host: 'localhost', port: portOf(region)", "...rest", "host, port", "url: urlOf(region), host: 'localhost'"] {
            add(object(settings));
        }
        add(format!("const web = {{ host: 'localhost', port: 80 }};\n{}", object("host")));
        add(format!("const host = 'localhost';\n{}", object("host: far.host")));
        add(pool("", "whole, { user: 'ann', database: 'orchard' }"));
        add("import { Pool } from 'pg';\nfunction open(host = 'localhost') { return new Pool({ host, user: 'ann', database: 'orchard' }); }\n".into());
        add("import { Pool } from 'pg';\nconst open = (host = 'localhost') => new Pool({ host, user: 'ann', database: 'orchard' });\n"
            .into());
    }
    for (file, text) in [
        ("config.py", "import psycopg2\nconn = psycopg2.connect(**config, user='ann', dbname='orchard')\n"),
        ("app/settings.py", "import psycopg2\nDB_HOST = 'localhost'\nDB_PORT = port_of(region)\nDB_USER = 'ann'\nDB_NAME = 'orchard'\n"),
        ("config/db.php", "<?php\nreturn array_merge($base, ['driver' => 'mysql', 'username' => 'ann', 'database' => 'orchard']);\n"),
    ] {
        cases.push((file.into(), text.into()));
    }
    // And for the tools whose settings have a reader of their own.
    for (host, port, ruby_host, ruby_port) in [
        ("host_of(region)", "5432", "<%= host_of(region) %>", "5432"),
        ("'localhost'", "port_of(region)", "localhost", "<%= port_of(region) %>"),
    ] {
        let elixir = host.replace('\'', "\"");
        for (file, text) in [
            (
                "knexfile.js",
                format!(
                    "module.exports = {{ development: {{ client: 'pg', connection: {{ host: {host}, port: {port}, user: 'ann', database: 'orchard' }} }} }};\n"
                ),
            ),
            (
                "drizzle.config.ts",
                format!(
                    "export default defineConfig({{ dialect: 'postgresql', dbCredentials: {{ host: {host}, port: {port}, database: 'orchard' }} }});\n"
                ),
            ),
            (
                "site/settings.py",
                format!(
                    "DATABASES = {{'default': {{'ENGINE': 'django.db.backends.postgresql', 'NAME': 'orchard', 'HOST': {host}, 'PORT': {port}}}}}\n"
                ),
            ),
            (
                "config/database.yml",
                format!("development:\n  adapter: postgresql\n  database: orchard\n  host: {ruby_host}\n  port: {ruby_port}\n"),
            ),
            (
                "config/dev.exs",
                format!("import Config\nconfig :orchard, Orchard.Repo,\n  hostname: {elixir},\n  port: {port},\n  database: \"orchard\"\n"),
            ),
        ] {
            cases.push((file.into(), text));
        }
    }
    for (file, text) in &cases {
        let found = look(&[(file, text)]);
        assert!(found.iter().all(|d| d.1 != Some(Label::Local)), "{file}: {found:?}\n{text}");
    }
    // Two places are two databases, and the one elsewhere isn't hidden behind the other.
    let later = "import { Pool } from 'pg';\nconst db = { host: 'localhost', user: 'ann', database: 'orchard' };\nif (isProd) db.host = 'db.orchard.example';\nexport const pool = new Pool(db);\n";
    let found = look(&[("src/config/database.ts", later)]);
    assert!(found.contains(&("postgresql://db.orchard.example:5432/orchard".into(), None)), "{found:?}");
    // Code alone never proves that a database is on this computer. An `.env` that names the same one does.
    let plain = "import { Pool } from 'pg';\nexport const pool = new Pool({ host: 'localhost', user: 'ann', database: 'orchard' });\n";
    let here = "postgresql://localhost:5432/orchard".to_string();
    assert_eq!(look(&[("src/config/database.ts", plain)]), [(here.clone(), None)]);
    let both = look(&[("src/config/database.ts", plain), (".env", "DATABASE_URL=postgres://ann@localhost:5432/orchard\n")]);
    assert_eq!(both, [(here, Some(Label::Local))]);
    // A port that is no usual one counts, also in Elixir.
    let elixir = "import Config\nconfig :orchard, Orchard.Repo,\n  hostname: \"localhost\",\n  port: 5433,\n  database: \"orchard\"\n";
    assert_eq!(look(&[("config/dev.exs", elixir)]), [("postgresql://localhost:5433/orchard".into(), Some(Label::Local))]);
}
