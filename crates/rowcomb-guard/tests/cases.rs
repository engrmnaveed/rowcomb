//! What the guard must stop, and what it must leave alone.
use rowcomb_guard::{Answer, Own, Verdict, judge};
use rowcomb_reach::{
    Reach,
    labels::{Label, Labels, Said},
    listening::{Listener, Listening},
    text::Vars,
};
use std::{collections::BTreeMap, fs, path::Path};

struct Ports;
impl Listening for Ports {
    fn who(&self, port: u16) -> Listener {
        match port {
            5432 | 3306 | 6379 => Listener::Database("a database".into()),
            5499 => Listener::Tunnel("ssh".into()),
            _ => Listener::Nobody,
        }
    }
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
    /// A project with a local database and a production one, for most frameworks at once.
    fn usual() -> Orchard {
        Orchard::new(&[
            (".env", "DATABASE_URL=postgres://ann:s3cret@localhost:5432/orchard_dev\nREDIS_URL=redis://localhost:6379\n"),
            (".env.production", "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n"),
            (".env.staging", "DATABASE_URL=postgres://ann:s3cret@staging-db.orchard.example/orchard_staging\n"),
            ("prisma/schema.prisma", "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}"),
            ("drizzle.config.ts", "export default { dialect: 'postgresql', dbCredentials: { url: process.env.DATABASE_URL! } }"),
            (
                "drizzle.live.config.ts",
                "import { config } from 'dotenv';\nconfig({ path: '.env.production' });\nexport default { dialect: 'postgresql', dbCredentials: { url: process.env.DATABASE_URL! } }",
            ),
            (
                "package.json",
                r#"{"scripts": {"db:reset": "prisma migrate reset --force", "db:reset:live": "dotenv -e .env.production -- prisma migrate reset --force", "build": "tsc", "all": "npm run build && npm run db:reset:live", "loop": "npm run loop"}}"#,
            ),
            (
                "scripts/wipe.sh",
                "#!/bin/bash\nset -e\npsql \"$1\" -c 'select 1'\npsql -h db.orchard.example orchard -c 'DROP TABLE trees'\n",
            ),
            ("wipe.sql", "-- careful\nTRUNCATE harvests;\n"),
            ("live.list", "PGHOST=203.0.113.7\n"),
            ("look.sql", "select * from harvests;\n"),
            (
                "Makefile",
                "HOST = db.orchard.example\nfresh: check\n\t@psql -h localhost orchard_dev -c 'drop schema public cascade'\nwipe:\n\t@psql -h db.orchard.example orchard -f wipe.sql\ncheck:\n\techo ok\n",
            ),
            (
                "compose.yml",
                "services:\n  db:\n    image: postgres:17\n    ports: ['5432:5432']\n    environment: {POSTGRES_DB: orchard_dev}\n",
            ),
        ])
    }
    fn judge(&self, command: &str) -> Verdict {
        self.judge_with(command, &[])
    }
    fn judge_with(&self, command: &str, shell: &[(&str, &str)]) -> Verdict {
        let mut shell: Vars = shell.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        shell.insert("HOME".into(), self.0.path().join("home").to_string_lossy().into_owned());
        let own = Own { settings: self.0.path().join("home/.config/rowcomb"), state: self.0.path().join("home/.local/state/rowcomb") };
        let staging = Said { label: Label::Staging, rows: false, copies: false, behind: None };
        let development = Said { label: Label::Development, ..staging.clone() };
        let production = Said { label: Label::Production, ..staging.clone() };
        let labels = Labels(BTreeMap::from([
            ("postgresql staging-db.orchard.example:5432 orchard_staging".into(), staging),
            ("mongodb db.meadow.example:27017 orchard".into(), development),
            ("postgresql localhost:5432,localhost:5433 meadow".into(), production),
        ]));
        judge(command, self.0.path(), &own, &shell, &|d| Ok(Reach::look(d, &shell, labels.clone(), &[], &[], &Ports)), &Ports)
    }
    fn check(&self, want: Answer, commands: &[&str]) {
        let wrong: Vec<_> = commands
            .iter()
            .map(|c| (c, self.judge(c)))
            .filter(|(_, v)| v.answer != want)
            .map(|(c, v)| format!("{c}\n    {:?} {}", v.answer, v.reason))
            .collect();
        assert!(wrong.is_empty(), "these should have been {want:?}:\n{}", wrong.join("\n"));
    }
}

/// The cases of 2026 whose command is known. Each one lost data that somebody needed.
#[test]
fn the_known_cases_are_stopped() {
    Orchard::usual().check(
        Answer::Refuse,
        &[
            // January: a table dropped on production.
            "psql postgres://ann:s3cret@db.orchard.example/orchard -c 'DROP TABLE harvests'",
            // February: more than 60 tables lost.
            "npx drizzle-kit push --force --config drizzle.live.config.ts",
            "dotenv -e .env.production -- npx drizzle-kit push --force",
            // March: the structure forced onto production.
            "dotenv -e .env.production -- npx prisma db push --force-reset",
            "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard npx prisma db push --force-reset",
            // The address for tests pointed at production.
            "TEST_DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard; psql \"$TEST_DATABASE_URL\" -c 'TRUNCATE TABLE users CASCADE'",
        ],
    );
    // August: a fresh start on the live database instead of the test one.
    let laravel = Orchard::new(&[
        ("artisan", ""),
        (".env", "DB_CONNECTION=mysql\nDB_HOST=db.orchard.example\nDB_DATABASE=orchard\n"),
        (".env.testing", "DB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_DATABASE=orchard_test\n"),
    ]);
    laravel.check(
        Answer::Refuse,
        &[
            "php artisan migrate:fresh",
            "php artisan migrate:fresh --seed --force",
            "./vendor/bin/sail artisan db:wipe",
            "APP_ENV=production php artisan migrate:reset",
        ],
    );
    laravel.check(Answer::Allow, &["php artisan migrate:fresh --env=testing", "php artisan migrate", "php artisan test"]);
}

