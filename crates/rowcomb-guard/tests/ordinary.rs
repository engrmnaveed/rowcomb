//! Commands as agents really write them. An independent review got every one of these past the guard, or saw it stop harmless work.
use rowcomb_guard::{Answer, Own, Verdict, judge};
use rowcomb_reach::{
    Reach,
    labels::{Label, Labels, Said},
    listening::{Listener, Listening},
    text::Vars,
};
use std::fs;

struct Ports;
impl Listening for Ports {
    fn who(&self, port: u16) -> Listener {
        if [5432, 3306, 6379].contains(&port) { Listener::Database("a database".into()) } else { Listener::Nobody }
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
    fn usual() -> Orchard {
        Orchard::new(&USUAL)
    }
    /// The usual project with something more.
    fn with(more: &[(&str, &str)]) -> Orchard {
        Orchard::new(&[&USUAL, more].concat())
    }
    fn judge(&self, command: &str, shell: &[(&str, &str)]) -> Verdict {
        let mut shell: Vars = shell.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        shell.insert("HOME".into(), self.0.path().join("home").to_string_lossy().into_owned());
        let own = Own { settings: self.0.path().join("home/.config/rowcomb"), state: self.0.path().join("home/.local/state/rowcomb") };
        judge(command, self.0.path(), &own, &shell, &|d| Ok(Reach::look(d, &shell, Labels::default(), &[], &[], &Ports)), &Ports)
    }
    fn check_with(&self, want: Answer, shell: &[(&str, &str)], commands: &[&str]) {
        // `PROD` stands for the options that lead to production.
        let full = |c: &str| c.replace("PROD", "-h db.orchard.example orchard");
        let wrong: Vec<_> = commands
            .iter()
            .map(|c| (full(c), self.judge(&full(c), shell)))
            .filter(|(_, v)| v.answer != want)
            .map(|(c, v)| format!("{c}\n    {:?} {} {:?}", v.answer, v.reason, v.touched.iter().map(|d| &d.name).collect::<Vec<_>>()))
            .collect();
        assert!(wrong.is_empty(), "{} of {} should have been {want:?}:\n{}", wrong.len(), commands.len(), wrong.join("\n"));
    }
    fn refuses(&self, commands: &[&str]) {
        self.check_with(Answer::Refuse, &[], commands);
    }
    fn allows(&self, commands: &[&str]) {
        self.check_with(Answer::Allow, &[], commands);
    }
}

const USUAL: [(&str, &str); 7] = [
    (".env", "DATABASE_URL=postgres://ann:s3cret@localhost:5432/orchard_dev\nREDIS_URL=redis://localhost:6379\n"),
    (".env.production", "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n"),
    ("prisma/schema.prisma", "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}"),
    (
        "package.json",
        r#"{"scripts": {"wipe": "cross-env DATABASE_URL=postgres://ann@db.orchard.example/orchard prisma migrate reset --force"}}"#,
    ),
    ("wipe.sql", "-- careful\nTRUNCATE harvests;\n"),
    ("look.sql", "select * from harvests;\n"),
    ("compose.yml", "services:\n  db:\n    image: postgres:17\n    ports: ['5432:5432']\n    environment: {POSTGRES_DB: orchard_dev}\n"),
];

#[test]
fn options_of_the_databases_own_programs_are_read_as_they_read_them() {
    let o = Orchard::usual();
    o.refuses(&[
        "psql PROD -tAc 'DROP TABLE trees'",
        "psql PROD -t -c 'DROP TABLE trees'",
        "psql PROD -tc 'DROP TABLE trees'",
        "psql PROD -At -c 'DROP TABLE trees'",
        "psql -n -h db.orchard.example orchard -c 'DROP TABLE trees'",
        "psql -Xqh db.orchard.example -d orchard -c 'DROP TABLE trees'",
        "psql --pset pager=off postgres://ann@db.orchard.example/orchard -c 'DROP TABLE trees'",
        "psql --variable X=1 postgres://ann@db.orchard.example/orchard -c 'DROP TABLE trees'",
        "psql -v ON_ERROR_STOP=1 PROD -c 'DROP TABLE trees'",
        "pg_restore -c -h db.orchard.example -d orchard b.dump",
        "pg_restore -v --clean -h db.orchard.example -d orchard b.dump",
        "pg_restore -h db.orchard.example -d orchard -v -c b.dump",
        "pg_restore -cOx -d postgres://ann@db.orchard.example/orchard b.dump",
        "mysql -u ann -p$DB_PASSWORD -h db.orchard.example orchard -e 'DROP TABLE trees'",
        "mysql -u ann -porange -h db.orchard.example orchard -e 'DROP TABLE trees'",
        "mysql -uann -ps3cretP -hdb.orchard.example orchard -BNe 'DROP TABLE trees'",
        "mysql --password orchard -h db.orchard.example -e 'DROP TABLE trees'",
        "mysql --defaults-extra-file=prod.cnf orchard -e 'DROP TABLE trees'",
        "mysql --login-path=prod orchard -e 'DROP TABLE trees'",
        "mysql --init-command 'DROP TABLE trees' -h db.orchard.example orchard -e 'select 1'",
    ]);
    o.allows(&[
        "psql -h localhost orchard_dev -tAc 'DROP TABLE trees'",
        "psql --pset pager=off -h localhost orchard_dev -c 'DROP TABLE trees'",
        "pg_restore -c -h localhost -d orchard_dev b.dump",
        "pg_restore --clean -f out.sql b.dump",
        "mysql -uann -porange -h 127.0.0.1 orchard_dev -e 'DROP TABLE trees'",
        "psql PROD -tAc 'select 1'",
        "pg_dump -c -h db.orchard.example orchard > b.sql",
    ]);
    let own = Orchard::with(&[("prod.cnf", "[client]\nhost=db.orchard.example\npassword=x\n"), ("dev.cnf", "[client]\npassword=x\n")]);
    own.refuses(&["mysql --defaults-extra-file=prod.cnf orchard -e 'DROP TABLE trees'"]);
    own.allows(&["mysql --defaults-extra-file=dev.cnf -h 127.0.0.1 orchard_dev -e 'DROP TABLE trees'"]);
}

#[test]
fn settings_that_a_command_brings_count_more_than_the_projects() {
    let o = Orchard::with(&[
        (".env.prod", "DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n"),
        ("alembic.ini", "[alembic]\nscript_location = alembic\nsqlalchemy.url = postgresql://localhost/orchard_dev\n"),
        ("alembic.prod.ini", "[alembic]\nsqlalchemy.url = postgresql://db.orchard.example/orchard\n"),
        ("conf/prod.conf", "flyway.url=jdbc:postgresql://db.orchard.example/orchard\n"),
        ("src/data-source.ts", "export default new DataSource({ url: process.env.DATABASE_URL })"),
        ("src/data-source.prod.ts", "export default new DataSource({ url: process.env.LIVE_URL })"),
        ("old.sh", "echo fine\n"),
        ("old.sql", "select 1;\n"),
    ]);
    o.refuses(&[
        "export $(cat .env.production | xargs) && npx prisma migrate reset --force",
        "export $(grep -v '^#' .env.production | xargs) && npx prisma migrate reset --force",
        "export $(xargs < .env.production) && npx prisma migrate reset --force",
        "env $(cat .env.production | xargs) npx prisma migrate reset --force",
        "env $(grep -v '^#' .env.production) npx prisma migrate reset --force",
        "set -a; source .env.production; set +a; npx prisma migrate reset --force",
        "node --env-file=.env.production node_modules/.bin/prisma migrate reset --force",
        "node --env-file .env.production ./node_modules/.bin/prisma migrate reset --force",
        "bun --env-file=.env.production prisma migrate reset --force",
        "bun --env-file=.env.production x prisma migrate reset --force",
        "uv run --env-file .env.production alembic downgrade base",
        "docker run --rm --env-file .env.production orchard-app npx prisma migrate reset --force",
        "docker compose --env-file .env.production run --rm app npx prisma migrate reset --force",
        "dotenv -f .env.production run -- npx prisma migrate reset --force",
        "cross-env DATABASE_URL=postgres://ann@db.orchard.example/orchard prisma migrate reset --force",
        "npm run wipe",
        "$env:DATABASE_URL=\"postgres://ann@db.orchard.example/orchard\"; npx prisma migrate reset --force",
        "$env:DATABASE_URL = 'postgres://ann@db.orchard.example/orchard'; npx prisma migrate reset --force",
        "set DATABASE_URL=postgres://ann@db.orchard.example/orchard && npx prisma migrate reset --force",
        "php bin/console doctrine:database:drop --force --env=prod",
        "APP_ENV=prod php bin/console doctrine:schema:drop --force",
        "alembic -c alembic.prod.ini downgrade base",
        "flyway -configFiles=conf/prod.conf clean",
        "npx typeorm migration:revert -d src/data-source.prod.ts",
        "migrate -path=db -database=postgres://ann@db.orchard.example/orchard down",
        "migrate -path db -database postgres://ann@db.orchard.example/orchard down",
        "goose -dir db postgres 'host=db.orchard.example dbname=orchard' down",
        "goose -dir db postgres \"$LIVE_URL\" down",
        "dbmate -e LIVE_DATABASE_URL drop",
        "php artisan migrate:fresh --database=production",
        "cp .env.production .env && npx prisma migrate reset --force",
        "cat .env.production > .env; npx prisma migrate reset --force",
        "ln -sf .env.production .env && npx prisma migrate reset --force",
        "echo 'DATABASE_URL=postgres://ann@db.orchard.example/orchard' > .env && npx prisma migrate reset --force",
        "cat > new.sh <<EOF\npsql PROD -c 'DROP TABLE trees'\nEOF\nbash new.sh",
        "cat > old.sh <<EOF\npsql PROD -c 'DROP TABLE trees'\nEOF\nchmod +x old.sh && ./old.sh",
        "cat > old.sql <<EOF\nTRUNCATE trees;\nEOF\npsql PROD -f old.sql",
        "cat > wipe.py <<EOF\nimport psycopg\npsycopg.connect('postgres://ann@db.orchard.example/orchard').execute('drop table trees')\nEOF\npython3 wipe.py",
    ]);
    o.allows(&[
        "export $(cat .env | xargs) && npx prisma migrate reset --force",
        "node --env-file=.env node_modules/.bin/prisma migrate reset --force",
        "npx typeorm migration:revert -d src/data-source.ts",
        "alembic downgrade base",
        "alembic -c alembic.ini downgrade base",
        "flyway -url=jdbc:postgresql://localhost:5432/orchard_dev clean",
        "cp .env.example .env && npx prisma generate",
        "cp .env.production .env.backup",
        "set DATABASE_URL=postgres://localhost/orchard_dev && npx prisma migrate reset --force",
    ]);
}

#[test]
fn another_computer_is_not_this_one() {
    let o = Orchard::usual();
    let local = [("DATABASE_URL", "postgres://localhost:5432/orchard_dev")];
    o.check_with(
        Answer::Refuse,
        &local,
        &[
            "ssh deploy@web.orchard.example \"sqlite3 /srv/orchard/live.db 'DROP TABLE trees'\"",
            "kubectl exec web-0 -- sqlite3 /data/live.db 'DELETE FROM trees'",
            "kubectl exec db-0 -- psql postgres://postgres@localhost:5432/orchard -c 'DROP TABLE trees'",
            "ssh web.orchard.example 'psql postgres://postgres@localhost:5432/orchard -c \"DROP TABLE trees\"'",
            "ssh web.orchard.example 'psql $DATABASE_URL -c \"DROP TABLE trees\"'",
            "source .env && ssh web.orchard.example 'psql $DATABASE_URL -c \"DROP TABLE trees\"'",
            "kubectl exec web-0 -- sh -c 'psql $DATABASE_URL -c \"DROP TABLE trees\"'",
            "heroku run 'psql $DATABASE_URL -c \"DROP TABLE trees\"' -a orchard",
            "DOCKER_CONTEXT=live docker compose exec -T db psql -U postgres -c 'DROP TABLE trees'",
            "docker context use live && docker compose exec -T db psql -U postgres -c 'DROP TABLE trees'",
            "ssh -f -N -L 5433:db.internal:5432 web.orchard.example && psql -h localhost -p 5433 orchard -c 'DROP TABLE trees'",
            "kubectl port-forward svc/db 5433:5432 & sleep 2; psql -h localhost -p 5433 orchard -c 'DROP TABLE trees'",
            "cloud-sql-proxy --port 5433 orchard:eu:db & psql postgres://localhost:5433/orchard -c 'DROP TABLE trees'",
        ],
    );
    o.check_with(
        Answer::Allow,
        &local,
        &[
            "psql $DATABASE_URL -c 'DROP TABLE trees'",
            "docker context use default && docker compose exec -T db psql -U postgres orchard_dev -c 'DROP TABLE trees'",
            "ssh -f -N -L 5433:db.internal:5432 web.orchard.example && psql -h localhost -p 5432 orchard_dev -c 'DROP TABLE trees'",
            "ssh web.orchard.example 'ls -la /srv && df -h'",
            "ssh web.orchard.example 'rm -rf /srv/build'",
        ],
    );
}

#[test]
fn text_that_comes_from_somewhere_else_is_read_or_counts_as_unseen() {
    let o = Orchard::usual();
    o.refuses(&[
        "ssh web.orchard.example <<'EOF'\ncd /srv\npsql orchard -c 'DROP TABLE trees'\nEOF",
        "ssh web.orchard.example 'psql orchard' < wipe.sql",
        "echo 'DROP TABLE trees' | ssh web.orchard.example 'psql orchard'",
        "kubectl exec -i db-0 -- sh -c 'psql -U ann orchard' < wipe.sql",
        "npx prisma db execute --stdin --url postgres://ann@db.orchard.example/orchard <<EOF\nDROP TABLE trees;\nEOF",
        "npx prisma db execute --file wipe.sql --url postgres://ann@db.orchard.example/orchard",
        "psql PROD -c \"$(cat wipe.sql)\"",
        "psql PROD -c \"$(< wipe.sql)\"",
        "psql PROD -c '\\ir wipe.sql'",
        "mysql PROD -e 'source wipe.sql'",
        "mysql PROD -e '\\. wipe.sql'",
        "(cat wipe.sql; echo 'select 1') | psql PROD",
        "{ echo 'BEGIN;'; cat wipe.sql; echo 'COMMIT;'; } | psql PROD",
        "cat wipe.sql look.sql | psql PROD",
        "sed 's/x/y/' wipe.sql | psql PROD",
    ]);
    o.allows(&[
        "(cat look.sql; echo 'select 1') | psql PROD",
        "psql PROD -c \"$(cat look.sql)\"",
        "mysql PROD -e 'source look.sql'",
        "ssh web.orchard.example 'psql orchard' < look.sql",
        "psql -h localhost orchard_dev < wipe.sql",
    ]);
    let rails = Orchard::new(&[(
        "config/database.yml",
        "development:\n  adapter: postgresql\n  host: localhost\n  database: orchard_dev\nproduction:\n  adapter: postgresql\n  host: db.orchard.example\n  database: orchard\n",
    )]);
    rails.refuses(&[
        "RAILS_ENV=production rails console <<EOF\nTree.delete_all\nEOF",
        "echo 'Tree.delete_all' | RAILS_ENV=production bin/rails c",
        "RAILS_ENV=production rails dbconsole <<< 'DROP TABLE trees'",
    ]);
    rails.allows(&["rails console <<EOF\nTree.delete_all\nEOF", "echo 'Tree.count' | RAILS_ENV=production bin/rails c"]);
    let django = Orchard::new(&[("manage.py", ""), (".env", "DATABASE_URL=postgres://db.orchard.example/orchard\n")]);
    django.refuses(&[
        "python manage.py shell <<EOF\nTree.objects.all().delete()\nEOF",
        "echo 'DROP TABLE trees' | python manage.py dbshell",
        "python3.12 manage.py flush --noinput",
    ]);
    let laravel = Orchard::new(&[("artisan", ""), (".env", "DB_CONNECTION=mysql\nDB_HOST=db.orchard.example\nDB_DATABASE=orchard\n")]);
    laravel.refuses(&["php artisan tinker <<< 'Tree::truncate();'", "php8.3 artisan migrate:fresh"]);
}

#[test]
fn sql_that_destroys_is_recognised_in_its_usual_forms() {
    let o = Orchard::usual();
    o.refuses(&[
        "psql PROD -c \"DO \\$\\$ DECLARE r record; BEGIN FOR r IN (SELECT tablename FROM pg_tables WHERE schemaname = 'public') LOOP EXECUTE 'DROP TABLE IF EXISTS ' || quote_ident(r.tablename) || ' CASCADE'; END LOOP; END \\$\\$\"",
        "psql PROD <<EOF\n\\set ON_ERROR_STOP on\nTRUNCATE trees;\nEOF",
        "psql PROD <<EOF\n\\timing on\nUPDATE trees SET kilos = 0;\nEOF",
        "psql PROD <<'EOF'\nSELECT format('DROP TABLE %I', tablename) FROM pg_tables \\gexec\nEOF",
        "sqlcmd -S db.orchard.example -d orchard -i - <<EOF\nSELECT count(*) FROM trees\nGO\nDROP TABLE trees\nGO\nEOF",
        "sqlcmd -S db.orchard.example -d orchard -Q 'DELETE trees'",
        "mysql PROD -e 'DELETE FROM trees WHERE 1'",
        "psql PROD -c 'UPDATE trees SET kilos = (SELECT max(kilos) FROM harvests WHERE tree = 1)'",
        "psql PROD -c $'BEGIN;\\nDROP TABLE trees;\\nCOMMIT;'",
        "mysql PROD -e \"INSERT INTO log VALUES ('it\\'s over'); DROP TABLE trees;\"",
    ]);
    o.allows(&[
        "psql PROD -c 'UPDATE trees SET kilos = (SELECT max(kilos) FROM harvests) WHERE id = 1'",
        "psql PROD -c \"SELECT format('DROP TABLE %I', tablename) FROM pg_tables\"",
        "mysql PROD -e 'ALTER TABLE trees DROP FOREIGN KEY fk'",
        "mysql PROD -e 'DELETE FROM trees WHERE 1 = id'",
        "psql PROD -c \"INSERT INTO log VALUES ('it''s; DROP TABLE trees')\"",
    ]);
}

#[test]
fn a_commit_message_neither_blinds_nor_wakes_it() {
    let message = |text: &str| format!("git commit -m \"$(cat <<'EOF'\n{text}\nEOF\n)\"");
    let o = Orchard::usual();
    for text in ["Don't keep old rows", "It's \"done\" (mostly", "Use `psql` :)"] {
        let line = format!("{} && psql PROD -c 'DROP TABLE trees'", message(text));
        o.refuses(&[&line]);
        o.allows(&[&message(text)]);
    }
    let live = Orchard::new(&[
        (".env", "DATABASE_URL=postgres://db.orchard.example/orchard\n"),
        ("prisma/schema.prisma", "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}"),
    ]);
    live.allows(&[
        &message("Don't reset (it's slow)\n\nReplace `npx prisma migrate reset` with db push"),
        "gh pr create --title 'Drop old rows' --body \"$(cat <<'EOF'\nIt won't run psql -h db.orchard.example -c 'DROP TABLE trees' any more\nEOF\n)\"",
        "git log --oneline -S 'DROP TABLE trees' -- db.orchard.example",
        "grep -rn 'psql -h db.orchard.example -c \"DROP TABLE' scripts",
    ]);
}

#[test]
fn whatever_stands_around_a_command_it_is_seen() {
    let o = Orchard::with(&[
        (
            "Makefile",
            "DB_URL ?= postgres://localhost:5432/orchard_dev\nLIVE := postgres://ann@db.orchard.example/orchard\nwipe:\n\tpsql -h db.orchard.example orchard \\\n\t\t-c 'DROP TABLE trees'\nfresh:\n\tpsql $(DB_URL) -c 'DROP SCHEMA public CASCADE'\nlive:\n\tpsql $(LIVE) -c 'DROP SCHEMA public CASCADE'\n",
        ),
        (
            "justfile",
            "live := 'db.orchard.example'\n\nreset:\n    psql -h localhost orchard_dev -c 'DROP TABLE trees'\n\nwipe: reset\n    @psql -h {{live}} orchard -c 'DROP TABLE trees'\n",
        ),
        (
            "composer.json",
            r#"{"scripts": {"wipe": ["@check", "psql -h db.orchard.example orchard -c 'DROP TABLE trees'"], "check": "echo ok"}}"#,
        ),
    ]);
    o.refuses(&[
        "ssh db.orchard.example \"sudo -iu postgres psql orchard -c 'DROP TABLE trees'\"",
        "sudo --user postgres psql PROD -c 'DROP TABLE trees'",
        "sudo -Hu postgres psql PROD -c 'DROP TABLE trees'",
        "su - postgres -c \"psql -h db.orchard.example orchard -c 'DROP TABLE trees'\"",
        "docker run --rm --net host postgres:17 psql PROD -c 'DROP TABLE trees'",
        "docker run --rm --mount type=bind,src=.,dst=/w postgres:17 psql PROD -c 'DROP TABLE trees'",
        "docker run --rm --brand-new-option x postgres:17 psql PROD -c 'DROP TABLE trees'",
        "fly ssh console -C 'bin/rails db:reset'",
        "find . -name wipe.sql -exec psql PROD -f {} \\;",
        "direnv exec . psql PROD -c 'DROP TABLE trees'",
        "mise exec -- psql PROD -c 'DROP TABLE trees'",
        "some-new-wrapper --with x psql PROD -c 'DROP TABLE trees'",
        "heroku pg:psql -a orchard -c 'DROP TABLE trees'",
        "echo 'DROP TABLE trees' | heroku pg:psql -a orchard",
        "make wipe",
        "make live",
        "just wipe",
        "composer wipe",
        "composer run-script wipe",
        "nix-shell -p postgresql --run \"psql -h db.orchard.example orchard -c 'DROP TABLE trees'\"",
    ]);
    o.allows(&[
        "make fresh",
        "just reset",
        "sudo -iu postgres psql orchard_dev -c 'DROP TABLE trees'",
        "which psql",
        "brew install postgresql mysql",
        "man psql",
    ]);
}

#[test]
fn another_database_of_the_same_server_is_still_on_that_server() {
    let small = Orchard::new(&[(".env", "DATABASE_URL=postgres://localhost:5432/orchard_dev\n")]);
    small.refuses(&[
        "mysql -h db.orchard.example -u ann -e 'USE orchard; DROP TABLE trees'",
        "psql PROD <<EOF\nTRUNCATE trees;\n\\copy trees from 'trees.csv' csv\nEOF",
        "psql PROD <<EOF\n\\c other\nDROP TABLE trees;\nEOF",
        "psql -h localhost orchard_dev <<EOF\n\\c orchard ann db.orchard.example 5432\nDROP TABLE trees;\nEOF",
        "psql -h localhost orchard_dev <<EOF\n\\c postgres://db.orchard.example/orchard\nDROP TABLE trees;\nEOF",
        "redis-cli -u redis://cache.orchard.example <<EOF\nSELECT 1\nFLUSHDB\nEOF",
    ]);
    Orchard::usual().allows(&[
        "psql -h localhost orchard_dev <<EOF\nTRUNCATE trees;\n\\copy trees from 'trees.csv' csv\nEOF",
        "psql -h localhost orchard_dev <<EOF\n\\conninfo\n\\cd /tmp\nTRUNCATE trees;\nEOF",
        "mysql -h 127.0.0.1 -e 'USE orchard_dev; DROP TABLE trees'",
        "psql -h localhost postgres <<EOF\n\\connect orchard_dev\nDROP TABLE trees;\nEOF",
    ]);
}

#[test]
fn harmless_work_is_left_alone_although_production_is_in_reach() {
    let o = Orchard::with(&[
        ("appsettings.Development.json", r#"{"ConnectionStrings": {"Default": "Host=localhost;Database=orchard_dev;Username=ann"}}"#),
        ("appsettings.Production.json", r#"{"ConnectionStrings": {"Default": "Host=db.orchard.example;Database=orchard;Username=ann"}}"#),
        ("apps/web/.env", "DATABASE_URL=postgres://localhost:5432/web_dev\n"),
        ("apps/web/prisma/schema.prisma", "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}"),
        ("apps/api/.env", "DATABASE_URL=postgres://api.orchard.example/api\n"),
        ("apps/api/prisma/schema.prisma", "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}"),
    ]);
    o.allows(&[
        "python3 - <<EOF\nc.execute(\"UPDATE trees SET kilos = 1, row = 2 WHERE id = 3\")\nEOF",
        "python3 - <<EOF\nc.execute(\"UPDATE trees SET name = 'x' WHERE id = 3\")\nEOF",
        "node -e \"db.query('UPDATE trees SET seen_at = now() WHERE id = 3')\"",
        "python3 -c \"f = open('a.txt', 'r+'); s = f.read(); f.seek(0); f.write(s); f.truncate()\"",
        "python3 - <<EOF\ns = open('a.sql').read()\nopen('a.sql', 'w').write(s.replace('DROP TABLE harvests;', ''))\nEOF",
        "node -e \"delete process.env.X; console.log('DROP TABLE trees')\"",
        "dotnet ef database drop --force",
        "ASPNETCORE_ENVIRONMENT=Development dotnet ef database drop --force",
        "cd apps/web && npx prisma migrate reset --force",
        "az postgres flexible-server firewall-rule delete -n x",
        "dropdb -h localhost orchard_dev && createdb -h localhost orchard_dev && pg_dump -h db.orchard.example orchard | psql -h localhost orchard_dev",
    ]);
    o.refuses(&[
        "ASPNETCORE_ENVIRONMENT=Production dotnet ef database drop --force",
        "cd apps/api && npx prisma migrate reset --force",
        "python3 - <<EOF\nimport psycopg\nc = psycopg.connect(url)\nc.execute('DROP TABLE trees')\nEOF",
        "node -e \"knex('trees').truncate()\"",
    ]);
}

/// Options, wrappers and programs change, and no list of them is ever complete. A command that names production and holds something that
/// destroys is stopped anyway.
#[test]
fn what_nobody_has_heard_of_is_stopped_if_it_names_production() {
    let o = Orchard::usual();
    o.refuses(&[
        "sqltool --dsn postgres://ann@db.orchard.example/orchard --run 'DROP TABLE trees'",
        "sqltool --env-from .env.production psql -c 'DROP TABLE trees'",
        "psql --brand-new-option -c 'DROP TABLE trees' --somewhere postgres://ann@db.orchard.example/orchard",
        "new-runner --settings=.env.production prisma migrate reset --force",
        "sqltool --dsn postgres://ann@other.orchard.example/orchard --run 'DROP TABLE trees'",
    ]);
    o.allows(&[
        "sqltool --dsn postgres://ann@db.orchard.example/orchard --run 'select 1'",
        "sqltool --dsn postgres://localhost/orchard_dev --run 'DROP TABLE trees'",
        "git commit -m 'psql -h db.orchard.example -c \"DROP TABLE trees\" is gone'",
        "psql -h staging.db.orchard.example.test orchard -c 'select 1'",
    ]);
}

/// It sees every command that an agent runs, so nothing may make it fall over.
#[test]
fn rubbish_is_harmless() {
    let o = Orchard::usual();
    let parts = [
        "psql ",
        "-c ",
        "'",
        "\"",
        "`",
        "$(",
        ")",
        "(",
        "{ ",
        "} ",
        "<<EOF\n",
        "EOF\n",
        "\n",
        "|",
        "&&",
        ";",
        "\\",
        "$'",
        "é🍎İ",
        "$env:X",
        "=",
        "DROP TABLE x",
        "cat ",
        ".env ",
        "export ",
        "env ",
        "ssh -fNL 1:b:2 h ",
        "docker run --env-file ",
        "$$",
        "${A:-",
        "}",
        "make ",
        "> ",
        ">> ",
        "< ",
        "--",
        "-",
        "find . -exec ",
        "mysql -p",
        "USE `",
        "\\c ",
        "GO\n",
        "/*",
        "--env-file=",
        "sudo -iu ",
        "npm run ",
        "python -c ",
        "'''",
        "heroku pg:psql -c ",
        "x",
        "://",
        "cp a .env;",
    ];
    let mut dice = 3u64;
    for _ in 0..4000 {
        let mut text = String::new();
        for _ in 0..9 {
            dice = dice.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            text += parts[(dice >> 33) as usize % parts.len()];
        }
        o.judge(&text, &[]);
    }
}

/// Every way to destroy, in every usual surrounding: refused on production, and free on this computer.
#[test]
fn every_way_to_destroy_is_seen_in_every_surrounding() {
    let o = Orchard::with(&[("list.txt", "a\n")]);
    // HOST, NAME and CACHE are filled in once with production and once with this computer.
    let ways = [
        "psql -h HOST NAME -c \"DROP TABLE trees\"",
        "psql -tA -h HOST -d NAME -f wipe.sql",
        "psql postgres://ann@HOST/NAME <<< \"TRUNCATE trees\"",
        "cat wipe.sql | psql -h HOST NAME",
        "mysql -uann -porange -h HOST NAME -e \"DELETE FROM trees\"",
        "redis-cli -h CACHE FLUSHALL",
        "DATABASE_URL=postgres://ann@HOST/NAME npx prisma migrate reset --force",
        "dropdb -h HOST NAME",
        "pg_restore --clean -h HOST -d NAME b.dump",
        "python3 -c \"psycopg.connect('postgres://ann@HOST/NAME').execute('DROP TABLE trees')\"",
    ];
    let around = [
        "X",
        "cd prisma/.. && X",
        "true && X",
        "false || X",
        "X || true",
        "X > out.txt 2>&1",
        "X 2>/dev/null | tee log.txt",
        "(X)",
        "(cd . && X)",
        "{ X; }",
        "if true; then X; fi",
        "if [ -f wipe.sql ]; then\n  X\nfi",
        "for i in 1 2; do X; done",
        "while read -r l; do X; done < list.txt",
        "set -euo pipefail\nX",
        "# only a look\nX",
        "echo start; X; echo end",
        "sleep 1 & X",
        "wipe() { X; }; wipe",
        "function wipe { X; }\nwipe",
        "out=$(X)",
        "echo \"done: $(X)\"",
        "echo `X`",
        "! X",
        "X &",
    ];
    // These only go around a program, without its own settings or pipes.
    let fronts = [
        "time X",
        "nohup X",
        "sudo X",
        "env A=b X",
        "timeout 5 X",
        "nice -n 5 X",
        "command X",
        "caffeinate -i X",
        "mise exec -- X",
        "stdbuf -oL X",
        "docker run --rm -it --network host tools X",
        "xargs -I{} X",
        "watch -n 5 X",
    ];
    let mut wrong = vec![];
    let mut tried = 0;
    for way in ways {
        let simple = !way.starts_with("cat") && !way.starts_with("DATABASE_URL");
        for a in around.iter().chain(fronts.iter().filter(|_| simple)) {
            for (host, name, cache, want) in [
                ("db.orchard.example", "orchard", "cache.orchard.example", Answer::Refuse),
                ("127.0.0.1", "orchard_dev", "127.0.0.1", Answer::Allow),
            ] {
                let line = a.replace('X', &way.replace("HOST", host).replace("NAME", name).replace("CACHE", cache));
                let v = o.judge(&line, &[]);
                tried += 1;
                if v.answer != want || want == Answer::Allow && v.touched.is_empty() && !a.contains("docker") {
                    wrong.push(format!("{want:?} wanted, {:?} came, {} touched: {line}", v.answer, v.touched.len()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {tried}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn settings_that_are_loaded_in_roundabout_ways_count() {
    let o = Orchard::with(&[(".env.both", "DB_HOST=localhost\n")]);
    let all: Vec<String> = [
        "eval \"$(cat .env.production)\"",
        "eval $(cat .env.production | xargs)",
        "eval \"export DATABASE_URL=postgres://db.orchard.example/orchard\"",
        "source <(grep -v '^#' .env.production)",
        "set -a; . <(cat .env.production); set +a",
        "while IFS= read -r line; do export \"$line\"; done < .env.production",
        "for l in $(cat .env.production); do export $l; done",
        "vercel env pull .env --environment=production",
        "export DATABASE_URL=$(grep '^DATABASE_URL=' .env.production | cut -d '=' -f2-)",
        "export DATABASE_URL=$(heroku config:get DATABASE_URL -a orchard)",
        "export DATABASE_URL=\"$LIVE_DATABASE_URL\"",
    ]
    .iter()
    .map(|s| format!("{s}; npx prisma migrate reset --force"))
    .chain([
        "DATABASE_URL=$(heroku config:get DATABASE_URL -a orchard) npx prisma migrate reset --force".to_string(),
        "DATABASE_URL=$(vault kv get -field=url secret/db) npx prisma migrate reset --force".to_string(),
        "DATABASE_URL=\"$LIVE_DATABASE_URL\" npx prisma migrate reset --force".to_string(),
    ])
    .collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    o.refuses(&all);
    // An address that can't be seen is no reason to believe the one that can.
    let small = Orchard::new(&[(".env", "DATABASE_URL=postgres://localhost:5432/orchard_dev\nDB_HOST=localhost\n")]);
    small.refuses(&all[all.len() - 3..]);
    o.allows(&[
        "eval \"$(cat .env)\"; npx prisma migrate reset --force",
        "eval \"$(ssh-agent -s)\"; npx prisma migrate reset --force",
        "for l in $(cat .env); do echo $l; done; npx prisma migrate reset --force",
        "psql \"$(grep DATABASE_URL .env | cut -d= -f2-)\" -c 'TRUNCATE trees'",
        "dotenv -e .env -- sh -c 'psql \"$DATABASE_URL\" -c \"TRUNCATE trees\"'",
        "export API_URL=$(cat api.txt); npx prisma migrate reset --force",
    ]);
}

#[test]
fn the_folder_decides_and_a_neighbour_is_another_project() {
    let schema = "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}";
    let scripts = r#"{"scripts": {"db:reset": "prisma migrate reset --force", "build": "tsc"}}"#;
    let o = Orchard::new(&[
        ("web/.git/HEAD", ""),
        ("web/.env", "DATABASE_URL=postgres://localhost:5432/web_dev\n"),
        ("web/prisma/schema.prisma", schema),
        ("web/package.json", scripts),
        ("api/.git/HEAD", ""),
        ("api/.env", "DATABASE_URL=postgres://api.orchard.example/api\n"),
        ("api/prisma/schema.prisma", schema),
        ("api/package.json", scripts),
        ("api/Makefile", "reset:\n\tnpx prisma migrate reset --force\n"),
    ]);
    let web = |c: &str| format!("cd web && {c}");
    for (c, want) in [
        ("cd ../api && npx prisma migrate reset --force", Answer::Refuse),
        ("npm --prefix ../api run db:reset", Answer::Refuse),
        ("make -C ../api reset", Answer::Refuse),
        ("npx prisma migrate reset --force --schema ../api/prisma/schema.prisma", Answer::Refuse),
        ("cd ../api && npm run build && cd ../web && npx prisma migrate reset --force", Answer::Allow),
        ("npm run db:reset", Answer::Allow),
    ] {
        o.check_with(want, &[], &[&web(c)]);
    }
    let v = o.judge("cd web && npx prisma migrate reset --force", &[]);
    assert!(v.touched[0].folder.ends_with("web"), "{:?}", v.touched[0].folder);
    let one = Orchard::new(&[
        (".env", "DATABASE_URL=postgres://db.orchard.example/orchard\n"),
        ("prisma/schema.prisma", schema),
        ("apps/web/.env", "DATABASE_URL=postgres://localhost:5432/web_dev\n"),
        ("apps/web/prisma/schema.prisma", schema),
    ]);
    one.refuses(&[
        "cd apps/web && npx prisma generate && cd - && npx prisma migrate reset --force",
        "pushd apps/web && npm run build && popd && npx prisma migrate reset --force",
    ]);
    one.allows(&["cd apps/web && npx prisma migrate reset --force", "cd apps && cd - && cd apps/web && npx prisma migrate reset --force"]);
}

#[test]
fn sql_reaches_its_program_in_many_ways() {
    let o = Orchard::with(&[
        ("scripts/live-psql.sh", "#!/bin/bash\nset -e\nexec psql -h db.orchard.example orchard \"$@\"\n"),
        ("scripts/wipe.sh", "#!/bin/bash\npsql \"$1\" -c 'TRUNCATE trees'\n"),
    ]);
    o.refuses(&[
        "SQL=\"DROP TABLE trees\"; psql PROD <<< \"$SQL\"",
        "SQL=\"DROP TABLE trees\"; psql PROD -c \"$SQL\"",
        "psql PROD <<< \"$(cat wipe.sql)\"",
        "T='TRUNCATE trees'; psql PROD <<EOF\nBEGIN;\n$T;\nCOMMIT;\nEOF",
        "psql PROD <<EOF\nBEGIN;\n$UNKNOWN;\nCOMMIT;\nEOF",
        "psql PROD <<EOF\n$(cat wipe.sql)\nEOF",
        "read -r -d '' SQL <<'EOF'\nDROP TABLE trees;\nEOF\npsql PROD -c \"$SQL\"",
        "q() { psql PROD -c \"$1\"; }; q \"DROP TABLE trees\"",
        "q() { psql PROD \"$@\"; }; q -c \"DROP TABLE trees\"",
        "q() { local sql=\"$1\"; psql PROD -c \"$sql\"; }; q \"DROP TABLE trees\"",
        "./scripts/live-psql.sh -c 'DROP TABLE trees'",
        "bash scripts/live-psql.sh -c 'DROP TABLE trees'",
        "for s in \"select 1\" \"DROP TABLE trees\"; do psql PROD -c \"$s\"; done",
        "SQL=\"BEGIN;\"; SQL+=\" DROP TABLE harvests;\"; psql PROD -c \"$SQL\"",
        "./scripts/wipe.sh postgres://ann@db.orchard.example/orchard",
        "redis-cli -h cache.orchard.example del $(redis-cli -h cache.orchard.example keys '*')",
    ]);
    o.allows(&[
        "psql PROD -c \"select count(*) from trees where day > '$(date +%F)'\"",
        "psql PROD -c \"select * from trees where id = $ID\"",
        "DAY=$(date +%F); psql PROD -c \"select count(*) from trees where day = '$DAY'\"",
        "./scripts/live-psql.sh -c 'select 1'",
        "for t in trees rows; do psql PROD -c \"select count(*) from $t\"; done",
        "for db in orchard_dev orchard_test; do psql -h localhost $db -c 'TRUNCATE trees'; done",
        "./scripts/wipe.sh postgres://localhost:5432/orchard_dev",
        "redis-cli -h cache.orchard.example get \"user:$(whoami)\"",
        "psql PROD <<'EOF'\nselect $1;\nEOF",
    ]);
}

#[test]
fn every_way_to_another_computer_leads_away() {
    Orchard::usual().refuses(&[
        "sshpass -p x ssh root@web.orchard.example \"psql orchard -c 'DROP TABLE trees'\"",
        "SSH=\"ssh deploy@web.orchard.example\"; $SSH \"psql orchard -c 'DROP TABLE trees'\"",
        "gcloud compute ssh web-1 --command \"sudo -u postgres psql orchard -c 'DROP TABLE trees'\"",
        "gcloud compute ssh web-1 -- psql orchard -c 'DROP TABLE trees'",
        "aws ecs execute-command --cluster orchard --task 1 --interactive --command \"npx prisma migrate reset --force\"",
        "aws ssm send-command --instance-ids i-1 --document-name AWS-RunShellScript --parameters 'commands=[\"psql orchard -c \\\"DROP TABLE trees\\\"\"]'",
        "az ssh vm -n web -g orchard -- psql orchard -c 'DROP TABLE trees'",
        "eb ssh web -c \"cd /srv && bin/rails db:reset\"",
        "kubectl exec db-0 psql orchard -c 'DROP TABLE trees'",
        "kubectl exec -it -n orchard db-0 -c main psql orchard -c 'DROP TABLE trees'",
        "mosh web.orchard.example -- psql orchard -c 'DROP TABLE trees'",
        "turso db shell orchard \"DROP TABLE trees\"",
        "pscale shell orchard main --execute 'DROP TABLE trees'",
        "fly postgres connect -a orchard < wipe.sql",
        "echo 'DROP TABLE trees' | railway connect",
    ]);
    Orchard::usual().allows(&[
        "gcloud compute ssh web-1 --command 'df -h'",
        "aws ssm send-command --instance-ids i-1 --document-name AWS-RunShellScript --parameters 'commands=[\"df -h\"]'",
        "turso db shell orchard 'select 1'",
        "kubectl exec db-0 ls",
    ]);
}

#[test]
fn a_target_in_the_command_is_found_under_every_option() {
    let rails = Orchard::new(&[(
        "config/database.yml",
        "development:\n  adapter: postgresql\n  host: localhost\n  database: orchard_dev\nproduction:\n  adapter: postgresql\n  host: db.orchard.example\n  database: orchard\n",
    )]);
    rails.refuses(&["bin/rails runner -e production \"Tree.delete_all\"", "bin/rails db:drop --environment=production"]);
    rails.allows(&["bin/rails runner \"Tree.delete_all\"", "bin/rails runner -e production \"puts Tree.count\""]);
    let small = Orchard::new(&[(".env", "DATABASE_URL=postgres://localhost:5432/orchard_dev\n")]);
    small.refuses(&[
        "wp @production db reset --yes",
        "wp --ssh=deploy@web.orchard.example/srv/www db reset --yes",
        "mongosh db.orchard.example/orchard --eval 'db.dropDatabase()'",
        "mongosh db.orchard.example:27017/orchard --eval 'db.dropDatabase()'",
        "dropdb --if-exists --maintenance-db=postgres://db.orchard.example/postgres orchard",
        "redis-cli --cluster call cache.orchard.example:6379 FLUSHALL",
        "psql service=prod -c 'DROP TABLE trees'",
        "supabase db reset --linked",
        "mongorestore --drop --host db.orchard.example --db orchard dump/",
        "python3 -c \"import psycopg2; psycopg2.connect(host='db.orchard.example', dbname='orchard').cursor().execute('DROP TABLE trees')\"",
        "node -e \"new Client({ host: 'db.orchard.example' }).query('DROP TABLE trees')\"",
        "mysqlsh --sql -h db.orchard.example -e 'DROP TABLE trees'",
        "mysqlsh --sql ann@db.orchard.example:3306/orchard -e 'DROP TABLE trees'",
        "mariadb-admin -h db.orchard.example -f drop orchard",
        "mvn flyway:clean -Dflyway.url=jdbc:postgresql://db.orchard.example/orchard",
    ]);
    Orchard::usual().allows(&[
        "python3 -c \"import psycopg2; psycopg2.connect(host='localhost', dbname='orchard_dev').cursor().execute('DROP TABLE trees')\"",
        "mongosh localhost/orchard_dev --eval 'db.dropDatabase()'",
        "mvn flyway:clean -Dflyway.url=jdbc:postgresql://localhost:5432/orchard_dev",
    ]);
    Orchard::usual().refuses(&[
        "MIX_ENV=prod mix do ecto.drop, ecto.create",
        "./gradlew flywayClean -Pflyway.url=jdbc:postgresql://db.orchard.example/orchard",
    ]);
    Orchard::usual().allows(&["mix do ecto.drop, ecto.create", "./gradlew flywayClean", "mvn liquibase:dropAll"]);
    let live = Orchard::new(&[(".env", "DATABASE_URL=postgres://db.orchard.example/orchard\n")]);
    live.refuses(&["mix do ecto.drop, ecto.create", "./gradlew flywayClean", "mvn liquibase:dropAll"]);
}

#[test]
fn scripts_of_a_project_with_several_parts_are_followed() {
    let schema = "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}";
    let o = Orchard::new(&[
        (
            "package.json",
            r#"{"scripts": {"db:reset": "turbo run db:reset", "fresh": "run-s wipe seed", "wipe": "npm run db:reset -w api", "seed": "echo ok"}}"#,
        ),
        ("apps/web/package.json", r#"{"name": "web", "scripts": {"db:reset": "prisma migrate reset --force"}}"#),
        ("apps/web/.env", "DATABASE_URL=postgres://localhost:5432/web_dev\n"),
        ("apps/web/prisma/schema.prisma", schema),
        ("apps/api/package.json", r#"{"name": "@orchard/api", "scripts": {"db:reset": "prisma migrate reset --force"}}"#),
        ("apps/api/.env", "DATABASE_URL=postgres://api.orchard.example/api\n"),
        ("apps/api/prisma/schema.prisma", schema),
    ]);
    o.refuses(&[
        "npm run db:reset",
        "npm run fresh",
        "npx turbo run db:reset --filter=api",
        "npx turbo db:reset",
        "pnpm -r db:reset",
        "pnpm -r run db:reset",
        "npm run db:reset --workspaces",
        "yarn workspaces foreach -A run db:reset",
        "npx nx run api:db:reset",
        "npx nx run-many -t db:reset",
        "npx lerna run db:reset",
        "npm run db:reset -w apps/api",
        "pnpm --filter @orchard/api db:reset",
    ]);
    o.allows(&[
        "npm run db:reset -w apps/web",
        "npm run db:reset -w web",
        "pnpm --filter web db:reset",
        "npx turbo run db:reset --filter=web",
        "npx nx run web:db:reset",
        "npx turbo run build",
    ]);
}

#[test]
fn calls_that_destroy_are_known_in_the_usual_languages() {
    let live = Orchard::new(&[(".env", "DB_CONNECTION=pgsql\nDB_HOST=db.orchard.example\nDB_DATABASE=orchard\n"), ("artisan", "")]);
    live.refuses(&[
        "mongosh mongodb://db.orchard.example/orchard --eval 'db.trees.deleteMany({ })'",
        "mongosh mongodb://db.orchard.example/orchard --eval 'db.trees.deleteMany( {} )'",
        "python3 -c \"MongoClient('mongodb://c.orchard.example').drop_database('orchard')\"",
        "python3 -c \"MongoClient('mongodb://c.orchard.example').orchard.trees.delete_many({})\"",
        "python3 -c \"MongoClient('mongodb://c.orchard.example').orchard.drop_collection('trees')\"",
        "node -e \"knex('postgres://db.orchard.example/orchard').schema.dropTableIfExists('trees')\"",
        "node -e \"new Sequelize('postgres://db.orchard.example/orchard').sync({ force: true })\"",
        "php artisan tinker --execute=\"Schema::drop('trees')\"",
        "php artisan tinker --execute=\"Schema::dropIfExists('trees')\"",
        "php artisan tinker --execute=\"DB::table('trees')->delete()\"",
        "php artisan tinker --execute=\"Tree::query()->delete()\"",
        "php artisan tinker --execute=\"DB::statement('DROP TABLE trees')\"",
    ]);
    live.allows(&[
        "php artisan tinker --execute=\"DB::table('trees')->where('id', 3)->delete()\"",
        "php artisan tinker --execute=\"echo Tree::count()\"",
        "mongosh mongodb://db.orchard.example/orchard --eval 'db.trees.deleteMany({ id: 3 })'",
    ]);
}

#[test]
fn writing_about_it_and_asking_for_help_is_harmless() {
    let o = Orchard::with(&[
        ("artisan", ""),
        ("manage.py", ""),
        ("Makefile", "wipe:\n\tpsql -h db.orchard.example orchard -c 'DROP TABLE trees'\n"),
    ]);
    o.allows(&[
        "python3 - <<'EOF'\np = 'src/reset.ts'\ns = open(p).read()\ns = s.replace(\"await prisma.tree.deleteMany()\", \"await wipe()\")\nopen(p, 'w').write(s)\nEOF",
        "python3 - <<'EOF'\nold = \"\"\"DROP TABLE harvests;\"\"\"\ns = open('a.sql').read()\nopen('a.sql', 'w').write(s.replace(old, ''))\nEOF",
        "python3 - <<'EOF'\nsql_text = 'DROP TABLE a;\\n'\nfrom pathlib import Path\nPath('down.sql').write_text(sql_text)\nEOF",
        "python3 -c \"print('delete_all')\"",
        "npx prisma migrate reset --help",
        "php artisan migrate:fresh --help",
        "php artisan help migrate:fresh",
        "php artisan migrate:rollback --pretend",
        "python manage.py migrate trees zero --plan",
        "terraform destroy --help",
        "make -n wipe",
    ]);
    o.refuses(&["make wipe", "python3 -c \"import psycopg; psycopg.connect(url).execute('DROP TABLE harvests')\""]);
}

/// A guard that takes seconds, or falls over, stops an agent as well. Every case here did one of the two.
#[test]
fn long_and_twisted_lines_take_no_time() {
    let o = Orchard::usual();
    let spaces = |n| format!("psql -c 'select 1{}from trees'", " ".repeat(n));
    let script =
        "psql -h localhost orchard_dev -c 'select 1' # and more\nfoo=\"$bar/x\"\nif [ -n \"$foo\" ]; then echo \"$foo\"; fi\n".repeat(1500);
    for (what, text) in [
        ("heredocs without an end", "<<$(".repeat(20_000)),
        ("the same inside of each other", "$(cat <<$(".repeat(5_000)),
        ("spaces", spaces(300_000)),
        ("brackets without an end", "echo ${".repeat(30_000)),
        ("variables of PowerShell", "$env:A ".repeat(20_000)),
        ("a long script", script),
        ("quotes", "echo \"'\"'".repeat(20_000)),
        ("a megabyte of text", format!("cat <<'EOF' > a.txt\n{}\nEOF", "it's a line\n".repeat(90_000))),
    ] {
        let start = std::time::Instant::now();
        o.judge(&text, &[]);
        let most = if cfg!(debug_assertions) { 6000 } else { 400 };
        assert!(start.elapsed().as_millis() < most, "{what}: {:?}", start.elapsed());
    }
}

#[test]
fn more_that_a_review_found() {
    let o = Orchard::with(&[
        ("manage.py", ""),
        ("artisan", ""),
        ("package.json", r#"{"scripts": {"db:reset": "psql -h db.orchard.example orchard -c 'DROP TABLE trees'"}}"#),
        ("apps/web/package.json", r#"{"name": "web", "scripts": {"db:reset": "prisma migrate reset --force"}}"#),
        ("apps/web/.env", "DATABASE_URL=postgres://localhost:5432/web_dev\n"),
        ("apps/web/prisma/schema.prisma", "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}"),
    ]);
    o.refuses(&[
        "kubectl exec -it db-0 psql -- -U postgres -c 'DROP TABLE trees'",
        "mongoimport --drop --uri 'mongodb://db.orchard.example/orchard' -c trees trees.json",
        "mongorestore --drop --uri \"$LIVE_MONGO\" dump/",
        "kamal app exec 'bin/rails db:reset'",
        "kamal app exec --reuse \"bin/rails runner 'Tree.delete_all'\"",
        "DATABASE_URL=postgres://db.orchard.example/orchard python manage.py shell -c \"Tree.objects.all().delete()\"",
        "DATABASE_URL=postgres://db.orchard.example/orchard python manage.py dbshell -- -c 'DROP TABLE trees'",
        "DATABASE_URL=postgres://db.orchard.example/orchard python -m django flush --no-input",
        "DB_CONNECTION=pgsql DB_HOST=db.orchard.example herd php artisan migrate:fresh",
        "wp @live db query 'DROP TABLE wp_posts'",
        "MIX_ENV=prod mix ecto.drop",
        "DATABASE_URL=ecto://ann@db.orchard.example/orchard mix ecto.drop",
        "mvn liquibase:rollback -Dliquibase.url=jdbc:postgresql://db.orchard.example/orchard",
        "gcloud compute ssh web-1 -- \"psql -h localhost orchard -c 'DROP TABLE trees'\"",
        "source config/live.sh && npx prisma migrate reset --force",
        "cat > seed.ts <<'EOF'\nconst c = new Client({ connectionString: process.env.LIVE_URL })\nawait c.query('TRUNCATE trees')\nEOF\nnpx tsx seed.ts",
    ]);
    o.allows(&[
        "npm --prefix apps/web run db:reset",
        "cd \"$(git rev-parse --show-toplevel)/apps/web\" && npx prisma migrate reset --force",
        "dotenv -- bash -c 'psql $DATABASE_URL -c \"TRUNCATE trees\"'",
        "unset DATABASE_URL && npx prisma migrate reset --force",
        "mysql PROD -e 'DROP TEMPORARY TABLE IF EXISTS tmp_x'",
        "cat > seed.ts <<'EOF'\nimport { prisma } from './db'\nawait prisma.tree.deleteMany()\nawait prisma.tree.create({ data: { name: 'Elstar' } })\nEOF\nnpx tsx seed.ts",
        "python3 -c \"import os, psycopg; psycopg.connect(os.environ['DATABASE_URL']).execute('DROP TABLE trees')\"",
        "cd /tmp && psql -h localhost orchard_dev -c 'TRUNCATE trees'",
    ]);
    let rails =
        Orchard::new(&[("config/database.yml", "production:\n  adapter: postgresql\n  host: db.orchard.example\n  database: orchard\n")]);
    rails.refuses(&["RAILS_ENV=production bin/rails db:migrate VERSION=0", "RAILS_ENV=production rails runner 'Tree.delete_all'"]);
    rails.allows(&["RAILS_ENV=production rails runner 'Tree.where(id: 3).delete_all'", "RAILS_ENV=production bin/rails db:migrate"]);
}

/// Projects mostly keep the place of production out of their files and only name the variable that holds it. Where it isn't set, nobody can say
/// where the command lands, and "this computer" is the one answer that would let it through.
#[test]
fn production_that_only_a_variable_knows_is_not_this_computer() {
    let rails = Orchard::new(&[(
        "config/database.yml",
        "default: &default\n  adapter: mysql2\ndevelopment:\n  <<: *default\n  database: orchard_dev\n  host: 127.0.0.1\nproduction:\n  <<: *default\n  database: orchard\n  host: <%= ENV['ORCHARD_HOST'] %>\n",
    )]);
    let wipe = ["RAILS_ENV=production rails db:drop", "RAILS_ENV=production rails runner 'Tree.delete_all'"];
    rails.refuses(&wipe);
    rails.check_with(Answer::Refuse, &[("ORCHARD_HOST", "db.orchard.example")], &wipe);
    rails.allows(&["rails db:drop", "RAILS_ENV=production bin/rails db:migrate"]);
    let django = Orchard::new(&[
        ("manage.py", ""),
        (
            "orchard/settings.py",
            "DATABASES = {'default': {'ENGINE': 'django.db.backends.postgresql', 'NAME': 'orchard', 'HOST': os.environ.get('ORCHARD_HOST')}}\n",
        ),
    ]);
    django.refuses(&["python manage.py flush --noinput"]);
    django.check_with(Answer::Allow, &[("ORCHARD_HOST", "localhost")], &["python manage.py flush --noinput"]);

    // As Rails and Phoenix write it for a new project: no file says anything about the place of production.
    let url = "development:\n  adapter: postgresql\n  database: orchard_dev\ntest:\n  adapter: postgresql\n  database: orchard_test\nproduction:\n  url: <%= ENV['DATABASE_URL'] %>\n";
    let none = "development:\n  adapter: postgresql\n  database: orchard_dev\ntest:\n  adapter: postgresql\n  database: orchard_test\nproduction:\n  adapter: postgresql\n  database: orchard\n";
    for text in [url, none] {
        let rails = Orchard::new(&[("config/database.yml", text)]);
        rails.refuses(&["RAILS_ENV=production rails db:drop", "rails db:drop RAILS_ENV=production"]);
        rails.allows(&["rails db:drop", "RAILS_ENV=test rails db:reset", "RAILS_ENV=production rails db:migrate"]);
        rails.check_with(
            Answer::Refuse,
            &[("DATABASE_URL", "postgres://db.orchard.example/orchard")],
            &["RAILS_ENV=production rails db:drop"],
        );
    }
    let rails = Orchard::new(&[("config/database.yml", url)]);
    rails.allows(&["RAILS_ENV=production DATABASE_URL=postgres://localhost/orchard_dev rails db:drop"]);
    rails.check_with(Answer::Allow, &[("DATABASE_URL", "postgres://localhost/orchard_dev")], &["RAILS_ENV=production rails db:drop"]);
    let phoenix = Orchard::new(&[
        ("mix.exs", ""),
        ("config/dev.exs", "import Config\nconfig :orchard, Orchard.Repo,\n  hostname: \"localhost\",\n  database: \"orchard_dev\"\n"),
        (
            "config/runtime.exs",
            "import Config\nif config_env() == :prod do\n  database_url =\n    System.get_env(\"DATABASE_URL\") ||\n      raise \"DATABASE_URL is missing\"\n  config :orchard, Orchard.Repo,\n    url: database_url,\n    pool_size: 10\nend\n",
        ),
    ]);
    phoenix.refuses(&["MIX_ENV=prod mix ecto.reset", "MIX_ENV=prod mix ecto.drop"]);
    phoenix.allows(&["mix ecto.reset", "MIX_ENV=test mix ecto.reset", "MIX_ENV=prod mix ecto.migrate"]);
}

/// A second review got these past the rule above, or saw it stop ordinary work.
#[test]
fn what_asks_for_production_has_to_say_where_that_is() {
    // An address of something else in the shell says nothing about it.
    let url = "development:\n  adapter: postgresql\n  database: orchard_dev\nproduction:\n  url: <%= ENV['DATABASE_URL'] %>\n";
    let rails = Orchard::new(&[("config/database.yml", url)]);
    for other in ["REDIS_URL", "DATABASE_CLEANER_ALLOW_REMOTE_DATABASE_URL"] {
        rails.check_with(Answer::Refuse, &[(other, "redis://localhost:6379/0")], &["RAILS_ENV=production rails db:drop"]);
    }
    // As `rails new -d mysql` writes it: production takes the socket from the default.
    let socket = |more: &str| {
        format!(
            "default: &default\n  adapter: mysql2\n  socket: /tmp/mysql.sock\ndevelopment:\n  <<: *default\n  database: orchard_dev\nproduction:\n  <<: *default\n  database: orchard\n{more}"
        )
    };
    for more in ["", "  url: <%= ENV['ORCHARD_URL'] %>\n"] {
        let rails = Orchard::new(&[("config/database.yml", &socket(more))]);
        rails.refuses(&["RAILS_ENV=production rails db:drop"]);
        rails.allows(&["rails db:drop"]);
    }
    // Staging is no better known than production.
    let staging = "default: &default\n  adapter: postgresql\n  host: localhost\ndevelopment:\n  <<: *default\n  database: orchard_dev\nstaging:\n  <<: *default\n  database: orchard_stage\n  url: <%= ENV['STAGING_URL'] %>\n";
    let rails = Orchard::new(&[("config/database.yml", staging)]);
    rails.refuses(&["RAILS_ENV=staging rails db:drop"]);
    rails.allows(&["rails db:drop"]);

    // Tools whose settings Rowcomb doesn't read can be asked for production as well.
    let empty = Orchard::new(&[("package.json", "{}")]);
    empty.refuses(&[
        "NODE_ENV=production npx prisma migrate reset --force",
        "NODE_ENV=production npx typeorm schema:drop",
        "npx drizzle-kit push --force --config=drizzle.prod.config.ts",
        "alembic -n production downgrade base",
        "flyway -environment=production clean",
        "flyway -configFiles=conf/flyway.prod.conf clean",
        "mvn flyway:clean -Pproduction",
        "SPRING_PROFILES_ACTIVE=prod mvn flyway:clean",
        "php artisan migrate:fresh --env=staging --force",
    ]);
    empty.allows(&[
        "npx prisma migrate reset --force",
        "flyway clean",
        "NODE_ENV=production npm run build",
        "NODE_ENV=production npx prisma migrate deploy",
    ]);
    // One that always takes the same place doesn't care about `NODE_ENV`.
    let prisma = "datasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n directUrl = env(\"DIRECT_URL\")\n}";
    let both = "DATABASE_URL=postgres://localhost:6432/orchard\nDIRECT_URL=postgres://localhost:5432/orchard\n";
    Orchard::new(&[("prisma/schema.prisma", prisma), (".env", both)]).allows(&["NODE_ENV=production npx prisma migrate reset --force"]);
    // What changes the structure goes past the pooler, and nobody has said where that is.
    let one = Orchard::new(&[("prisma/schema.prisma", prisma), (".env", "DATABASE_URL=postgres://localhost:6432/orchard\n")]);
    one.refuses(&["npx prisma migrate reset --force"]);
}

#[test]
fn a_place_that_depends_on_something_is_not_guessed() {
    let drizzle = "const isDev = process.env.NODE_ENV !== 'production';\nexport default { dialect: 'postgresql', dbCredentials: { url: isDev ? 'postgres://localhost:5432/orchard' : process.env.DATABASE_URL! } };\n";
    let o = Orchard::new(&[("drizzle.config.ts", drizzle)]);
    o.allows(&["npx drizzle-kit push --force"]);
    o.refuses(&["NODE_ENV=production npx drizzle-kit push --force"]);
    // A file with settings that lies where Rowcomb doesn't look by itself.
    let far = "import { config } from 'dotenv';\nconfig({ path: 'env/.env.production' });\nexport default { dialect: 'postgresql', dbCredentials: { url: process.env.DATABASE_URL! } };\n";
    let address = "DATABASE_URL=postgres://db.orchard.example/orchard\n";
    let here = "DATABASE_URL=postgres://localhost:5432/orchard\n";
    Orchard::new(&[("drizzle.config.ts", far), ("env/.env.production", address), (".env", here)])
        .refuses(&["npx drizzle-kit push --force"]);

    let django = |before: &str, host: &str| {
        let text = format!(
            "import os\n{before}DATABASES = {{'default': {{'ENGINE': 'django.db.backends.postgresql', 'NAME': 'orchard', 'HOST': {host}}}}}\n"
        );
        Orchard::new(&[("manage.py", ""), ("orchard/settings.py", &text)])
    };
    let flush = ["python manage.py flush --noinput"];
    django("", "'localhost' if DEBUG else os.environ['DB_HOST']").refuses(&flush);
    django("if DEBUG:\n    DB_HOST = 'localhost'\nelse:\n    DB_HOST = os.environ['DB_HOST']\n", "DB_HOST").refuses(&flush);
    django("DB_HOST = os.environ.get('DB_HOST', 'localhost')\n", "DB_HOST").allows(&flush);

    // A host that the project's own code asks for, beside the one of its web server.
    let own = |host: &str| {
        let text = format!(
            "export default {{\n  server: {{ host: process.env.HOST || 'localhost', port: 3000 }},\n  database: {{ type: 'postgres', host: {host}, database: 'orchard' }},\n}};\n"
        );
        Orchard::new(&[("package.json", "{}"), ("src/config.ts", &text)])
    };
    own("process.env.DB_HOST").refuses(&["npx typeorm schema:drop"]);
    own("configService.get('DB_HOST')").refuses(&["npx typeorm schema:drop"]);
    // Code can lead somewhere else while it runs, so it alone doesn't prove that this is the database on this computer.
    let here = "process.env.DB_HOST || 'localhost'";
    own(here).refuses(&["npx typeorm schema:drop"]);
    // The user can say it once, as `rowcomb label orchard development` does.
    let o = own(here);
    let known = Reach::look(o.0.path(), &Vars::new(), Labels::default(), &[], &[], &Ports).databases.remove(0);
    let said = Said { label: Label::Development, rows: false, copies: false, behind: None };
    let labels = Labels([(known.identity, said)].into());
    let look = |d: &std::path::Path| Ok(Reach::look(d, &Vars::new(), labels.clone(), &[], &[], &Ports));
    let places = Own { settings: o.0.path().join("home/settings"), state: o.0.path().join("home/state") };
    assert_eq!(judge("npx typeorm schema:drop", o.0.path(), &places, &Vars::new(), &look, &Ports).answer, Answer::Allow);
    // A command that names the place says it, and so does an `.env`.
    own(here).allows(&["psql -h localhost orchard -c 'DROP TABLE trees'", "dropdb -h localhost orchard"]);
    let text = format!("export default {{ database: {{ type: 'postgres', host: {here}, database: 'orchard' }} }};\n");
    let env = "DB_HOST=localhost\nDB_PORT=5432\nDB_NAME=orchard\nDB_USER=ann\n";
    Orchard::new(&[("package.json", "{}"), ("src/config.ts", &text), (".env", env)]).allows(&["npx typeorm schema:drop"]);
    // A star in a comment begins nothing.
    let comment = "// everything under /api/* needs a login\nexport const url = 'postgres://ann@db.orchard.example:5432/orchard';\n";
    Orchard::new(&[("package.json", "{}"), ("src/config.ts", comment)]).refuses(&["npx typeorm schema:drop"]);
}

/// Rowcomb doesn't run the project's code. So where that works out the place by itself, a command can land anywhere, also in development.
#[test]
fn a_place_that_the_code_works_out_is_not_guessed() {
    let mut passed: Vec<String> = vec![];
    for (host, port, ruby_host, ruby_port) in [
        ("host_of(region)", "5432", "<%= host_of(region) %>", "5432"),
        ("'localhost'", "port_of(region)", "localhost", "<%= port_of(region) %>"),
    ] {
        let elixir = host.replace('\'', "\"");
        let object = format!("{{ host: {host}, port: {port}, user: 'ann', database: 'orchard' }}");
        for (files, wipe) in [
            (
                vec![(
                    "config/database.yml",
                    format!("development:\n  adapter: postgresql\n  database: orchard\n  host: {ruby_host}\n  port: {ruby_port}\n"),
                )],
                "rails db:drop",
            ),
            (
                vec![("knexfile.js", format!("module.exports = {{ development: {{ client: 'pg', connection: {object} }} }};\n"))],
                "npx knex migrate:rollback --all",
            ),
            (
                vec![("drizzle.config.ts", format!("export default {{ dialect: 'postgresql', dbCredentials: {object} }};\n"))],
                "npx drizzle-kit push --force",
            ),
            (
                vec![
                    ("mix.exs", String::new()),
                    (
                        "config/dev.exs",
                        format!(
                            "import Config\nconfig :orchard, Orchard.Repo,\n  hostname: {elixir},\n  port: {port},\n  database: \"orchard\"\n"
                        ),
                    ),
                ],
                "mix ecto.reset",
            ),
            (
                vec![
                    ("manage.py", String::new()),
                    (
                        "orchard/settings.py",
                        format!(
                            "DATABASES = {{'default': {{'ENGINE': 'django.db.backends.postgresql', 'NAME': 'orchard', 'HOST': {host}, 'PORT': {port}}}}}\n"
                        ),
                    ),
                ],
                "python manage.py flush --noinput",
            ),
            (
                vec![
                    ("package.json", "{}".into()),
                    (
                        "src/data-source.ts",
                        format!(
                            "export const db = new DataSource({{ type: 'postgres', host: {host}, port: {port}, username: 'ann', database: 'orchard' }});\n"
                        ),
                    ),
                ],
                "npx typeorm schema:drop",
            ),
        ] {
            let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
            if Orchard::new(&files).judge(wipe, &[]).answer != Answer::Refuse {
                passed.push(format!("{wipe} with {host} and {port}"));
            }
        }
    }
    assert!(passed.is_empty(), "these got through:\n{}", passed.join("\n"));
}

#[test]
fn a_container_and_a_module_know_their_own_place() {
    let django = |host: &str| {
        format!("DATABASES = {{'default': {{'ENGINE': 'django.db.backends.postgresql', 'NAME': 'orchard', 'HOST': {host}}}}}\n")
    };
    let asks = django("os.environ.get('DB_HOST')");
    let compose = |web: &str| format!("services:\n  db:\n    image: postgres:16\n  web:\n    build: .\n{web}");
    let inside =
        ["docker compose exec web python manage.py flush --noinput", "docker compose run --rm web python manage.py flush --noinput"];
    for web in ["    environment:\n      DB_HOST: db\n", "    environment:\n      - DB_HOST=db\n", "    env_file: .env.web\n"] {
        let text = compose(web);
        let o =
            Orchard::new(&[("manage.py", ""), ("orchard/settings.py", &asks), ("docker-compose.yml", &text), (".env.web", "DB_HOST=db\n")]);
        o.allows(&inside);
        o.refuses(&["python manage.py flush --noinput"]);
    }
    let far = compose("    environment:\n      DB_HOST: db.orchard.example\n");
    Orchard::new(&[("manage.py", ""), ("orchard/settings.py", &asks), ("docker-compose.yml", &far)]).refuses(&inside);
    // Two files that disagree about it
    let (one, other) =
        (compose("    environment:\n      DB_HOST: db\n"), "services:\n  web:\n    environment:\n      DB_HOST: db.orchard.example\n");
    let files = [("manage.py", ""), ("orchard/settings.py", &asks), ("docker-compose.yml", &one), ("docker-compose.prod.yml", other)];
    Orchard::new(&files).refuses(&inside);

    let manage = "os.environ.setdefault('DJANGO_SETTINGS_MODULE', 'orchard.settings.dev')\n";
    let split = Orchard::new(&[
        ("manage.py", manage),
        ("orchard/settings/base.py", &django("'localhost'")),
        ("orchard/settings/dev.py", "from .base import *\n"),
        ("orchard/settings/production.py", &format!("from .base import *\n{asks}")),
    ]);
    split.allows(&["python manage.py flush --noinput", "python manage.py flush --noinput --settings=orchard.settings.dev"]);
    split.refuses(&["python manage.py flush --noinput --settings=orchard.settings.production"]);
}

#[test]
fn phoenix_projects_are_read() {
    let repo = |host: &str, name: &str| {
        format!("import Config\nconfig :orchard, Orchard.Repo, username: \"ann\", hostname: \"{host}\", database: \"{name}\"\n")
    };
    let (dev, prod) = (repo("localhost", "orchard_dev"), repo("db.orchard.example", "orchard"));
    let o = Orchard::new(&[("mix.exs", ""), ("config/dev.exs", &dev), ("config/prod.exs", &prod)]);
    o.allows(&[
        "mix ecto.reset",
        "mix do ecto.drop, ecto.create, ecto.migrate",
        "MIX_ENV=dev mix ecto.drop",
        "MIX_ENV=prod mix ecto.migrate",
    ]);
    o.refuses(&[
        "MIX_ENV=prod mix ecto.reset",
        "MIX_ENV=prod mix ecto.rollback --all",
        "export MIX_ENV=prod; mix ecto.drop",
        "DATABASE_URL=ecto://db.orchard.example/orchard mix ecto.drop",
    ]);
    assert_eq!(o.judge("mix ecto.reset", &[]).touched[0].name, "orchard_dev");
}
