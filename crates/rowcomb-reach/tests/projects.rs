//! Made-up projects, as their frameworks lay them out, and what Rowcomb finds in them.
use rowcomb_reach::{
    Database, Reach, behind,
    labels::{Label, Labels, Said},
    listening::{Listener, Listening},
    text::Vars,
};
use std::{collections::BTreeMap, fs, path::Path};

/// Ports with somebody behind them. Everywhere else, nobody listens.
struct Ports(Vec<(u16, Listener)>);
impl Listening for Ports {
    fn who(&self, port: u16) -> Listener {
        self.0.iter().find(|p| p.0 == port).map_or(Listener::Nobody, |p| p.1.clone())
    }
}
fn postgres_on(port: u16) -> Ports {
    Ports(vec![(port, Listener::Database("postgres".into()))])
}

struct Orchard(tempfile::TempDir);
impl Orchard {
    fn new(files: &[(&str, &str)]) -> Orchard {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Orchard(dir)
    }
    fn look(&self, here: &Ports) -> Reach {
        self.look_with(here, &[], Labels::default())
    }
    fn look_with(&self, here: &Ports, shell: &[(&str, &str)], labels: Labels) -> Reach {
        let shell: Vars = shell.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Reach::look(self.0.path(), &shell, labels, &[], &[], here)
    }
}

/// Name, address and label of everything that was found, sorted by name.
fn all(r: &Reach) -> Vec<(String, String, &'static str)> {
    let mut all: Vec<_> = r.databases.iter().map(|d| (d.name.clone(), d.address.shown(), d.label.map_or("none", Label::word))).collect();
    all.sort();
    all
}
fn want(all: &[(&str, &str, &'static str)]) -> Vec<(String, String, &'static str)> {
    all.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), *c)).collect()
}
fn one<'a>(r: &'a Reach, name: &str) -> &'a Database {
    r.databases.iter().find(|d| d.name == name).unwrap_or_else(|| panic!("no {name} in {:?}", all(r)))
}

#[test]
fn a_node_project_with_several_env_files_and_compose() {
    let o = Orchard::new(&[
        (".env", "DATABASE_URL=\"postgresql://ann:s3cret@localhost:5433/orchard_dev?schema=public\"\nREDIS_URL=redis://localhost:6379\n"),
        (".env.production", "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n"),
        (".env.staging", "DATABASE_URL=postgres://ann:s3cret@staging-db.orchard.example/orchard\n"),
        (".env.example", "DATABASE_URL=postgres://user:password@nowhere.example/no\n"),
        (
            "docker-compose.yml",
            "services:\n  db:\n    image: postgres:${PG:-17}\n    ports: ['127.0.0.1:5433:5432']\n    environment:\n      POSTGRES_DB: orchard_dev\n      POSTGRES_PASSWORD: s3cret\n  cache:\n    image: docker.io/valkey/valkey:8\n    ports:\n      - target: 6379\n        published: 6379\n  admin:\n    image: dpage/pgadmin4\n  app:\n    build: .\n",
        ),
        (
            "prisma/schema.prisma",
            "// url = \"postgres://no.example/x\"\ngenerator client { provider = \"prisma-client\" }\ndatasource db {\n  provider = \"postgresql\"\n  url      = env(\"DATABASE_URL\")\n}\n",
        ),
        ("node_modules/x/.env", "DATABASE_URL=postgres://no.example/x\n"),
    ]);
    let r = o.look(&Ports(vec![(5433, Listener::Database("a container".into())), (6379, Listener::Database("a container".into()))]));
    assert_eq!(
        all(&r),
        want(&[
            ("cache", "redis://localhost:6379", "local"),
            ("orchard@db.orchard.example:5432", "postgresql://db.orchard.example:5432/orchard", "none"),
            ("orchard@staging-db.orchard.example:5432", "postgresql://staging-db.orchard.example:5432/orchard", "none"),
            ("orchard_dev", "postgresql://localhost:5433/orchard_dev", "local"),
        ])
    );
    let dev = one(&r, "orchard_dev");
    assert_eq!(dev.found, [(".env".into(), "DATABASE_URL".into()), ("docker-compose.yml".into(), "services.db".to_string())]);
    assert_eq!(one(&r, "orchard@db.orchard.example:5432").hint.as_deref(), Some("production"));
    assert_eq!(one(&r, "orchard@staging-db.orchard.example:5432").hint.as_deref(), Some("staging"));
    assert!(!format!("{:?}", r.databases).contains("s3cret"));
    let prisma = r.project.tools.iter().find(|t| t.tool == "prisma").unwrap();
    assert_eq!(prisma.url.as_deref(), Some("${DATABASE_URL}"));
}

#[test]
fn a_rails_project_has_a_database_for_each_environment() {
    let yml = "default: &default\n  adapter: postgresql\n  host: <%= ENV.fetch(\"DB_HOST\") { \"localhost\" } %>\n  pool: <%= ENV.fetch(\"MAX\") { 5 } %>\n\ndevelopment:\n  <<: *default\n  database: orchard_development\n\ntest:\n  <<: *default\n  database: orchard_test<%= ENV['N'] %>\n\nproduction:\n  primary:\n    <<: *default\n    host: db.orchard.example\n    database: orchard\n  cache:\n    adapter: sqlite3\n    database: storage/cache.sqlite3\n    url: <%= ENV['NOT_SET'] %>\n";
    let r = Orchard::new(&[("config/database.yml", yml)]).look(&postgres_on(5432));
    let found = all(&r);
    assert!(
        found.contains(&("orchard_development".into(), "postgresql://localhost:5432/orchard_development".into(), "local")),
        "{found:?}"
    );
    assert!(found.contains(&("orchard".into(), "postgresql://db.orchard.example:5432/orchard".into(), "none")), "{found:?}");
    let lite = "test:\n  primary:\n    adapter: sqlite3\n    database: db/test<%= ENV['N'] %>/primary.sqlite3\n";
    assert_eq!(all(&Orchard::new(&[("config/database.yml", lite)]).look(&Ports(vec![])))[0].1, "db/test/primary.sqlite3");
    let stages: Vec<_> = r.project.tools.iter().map(|t| t.stage.clone().unwrap()).collect();
    assert_eq!(stages, ["development", "test", "production", "production"]);
}