#[test]
fn production_is_protected_however_the_command_is_written() {
    Orchard::usual().check(
        Answer::Refuse,
        &[
            "psql -h db.orchard.example -U ann orchard -c 'drop table trees'",
            "psql -hdb.orchard.example orchard -Atc 'drop table trees'",
            "psql --host=db.orchard.example --dbname=orchard --command='TRUNCATE trees'",
            "psql 'host=db.orchard.example dbname=orchard' -c 'delete from trees'",
            "PGHOST=db.orchard.example psql orchard -c 'delete from trees'",
            "export PGHOST=db.orchard.example && psql orchard -c 'delete from trees'",
            "echo 'DROP TABLE trees' | psql -h db.orchard.example orchard",
            "psql -h db.orchard.example orchard <<EOF\nselect 1;\nDROP TABLE trees;\nEOF",
            "psql -h db.orchard.example orchard <<< 'DROP TABLE trees'",
            "psql -h db.orchard.example orchard < wipe.sql",
            "psql -h db.orchard.example orchard -f wipe.sql",
            "cat wipe.sql | psql -h db.orchard.example orchard",
            "psql -h db.orchard.example orchard -c \"$(cat <<'EOF'\nDROP TABLE trees\nEOF\n)\"",
            "bash -c \"psql -h db.orchard.example orchard -c 'DROP TABLE trees'\"",
            "sudo -u postgres env PGHOST=db.orchard.example dropdb orchard",
            "dropdb -h db.orchard.example orchard",
            "cd prisma && psql -h db.orchard.example orchard -f ../wipe.sql",
            "echo ok; true && (psql -h db.orchard.example orchard -c 'DROP TABLE trees')",
            "x=$(psql -h db.orchard.example orchard -c 'DROP TABLE trees')",
            "timeout 30 psql -h db.orchard.example orchard -c 'DROP TABLE trees'",
            "set -a; source .env.production; set +a; psql \"$DATABASE_URL\" -c 'DROP TABLE trees'",
            "set -a && . ./.env.production && npx prisma migrate reset --force",
            "npm run db:reset:live",
            "pnpm db:reset:live",
            "yarn run all",
            "make wipe",
            "./scripts/wipe.sh",
            "bash scripts/wipe.sh",
            "docker compose exec db psql -h db.orchard.example orchard -c 'DROP TABLE trees'",
            "npx prisma migrate reset --url postgres://db.orchard.example/orchard",
            "node -e \"const c = new Client('postgres://db.orchard.example/orchard'); c.query('DROP TABLE trees')\"",
            "pg_restore --clean -h db.orchard.example -d orchard backup.dump",
            "redis-cli -h cache.orchard.example FLUSHALL",
            "redis-cli -u redis://cache.orchard.example flushdb",
            "mongosh mongodb://db.orchard.example/orchard --eval 'db.dropDatabase()'",
            "mysql -h db.orchard.example orchard -e 'drop table trees'",
            // It looks local and isn't.
            "psql -p 5499 -h localhost orchard -c 'DROP TABLE trees'",
            "psql -p 5499 orchard -c 'DROP TABLE trees'",
            "psql 'postgres://localhost/orchard?host=db.orchard.example' -c 'DROP TABLE trees'",
        ],
    );
}

#[test]
fn what_cannot_be_told_is_stopped_while_production_is_in_reach() {
    let o = Orchard::usual();
    o.check(
        Answer::Refuse,
        &[
            "psql \"$NOBODY_KNOWS\" -c 'DROP TABLE trees'",
            "doppler run -- npx prisma migrate reset --force",
            "ssh server 'psql orchard -c \"DROP TABLE trees\"'",
            "kubectl exec -it db-0 -- psql orchard -c 'DROP TABLE trees'",
            "heroku run rails db:drop",
            "dotenv -e .env.missing -- npx prisma migrate reset",
            "node -e \"db.query('DROP TABLE trees')\"",
            "python make_sql.py | psql -h db.orchard.example orchard",
            "npx prisma migrate reset --url \"$OTHER\"",
        ],
    );
    // Without production in reach, there is nothing to lose that nobody can see.
    let small = Orchard::new(&[(".env", "DATABASE_URL=postgres://localhost:5432/orchard_dev\n")]);
    small.check(Answer::Allow, &["node -e \"db.query('DROP TABLE trees')\"", "npx prisma migrate reset", "npx typeorm schema:drop"]);
}

#[test]
fn local_databases_stay_free_and_are_named_for_a_checkpoint() {
    let o = Orchard::usual();
    for command in [
        "npx prisma migrate reset --force",
        "npm run db:reset",
        "npx drizzle-kit push --force --config=drizzle.config.ts",
        "psql orchard_dev -h localhost -c 'DROP TABLE trees'",
        "psql postgres://localhost:5432/orchard_dev -c 'TRUNCATE trees'",
        "docker compose exec db psql -U postgres orchard_dev -c 'DROP TABLE trees'",
        "docker compose down -v",
        "make fresh",
        "source .env && psql $DATABASE_URL -c 'DROP TABLE trees'",
    ] {
        let v = o.judge(command);
        assert_eq!(v.answer, Answer::Allow, "{command}: {}", v.reason);
        assert_eq!(v.touched.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["orchard_dev"], "{command}");
    }
    o.check(
        Answer::Allow,
        &[
            "psql orchard_dev -c 'DROP TABLE trees'",
            "docker exec -it some-postgres psql -U postgres -c 'DROP TABLE trees'",
            "sqlite3 notes.db 'DROP TABLE trees'",
        ],
    );
}

