//! Which commands destroy data. This is a list, so that a new tool is one more line.

/// A command of a tool that works on a database through a project's settings.
pub struct Rule {
    /// The name under which the settings are known, or a name of its own if Rowcomb can't read them.
    pub tool: &'static str,
    pub programs: &'static [&'static str],
    /// Words that must stand there in this order, each as one of several. `db:drop*` also means `db:drop:all`.
    pub words: &'static [&'static [&'static str]],
    /// One of these must be there as well, if there are any.
    pub flags: &'static [&'static str],
    /// What the command would do, after "this command would".
    pub what: &'static str,
}

const fn rule(
    tool: &'static str,
    programs: &'static [&'static str],
    words: &'static [&'static [&'static str]],
    flags: &'static [&'static str],
    what: &'static str,
) -> Rule {
    Rule { tool, programs, words, flags, what }
}

const RESET: &str = "drop every table and build them again";
const DROP: &str = "drop the database";
const UNDO: &str = "undo migrations, which drops tables or columns";
const EMPTY: &str = "delete all rows";

/// Tools of hosting companies and the like. Which database they mean can't be seen in the project, so the guard only lets them through
/// where the project can reach nothing precious.
pub const HOST: &str = "host";
const GONE: &str = "delete a whole database, or the server that it is on";

pub const RULES: &[Rule] = &[
    rule("prisma", &["prisma"], &[&["migrate"], &["reset"]], &[], RESET),
    rule("prisma", &["prisma"], &[&["db"], &["push"]], &["--force-reset"], RESET),
    rule(
        "prisma",
        &["prisma"],
        &[&["db"], &["push"]],
        &["--accept-data-loss"],
        "drop columns or tables that the new structure doesn't have",
    ),
    rule("drizzle", &["drizzle-kit"], &[&["push*"]], &["--force"], "drop columns or tables that the new structure doesn't have"),
    rule("rails", &["rails", "rake"], &[&["db:drop*", "db:purge*"]], &[], DROP),
    rule(
        "rails",
        &["rails", "rake"],
        &[&["db:reset*", "db:migrate:reset*", "db:setup*", "db:schema:load*", "db:structure:load*"]],
        &[],
        RESET,
    ),
    rule("rails", &["rails", "rake"], &[&["db:truncate_all", "db:seed:replant"]], &[], EMPTY),
    rule("rails", &["rails", "rake"], &[&["db:rollback*", "db:migrate:down*", "db:migrate:redo*"]], &[], UNDO),
    rule("rails", &["rails", "rake"], &[&["db:migrate"], &["VERSION=0"]], &[], UNDO),
    rule("laravel", &["artisan"], &[&["migrate:fresh", "migrate:refresh"]], &[], RESET),
    rule("laravel", &["artisan"], &[&["db:wipe"]], &[], "drop every table"),
    rule("laravel", &["artisan"], &[&["migrate:reset", "migrate:rollback"]], &[], UNDO),
    rule("django", &["manage.py", "django-admin", "django"], &[&["flush"]], &[], EMPTY),
    rule("django", &["manage.py", "django-admin", "django"], &[&["reset_db"]], &[], DROP),
    rule("django", &["manage.py", "django-admin", "django"], &[&["migrate"], &["zero"]], &[], UNDO),
    rule("alembic", &["alembic"], &[&["downgrade"]], &[], UNDO),
    rule("alembic", &["flask"], &[&["db"], &["downgrade"]], &[], UNDO),
    rule("sequelize", &["sequelize", "sequelize-cli"], &[&["db:drop"]], &[], DROP),
    rule("sequelize", &["sequelize", "sequelize-cli"], &[&["db:migrate:undo*", "db:seed:undo*"]], &[], UNDO),
    rule("knex", &["knex"], &[&["migrate:rollback", "migrate:down"]], &[], UNDO),
    rule("typeorm", &["typeorm", "typeorm-ts-node-commonjs", "typeorm-ts-node-esm"], &[&["schema:drop"]], &[], "drop every table"),
    rule("typeorm", &["typeorm", "typeorm-ts-node-commonjs", "typeorm-ts-node-esm"], &[&["migration:revert"]], &[], UNDO),
    rule("mikro-orm", &["mikro-orm", "mikro-orm-esm"], &[&["schema:drop", "schema:fresh", "migration:fresh"]], &[], RESET),
    rule("dotnet", &["dotnet-ef"], &[&["database"], &["drop"]], &[], DROP),
    rule("dotnet", &["dotnet-ef"], &[&["database"], &["update"], &["0"]], &[], UNDO),
    rule("flyway", &["flyway"], &[&["clean"]], &[], "drop everything in the schema"),
    rule("flyway", &["mvn", "mvnw", "gradle", "gradlew"], &[&["flyway:clean", "flywayClean"]], &[], "drop everything in the schema"),
    rule("liquibase", &["mvn", "mvnw", "gradle", "gradlew"], &[&["liquibase:dropAll", "dropAll"]], &[], "drop everything in the schema"),
    rule("liquibase", &["mvn", "mvnw"], &[&["liquibase:rollback*"]], &[], UNDO),
    rule("liquibase", &["liquibase"], &[&["dropAll", "drop-all"]], &[], "drop everything in the schema"),
    rule("liquibase", &["liquibase"], &[&["rollback*"]], &[], UNDO),
    rule("supabase", &["supabase"], &[&["db"], &["reset"]], &[], RESET),
    rule("ecto", &["mix"], &[&["ecto.drop"]], &[], DROP),
    rule("ecto", &["mix"], &[&["ecto.reset"]], &[], RESET),
    rule("ecto", &["mix"], &[&["ecto.rollback"]], &[], UNDO),
    rule("url", &["diesel"], &[&["database"], &["reset"]], &[], RESET),
    rule("url", &["diesel"], &[&["migration"], &["revert", "redo"]], &[], UNDO),
    rule("url", &["sqlx", "cargo-sqlx"], &[&["database"], &["drop", "reset"]], &[], DROP),
    rule("url", &["sqlx", "cargo-sqlx"], &[&["migrate"], &["revert"]], &[], UNDO),
    rule("url", &["sea-orm-cli"], &[&["migrate"], &["fresh", "refresh", "reset", "down"]], &[], RESET),
    rule("url", &["dbmate"], &[&["drop"]], &[], DROP),
    rule("url", &["dbmate"], &[&["down", "rollback"]], &[], UNDO),
    rule("url", &["migrate"], &[&["drop"]], &[], "drop everything in the database"),
    rule("url", &["migrate", "goose"], &[&["down", "down-to", "reset"]], &[], UNDO),
    rule("url", &["atlas"], &[&["schema"], &["clean"]], &[], "drop everything in the database"),
    rule("doctrine", &["console"], &[&["doctrine:database:drop", "d:d:d"]], &[], DROP),
    rule("doctrine", &["console"], &[&["doctrine:schema:drop", "d:s:d"]], &[], "drop every table"),
    rule("doctrine", &["console"], &[&["doctrine:fixtures:load", "d:f:l"]], &[], EMPTY),
    rule("wordpress", &["wp"], &[&["db"], &["reset", "drop", "clean"]], &[], "drop every table"),
    rule("payload", &["payload"], &[&["migrate:fresh", "migrate:reset", "migrate:refresh"]], &[], RESET),
    rule(HOST, &["hasura"], &[&["migrate"], &["apply"]], &["--down"], UNDO),
    rule(HOST, &["heroku"], &[&["pg:reset*", "addons:destroy", "apps:destroy"]], &[], GONE),
    rule(HOST, &["neonctl", "neon"], &[&["branches", "databases", "projects"], &["delete", "reset"]], &[], GONE),
    rule(HOST, &["turso"], &[&["db", "group"], &["destroy"]], &[], GONE),
    rule(HOST, &["pscale"], &[&["database", "branch"], &["delete"]], &[], GONE),
    rule(HOST, &["supabase"], &[&["projects", "branches"], &["delete"]], &[], GONE),
    rule(HOST, &["railway"], &[&["volume"], &["delete"]], &[], GONE),
    rule(HOST, &["fly", "flyctl"], &[&["postgres", "pg", "mpg", "apps", "volumes"], &["destroy", "delete"]], &[], GONE),
    rule(HOST, &["wrangler"], &[&["d1"], &["delete"]], &[], GONE),
    rule(HOST, &["aws"], &[&["rds"], &["delete-*"]], &[], GONE),
    rule(HOST, &["aws"], &[&["dynamodb"], &["delete-table"]], &[], GONE),
    rule(HOST, &["gcloud"], &[&["sql"], &["databases", "instances"], &["delete"]], &[], GONE),
    rule(HOST, &["az"], &[&["postgres", "mysql", "mariadb", "sql", "cosmosdb"], &["delete"]], &[], GONE),
    rule(HOST, &["doctl"], &[&["databases", "database", "db", "dbs"], &["delete", "d", "rm"]], &[], GONE),
    rule(HOST, &["kubectl"], &[&["delete"], &["pvc*", "persistentvolumeclaim*", "pv", "pv/*"]], &[], GONE),
    rule(HOST, &["terraform", "tofu", "terragrunt", "pulumi"], &[&["destroy"]], &[], "delete servers, maybe with their databases"),
    rule(
        HOST,
        &["terraform", "tofu", "terragrunt"],
        &[&["apply"]],
        &["-destroy", "--destroy"],
        "delete servers, maybe with their databases",
    ),
];