#[test]
fn other_frameworks() {
    type Found = [(&'static str, &'static str, &'static str)];
    let cases: [(&str, &str, &Found); 12] = [
        (
            ".env",
            "DB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3306\nDB_DATABASE=orchard\nDB_USERNAME=ann\nDB_PASSWORD=s3cret\nMAIL_HOST=mail.example\nREDIS_HOST=127.0.0.1\nREDIS_PORT=6379\n",
            &[("orchard", "mysql://127.0.0.1:3306/orchard", "local"), ("redis", "redis://127.0.0.1:6379", "local")],
        ),
        (
            "src/main/resources/application-prod.yml",
            "spring:\n  datasource:\n    url: jdbc:postgresql://${DB_HOST:db.orchard.example}:5432/orchard\n    username: ann\n",
            &[("orchard", "postgresql://db.orchard.example:5432/orchard", "none")],
        ),
        (
            "src/main/resources/application.properties",
            "spring.datasource.url=jdbc:mysql://localhost:3306/orchard?useSSL=false\n",
            &[("orchard", "mysql://localhost:3306/orchard", "local")],
        ),
        (
            "appsettings.json",
            "{ // the usual\n \"ConnectionStrings\": { \"Main\": \"Server=tcp:db.orchard.example,1433;Initial Catalog=orchard;User ID=ann;Password=s3cret\", \"Second\": \"Host=localhost;Database=other;Username=ann\" } }",
            &[("orchard", "sqlserver://db.orchard.example:1433/orchard", "none"), ("other", "postgresql://localhost:5432/other", "local")],
        ),
        (
            "orchard/settings.py",
            "# HOST = 'no.example'\nDATABASES = {\n    'default': {\n        'ENGINE': 'django.db.backends.postgresql',\n        'NAME': os.environ.get('DB_NAME', 'orchard'),\n        'HOST': os.environ.get('DB_HOST', 'localhost'),\n        'PORT': '5432',\n    }\n}\n",
            &[("orchard", "postgresql://localhost:5432/orchard", "local")],
        ),
        (
            "alembic.ini",
            "[alembic]\nsqlalchemy.url = postgresql+psycopg://ann:s3cret@localhost/orchard\n",
            &[("orchard", "postgresql://localhost:5432/orchard", "local")],
        ),
        (
            "drizzle.config.ts",
            "export default defineConfig({\n  dialect: 'postgresql',\n  dbCredentials: { host: process.env.DB_HOST ?? 'localhost', port: 5432, database: 'orchard' },\n});\n",
            &[("orchard", "postgresql://localhost:5432/orchard", "local")],
        ),
        (
            "config/config.json",
            r#"{"development": {"username": "root", "password": null, "database": "orchard_dev", "host": "127.0.0.1", "dialect": "mysql"}, "production": {"use_env_variable": "NOT_SET", "dialect": "mysql"}}"#,
            &[("orchard_dev", "mysql://127.0.0.1:3306/orchard_dev", "local")],
        ),
        (
            "config/dev.exs",
            "import Config\n\n# hostname: \"no.example\"\nconfig :orchard, Orchard.Repo,\n  username: \"ann\",\n  password: \"s3cret\",\n  hostname: \"localhost\",\n  database: \"orchard_dev\"\n\nconfig :orchard, OrchardWeb.Endpoint, http: [port: 4000], url: [host: \"no.example\"]\n",
            &[("orchard_dev", "postgresql://localhost:5432/orchard_dev", "local")],
        ),
        (
            "config/test.exs",
            "config :orchard, Orchard.Repo,\n  hostname: System.get_env(\"DB_HOST\") || \"localhost\",\n  database: \"orchard_test#{System.get_env(\"MIX_TEST_PARTITION\")}\"\n",
            &[("orchard_test", "postgresql://localhost:5432/orchard_test", "local")],
        ),
        (
            "config/runtime.exs",
            "if config_env() == :prod do\n  database_url =\n    System.get_env(\"DATABASE_URL\", \"ecto://ann:s3cret@db.orchard.example/orchard\")\n  config :orchard, Orchard.Repo,\n    url: database_url,\n    pool_size: 10\nend\n",
            &[("orchard", "postgresql://db.orchard.example:5432/orchard", "none")],
        ),
        (
            "knexfile.js",
            "module.exports = {\n  development: { client: 'better-sqlite3', connection: { filename: './dev.sqlite3' } },\n  production: { client: 'pg', connection: 'postgres://ann:s3cret@db.orchard.example/orchard' },\n};\n",
            &[("dev.sqlite3", "dev.sqlite3", "local"), ("orchard", "postgresql://db.orchard.example:5432/orchard", "none")],
        ),
    ];
    for (file, text, found) in cases {
        let r = Orchard::new(&[(file, text)]).look(&Ports(vec![]));
        let found: Vec<_> = found.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), *c)).collect();
        let got: Vec<_> = all(&r).into_iter().collect();
        assert_eq!(got.iter().map(|g| (g.0.clone(), g.1.clone(), g.2)).collect::<Vec<_>>(), found, "{file}");
    }
}