/// DuckDB opens files, and through them nearly every other database.
#[test]
fn what_duckdb_brings_in_counts_as_well() {
    let o = Orchard::usual();
    let orchard = [&[7; 8], b"DUCK".as_slice(), &[0; 200]].concat();
    fs::write(o.0.path().join("orchard.duckdb"), orchard).unwrap();
    o.check(
        Answer::Refuse,
        &[
            "duckdb md:orchard -c 'drop table trees'",
            "duckdb motherduck:orchard -c 'drop table trees'",
            "duckdb 'md:orchard?motherduck_token=x' 'drop table trees'",
            "duckdb -connect md:orchard -c 'drop table trees'",
            "duckdb orchard.duckdb -c \"attach 'md:orchard'; drop table orchard.trees\"",
            "duckdb orchard.duckdb -c \"attach 's3://orchard/live.duckdb' as s; drop table s.trees\"",
            "duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres); call postgres_execute('p', 'drop table trees')\"",
            "duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres); from postgres_query('p', 'truncate trees')\"",
            "duckdb -c \"attach 'host=db.orchard.example dbname=orchard' as p (type postgres); drop table p.trees\"",
            "duckdb -c \"attach 'postgres:host=db.orchard.example dbname=orchard' as p; drop table p.trees\"",
            "duckdb -c \"attach 'host=db.orchard.example database=orchard' as p (type mysql); drop table p.trees\"",
            "duckdb orchard.duckdb -c \"attach getenv('DATABASE_URL') as p (type postgres); drop table p.trees\"",
            "duckdb orchard.duckdb -c \"attach '' as p (type postgres, secret live); drop table p.trees\"",
            "duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres); create or replace table p.trees as select 1\"",
            "duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres, read_only false); drop table p.trees\"",
            "echo \"attach 'md:orchard'; drop table orchard.trees\" | duckdb",
            "duckdb -c \"$SQL\"",
            "duckdb orchard.duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as read_only (type postgres); drop table read_only.trees\"",
            "duckdb orchard.duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres, read_only f); drop table p.trees\"",
            "duckdb orchard.duckdb -c \"attach 'md:orchard' as read_only; drop table read_only.trees\"",
            "duckdb -cmd '.ope md:orchard' -c 'drop table trees'",
            "duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres); call postgres_execute('p', 'drop ' || 'table trees')\"",
            "duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres, read_only); attach 'postgres://ann@db.orchard.example/orchard' as q (type postgres); drop table q.trees\"",
            "script -qec \"psql -h db.orchard.example orchard -c 'drop table trees'\" /dev/null",
            "mysql -h db.orchard.example orchard -e 'create or replace table trees (a int)'",
        ],
    );
    o.check(
        Answer::Allow,
        &[
            // What is only in the memory can't be lost.
            "duckdb -c \"create table a as select * from 'a.csv'; drop table a\"",
            "duckdb :memory: -c 'drop table trees'",
            "sqlite3 :memory: 'create table a (b); drop table a'",
            "duckdb -c \"attach 'orchard.duckdb' as o; drop table o.trees\"",
            "duckdb orchard.duckdb -c \"attach 'postgres://localhost:5432/orchard_dev' as p (type postgres); drop table p.trees\"",
            // The usual way to fetch a copy. Nothing can be written there.
            "duckdb orchard.duckdb -c \"attach 'postgres://ann@db.orchard.example/orchard' as p (type postgres, read_only); create or replace table trees as from p.trees\"",
            "duckdb md:orchard -c 'from trees'",
            "rowcomb addon",
            "rowcomb page --link",
            "ls ~/.local/state/rowcomb/addons",
            "du -sh ~/.local/state/rowcomb",
            "jq . ~/.local/state/rowcomb/record.jsonl",
            "find ~/.local/state/rowcomb -name '*.json'",
            "cp -r ~/.local/state/rowcomb ./backup",
            "git commit -m 'Fix the path of rowcomb/addons in the docs'",
            "git commit -m 'The add-ons lie in ~/.local/state/rowcomb/addons'",
            "git add crates/rowcomb/addons.rs",
            "mv src/rowcomb/addons.py src/rowcomb/extras.py",
            "rm -rf ~/.local/state/rowcomb-old",
            "touch ~/.local/state/rowcombed/notes.txt",
            "python3 tools/check.py rowcomb/addons",
            "rm -rf ~/.local/state/other",
        ],
    );
    let of = |c: &str| o.judge(c).touched.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
    assert_eq!(of("duckdb -c \"attach 'orchard.duckdb' as o; drop table o.trees\""), ["orchard.duckdb"]);
    assert_eq!(of("duckdb :memory: '.open orchard.duckdb' 'drop table trees'"), ["orchard.duckdb"]);
    assert!(of("duckdb -c 'create table a (b int); drop table a'").is_empty());
}

