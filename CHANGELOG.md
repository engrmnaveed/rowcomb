# What changed

What people notice, version by version. Everything else is in the pull requests.

## 0.3.2

- **Rows no longer stay marked as old for no reason.** If the page's own question failed once, for example while the database was busy, it said "These rows are from before" until the next change, although all was well again. Now it asks again by itself, and never on production
- **For people with Rust:** from this version on, Rowcomb also goes to crates.io, as `rowcomb`
- **The licence names its owner.** It is still Apache-2.0, and nothing else in it has changed

## 0.3.1

**Please update if you rely on the guard.** 0.3.0 can let a command through that destroys a database on another computer.

- **The guard let commands through where only your project's code knows the place.** It took a database for one on this computer if the code works out the host or the port, changes it later, or takes it from elsewhere: `host: hostOf(region)`, `if (isProd) db.host = …`, `{ ...rest, database: 'orchard' }`. That goes for code, and for the settings of Rails, Django, Knex, Drizzle, Prisma, Phoenix, WordPress, Laravel, Alembic and Sequelize. An `.env` that names a local database hid it from TypeORM, Sequelize, MikroORM, Payload, .NET and Flask. For them, such a variable only counts now if your project's code names it. Now the guard says that it doesn't know where this leads, and refuses
- **A database that only your project's code names has no label at first,** and is treated like production, also if the code says `localhost`. Code can lead somewhere else while it runs. If it is yours alone, say so once in your own terminal: `rowcomb label orchard development`. Nothing changes for databases in an `.env`, a compose file or other settings, or if the command itself names the place
- **More databases are found by themselves,** also where the code names them: connection pools in JavaScript, Python and PHP, Sequelize, TypeORM, MikroORM, LoopBack, Keystone, Peewee, Tortoise, CodeIgniter, CakePHP, Yii, Drupal, Joomla, Magento, Moodle and other PHP applications, Mongoid, JDBC and R2DBC, Hibernate, Flyway, Liquibase, `web.config`, dbt, Airflow, Odoo, Streamlit, Rocket, Vapor, `.envrc`, `mise.toml` and Makefiles. Also servers in containers that listen on a port of their own, and SQLite files that any settings name

## 0.3.0

Rowcomb is a whole database application now: ask why a question is slow, change structure with forms, bring files in, and compare two databases. DuckDB and ClickHouse are new.

**Three faults are fixed that could cost you data. Please update.**

- **The guard took production for this computer** if a project only names the variable that holds its host, and that variable wasn't set where the agent worked: `host: <%= ENV['DB_HOST'] %>` in Rails, `os.environ.get('DB_HOST')` in Django, and the same with Knex, Sequelize, Drizzle and Phoenix. Then `RAILS_ENV=production rails db:drop` went through. Now such a database has no label and counts as production. A command that asks for production is also refused if no file says where that is, as in a new project of Rails or Phoenix
- **SQLite: a row that your app wrote could get lost** if that happened in the moment in which Rowcomb wrote to the same file, for a roll back or a change by hand, and somebody looked at the page meanwhile. On macOS and Linux, looking at the file took away the protection of the write
- **PostgreSQL behind a pooler,** such as PgBouncer, or the pooled addresses of hosting companies: settings that Rowcomb made for itself stayed on a connection that your app got next, among them a limit of 10 seconds for waiting on a lock, and for a moment an empty `search_path`. Now nothing that Rowcomb sets outlives its own transaction

And this is new:

- **What a table is made of,** in the words of its database: indexes, rules, triggers, links from other tables, and the text of a view. `rowcomb structure <database> <table>` says the same
- **About a database:** its server and version, what your login may do in it, and its functions, types and the like. If a login can change production, Rowcomb says so. Also as `rowcomb about <database>`
- **Checkpoints with a name** stay, while others make room for newer ones: with a right click on one, or `rowcomb keep`. `rowcomb checkpoints` lists them, and `rowcomb forget <database> <checkpoint>` deletes a single one
- **Add a database on the page,** if you opened it yourself from a terminal. Paste an address, or fill in its parts. It is tried first, and only a password that works goes into the keychain
- **How a question runs:** the database's own plan, step by step, with the costly parts marked and a word where it reads a whole table. `Ctrl+Alt+P`, or `rowcomb plan`. With "Run it and measure", or `--run`, it is really run, and each step says how many rows it had and how long it took. For PostgreSQL, MySQL, MariaDB, MongoDB and SQLite
- **Names that know the question:** behind `t.` stand the columns of the table that `t` means, after `join` the tables that are linked come first, and after `on` the whole link is offered
- **DuckDB, as an add-on:** look, ask, change, bring in, remember and roll back, as with the others. DuckDB's own program does it, about 20 MB that are only fetched when you first open such a file, after you have seen what it is and said yes. `rowcomb addon` does the same in a terminal
- **ClickHouse:** look at its tables, filter them, ask, see how a question runs, and save. Rowcomb changes and remembers nothing there
- **Bring in CSV and JSON,** into a table that is there or a new one: drop the file on a table, or `rowcomb bring`. The file is looked at first, a checkpoint is taken, and all rows are written, or none if one doesn't fit
- **Save a table however large it is,** also with `rowcomb save`. In a file, an empty text is `""` now, and nothing at all is NULL. So what goes out can come back as it was
- **Change the structure with forms:** add, rename and remove columns, change their type or default, add indexes and links, make, rename and remove tables. Each form shows the statement that it runs, and all of it can be rolled back
- **Compare two databases** of the same kind, in how they are made and row by row, and make one like the other: a row, a table, or everything. In the menu of a database, or with `rowcomb compare` and `rowcomb make-like`. Of production, only the structure is compared, and it is never changed
- **MySQL and MariaDB: a view that pointed to a missing table** comes back when you roll back. Before, the roll back stopped half way
- **Rowcomb finds more databases by itself:** WordPress, Supabase on your own computer, Cloudflare's D1, settings in TOML, INI, YAML and JSON, and addresses that stand in the code which sets up the database
- **Servers that want a certificate from you:** `sslcert` and `sslkey` in an address of PostgreSQL, `ssl-cert` and `ssl-key` for MySQL, `tlsCertificateKeyFile` for MongoDB
- **Checkpoints take at most 2 GB of the disk** for each database, besides the last one of each kind and those with a name. Until now, only their number had a limit
- In the form for a new row, a column with an enum of PostgreSQL has a list to choose from
- **The guard knows more ways to lose data:** `create or replace table`, and what DuckDB can attach, such as MotherDuck or a PostgreSQL server. Settings for staging are read as strictly as those for production
- A checkpoint that has a name only gets another one in your own terminal. An agent could have put another state under its name
- **The right mouse button answers everywhere on the page,** and what it shows is about the place: a column in the tree, a line of the record, a row that is gone, a value of the whole row, the question, the lines at the top and bottom, a message. Empty room has a menu as well, such as adding a row or saving below a table
- In fields for text, that menu cuts, copies and pastes. **Shift** with a right click still opens the browser's own
- With a menu open, a right click somewhere else opens the menu of that place. Before, it only closed the first one
- A menu opens beside the mouse and no longer under it, where the next click could hit a line in it

## 0.2.1

**Please update if you rely on the guard.** It let some commands through to production that it should have stopped.

- **The guard was too trusting with some commands, and these are closed.** Until now, a command that destroys data could go through to production
  - when it named several ports of this computer, and a tunnel was behind one of them: `postgres://localhost:5432,localhost:5499/orchard`
  - when a port stood where the guard didn't look: `mongosh localhost:5499`, `mongorestore --host localhost --port 5499`, `PGPORT=5499 psql postgres://localhost/orchard`
  - when `PGHOSTADDR`, `PGSERVICE`, `mysql --dns-srv-name` or spaces in `host = …` led somewhere else
  - when `localhost:27017` was meant on another computer
  - when a container was given the server, with `docker run -e PGHOST=…` or `--env-file`, or had no network of its own, with `--network host`
- **MongoDB as hosting companies give it:** addresses that begin with `mongodb+srv`, and those that name several servers. Rowcomb takes the one that is written to, and follows when the group chooses another one. It works through `ssh` as well. **Not tried yet with a real cluster at MongoDB Atlas,** only against groups of three servers in containers. If it doesn't work with yours, please say so
- **If one of your databases has an address with several servers,** Rowcomb takes it for a new one: say its label again. Its earlier checkpoints aren't found any more. If you called it production, that still counts, and now for each of its servers
- When `ssh` can't get through, the message names the server that is the trouble: the one for `ssh`, or the database behind it
- One server of a MongoDB group that isn't written to can be looked at
- Copying never takes the keys away from a field in which you already type. Where the browser doesn't let a page copy at once, that could happen