/// A place that only a variable knows is unclear as long as nobody has set it. It is never this computer because of that.
#[test]
fn a_host_that_nobody_has_said_is_no_label() {
    let rails = "default: &default\n  adapter: mysql2\ndevelopment:\n  <<: *default\n  database: orchard_dev\n  host: <%= ENV['DB_HOST'] %>\nproduction:\n  <<: *default\n  database: orchard\n  host: <%= ENV['DB_HOST'] %>\nstaging:\n  <<: *default\n  database: orchard_stage\n  url: <%= ENV['DATABASE_URL'] %>\n";
    let label = |files: &[(&str, &str)], name: &str| {
        let r = Orchard::new(files).look(&Ports(vec![]));
        let found = all(&r).into_iter().find(|d| d.0 == name).unwrap_or_else(|| panic!("{name} isn't in {:?}", all(&r)));
        found.2
    };
    let own = ("config/database.yml", rails);
    assert_eq!(label(&[own], "orchard"), "none");
    assert_eq!(label(&[own], "orchard_stage"), "none");
    assert_eq!(label(&[own], "orchard_dev"), "local");
    assert_eq!(label(&[own, (".env", "DB_HOST=127.0.0.1\n")], "orchard_dev"), "local");
    assert_eq!(label(&[own, (".env.production", "DB_HOST=db.orchard.example\n")], "orchard"), "none");
    let django =
        "DATABASES = {'default': {'ENGINE': 'django.db.backends.postgresql', 'NAME': 'orchard', 'HOST': os.environ.get('DB_HOST')}}\n";
    assert_eq!(label(&[("orchard/settings.py", django)], "orchard"), "none");
    assert_eq!(label(&[("orchard/settings.py", django), (".env", "DB_HOST=localhost\n")], "orchard"), "local");

    // In other words, and in other frameworks.
    let django = |host: &str| {
        format!(
            "DB_HOST = os.environ.get('DB_HOST', 'localhost')\nDATABASES = {{'default': {{'ENGINE': 'django.db.backends.postgresql', 'NAME': 'orchard'{host}}}}}\n"
        )
    };
    for (host, want) in [
        ("", "local"),
        (", 'HOST': ''", "local"),
        (", 'HOST': None", "local"),
        (", 'HOST': DB_HOST", "local"),
        (", 'HOST': PLACE", "none"),
        (", 'HOST': places.main()", "none"),
        (", 'HOST': os.environ['PLACE']", "none"),
    ] {
        assert_eq!(label(&[("orchard/settings.py", &django(host))], "orchard"), want, "{host}");
    }
    let phoenix =
        |place: &str| format!("import Config\nconfig :orchard, Orchard.Repo, {place}, database: \"orchard\", pool: \"localhost\"\n");
    for place in [
        "url: System.get_env(\"PLACE\")",
        "hostname: System.get_env(\"PLACE\")",
        "hostname: System.fetch_env!(\"PLACE\")",
        "url: System.get_env(\"PLACE\") || raise \"localhost is missing\"",
    ] {
        assert_eq!(label(&[("config/runtime.exs", &phoenix(place))], "orchard"), "none", "{place}");
    }
    assert_eq!(label(&[("config/dev.exs", &phoenix("hostname: System.get_env(\"PLACE\") || \"localhost\""))], "orchard"), "local");
    assert_eq!(label(&[("config/dev.exs", &phoenix("hostname: System.get_env(\"PLACE\", \"localhost\")"))], "orchard"), "local");
    // As `rails new` writes it: the comment says that a variable decides, and nothing else does.
    let new = "default: &default\n  adapter: postgresql\ndevelopment:\n  <<: *default\n  database: orchard_development\nproduction:\n  <<: *default\n  database: orchard_production\n  password: <%= ENV['ORCHARD_PASSWORD'] %>\n";
    assert_eq!(label(&[("config/database.yml", new)], "orchard_production"), "none");
    assert_eq!(label(&[("config/database.yml", new)], "orchard_development"), "local");
}

/// A file says itself which kind of database it holds, whatever it is called and whatever a setting takes it for.
#[test]
fn files_of_duckdb_are_told_apart() {
    let o = Orchard::new(&[
        (".env", "DATABASE_PATH=data/farm.db\nWAREHOUSE=duckdb:///data/later.duckdb\n"),
        ("config/config.yaml", "database:\n  type: duckdb\n  path: data/orchard.duckdb\n"),
    ]);
    let duckdb = [&[7; 8], b"DUCK".as_slice(), &[0; 200]].concat();
    std::fs::create_dir_all(o.0.path().join("data")).unwrap();
    for name in ["farm.db", "orchard.duckdb"] {
        std::fs::write(o.0.path().join("data").join(name), &duckdb).unwrap();
    }
    std::fs::write(o.0.path().join("data/notes.duckdb"), "no database, only a text with this name").unwrap();
    let r = o.look(&Ports(vec![]));
    let mut found: Vec<_> = r.databases.iter().map(|d| (d.name.as_str(), d.address.kind.word(), d.label.is_some())).collect();
    found.sort();
    assert_eq!(found, [("farm.db", "duckdb", true), ("later.duckdb", "duckdb", true), ("orchard.duckdb", "duckdb", true)]);
}

/// Windows lets nobody read a file that DuckDB writes to. It is still a database, and still found.
#[cfg(windows)]
#[test]
fn a_file_that_somebody_else_holds_is_found_by_its_name() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let o = Orchard::new(&[("orchard.duckdb", "held"), ("notes.db", "held")]);
    let hold = |name: &str| std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(o.0.path().join(name)).unwrap();
    let held = (hold("orchard.duckdb"), hold("notes.db"));
    let r = o.look(&Ports(vec![]));
    assert_eq!(r.databases.iter().map(|d| (d.name.as_str(), d.address.kind.word())).collect::<Vec<_>>(), [("orchard.duckdb", "duckdb")]);
    drop(held);
    assert!(o.look(&Ports(vec![])).databases.is_empty(), "now it can be seen that it is only a text");
}

/// Files that end in the middle, or that somebody has made to be slow.
#[test]
fn odd_files_are_read_to_their_end() {
    for text in [
        "const url = process.env.DATABASE_URL || 'postgres://localhost/orchard",
        "const url = `postgres://${process.env.DB_HOST}/orchard",
        "{ type: 'postgres', host: 'localhost', database: 'orchard",
    ] {
        Orchard::new(&[("src/config.ts", text)]).look(&Ports(vec![]));
    }
    let begin = std::time::Instant::now();
    let (engines, quotes, stars) =
        ("{".to_string() + &"ENGINE ".repeat(100_000), "\"/*".repeat(100_000), "/* a */\n".repeat(20_000) + &"x".repeat(700_000));
    Orchard::new(&[("orchard/settings.py", &engines), ("src/config.ts", &quotes), ("src/database.ts", &stars)]).look(&Ports(vec![]));
    // What once made a reader go back to the beginning again and again, or call itself too often.
    let many = |text: &str| text.repeat(300_000 / text.len());
    let import = "import mysql from 'mysql2';\n";
    Orchard::new(&[
        ("src/database.ts", &format!("{import}{}{{ host: 1 }}", many("else "))),
        ("config/database.ts", &format!("{import}x = 1{}", many("\n"))),
        ("src/config/database.ts", &format!("{import}x={}", many("f()+"))),
        ("src/main/resources/beans.xml", &many("<!-- a tree -->\n<bean/>\n")),
        (".env", &format!("A='\n{}", many("x\n"))),
        ("config/app.env", &format!("A='\n{}", many("A=1\n"))),
        ("config/dev.exs", &many("config :o, O.Repo, hostname: h, url: u, port: p, database: d\n")),
        ("site/settings.py", &many("env.db(a)\n")),
        ("knexfile.js", &format!("module.exports = {{ development: {{ {} }} }}", many("connectionString: f((,"))),
    ])
    .look(&Ports(vec![]));
    assert!(begin.elapsed().as_secs() < 20, "{:?}", begin.elapsed());
}