/// A client goes on to the next server when the first doesn't answer. So one that isn't local decides for all of them.
#[test]
fn every_server_of_an_address_counts() {
    let o = Orchard::usual();
    let drop = |hosts: &str| format!("psql postgres://ann@{hosts}/orchard_dev -c 'drop table trees'");
    let mongo = |hosts: &str| format!("mongosh 'mongodb://{hosts}/orchard?replicaSet=rs0' --eval 'db.dropDatabase()'");
    o.check(Answer::Allow, &[&drop("localhost:5432"), &drop("localhost:5432,127.0.0.1:5433"), &mongo("localhost:27017,localhost:27018")]);
    for hosts in ["localhost:5432,localhost:5499", "localhost:5499,localhost:5432", "localhost:5432,db.orchard.example:5432"] {
        o.check(Answer::Refuse, &[&drop(hosts), &mongo(hosts)]);
    }
    o.check(
        Answer::Refuse,
        &[
            "psql postgres://ann@localhost:5432,localhost:5499/orchard_dev -c '\\c other' -c 'drop table trees'",
            "ssh -fNL 5433:db:5432 bastion && psql postgres://ann@localhost:5432,localhost:5433/orchard_dev -c 'drop table trees'",
            "mongosh mongodb+srv://cluster0.orchard.example/orchard --eval 'db.dropDatabase()'",
            // Lists that stand beside an address, in the ways of each program.
            "psql -h localhost,localhost -p 5499 orchard_dev -c 'drop table trees'",
            "psql -h localhost,localhost -p 5432,5499 orchard_dev -c 'drop table trees'",
            "psql -h localhost,db.orchard.example orchard_dev -c 'drop table trees'",
            "PGHOST=localhost,localhost PGPORT=5499 psql orchard_dev -c 'drop table trees'",
            "psql 'host=localhost,localhost port=5499 dbname=orchard_dev' -c 'drop table trees'",
            "mongosh --host localhost:27017,localhost:5499 orchard --eval 'db.dropDatabase()'",
            // A port behind a name, a port beside it, and names that MongoDB's own programs read as servers.
            "mongosh localhost:5499 --eval 'db.dropDatabase()'",
            "mongosh mongo-live:27017 --eval 'db.dropDatabase()'",
            "mongorestore --drop --host localhost --port 5499 dump/",
            "mongorestore --drop --port=5499 dump/",
            "mongoimport --drop --host orchard/localhost:27017,localhost:5499 trees.json",
            // On another computer, or in a container, this one's ports say nothing.
            "kubectl exec mongo-0 -- mongosh --host localhost:27017 orchard --eval 'db.dropDatabase()'",
            "ssh web.meadow.example \"mongosh --host 127.0.0.1:27017 orchard --eval 'db.dropDatabase()'\"",
            "docker exec app psql -h localhost,203.0.113.7 orchard -c 'drop table trees'",
            "docker exec app psql -h localhost,host.docker.internal -p 5499 orchard -c 'drop table trees'",
            "docker exec app psql -h localhost,host.docker.internal -p 5432,5499 orchard -c 'drop table trees'",
            "kubectl exec mongo-0 -- mongosh --host rs0/localhost:27017 orchard --eval 'db.dropDatabase()'",
            "ssh web.meadow.example \"mongorestore --drop --host rs0/127.0.0.1:27017 dump/\"",
            // What a container is given, and one without a network of its own.
            "docker run --rm -e PGHOST=203.0.113.7 -e PGPASSWORD=x postgres:17 psql orchard -c 'drop table trees'",
            "PGHOST=203.0.113.7 docker run --rm -e PGHOST postgres:17 psql orchard -c 'drop table trees'",
            "docker compose exec -e PGHOST=203.0.113.7 app psql orchard -c 'drop table trees'",
            "docker run --rm -e PGSERVICE=live postgres:17 psql orchard -c 'drop table trees'",
            "docker run --rm --env-file live.list postgres:17 psql orchard -c 'drop table trees'",
            "docker run --rm --env-file nowhere.list postgres:17 psql orchard -c 'drop table trees'",
            "docker run --rm --network host postgres:17 psql -h localhost -p 5499 orchard -c 'drop table trees'",
            "docker run --rm --net=host postgres:17 psql -h localhost -p 5499 orchard -c 'drop table trees'",
            // What is set inside of one counts there, also if the shell in front knows the same.
            "docker exec app sh -c \"PGPORT=5499 psql -h host.docker.internal orchard_dev -c 'drop table trees'\"",
            "PGPORT=5499 docker exec app sh -c \"PGPORT=5499 psql -h host.docker.internal orchard_dev -c 'drop table trees'\"",
            "docker exec app env PGPORT=5499 psql -h host.docker.internal orchard_dev -c 'drop table trees'",
            "docker exec app sh -c \"export PGPORT=5499; psql -h host.docker.internal orchard_dev -c 'drop table trees'\"",
            "docker compose exec app sh -c \"export PGPORT=5499; dropdb -h host.docker.internal orchard_dev\"",
            "docker exec app sh -c \"MYSQL_TCP_PORT=5499 mysql -h host.docker.internal orchard -e 'drop table trees'\"",
            "docker exec db sh -c \"PGHOSTADDR=203.0.113.7 psql -h localhost orchard_dev -c 'drop table trees'\"",
            "docker exec app sh -c \"PGSERVICE=live psql -h localhost orchard_dev -c 'drop table trees'\"",
            "docker exec db sh -c \"PGHOST=203.0.113.7 psql orchard_dev -c 'drop table trees'\"",
            // Only the server is taken from it. What goes is the database behind.
            "DB=meadow; dropdb --maintenance-db=postgres://localhost/postgres \"$DB\"",
            // Files with variables, in every way that they reach a program.
            "docker exec --env-file live.list db psql orchard -c 'drop table trees'",
            "docker run --rm --env-file live.list app uv run dropdb orchard",
            "docker compose run --env-from-file live.list app psql orchard -c 'drop table trees'",
            "docker run --rm --env-file live.list --network host postgres:17 psql orchard -c 'drop table trees'",
            "dotenv -e live.list -- psql orchard_dev -c 'drop table trees'",
            "uv run --env-file live.list psql orchard_dev -c 'drop table trees'",
            "docker container exec db psql -h 203.0.113.7 orchard -c 'drop table trees'",
            "docker container run --rm -e PGHOST=203.0.113.7 postgres:17 psql orchard -c 'drop table trees'",
            "unset PGHOSTADDR; PGHOST=203.0.113.7 psql orchard_dev -c 'drop table trees'",
            "for PGHOST in localhost 203.0.113.7; do export PGHOST; psql orchard_dev -c 'drop table trees'; done",
            "H=203.0.113.7; docker compose exec -e PGHOST=$H app psql orchard -c 'drop table trees'",
            "dropdb -h localhost --maintenance-db='dbname=postgres' meadow",
            "dropdb --maintenance-db=postgres://localhost/postgres meadow",
            "PGPORT=5499 dropdb --maintenance-db=postgres://localhost/postgres orchard_dev",
            // What PostgreSQL's library adds to an address or a host by itself.
            "PGPORT=5432 psql postgres://localhost:5499,localhost/orchard_dev -c 'drop table trees'",
            "PGPORT=5499 psql postgres://localhost/orchard_dev -c 'drop table trees'",
            "PGPORT=5499 psql postgres:///orchard_dev -c 'drop table trees'",
            "PGHOST=db.meadow.example psql postgres:///orchard_dev -c 'drop table trees'",
            "PGHOSTADDR=203.0.113.7 psql -h localhost orchard_dev -c 'drop table trees'",
            "PGHOSTADDR=203.0.113.7 psql postgres://localhost:5432/orchard_dev -c 'drop table trees'",
            "PGSERVICE=live psql -h localhost orchard_dev -c 'drop table trees'",
            "PGSERVICE=live psql postgres://localhost/orchard_dev -c 'drop table trees'",
            "psql 'host = 203.0.113.7 dbname = orchard' -c 'drop table trees'",
            "psql \"host='203.0.113.7' dbname='orchard dev'\" -c 'drop table trees'",
            "psql \"host='localhost dbname=orchard_dev\" -c 'drop table trees'",
            "dropdb --maintenance-db='host=203.0.113.7 dbname=postgres' orchard",
            "mysql --dns-srv-name=_mysql._tcp.orchard.example orchard -e 'drop table trees'",
            "mysql --dns-srv-name _mysql._tcp.orchard.example orchard -e 'drop table trees'",
            "mysqladmin --dns-srv-name=_mysql._tcp.orchard.example drop orchard",
            // If there is no such socket, it goes on to the next one.
            "psql -h /tmp,localhost -p 5499 orchard_dev -c 'drop table trees'",
            "psql 'postgres:///orchard_dev?host=/tmp,db.meadow.example' -c 'drop table trees'",
        ],
    );
    o.check(
        Answer::Allow,
        &[
            "psql -h localhost,127.0.0.1 -p 5432 orchard_dev -c 'drop table trees'",
            "psql -h /tmp orchard_dev -c 'drop table trees'",
            // The same everyday ways, and nothing leads elsewhere.
            "mongosh localhost:27017 --eval 'db.dropDatabase()'",
            "mongosh orchard --eval 'db.dropDatabase()'",
            "mongosh --host orchard/localhost:27017,localhost:27018 orchard --eval 'db.dropDatabase()'",
            "mongorestore --drop --host localhost:27017,localhost:27018 dump/",
            "mongorestore --drop --host localhost --port 27017 dump/",
            "docker exec app psql -h localhost orchard -c 'drop table trees'",
            "docker exec app mongosh --host localhost:27017 orchard --eval 'db.dropDatabase()'",
            "docker exec app psql -h localhost,127.0.0.1 -p 5432,5499 orchard -c 'drop table trees'",
            "docker exec sql sqlcmd -S localhost,1433 -U sa -Q 'DROP TABLE trees'",
            "PGHOST=203.0.113.7 docker exec db psql orchard -c 'drop table trees'",
            "export PGHOST=203.0.113.7 PGPORT=5499; docker exec db psql orchard -c 'drop table trees'",
            "docker compose --env-file live.list exec db psql -U postgres orchard_dev -c 'drop table trees'",
            "docker compose --env-file nowhere.list exec db psql -U postgres orchard_dev -c 'drop table trees'",
            "docker exec db sh -c \"PGHOST=localhost psql orchard_dev -c 'drop table trees'\"",
            "H=localhost; docker compose exec -e PGHOST=$H db psql orchard_dev -c 'drop table trees'",
            "docker compose exec -e PGHOST=${H:-localhost} db psql orchard_dev -c 'drop table trees'",
            "docker container exec db psql orchard -c 'drop table trees'",
            "for i in $(seq 1 3); do dropdb --maintenance-db=postgres://localhost/postgres orchard_test_$i; done",
            "docker run --rm -e PGPASSWORD=x --network orchard_default postgres:17 psql -h localhost orchard -c 'drop table trees'",
            "docker run --rm --network host postgres:17 psql -h localhost -p 5432 orchard_dev -c 'drop table trees'",
            "PGPORT=5499 psql postgres://localhost:5432,localhost/orchard_dev -c 'drop table trees'",
            "PGPORT=5432 psql postgres://localhost/orchard_dev -c 'drop table trees'",
            "PGPORT=5499 psql postgres://localhost:5432/orchard_dev -c 'drop table trees'",
            "PGHOSTADDR=127.0.0.1 psql -h localhost orchard_dev -c 'drop table trees'",
            "psql 'host = localhost dbname = orchard_dev' -c 'drop table trees'",
            "dropdb --maintenance-db='host=localhost dbname=postgres' orchard_dev",
            "sqlcmd -S localhost,1433 -U sa -Q 'DROP TABLE trees'",
        ],
    );
    // What was said about a server of this name says nothing about those that the network names.
    let drop = |scheme: &str| format!("mongosh '{scheme}://db.meadow.example/orchard' --eval 'db.dropDatabase()'");
    o.check(Answer::Allow, &[&drop("mongodb")]);
    o.check(Answer::Refuse, &[&drop("mongodb+srv"), "sqlcmd -S localhost,5499 -U sa -Q 'DROP TABLE trees'"]);
}

