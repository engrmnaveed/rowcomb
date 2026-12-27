# Rowcomb beside your coding agent

*December 27, 2026. For version 0.1.0. The plugin needs Rowcomb itself, and [the README](../README.md#install) says how to install it.*

A plugin asks Rowcomb before every command that your agent wants to run. Rowcomb finds out which database the command would reach, and says no if it would destroy data in the wrong one.

## Add the plugin

**Claude Code:**

```bash
claude plugin install rowcomb --marketplace engrmnaveed/rowcomb
```

**Codex:**

```bash
codex plugin marketplace add engrmnaveed/rowcomb
```

```bash
codex plugin add rowcomb@rowcomb
```

Codex asks you once to trust the plugin's hooks. Without that, it guards nothing.

**If `rowcomb` isn't installed,** the plugin guards nothing either. Claude Code then shows a notice that a hook has failed.

## What happens

| The command would destroy data in | Claude Code | Codex |
|---|---|---|
| A database on this computer, or one you called development | It runs | It runs |
| Staging | You are asked | It is refused, because Codex can't ask from a hook |
| Production, or a database without a label | It is refused | It is refused |
| A database that Rowcomb can't make out, with production in reach of the project | It is refused | It is refused |

Everything else runs as if Rowcomb weren't there. It answers within a few milliseconds.

**Say what your databases are.** `rowcomb list` shows them, and `rowcomb label <database> staging` or `development` says that one isn't production. You have to do that yourself, in your own terminal. An agent can't.

**Before a destructive command runs on a local PostgreSQL, MySQL, MariaDB, SQLite or Redis, Rowcomb takes a checkpoint.** Deleting a SQLite file counts as one. One is taken at the start of each session as well. `rowcomb changes` shows what is different since then, and `rowcomb rollback <database>` puts it back. Only you can do that, not your agent.

## What it recognises

- `DROP`, `TRUNCATE`, and `DELETE` or `UPDATE` without a condition, through `psql`, `mysql`, `sqlite3`, `sqlcmd` and others, also from files, pipes and `<<EOF`
- `FLUSHALL` and `FLUSHDB` for Redis, and `dropDatabase()` and its relatives for MongoDB
- The commands of Prisma, Drizzle, Rails, Laravel, Django, Alembic, Sequelize, Knex, TypeORM, MikroORM, Entity Framework, Flyway, Liquibase, Supabase, Ecto, Diesel, SQLx, Doctrine and others that reset, drop or roll back
- The same inside of `npm run`, `make`, `just`, `composer`, Turborepo, Nx and Lerna, `bash -c`, shell scripts, `docker exec`, `ssh`, `kubectl exec` and `dotenv -e`
- Settings that a command brings along, such as `export $(cat .env.production | xargs)`, and another folder, such as `cd ../api && …`

## What it can't do

It is a seat belt, not a wall.

- **What a program does inside of itself can't be seen.** A test or a script that empties a table is an example
- **It only knows the usual tools of hosting companies.** Commands that delete a database at Heroku, Neon, Turso, PlanetScale, Supabase, Railway, Fly.io, Cloudflare, AWS, Google Cloud, Azure or DigitalOcean, and `terraform destroy`, are refused if the project can reach production. A click on their page, a call of their interface with `curl`, or another tool passes
- **It can be fooled** by someone who tries. It is made for mistakes, not for attacks
- **There are no checkpoints of databases that Rowcomb only recognises,** such as MongoDB and SQL Server. On another local database, a destructive command simply runs