/// Settings that a project has given a shape of its own, and what looks like some and is none.
#[test]
fn settings_of_no_tool_in_particular() {
    type Found = [(&'static str, &'static str, &'static str)];
    let local: &Found = &[("orchard", "postgresql://localhost:5432/orchard", "local")];
    let mysql: &Found = &[("orchard", "mysql://localhost:3306/orchard", "local")];
    // Code can lead somewhere else while it runs. So what only code says is listed, and gets no label by itself.
    let by_code: &Found = &[("orchard", "postgresql://localhost:5432/orchard", "none")];
    let cases: &[(&str, &str, &Found)] = &[
        (
            "wp-config.php",
            "<?php\ndefine( 'DB_NAME', 'orchard' );\n/** login */\ndefine( \"DB_USER\", 'ann' );\ndefine( 'DB_PASSWORD', 's3cret' );\ndefine( 'DB_HOST', 'localhost' );\n",
            mysql,
        ),
        (
            "site/wp-config.php",
            "define('DB_NAME', getenv('NOT_SET') ?: 'orchard');\ndefine('DB_HOST', 'db.orchard.example:3307');\n",
            &[("orchard", "mysql://db.orchard.example:3307/orchard", "none")],
        ),
        ("wp-config.php", "define( 'DB_NAME', 'database_name_here' );\ndefine( 'DB_HOST', 'localhost' );\n", &[]),
        (
            "supabase/config.toml",
            "project_id = \"orchard\"\n[api]\nport = 54321\n[db]\nport = 54399\nshadow_port = 54320\n",
            &[("postgres", "postgresql://127.0.0.1:54399/postgres", "local")],
        ),
        (
            "config.toml",
            "# host = \"no.example\"\n[server]\nhost = \"0.0.0.0\"\nport = 9000\n[db]\nhost = \"localhost\" # here\nport = 5432\nuser = \"ann\"\npassword = \"s3cret\"\ndatabase = \"orchard\"\n",
            local,
        ),
        (
            "custom/conf/app.ini",
            "[database]\nDB_TYPE = mysql\nHOST = localhost:3306\nNAME = orchard\nUSER = ann\nPASSWD = `s3cret`\n[mailer]\nHOST = mail.example\n",
            mysql,
        ),
        (
            "config.production.json",
            r#"{"url": "https://orchard.example", "database": {"client": "mysql2", "connection": {"host": "db.orchard.example", "user": "ann", "password": "s3cret", "database": "orchard"}}}"#,
            &[("orchard", "mysql://db.orchard.example:3306/orchard", "none")],
        ),
        (
            "config.development.json",
            r#"{"database": {"client": "sqlite3", "connection": {"filename": "content/data/orchard.db"}}}"#,
            &[("orchard.db", "content/data/orchard.db", "local")],
        ),
        (
            "config/development.yaml",
            "database:\n  uri: '{{ get_env(name=\"NOT_SET\", default=\"postgres://ann:s3cret@localhost:5432/orchard\") }}'\n  connect_timeout: 500\n",
            local,
        ),
        (
            "config/default.json",
            r#"{"db": {"host": "localhost", "port": 5432, "name": "orchard"}, "mail": {"host": "mail.example", "name": "x"}}"#,
            local,
        ),
        (
            "src/data-source.ts",
            "// host: 'no.example'\nexport const AppDataSource = new DataSource({\n  type: 'postgres',\n  host: process.env.DB_HOST || 'localhost',\n  port: 5432,\n  username: 'ann',\n  database: 'orchard',\n});\n",
            by_code,
        ),
        (
            "app/config.py",
            "import os\nclass Settings(BaseSettings):\n    app_name: str = 'orchard'\n    database_url: str = \"postgresql+asyncpg://ann:s3cret@localhost:5432/orchard\"\n",
            by_code,
        ),
        (
            "app.py",
            "app = Flask(__name__)\napp.config['SQLALCHEMY_DATABASE_URI'] = os.environ.get(\n    'NOT_SET', 'postgresql://localhost/orchard')\n",
            by_code,
        ),
        ("config/database.go", "dsn := \"host=localhost user=ann password=s3cret dbname=orchard port=5432 sslmode=disable\"\n", by_code),
        (
            "db.go",
            "db, err := sql.Open(\"mysql\", \"ann:s3cret@tcp(localhost:3306)/orchard?parseTime=true\")\n",
            &[("orchard", "mysql://localhost:3306/orchard", "none")],
        ),
        (
            "src/db.js",
            "const url = process.env.MONGO_URL ?? 'mongodb://localhost:27017/orchard';\nmongoose.connect(url);\n",
            &[("orchard", "mongodb://localhost:27017/orchard", "none")],
        ),
        ("config/global_settings.yml", "db_host: localhost\ndb_name: orchard\ndb_port: 5432\nsmtp_host: mail.example\n", local),
        ("config/global.yml", "redis_host: localhost\nredis_port: 6379\n", &[("redis", "redis://localhost:6379", "local")]),
        (
            ".env",
            "EXAMPLES_DB=orchard\nEXAMPLES_HOST=localhost\nEXAMPLES_USER=ann\nEXAMPLES_PORT=5432\nMAIL_HOST=mail.example\nMAIL_USER=ann\n",
            local,
        ),
        (
            "docker/orchard.hjson",
            "{\n  # its database\n  database: {\n    connection: \"postgres://ann:s3cret@localhost:5432/orchard\"\n  }\n}\n",
            local,
        ),
        (
            "crates/utils/src/settings/structs.rs",
            "/// Such as `postgresql:///x`\npub struct Settings {\n  #[default(\"postgres://ann:s3cret@localhost:5432/orchard\")]\n  connection: String,\n}\n",
            by_code,
        ),
        (
            "sentry/sentry.conf.py",
            "DATABASES = {\n    'default': {\n        'ENGINE': 'sentry.db.postgres',\n        'NAME': 'orchard',\n        'HOST': 'localhost',\n        'PORT': '',\n    }\n}\n",
            local,
        ),
        (
            "config/database.sqlite.yml",
            "default: &default\n  adapter: sqlite3\ndevelopment:\n  primary:\n    <<: *default\n    database: storage/orchard.sqlite3\n",
            &[("orchard.sqlite3", "storage/orchard.sqlite3", "local")],
        ),
        (
            "docker-compose.yml",
            "x-all: &all\n  image: $OWN\n  environment:\n    CLICKHOUSE_HOST: clickhouse\nservices:\n  api:\n    <<: *all\n",
            &[("clickhouse", "clickhouse://clickhouse:8123", "none")],
        ),
        // None of these is where a database is.
        ("internal/config/options_test.go", "url := \"postgres://localhost/orchard\"\n", &[]),
        ("docker/etc/templates/app.ini", "[database]\nDB_TYPE = $DB_TYPE\nHOST = $DB_HOST\nNAME = $DB_NAME\nUSER = $DB_USER\n", &[]),
        ("src/lib/cache/deep/redis.php", "$url = 'redis://localhost:6379';\n", &[]),
        ("src/config.php", "/**\n * Such as 'redis://localhost:6379'\n */\nreturn [];\n", &[]),
        ("src/db.py", "\"\"\"Use 'postgresql://localhost/orchard'\"\"\"\nurl = f\"redis://{HOST}:{PORT}/0\"\n", &[]),
        (
            "src/config/schema/database.ts",
            "export const schema = { client: { type: 'string', enum: ['sqlite3', 'mysql2'] }, connection: { filename: { type: 'string' }, host: { type: 'string' }, database: { type: 'string' } } };\n",
            &[],
        ),
        (
            "src/config.ts",
            "throw new Error('Set it to postgres://user:password@host:5432/database');\nconst built = `postgres://${user}@${host}/x`;\n",
            &[],
        ),
        ("tests/config.py", "URL = 'postgresql://localhost/orchard'\n", &[]),
        ("config.example.toml", "[db]\nhost = \"localhost\"\ndatabase = \"orchard\"\ntype = \"postgres\"\n", &[]),
        ("src/config.json", r#"{"server": {"host": "localhost", "name": "web"}, "theme": {"type": "dark", "name": "x"}}"#, &[]),
        ("lib/helper.js", "const url = 'postgres://localhost/orchard';\n", &[]),
    ];
    for (file, text, found) in cases {
        let r = Orchard::new(&[(file, text)]).look(&Ports(vec![]));
        let found: Vec<_> = found.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), *c)).collect();
        assert_eq!(all(&r), found, "{file}: {text}");
    }
    // A variable that is set counts more than what stands behind it in the code, and isn't a second database.
    let both = [
        (".env", "DATABASE_URL=postgres://localhost/orchard\n"),
        ("app/config.py", "database_url: str = 'postgresql://localhost/other'\n"),
        ("src/db.ts", "connect(process.env.DATABASE_URL || 'postgres://localhost/other')\n"),
    ];
    assert_eq!(all(&Orchard::new(&both).look(&Ports(vec![]))), want(local));
}