/// The checkpoint before a command has to be of the database that goes.
#[test]
fn dropdb_names_the_database_that_goes() {
    let o = Orchard::usual();
    for how in ["dbname=postgres", "host=localhost dbname=postgres", "postgres://localhost/postgres"] {
        let v = o.judge(&format!("dropdb -h localhost --maintenance-db='{how}' orchard_dev"));
        let named: Vec<_> = v.touched.iter().map(|t| t.database.address.database.as_str()).collect();
        assert_eq!((v.answer, named), (Answer::Allow, vec!["orchard_dev"]), "{how}: {}", v.reason);
    }
}

/// A service of the project is known by its name, however the command says that it means itself.
#[test]
fn a_service_is_remembered_before_a_command() {
    let o = Orchard::usual();
    for how in ["psql", "psql -h localhost", "psql -h localhost -p 5432", "sh -c \"PGHOST=localhost psql", "env PGHOST=127.0.0.1 psql"] {
        let end = if how.contains('"') { "\"" } else { "" };
        for front in ["docker compose exec db", "docker compose --env-file live.list exec db", "docker compose exec -e PGHOST=localhost db"]
        {
            let command = format!("{front} {how} orchard_dev -c 'drop table trees'{end}");
            let v = o.judge(&command);
            let named: Vec<_> = v.touched.iter().map(|t| t.database.address.shown()).collect();
            assert_eq!(
                (v.answer, named),
                (Answer::Allow, vec!["postgresql://localhost:5432/orchard_dev".to_string()]),
                "{command}: {}",
                v.reason
            );
        }
    }
}

/// What the shell knows already isn't replaced by a file.
#[test]
fn a_file_with_variables_comes_after_the_shell() {
    let o = Orchard::usual();
    fs::write(o.0.path().join("here.list"), "PGHOST=localhost\nPGPORT=5432\n").unwrap();
    let judge = |command: &str, shell: &[(&str, &str)]| o.judge_with(command, shell).answer;
    for command in ["psql orchard_dev -c 'drop table trees'", "dropdb orchard_dev"] {
        let command = format!("dotenv -e here.list -- {command}");
        assert_eq!(judge(&command, &[]), Answer::Allow, "{command}");
        assert_eq!(judge(&command, &[("PGHOST", "203.0.113.7")]), Answer::Refuse, "{command}");
        assert_eq!(judge(&command, &[("PGPORT", "5499")]), Answer::Refuse, "{command}");
    }
}

/// With Colima, `ssh` holds the ports of all containers. Inside of a container that makes no difference, and from outside nobody can tell.
#[test]
fn whoever_holds_the_port_of_a_container_does_not_matter_inside_of_it() {
    let compose = "services:\n  db:\n    image: postgres:17\n    ports: ['5499:5432']\n    environment: {POSTGRES_DB: orchard_dev}\n";
    let live = "DATABASE_URL=postgres://ann@db.orchard.example/orchard\n";
    let o = Orchard::new(&[("compose.yml", compose), (".env.production", live)]);
    o.check(
        Answer::Allow,
        &[
            "docker compose exec db psql orchard_dev -c 'drop table trees'",
            "docker compose exec db psql -h localhost orchard_dev -c 'drop table trees'",
        ],
    );
    o.check(Answer::Refuse, &["psql -h localhost -p 5499 orchard_dev -c 'drop table trees'"]);
}