impl Rule {
    pub fn fits(&self, program: &str, words: &[String]) -> bool {
        let is = |pattern: &str, word: &str| match pattern.strip_suffix('*') {
            Some(front) => word.starts_with(front),
            // `mix do ecto.drop, ecto.create`
            None => word.trim_end_matches(',') == pattern,
        };
        // Asking for help, or for what it would do, does nothing.
        let harmless = ["--help", "--pretend", "--plan", "--dry-run", "-dryRunOutput"];
        if words.iter().any(|w| harmless.contains(&w.as_str())) || words.first().is_some_and(|w| w == "help") {
            return false;
        }
        // Rules for a firewall and the like hold no data.
        if self.tool == HOST && words.iter().any(|w| w.ends_with("-rule") || w.ends_with("-admin") || w == "parameter") {
            return false;
        }
        let mut rest = words.iter().filter(|w| !w.starts_with('-'));
        // Tasks such as `db:drop` can stand anywhere, and `rake` takes several.
        self.programs.contains(&program)
            && self.words.iter().all(|any| rest.any(|w| any.iter().any(|p| is(p, w.split('[').next().unwrap_or(w)))))
            && (self.flags.is_empty() || words.iter().any(|w| self.flags.contains(&w.split('=').next().unwrap_or(w))))
    }
}