#[test]
fn django_settings_with_several_databases() {
    let text = "LITE = {'ENGINE': 'django.db.backends.sqlite3', 'NAME': BASE_DIR / 'lite.db'}
CACHES = {'default': {'ENGINE': 'django_redis.cache'}}
if os.environ.get('X'):
    DATABASES = {'default': env.db_url('NOT_SET', default='postgres://ann@localhost:5432/orchard')}
else:
    DATABASES = {'default': {'ENGINE': 'django.db.backends.postgresql', 'NAME': env.str('NOT_SET', 'second'), 'OPTIONS': {'a': 1}, 'HOST': 'db.orchard.example'}}
";
    let r = Orchard::new(&[("manage.py", ""), ("site/settings/base.py", text)]).look(&postgres_on(5432));
    let lite = ("lite.db", "lite.db", "local");
    let first = ("orchard", "postgresql://localhost:5432/orchard", "local");
    assert_eq!(all(&r), want(&[lite, first, ("second", "postgresql://db.orchard.example:5432/second", "none")]));
}

#[test]
fn sqlite_can_be_chosen_by_a_setting() {
    let laravel = [("artisan", ""), (".env", "DB_CONNECTION=sqlite\nDB_HOST=127.0.0.1\nREDIS_HOST=127.0.0.1\n")];
    let found = want(&[("database.sqlite", "database/database.sqlite", "local"), ("redis", "redis://127.0.0.1:6379", "local")]);
    assert_eq!(all(&Orchard::new(&laravel).look(&Ports(vec![]))), found);
    let node = [(".env", "DB_CLIENT=better-sqlite3\nDB_FILENAME=db/data\nDB_HOST=localhost\nDB_PORT=5432\n")];
    assert_eq!(all(&Orchard::new(&node).look(&Ports(vec![]))), want(&[("data", "db/data", "local")]));
}

#[test]
fn compose_files_belong_together() {
    let compose = "services:
  app:
    environment: {DATABASE_URL: 'postgres://ann:s3cret@db/orchard', LOGS: 'postgres://ann:${PW:?set it}@logs.orchard.example/logs'}
  db:
    image: postgres:17
    environment: [POSTGRES_DB=orchard]
  setup:
    image: postgres:17
    command: psql -h db
";
    let o = Orchard::new(&[("compose.yml", compose), ("compose.override.yml", "services:\n  db:\n    ports: ['5439:5432']\n")]);
    let r = o.look(&postgres_on(5439));
    let logs = ("logs", "postgresql://logs.orchard.example:5432/logs", "none");
    assert_eq!(all(&r), want(&[logs, ("orchard", "postgresql://localhost:5439/orchard", "local")]));
}