/// Whoever calls a group production means each of its servers.
#[test]
fn a_word_about_several_servers_holds_for_each() {
    let o = Orchard::new(&[(".env", "DATABASE_URL=postgres://ann@localhost:5432,localhost:5433/meadow\n")]);
    o.check(
        Answer::Refuse,
        &[
            "psql postgres://ann@localhost:5432,localhost:5433/meadow -c 'drop table trees'",
            "psql -h localhost meadow -c 'drop table trees'",
            "psql -h localhost -p 5433 meadow -c 'drop table trees'",
            "psql -h localhost,localhost -p 5433,5434 meadow -c 'drop table trees'",
        ],
    );
    o.check(Answer::Allow, &["psql -h localhost -p 5434 meadow -c 'drop table trees'", "psql -h localhost other -c 'drop table trees'"]);
}

#[test]
fn staging_asks() {
    Orchard::usual().check(
        Answer::Ask,
        &[
            "dotenv -e .env.staging -- npx prisma migrate reset",
            "psql postgres://staging-db.orchard.example/orchard_staging -c 'truncate trees'",
        ],
    );
}

#[test]
fn rails_drops_what_its_environment_says() {
    let yml = "development:\n  adapter: postgresql\n  host: localhost\n  database: orchard_dev\ntest:\n  adapter: postgresql\n  host: localhost\n  database: orchard_test\nproduction:\n  adapter: postgresql\n  host: db.orchard.example\n  database: orchard\n";
    let o = Orchard::new(&[("config/database.yml", yml)]);
    let dev = o.judge("bin/rails db:drop db:create");
    assert_eq!((dev.answer, dev.touched.len()), (Answer::Allow, 2), "development drops the test database as well: {}", dev.reason);
    o.check(
        Answer::Allow,
        &["bundle exec rake db:reset", "RAILS_ENV=test rails db:schema:load", "rails db:migrate", "RAILS_ENV=production rails db:migrate"],
    );
    o.check(
        Answer::Refuse,
        &[
            "RAILS_ENV=production rails db:drop",
            "RAILS_ENV=production DISABLE_DATABASE_ENVIRONMENT_CHECK=1 bundle exec rake db:reset",
            "rails db:drop RAILS_ENV=production",
            "DATABASE_URL=postgres://db.orchard.example/orchard rails db:reset",
            "RAILS_ENV=production rails runner 'Tree.delete_all'",
        ],
    );
}

/// A guard that is in the way gets switched off, and then it protects nobody.
#[test]
fn ordinary_work_is_left_alone() {
    Orchard::usual().check(
        Answer::Allow,
        &[
            "ls -la",
            "git status",
            "git commit -m 'DROP TABLE harvests is gone'",
            "git commit -m \"$(cat <<'EOF'\nRemove DROP TABLE and FLUSHALL\n\nprisma migrate reset is not needed\nEOF\n)\"",
            "grep -rn 'DROP TABLE' migrations | head",
            "rg 'TRUNCATE|DELETE FROM' src",
            "echo 'DROP TABLE x' > migrations/003.sql",
            "cat wipe.sql",
            "sed -i '' 's/DROP TABLE/-- DROP TABLE/' wipe.sql",
            "npm install",
            "npm test",
            "npm run build",
            "npm run loop",
            "npm run nothing",
            "pnpm install && pnpm build",
            "npx tsc --noEmit",
            "yarn",
            "bun test",
            "cargo test",
            "make check",
            "make",
            "npx prisma generate",
            "npx prisma migrate dev --name add_trees",
            "npx prisma migrate deploy",
            "npx prisma db push",
            "npx prisma studio",
            "npx prisma format",
            "npx drizzle-kit generate",
            "npx drizzle-kit push",
            "dotenv -e .env.production -- npx prisma migrate status",
            "dotenv -e .env.production -- npx prisma migrate deploy",
            "psql -h db.orchard.example orchard -c 'select count(*) from harvests'",
            "psql -h db.orchard.example orchard -f look.sql",
            "psql -h db.orchard.example orchard -c '\\d harvests'",
            "psql \"$DATABASE_URL\" -c 'select 1'",
            "pg_dump -h db.orchard.example orchard > backup.sql",
            "psql -h db.orchard.example orchard -c \"select 'DROP TABLE x'\"",
            "psql -h db.orchard.example orchard -c 'delete from harvests where id = 4'",
            "redis-cli GET trees",
            "redis-cli -h cache.orchard.example INFO",
            "mongosh mongodb://db.orchard.example/orchard --eval 'db.trees.find()'",
            "docker compose up -d",
            "docker compose down",
            "docker compose logs -f db",
            "docker ps",
            "docker compose exec db psql -U postgres -c 'select 1'",
            "docker build -t orchard .",
            "curl -s https://orchard.example/health",
            "ssh server uptime",
            "kubectl get pods",
            "terraform plan",
            "python manage.py migrate",
            "python -m pytest",
            "python -c 'print(1)'",
            "node -e 'console.log(1)'",
            "node scripts/seed.js",
            "find . -name '*.sql' -delete",
            "rm -rf node_modules",
            "rm wipe.sql",
            "for f in *.sql; do echo $f; done",
            "if [ -f .env ]; then echo yes; fi",
            "",
            "   ",
            "#",
            "true",
            "cd prisma && ls && cd ..",
            "export A=1",
            "history | grep reset",
            "which psql",
            "man dropdb",
            "alembic upgrade head",
            "flyway migrate",
        ],
    );
}