## 0.2.0

The page is new. It does what a page can do and a terminal can't, and every key from before still works.

- **The table is a real one now.** Drag the edge of a column to resize it, drag its header to move it, hide columns, or hold them in place. Select cells or rows and copy them as text, CSV, JSON, Markdown or SQL, with their sum at the bottom. Save the rows of a filter to a file, up to 100,000
- **Filter in the language of your database,** `kilos > 5 and picker = 2` or `{kind: "Apple"}`, with columns and values offered while you type. `rowcomb rows` takes the same with `--where`
- **The right mouse button** opens a menu everywhere, which also shows the keys. From a value you filter by it, or go to the row that it points to and back
- **A reload keeps everything:** tabs, filters, questions and how the columns are arranged. Tabs have a cross, a menu, and can be moved
- **Rolling back is where the change is:** a button at each row, ticks for several, and a menu on what you have selected. An overview shows what changed in a database, and compares with any checkpoint
- **Before it writes or rolls back,** Rowcomb shows each value as it is and as it will be
- **One search for everything,** `Ctrl+K`: tables, questions and actions
- **Questions** have colours, a history and names. Of several statements, the one with the cursor runs
- **The tree** unfolds columns, shows how many rows a table has, and can be searched
- **Light or dark**
- **While an agent writes,** nothing moves under your hands: neither the cell in which you type nor the rows that you have selected
- A server that doesn't answer is explained in plain words
- The page works in Chrome, Edge, Firefox and Safari, and is tested with the engines of all of them
- The page's server takes less memory: around 30 MB after work with a million rows, where it took 40
- When a database server stops, the page says so and marks the rows as old. When it comes back, the page goes on by itself
- **MySQL and MariaDB: rolling back never drops a table that an app is just writing into.** The last rows could be lost with it, and in no checkpoint. Now nothing is rolled back, and Rowcomb says why
- A label that you give in the terminal counts at once, also on a page that is open
- Databases in containers are recognised as local also when `docker` isn't on the PATH, as in some desktop applications

## 0.1.1

- **Installing is one short command,** `curl -fsSL https://16xlabs.com/rowcomb | sh`, or `irm https://16xlabs.com/rowcomb.ps1 | iex` in PowerShell. It shows what it does and sets the PATH. The same command updates, and with `--uninstall` it removes everything but your own data. [The install guide](docs/installing.md)
- **`rwc`** is a short name for `rowcomb`
- **Windows on ARM** has a package of its own
- **Claude and Codex:** if you use one of them, Rowcomb asks once whether to add its plugin. `rowcomb plugin add` and `rowcomb plugin remove` do it at any time
- **After an update,** the page comes from the new version at once. `rowcomb stop` closes all pages, once nothing is in work any more. Only a page of 0.1.0 that is still open doesn't hear it. That one ends ten minutes after you close it
- **The guard** refuses an agent that wants to remove Rowcomb or its plugin

## 0.1.0

The first version.

- **Look and ask:** PostgreSQL, MySQL, MariaDB, SQLite, MongoDB, Redis and Valkey, on a local page and as commands. Questions can only read
- **Remember:** checkpoints of local and development databases, what is new, changed or gone since then, and rolling back a row, a table or everything
- **Guard:** plugins for Claude Code and Codex stop commands that would destroy data in production, and take a checkpoint before those that destroy data on your own computer
- **Other computers:** certificates that are checked, tunnels through your own `ssh`, passwords in the system's keychain
- **Change by hand:** cells, rows and statements, after a second look and a checkpoint. Staging and production only in your own terminal

**Good to know:**

- It has been tested a lot, and used by nobody yet. Names, commands and limits may still change
- The packages aren't signed yet, neither for macOS nor for Windows. The install scripts work. A package that was downloaded with a browser is refused by macOS, and Windows may warn
- After an update, macOS asks again whether Rowcomb may use its passwords in the keychain
- The guard is a seat belt, not a wall. It follows ordinary commands, and somebody who tries can get past it
- MongoDB: addresses that begin with `mongodb+srv` or name several servers can't be opened yet
- Not tried yet: Firefox and Safari, databases at hosting companies, older versions of the servers, and the keychain on Linux