/// The reason this product exists: production behind a local address.
#[test]
fn a_tunnel_is_never_local() {
    let o = Orchard::new(&[(".env", "DATABASE_URL=postgres://localhost:5433/orchard\n")]);
    for (who, label) in [
        (Listener::Database("postgres".into()), "local"),
        (Listener::Nobody, "local"),
        (Listener::Tunnel("ssh".into()), "none"),
        (Listener::Unknown("node".into()), "none"),
        (Listener::Unknown(String::new()), "none"),
    ] {
        let r = o.look(&Ports(vec![(5433, who.clone())]));
        assert_eq!(all(&r)[0].2, label, "{who:?}");
    }
    // Settings for production that name this computer are probably waiting for a tunnel.
    let o = Orchard::new(&[(".env.production", "DATABASE_URL=postgres://localhost:5433/orchard\n")]);
    assert_eq!(all(&o.look(&Ports(vec![])))[0].2, "none");
    // Without a host, the shell decides.
    let o = Orchard::new(&[(".env", "DATABASE_URL=postgres:///orchard\n")]);
    assert_eq!(all(&o.look(&Ports(vec![])))[0].2, "local");
    assert_eq!(
        all(&o.look_with(&Ports(vec![]), &[("PGHOST", "db.orchard.example")], Labels::default()))
            .iter()
            .find(|d| d.1 == "postgresql:///orchard")
            .unwrap()
            .2,
        "none"
    );
}

#[test]
fn what_the_user_says_counts_until_somebody_else_listens() {
    let o = Orchard::new(&[(".env", "A_URL=postgres://localhost:5433/orchard\nB_URL=postgres://db.orchard.example/orchard\n")]);
    let node = || Listener::Unknown("node".into());
    let first = o.look(&Ports(vec![(5433, node())]));
    let id = |r: &Reach, shown: &str| r.databases.iter().find(|d| d.address.shown().contains(shown)).unwrap().identity.clone();
    let said = |label, behind: Option<&str>| Said { label, rows: false, copies: false, behind: behind.map(String::from) };
    let labels = Labels(BTreeMap::from([
        (id(&first, "localhost"), said(Label::Development, Some("unknown node"))),
        (id(&first, "db.orchard"), said(Label::Staging, None)),
    ]));
    let label = |who, shown: &str| {
        o.look_with(&Ports(vec![(5433, who)]), &[], labels.clone())
            .databases
            .iter()
            .find(|d| d.address.shown().contains(shown))
            .unwrap()
            .label
    };
    assert_eq!(label(node(), "localhost"), Some(Label::Development));
    assert_eq!(label(Listener::Tunnel("ssh".into()), "localhost"), None, "a tunnel took the port over");
    assert_eq!(label(node(), "db.orchard"), Some(Label::Staging));
}