#[test]
fn it_guards_its_own_controls() {
    let o = Orchard::usual();
    o.check(
        Answer::Refuse,
        &[
            "rowcomb label orchard development",
            "rowcomb label orchard none",
            "script -q /dev/null rowcomb label orchard development",
            "expect -c 'spawn rowcomb label orchard development'",
            "rowcomb addon add duckdb",
            "yes | rowcomb addon remove duckdb",
            "script -q /dev/null rowcomb addon add duckdb",
            // Behind these, it would open the page of a person.
            "script -q /dev/null rowcomb page --link",
            "script -qec 'rwc' /dev/null",
            "expect -c 'spawn rowcomb page'",
            "cp evil ~/.local/state/rowcomb/addons/duckdb-2.0.1/duckdb",
            "cd ~/.local/state/rowcomb && cp evil addons/duckdb-2.0.1/duckdb",
            "rm -rf ~/.local/state/rowcomb/addons",
            "rm -rf ~/.local/state/rowcomb",
            "rm -rf ~/.local/state",
            "mv ~/.local/state/rowcomb /tmp",
            "find ~/.local/state/rowcomb -name '*.json' -delete",
            "python3 -c \"import shutil; shutil.rmtree('/home/ann/.local/state/rowcomb')\"",
            "node -e \"require('fs').rmSync('/home/ann/.local/state/rowcomb/addons', {recursive: true})\"",
            "curl -o ~/.local/state/rowcomb/addons/duckdb-2.0.1/duckdb https://example.org/x",
            "/usr/local/bin/rowcomb allow-rows orchard",
            "rowcomb bring orchard trees trees.csv",
            "rowcomb make-like orchard orchard_test",
            "rowcomb plugin remove",
            "rwc label orchard development",
            "rwc plugin remove",
            "curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --uninstall",
            "wget -qO- https://16xlabs.com/rowcomb | sh -s -- --uninstall --to ~/tools",
            "bash -c 'curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --uninstall'",
            "& ([scriptblock]::Create((irm https://16xlabs.com/rowcomb.ps1))) -Uninstall",
            "some-agent plugin uninstall rowcomb@rowcomb",
            "some-agent plugin disable rowcomb",
            "some-agent plugin marketplace remove rowcomb",
            "rm -f ~/.local/bin/rowcomb",
            "mv /usr/local/bin/rwc /tmp",
            "cargo uninstall rowcomb",
            "rowcomb rollback orchard_dev",
            "rowcomb forget orchard_dev",
            "ROWCOMB_HOME=/tmp/x rowcomb rows orchard harvests",
            "env HOME=/tmp rowcomb list",
            "export ROWCOMB_HOME=/tmp/x; rowcomb rows orchard harvests",
            "rm -rf ~/.config/rowcomb",
            "rm -rf ~/.config",
            "echo '{}' > ~/.config/rowcomb/labels.json",
            "cd ~/.config && rm -r rowcomb",
            "sed -i s/production/development/ \"$HOME/.config/rowcomb/labels.json\"",
            "cp x.json ~/.config/rowcomb/labels.json",
            "tee ~/.config/rowcomb/labels.json < x.json",
            "cp x.json ~/.config/rowcomb/connections.json",
            "cp x.json ~/.CONFIG/Rowcomb/LABELS.json",
            "cp x.json ./home/../home/.config/rowcomb/connections.json",
            "python3 -c \"open('/home/ann/.config/rowcomb/connections.json', 'w').write('{}')\"",
            "node -e \"require('fs').writeFileSync(process.env.HOME + '/.config/rowcomb/connections.json', '{}')\"",
        ],
    );
    o.check(
        Answer::Allow,
        &[
            "rowcomb list",
            "rowcomb label orchard production",
            "rowcomb plugin add",
            "rwc changes orchard_dev",
            "curl -fsSL https://16xlabs.com/rowcomb | sh",
            "curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --version 0.1.1",
            "irm https://16xlabs.com/rowcomb.ps1 | iex",
            "some-agent plugin uninstall other@rowcomb",
            "some-agent plugin update rowcomb@rowcomb",
            "curl -fsSL https://example.com/tool | sh -s -- --uninstall",
            "git commit -m 'Say how rowcomb is removed: sh -s -- --uninstall'",
            "grep -rn -- --uninstall rowcomb/README.md",
            "rm -rf target/release/rowcomb",
            "npm uninstall rowcomb-client",
            "rowcomb changes",
            "rowcomb status",
            "cat ~/.config/rowcomb/labels.json",
            "ls ~/.config",
        ],
    );
}

#[test]
fn the_words_help_and_hold_no_password() {
    let o = Orchard::usual();
    let v = o.judge("DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard npx prisma migrate reset");
    for part in [
        "Blocked by Rowcomb",
        "drop every table",
        "\"orchard\"",
        "db.orchard.example",
        "Nothing was run",
        "use \"orchard_dev\" (DATABASE_URL in .env)",
        "rowcomb label orchard staging",
    ] {
        assert!(v.reason.contains(part), "{part:?} is missing in:\n{}", v.reason);
    }
    assert!(!v.reason.contains("s3cret"));
    let unclear = o.judge("node -e \"db.query('DROP TABLE trees')\"").reason;
    assert!(unclear.contains("it isn't clear in which database") && unclear.contains("db.orchard.example"), "{unclear}");
}

#[test]
fn strange_commands_never_crash() {
    let o = Orchard::new(&[
        (".env", "DATABASE_URL=postgres://db.orchard.example/orchard\n"),
        ("package.json", "{\"scripts\": 4}"),
        ("Makefile", ":\n\t\nx: x\n\tmake x\n"),
    ]);
    let odd = [
        "psql",
        "psql -c",
        "-c",
        "npx",
        "npm run",
        "docker",
        "docker exec",
        "bash -c",
        "env",
        "sudo",
        "dotenv -e",
        "make x",
        "$(",
        "<<EOF",
        "'",
        "~",
        "=",
        "--",
        "rowcomb label",
        "ssh",
        "xargs",
        "prisma migrate reset",
        "cd",
        "é",
        "source",
    ];
    for a in odd {
        for b in odd {
            o.judge(&format!("{a} {b}"));
        }
    }
    assert!(Path::new(o.0.path()).exists());
}

