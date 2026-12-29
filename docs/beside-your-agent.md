# Rowcomb beside your coding agent

*December 27, 2026. The plugin needs Rowcomb itself, and [the README](../README.md#install) says how to install it.*

A plugin asks Rowcomb before every command that your agent wants to run. Rowcomb finds out which database the command would reach, and says no if it would destroy data in the wrong one.

## Add the plugin

If you use Claude or Codex, Rowcomb asks once whether to add the plugin: at the end of installing, or when you first open its page. It is enough to have their desktop app. You can also do it yourself at any time:

```bash
rowcomb plugin add
```

**Then quit Claude completely and open it again.** It only learns when it starts where new programs are. Until then it doesn't find Rowcomb, and the plugin guards nothing.

**Codex needs one more step,** because it runs nothing from a plugin before you allow it. Quit ChatGPT completely and open it again. Then choose **Review hooks** in a new chat, or open **Settings › Hooks**, and trust Rowcomb. In a terminal, Codex asks when it starts.

`rowcomb plugin remove` takes the plugin out again, and so does removing Rowcomb. That is for you: if your agent tries one of the ways that are written down here, the guard refuses it.

<details>
<summary><b>Adding the plugin by hand</b></summary>

**In the Claude desktop app,** click **+** next to the prompt and choose **Add plugins**. Add the marketplace `engrmnaveed/rowcomb`, and install **rowcomb** for your user account.

**Claude Code in a terminal:**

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

</details>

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

**Before a destructive command runs on a local PostgreSQL, MySQL, MariaDB, SQLite, DuckDB, MongoDB or Redis, Rowcomb takes a checkpoint.** Deleting a file of SQLite or DuckDB counts as one. For DuckDB, its add-on has to be there. One is taken at the start of each session as well. `rowcomb changes` shows what is different since then, and `rowcomb rollback <database>` puts it back. Only you can do that, not your agent.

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
- **There are no checkpoints of databases that Rowcomb only recognises,** such as SQL Server. On another local database, a destructive command simply runs