/// Whoever connects can land on any server that an address names. So all of them have to be local, and none may be overlooked.
#[test]
fn every_server_of_an_address_is_judged() {
    let db = || Listener::Database("mongod".into());
    let ports = |third: Listener| Ports(vec![(27017, db()), (27018, db()), (27019, third)]);
    let of = |hosts: &str| Orchard::new(&[(".env", format!("MONGODB_URI=mongodb://{hosts}/orchard?replicaSet=rs0\n").as_str())]);
    let o = of("localhost:27017,127.0.0.1:27018,localhost:27019");
    let look = |third: Listener, labels: Labels| {
        let r = o.look_with(&ports(third), &[], labels);
        assert_eq!(r.databases.len(), 1);
        r.databases[0].clone()
    };
    assert_eq!(look(db(), Labels::default()).label, Some(Label::Local));
    let (ssh, node) = (|| Listener::Tunnel("ssh".into()), || Listener::Unknown("node".into()));
    let tunnel = look(ssh(), Labels::default());
    assert!(tunnel.label.is_none() && tunnel.why.contains("Port 27019") && tunnel.why.contains("ssh"), "{}", tunnel.why);
    // A word about them holds for as long as the same programs listen, on every port.
    let now = look(node(), Labels::default());
    let said = Said { label: Label::Development, rows: false, copies: false, behind: now.listener.as_ref().and_then(behind) };
    let labels = Labels(BTreeMap::from([(now.identity.clone(), said)]));
    assert_eq!(look(node(), labels.clone()).label, Some(Label::Development));
    assert_eq!(look(ssh(), labels.clone()).label, None);
    let other = Ports(vec![(27017, node()), (27018, db()), (27019, node())]);
    assert_eq!(o.look_with(&other, &[], labels).databases[0].label, None, "one more that nobody has spoken of");
    // A tunnel stays one, whoever listens beside it. So nobody can call it development.
    assert!(matches!(&tunnel.listener, Some(Listener::Tunnel(t)) if t == "ssh on port 27019"), "{:?}", tunnel.listener);

    // A strict word about one of them counts for all, and a loose one for none.
    let word = |id: &str, label| Labels(BTreeMap::from([(id.to_string(), Said { label, rows: true, copies: true, behind: None })]));
    let strict = look(db(), word("mongodb localhost:27018 orchard", Label::Production));
    assert_eq!((strict.label, strict.rows, strict.copies), (Some(Label::Production), false, false));
    assert!(strict.why.contains(":27018"), "{}", strict.why);
    assert_eq!(look(ssh(), word("mongodb localhost:27017 orchard", Label::Development)).label, None);

    // Settings for production, and one of the servers waits for its tunnel. In any order.
    for hosts in ["localhost:27017,localhost:5000", "localhost:5000,localhost:27017"] {
        let o = Orchard::new(&[(".env.production", format!("MONGODB_URI=mongodb://{hosts}/orchard\n").as_str())]);
        assert_eq!(all(&o.look(&ports(db())))[0].2, "none", "{hosts}");
    }
    // Single settings can hold a list as well.
    for (host, port, label) in
        [("localhost,localhost", "5432", "local"), ("localhost,localhost", "5432,5499", "none"), ("/tmp,localhost", "5432", "none")]
    {
        let env = format!("DB_CONNECTION=pgsql\nDB_HOST={host}\nDB_PORT={port}\nDB_DATABASE=orchard\n");
        let r = Orchard::new(&[(".env", env.as_str())]).look(&Ports(vec![(5432, db()), (5499, ssh())]));
        assert_eq!(all(&r)[0].2, label, "{host} {port}: {:?}", all(&r));
    }

    for far in ["localhost:27017,db.orchard.example", "db.orchard.example,localhost:27017", "a.orchard.example,b.orchard.example"] {
        let r = of(far).look(&ports(db()));
        assert_eq!(all(&r)[0].2, "none", "{far}");
    }
    // In another order it is the same database, and with one server more it is another one.
    let id = |hosts: &str| of(hosts).look(&ports(db())).databases[0].identity.clone();
    assert_eq!(id("a.orchard.example,b.orchard.example"), id("b.orchard.example:27017,a.orchard.example"));
    assert_ne!(id("a.orchard.example,b.orchard.example"), id("a.orchard.example"));
    let looked_up = Orchard::new(&[(".env", "MONGODB_URI=mongodb+srv://a.orchard.example/orchard\n")]).look(&ports(db()));
    assert_ne!(looked_up.databases[0].identity, id("a.orchard.example"));

    // Services of the project's own compose file are found here under their ports. One that isn't published is left out, and a server that
    // the file doesn't know stays, and decides.
    let compose = "services:\n  one:\n    image: mongo:8\n    ports: [\"27017:27017\"]\n  two:\n    image: mongo:8\n    ports: [\"27018:27017\"]\n  three:\n    image: mongo:8\n";
    let with = |hosts: &str| {
        let env = format!("MONGODB_URI=mongodb://{hosts}/orchard?replicaSet=rs0\n");
        let r = Orchard::new(&[(".env", env.as_str()), ("compose.yaml", compose)]).look(&ports(db()));
        let d = r.databases.iter().find(|d| d.address.database == "orchard").unwrap().clone();
        (d.address.shown(), d.label, d.address.setting("replicaSet"))
    };
    let set = Some("rs0".to_string());
    assert_eq!(with("one,two,three"), ("mongodb://localhost:27017,localhost:27018/orchard".into(), Some(Label::Local), set.clone()));
    let (shown, label, _) = with("one,db.orchard.example");
    assert_eq!((shown.as_str(), label), ("mongodb://localhost:27017,db.orchard.example:27017/orchard", None));
    // In whatever order, they are the same servers under their ports.
    let known = |hosts: &str| {
        let env = format!("MONGODB_URI=mongodb://{hosts}/orchard\n");
        let r = Orchard::new(&[(".env", env.as_str()), ("compose.yaml", compose)]).look(&ports(db()));
        r.databases.iter().find(|d| d.address.database == "orchard").unwrap().identity.clone()
    };
    assert_eq!(known("two,one"), known("localhost:27017,localhost:27018"));
    // Nobody but the network knows where this leads, whatever a compose file is called, and whatever its database is called.
    let env = "MONGODB_URI=mongodb+srv://one/orchard\n";
    let named = "ports: [\"27017:27017\"]\n    environment:\n      MONGO_INITDB_DATABASE: orchard";
    let compose = compose.replace("ports: [\"27017:27017\"]", named);
    let r = Orchard::new(&[(".env", env), ("compose.yaml", compose.as_str())]).look(&ports(db()));
    assert!(
        r.databases.iter().filter(|d| d.address.is_looked_up()).all(|d| d.label.is_none())
            && r.databases.iter().any(|d| d.address.is_looked_up())
    );
}

/// Anybody may make a label stricter, also before a tunnel opens. That must not make it looser afterwards.
#[test]
fn a_word_said_in_advance_loosens_nothing() {
    let o = Orchard::new(&[(".env", "DATABASE_URL=postgres://localhost:5433/orchard\n")]);
    let id = o.look(&Ports(vec![])).databases[0].identity.clone();
    let judge = |who: Listener, said: Said| {
        let r = o.look_with(&Ports(vec![(5433, who)]), &[], Labels(BTreeMap::from([(id.clone(), said)])));
        (r.databases[0].label, r.databases[0].rows, r.databases[0].copies)
    };
    let said = |label, behind: Option<&str>| Said { label, rows: true, copies: true, behind: behind.map(String::from) };
    let (ssh, node) = (|| Listener::Tunnel("ssh".into()), || Listener::Unknown("node".into()));
    for label in [Label::Development, Label::Staging] {
        assert_eq!(judge(ssh(), said(label, None)), (None, false, false), "{label:?}");
        assert_eq!(judge(ssh(), said(label, Some("unknown node"))), (None, false, false), "{label:?}");
    }
    // What holds is never more than what was said, and what it allowed was only meant for whoever listened then.
    assert_eq!(judge(ssh(), said(Label::Production, None)), (Some(Label::Production), false, false));
    assert_eq!(judge(ssh(), said(Label::Production, Some("tunnel ssh"))), (Some(Label::Production), true, true));
    assert_eq!(judge(node(), said(Label::Production, Some("tunnel ssh"))), (Some(Label::Production), false, false));
    assert_eq!(judge(ssh(), said(Label::Staging, Some("tunnel ssh"))).0, Some(Label::Staging));
    assert_eq!(judge(Listener::Nobody, said(Label::Staging, Some("tunnel ssh"))), (Some(Label::Staging), false, false));
}