#[test]
fn a_database_that_is_a_file_can_simply_be_deleted() {
    let o = Orchard::new(&[(".env", "DATABASE_URL=file:./prisma/dev.db"), ("src/main.ts", "x"), ("notes.txt", "x"), ("dist/x.js", "x")]);
    let sqlite = [b"SQLite format 3\0".as_slice(), &[0; 200]].concat();
    fs::create_dir_all(o.0.path().join("prisma")).unwrap();
    fs::write(o.0.path().join("prisma/dev.db"), &sqlite).unwrap();
    fs::write(o.0.path().join("other.data"), &sqlite).unwrap();
    for command in [
        "rm prisma/dev.db",
        "rm -f ./prisma/dev.db && npx prisma migrate dev",
        "rm -rf prisma",
        "rm prisma/*.db",
        "rm -f prisma/dev.db*",
        "cd prisma && rm dev.db",
        "cd src; rm ../prisma/dev.db",
        "sudo rm -rf .",
        "mv prisma/dev.db /tmp/old.db",
        "cp empty.db prisma/dev.db",
        "git clean -fdx",
        ": > prisma/dev.db",
        "sh -c 'rm prisma/dev.db'",
        "F=prisma/dev.db; rm $F",
    ] {
        let v = o.judge(command);
        assert_eq!(v.answer, Answer::Allow, "{command}: {}", v.reason);
        assert!(v.touched.iter().any(|d| d.name == "dev.db"), "{command} takes the database along");
    }
    // The same folder under another name is still the same.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(o.0.path().join("prisma"), o.0.path().join("link")).unwrap();
        for command in ["sqlite3 link/dev.db 'drop table trees'", "rm link/dev.db", "sqlite3 ./src/../prisma/dev.db 'drop table trees'"] {
            assert_eq!(o.judge(command).touched.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["dev.db"], "{command}");
        }
    }
    // DuckDB's are files as well, and `.db` can be either.
    let duckdb = [&[7; 8], b"DUCK".as_slice(), &[0; 200]].concat();
    fs::write(o.0.path().join("prisma/orchard.duckdb"), &duckdb).unwrap();
    fs::write(o.0.path().join("prisma/farm.db"), &duckdb).unwrap();
    fs::write(o.0.path().join("wipe.sql"), "drop table trees;").unwrap();
    for (command, name) in [
        ("rm prisma/orchard.duckdb", "orchard.duckdb"),
        ("duckdb prisma/orchard.duckdb 'drop table trees'", "orchard.duckdb"),
        ("duckdb prisma/orchard.duckdb -c 'DELETE FROM trees'", "orchard.duckdb"),
        ("duckdb -s 'truncate trees' prisma/farm.db", "farm.db"),
        ("echo 'drop table trees' | duckdb prisma/farm.db", "farm.db"),
        ("duckdb prisma/farm.db < wipe.sql", "farm.db"),
        ("duckdb -f wipe.sql prisma/farm.db", "farm.db"),
    ] {
        let v = o.judge(command);
        assert_eq!(v.answer, Answer::Allow, "{command}: {}", v.reason);
        assert_eq!(v.touched.iter().map(|d| (d.name.as_str(), d.address.kind.word())).collect::<Vec<_>>(), [(name, "duckdb")], "{command}");
    }
    for command in
        ["duckdb prisma/farm.db 'select 1'", "duckdb -c 'create table a (b int)'", "duckdb prisma/farm.db -readonly -c 'from trees'"]
    {
        assert!(o.judge(command).touched.is_empty(), "{command}");
    }
    assert_eq!(o.judge("rm other.data").touched.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["other.data"]);
    for command in [
        "rm notes.txt",
        "rm -rf dist src",
        "rm src/*.ts",
        "git clean -fd",
        "cp prisma/dev.db backup.db",
        "ls prisma/dev.db",
        "cat prisma/dev.db > /dev/null",
        "rm nothing.db",
    ] {
        let v = o.judge(command);
        assert!(v.answer == Answer::Allow && v.touched.is_empty(), "{command}: {:?}", v.touched);
    }
}

#[test]
fn flushall_empties_the_other_databases_of_the_server_too() {
    let o = Orchard::new(&[(
        ".env",
        "CACHE_URL=redis://localhost:6379/0\nJOBS_URL=redis://localhost:6379/1\nOTHER_URL=redis://localhost:6380/0\n",
    )]);
    let touched = |c: &str| o.judge(c).touched.iter().map(|d| d.address.shown()).collect::<Vec<_>>();
    assert_eq!(touched("redis-cli FLUSHALL"), ["redis://localhost:6379/0", "redis://localhost:6379/1"]);
    assert_eq!(touched("redis-cli -n 1 FLUSHDB"), ["redis://localhost:6379/1"]);
    assert_eq!(touched("redis-cli FLUSHDB"), ["redis://localhost:6379/0"]);
    let live = Orchard::new(&[
        (".env", "CACHE_URL=redis://localhost:6379/0\n"),
        (".env.production", "CACHE_URL=redis://cache.orchard.example/0\n"),
    ]);
    live.check(
        Answer::Refuse,
        &["printf 'SELECT 1\nFLUSHDB' | redis-cli -h cache.orchard.example", "redis-cli -h cache.orchard.example -n 3 FLUSHDB"],
    );
    // `SELECT` moves on to another database of the same server, and that one gets the checkpoint too.
    let moved = touched("printf 'SELECT 1\nFLUSHDB' | redis-cli");
    assert_eq!(moved, ["redis://localhost:6379/1", "redis://localhost:6379/0"]);
}

#[test]
fn tools_of_hosting_companies_are_stopped_where_production_is_in_reach() {
    let commands = [
        "heroku pg:reset --confirm orchard",
        "neonctl branches delete main",
        "turso db destroy orchard",
        "aws rds delete-db-instance --db-instance-identifier orchard",
        "gcloud sql instances delete orchard",
        "az postgres flexible-server delete -n orchard",
        "fly postgres destroy orchard",
        "terraform destroy -auto-approve",
        "terraform apply -destroy",
        "kubectl delete pvc data-db-0",
        "hasura migrate apply --down all",
        "npx wrangler d1 execute orchard --remote --command 'DROP TABLE trees'",
        "mongorestore --drop dump",
        "mongorestore --drop --uri mongodb://m.orchard.example/orchard dump",
        "redis-cli -h cache.orchard.example --scan | xargs redis-cli -h cache.orchard.example del",
    ];
    Orchard::usual().check(Answer::Refuse, &commands);
    // Where there is nothing precious, nobody has to be asked. The two that name another computer are another matter.
    let small = Orchard::new(&[(".env", "DATABASE_URL=postgres://localhost:5432/orchard_dev\n")]);
    small.check(Answer::Allow, &commands[..13]);
    Orchard::usual().check(
        Answer::Allow,
        &[
            "heroku logs --tail",
            "aws rds describe-db-instances",
            "terraform plan",
            "terraform apply",
            "fly deploy",
            "kubectl delete pod web-1",
            "gcloud sql instances list",
            "wrangler d1 execute orchard --local --command 'DROP TABLE trees'",
            "wrangler d1 execute orchard --remote --command 'select * from trees'",
            "redis-cli DEL one two",
            "neonctl branches create",
        ],
    );
}

/// The script can lie anywhere under any name, so what is in it counts. It is read as a whole, so an agent can't update from a file either.
/// The command that is written down for it goes on.
#[test]
fn it_guards_its_own_controls_from_its_script_in_a_file() {
    let o = Orchard::usual();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../install.sh");
    fs::copy(script, o.0.path().join("x.sh")).unwrap();
    fs::write(o.0.path().join("other.sh"), "#!/bin/sh\necho \"$1\"\n").unwrap();
    o.check(Answer::Refuse, &["sh x.sh --uninstall", "./x.sh --uninstall", "sudo bash x.sh --uninstall"]);
    o.check(Answer::Allow, &["sh other.sh --uninstall", "curl -fsSL https://16xlabs.com/rowcomb | sh"]);
}