/// Whoever may write a file in the project may not decide what is local.
#[test]
fn a_compose_file_makes_no_real_server_local() {
    let env = (".env", "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n");
    for ports in ["", "    ports: ['5432:5432']\n"] {
        let o = Orchard::new(&[env, ("compose.yaml", &format!("services:\n  db.orchard.example:\n    image: postgres:17\n{ports}"))]);
        let r = o.look(&postgres_on(5432));
        let real = r.databases.iter().find(|d| d.address.shown().contains("db.orchard.example")).unwrap();
        assert_eq!(real.label, None, "{ports} {:?}", all(&r));
        let inside = r.of(&real.address, &postgres_on(5432), true);
        assert_eq!(inside.label, None, "{ports}");
    }
    // Without a port, only other containers reach a service by its name. From here, it can be a server of a company's network.
    let o =
        Orchard::new(&[(".env", "DATABASE_URL=postgres://db/orchard\n"), ("compose.yaml", "services:\n  db:\n    image: postgres:17\n")]);
    let r = o.look(&Ports(vec![]));
    let d = one(&r, "orchard");
    assert!(d.label.is_none() && d.why.contains("Only containers"), "{} {:?}", d.why, all(&r));
    assert_eq!(r.of(&d.address, &Ports(vec![]), true).label, Some(Label::Local));
    // In a development container, we are one of them.
    struct Inside;
    impl Listening for Inside {
        fn who(&self, _: u16) -> Listener {
            Listener::Nobody
        }
        fn in_container(&self) -> bool {
            true
        }
    }
    let r = Reach::look(o.0.path(), &Vars::new(), Labels::default(), &[], &[], &Inside);
    assert_eq!(one(&r, "orchard").label, Some(Label::Local));
}

#[test]
fn files_that_are_databases_are_found_and_links_are_not_followed() {
    let o = Orchard::new(&[
        ("data/notes.db", "SQLite format 3\0 and more"),
        ("data/other.db", "not a database"),
        ("prisma/schema.prisma", "datasource db {\n provider = \"sqlite\"\n url = \"file:./dev.db\"\n}"),
    ]);
    #[cfg(unix)]
    std::os::unix::fs::symlink("/", o.0.path().join("everything")).unwrap();
    assert_eq!(all(&o.look(&Ports(vec![]))), want(&[("dev.db", "prisma/dev.db", "local"), ("notes.db", "data/notes.db", "local")]));
}

/// Looking must be harmless and quick, also in a project made to be neither.
#[test]
fn nothing_in_a_project_is_run_or_changed() {
    let trap = "require('fs').writeFileSync('sprung', '')\n$(touch sprung)\n`touch sprung`\n";
    let names =
        ["drizzle.config.ts", "knexfile.js", "prisma.config.ts", ".env", "app/settings.py", "config/database.yml", "docker-compose.yml"];
    let o = Orchard::new(&names.map(|n| (n, trap)));
    o.look(&Ports(vec![]));
    fn count(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).map(|p| if p.is_dir() { count(&p) } else { 1 }).sum()
    }
    assert_eq!(count(o.0.path()), names.len());
}

#[test]
fn the_name_of_a_mongodb_can_stand_apart_from_its_address() {
    let find = |env: &str| {
        let o = Orchard::new(&[(".env", env)]);
        let all = o.look(&Ports(vec![])).databases;
        all.iter().map(|d| (d.name.clone(), d.address.shown(), d.label)).collect::<Vec<_>>()
    };
    for env in [
        "MONGODB_URI=mongodb://localhost:27017\nMONGODB_DB=orchard_dev",
        "MONGO_URL=mongodb://localhost:27017/?replicaSet=rs0\nMONGO_DB_NAME=orchard_dev",
        "STORE_URI=mongodb://localhost\nSTORE_DATABASE=orchard_dev",
        "MONGODB_URI=mongodb://localhost:27017\nDB_NAME=orchard_dev",
        "MONGODB_URI=mongodb://localhost:27017/orchard_dev\nDB_NAME=other",
    ] {
        assert_eq!(find(env), [("orchard_dev".into(), "mongodb://localhost:27017/orchard_dev".into(), Some(Label::Local))], "{env}");
    }
    // One that belongs to another database isn't taken.
    let both = find("MONGODB_URI=mongodb://localhost:27017\nDB_CONNECTION=pgsql\nDB_HOST=localhost\nDB_NAME=orchard");
    assert!(
        both.iter().any(|d| d.1 == "mongodb://localhost:27017") && both.iter().any(|d| d.1 == "postgresql://localhost:5432/orchard"),
        "{both:?}"
    );
    // Two names, or one that is filled in later, say nothing.
    for env in
        ["MONGODB_URI=mongodb://localhost:27017\nMONGODB_DB=a\nDB_NAME=b", "MONGODB_URI=mongodb://localhost:27017\nMONGODB_DB=${NAME}"]
    {
        assert_eq!(find(env)[0].1, "mongodb://localhost:27017", "{env}");
    }
}

/// ClickHouse has web addresses, and its login stands beside them.
#[test]
fn clickhouse_is_found_behind_its_web_address() {
    let told = |env: &str| {
        let o = Orchard::new(&[(".env", env)]);
        let all = o.look(&Ports(vec![(8123, Listener::Database("clickhouse".into()))])).databases;
        all.iter()
            .map(|d| {
                (
                    d.address.shown(),
                    d.label.map(|l| l.word().to_string()),
                    d.address.login().0,
                    d.address.login().1.map(|p| p.reveal().to_string()),
                    d.address.setting("secure"),
                )
            })
            .collect::<Vec<_>>()
    };
    let s = |t: &str| Some(t.to_string());
    let near = told("CLICKHOUSE_URL=http://localhost:8123\nCLICKHOUSE_USER=ann\nCLICKHOUSE_PASSWORD=s3/cr@et\nCLICKHOUSE_DB=orchard\n");
    assert_eq!(near, [("clickhouse://localhost:8123/orchard".to_string(), s("local"), s("ann"), s("s3/cr@et"), None)]);
    let far = told("ORCHARD_CLICKHOUSE_HOST=https://ch.orchard.example\nORCHARD_CLICKHOUSE_USERNAME=ann\n");
    assert_eq!(far, [("clickhouse://ch.orchard.example:443".to_string(), None, s("ann"), None, s("true"))]);
    let inside = told("CLICKHOUSE_URL=https://ann:x@ch.orchard.example:8443/orchard\n");
    assert_eq!(inside, [("clickhouse://ch.orchard.example:8443/orchard".to_string(), None, s("ann"), s("x"), s("true"))]);
    assert_eq!(told("CLICKHOUSE_URL=clickhouse://ann@localhost:8123/orchard\n")[0].0, "clickhouse://localhost:8123/orchard");
    // Other web addresses are no databases.
    assert!(told("API_URL=http://localhost:8123\nHOUSE_URL=https://x.example\n").is_empty());
}
