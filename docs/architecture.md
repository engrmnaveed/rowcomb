# Rowcomb architecture

*December 30, 2026. This describes what is built, for PostgreSQL, SQLite, DuckDB, MySQL, MariaDB, MongoDB, Redis, Valkey and ClickHouse. How fast checkpoints are [has been measured](measurements.md). When a part is built, its section changes from plan to fact in the same pull request.*

## The design in short

Rowcomb is one small Rust program that does everything. It reads a project's settings to find the databases, keeps checkpoints of them, answers commands for agents, and serves one interface as a local page.

Three ideas hold it together:

1. **It starts from the project.** Nobody types in a connection that the project already knows
2. **Every view has a memory.** Wherever data is shown, a mark says what is new, changed or gone since the checkpoint
3. **A label decides what may happen.** What you, an agent and the guard may do depends on whether a database is local, development, staging or production

## The parts

```mermaid
flowchart TD
    PAGE["the page<br/>what people see"] -- "requests, and one stream of news" --> SERVE
    CLI["commands<br/>for agents, scripts, Hexcomb"] --> APP
    PLUGIN["a plugin per agent<br/>hooks that call commands"] --> CLI
    SERVE["serve<br/>the local page, and its protection"] --> APP
    APP["app<br/>state, named actions, keymaps as data"]
    APP --> REACH["reach<br/>a project's settings, labels"]
    APP --> GUARD["guard<br/>rules for commands, the decision"]
    APP --> MEMORY["memory<br/>checkpoints, what changed, rolling back"]
    APP --> RECORD["record<br/>what happened"]
    GUARD --> REACH
    MEMORY --> DRIVERS
    APP --> DRIVERS["drivers<br/>one per family, behind one small set of questions"]
    DRIVERS -. pipes .-> PARTS["downloaded parts<br/>DuckDB"]
```

Each part becomes a crate named `rowcomb-<part>` when its first code is written, not before.

**A driver answers a small set of questions:** what is there, a window of rows after a given key, all rows sorted by key, one question that only reads, and writing rows back. Every family answers the same set, so the memory and the page don't care which database is behind it.

**An add-on is a program that others have made,** asked through pipes. There is one, DuckDB's own, because it is several times as large as Rowcomb and only some people need it. If it crashes, only one answer is lost.

- **Nothing is fetched before a person says yes,** in a terminal or on a page that they have opened. Before that, they see how large it is, where it comes from and where it goes. An agent hears which command the user can type
- **Its address and its checksum [are part of Rowcomb](../crates/rowcomb-app/src/addons.rs),** so nothing in a project, and nobody on the way, can bring another program in its place. Whatever has another sum is thrown away without being unpacked
- **The computer's own `curl` or `wget` fetches it,** because they know the way through a proxy. Where that doesn't work, a package that was downloaded in another way is taken, if it has the same sum
- **It lies in Rowcomb's own state folder.** `rowcomb addon remove duckdb` takes it away again, and so does uninstalling Rowcomb

## The rules

Four of them are checked by [a test](../crates/rowcomb/tests/rules.rs) on every change:

1. **Nothing below `serve` knows about the page or about HTTP.** So the same core stands behind the page and the commands
2. **Nothing in the core knows a particular agent.** Agents are plugins that call commands and translate their own events
3. **No part starts another program unless the test names it.** Opening a project must never run anything from it, and this keeps the places small where that could go wrong
4. **Every dependency has a licence we can ship**

These hold as well, and get their test with the part they belong to:

5. **Reading only is enforced by the database** ([test](../crates/rowcomb-drivers/tests/postgres.rs)), through a login or a transaction that can't write, never by checking the text of a question. Checks of the text have been beaten again and again in similar tools
6. **When in doubt, it is production.** An address that can't be read with certainty gets no label, and no label is treated as production
7. **A password is never in an answer, a log or an error message.** Commands are kept without the passwords that stand in them. There is no complete list of the ways to write one, so [this](../crates/rowcomb-app/src/hide.rs) rather hides too much, and agents only get to see the first words of a command
8. **Nothing on the page loosens a label, lets a blocked command through, or changes production.** An agent may be able to click there

## Labels

| Label | You | An agent that looks | An agent's destructive command | Checkpoints |
|---|---|---|---|---|
| **local** | Everything | Structure and rows | Runs after a checkpoint | Yes, by themselves |
| **development,** on another computer | Everything | Structure and rows | Runs after a checkpoint, if they are on | After one question, which says how much is copied |
| **staging** | Look and ask. Change it in your own terminal | Structure and rows | You are asked. Where the agent can't ask, it is refused | No |
| **production** | Look and ask, in a marked frame. Change it in your own terminal | Structure only, unless you allow rows | Always refused | No |
| **no label** | As production | As production | As production | No |

**A checkpoint before a destructive command** is possible for every kind of database that Rowcomb can open. On another local database the command simply runs, and the agent isn't told that a copy exists.

- **A label is made stricter on the page** with one key, and **loosened only in the user's own terminal** with `rowcomb label <database> <label>`. The guard refuses that command when an agent runs it
- A name such as `.env.production`, or "staging" in an address, is shown as a hint. It never loosens anything

### Not everything on this computer is local

`localhost` alone doesn't prove that a database is local. These addresses look local and can lead to production:

| It looks local | It may be |
|---|---|
| `localhost:5433` | A tunnel to a server, opened with `ssh -L`, `kubectl port-forward` or a cloud provider's proxy |
| `postgres://localhost/orchard?host=db.orchard.example` | PostgreSQL's own library follows the `host` after the question mark |
| `postgres://${DB_HOST}/orchard` | Whatever the environment says when the command runs |
| `postgres://localhost:5432,localhost:5433/orchard` | The second one, because a library goes on to it when the first doesn't answer. So all of them have to be local |

So **local** needs more than the address: a service that the project's own compose file gives a port on this computer, a file or a socket on this computer, or a port where a database's own program, or a container made from a database's image, is seen listening. A known tunnel gets no label, and neither does a program that Rowcomb doesn't know or a system that doesn't tell. On Linux, a port that belongs to a user such as `postgres` counts as a database.

**When nobody listens,** the database is most likely just switched off, so it stays local. The exception is an address that only stands in settings for production, because that is probably waiting for a tunnel.

**The name of a service** such as `db` only means the project's own database to other containers. On this computer it could be a server of your company's network, so without a port it has no label here. A service whose name has a dot is never taken for the host of the same name, or a file in the project could make a real server local.

**What you say about a label holds as long as the same program listens.** If somebody else takes the port over, only the stricter of the two counts, what you said or what Rowcomb sees, and what you allowed is over. A tunnel can be called staging or production, but not development, because tomorrow it can lead somewhere else.

## Reach: finding the databases

Rowcomb reads files and never runs anything from the project. Files that are code are read as text for the names they mention.

| It reads | For |
|---|---|
| `.env` and `.env.*` | Addresses such as `DATABASE_URL` and `REDIS_URL`, and single settings for host, port, name and password |
| Compose files | Database services, their ports and settings |
| `prisma/schema.prisma`, `drizzle.config.*` | Which setting holds the address |
| `config/database.yml`, `application.properties`, `appsettings.json`, `config/*.exs` | Connections of Rails, Spring, .NET and Phoenix, per environment |
| Settings in TOML, INI, YAML, JSON and XML, and code that is called or placed like settings | Whole addresses, and groups of host, port and name |
| The environment of the shell it was started from | The same names |

**One reader takes code apart, whatever the language.** Brackets inside of brackets, with names in front of values, look much the same in JavaScript, Python, PHP, Ruby, Java and Go. So `mysql.createPool({ host: "localhost" })` is a setting `host` in a part called `mysql.createPool`. [The setups that it has to understand](../crates/rowcomb-reach/tests/setups.txt) are a test.

**What can't be read stays unread.** A value counts only if all of it is understood. `"localhost" + domain` and `hostOf(region) || "localhost"` have none, and nobody takes a part of them for the whole. It never becomes the usual port or this computer.

**What only code says is never called local.** Code can change a place in more ways than a reader can know, so its findings are hints: they show where databases may be, and one that stands there plainly is always listed. Proof comes from settings or from a command that names the place itself, and the user can give the database a label. [An independent review](../crates/rowcomb-guard/tests/doubts.txt) has written more than 600 commands that try to get around this, and they are a test. For tools that take their place from code, such as TypeORM, a variable in an `.env` only counts if the project's code names that variable. If the code loads an `.env` by its name, it counts as unknown which one that is, unless it is surely the only one. An `.envrc` can always warn, and it only proves something if each of its lines does nothing but set a variable.

**A password found in a project stays in its file.** It is read at the moment of connecting, and no copy is kept.

## Guard: stopping a command in time

1. **It recognises commands that destroy:** `DROP`, `TRUNCATE` and deletes without a condition, and the reset and forced-push commands of Prisma, Drizzle, Rails, Laravel, Django and others. The rules are data
2. **It finds where the command lands:** an address in the command, a setting given with it, a file it loads, the environment it names, and then the project's settings for that tool
3. **The label decides**
4. **If it can't tell,** it refuses when production or a database without a label is within reach, and also when the command itself asks for production or staging, as `RAILS_ENV=production` or `flyway -environment=production` do, and nothing says where that is. The same goes for settings that ask a variable which isn't set, or that decide it in their own code
5. **It looks a second time,** at each whole command and without caring how it is put together. If it holds something that destroys, names a program for databases or an address, and names production, it is refused, also if the first look has understood it in another way. Options and tools change faster than any list of them

It follows a line as a shell would: variables, `export $(cat .env.production | xargs)`, files that the line itself has written, pipes and text on the input, scripts of `npm`, `make`, `just` and `composer`, containers and `ssh`. What it can't see counts as unseen, and not as harmless. [One test](../crates/rowcomb-guard/tests/ordinary.rs) puts ten ways to destroy into 38 surroundings, once towards production and once towards this computer.

It answers within milliseconds: most commands destroy nothing and are recognised at once, and only for the others the project's settings are read. That happens anew every time, so nothing can be out of date or tampered with. **It also guards its own controls:** an agent's command or edit that would change Rowcomb's own settings is refused in the same way.

## Memory: checkpoints and rolling back

A checkpoint is a copy of each table's rows at one moment, sorted by key, with the table's structure. It lives in Rowcomb's own folder, never in the project.

- **One moment for all tables,** through a transaction that sees the data as it was at its start. Reading doesn't stop the app from writing
- **What changed** comes from the server where it knows. PostgreSQL keeps with every row the number of the transaction that wrote it, so only rows written since the checkpoint are fetched and compared. Keys are listed only when the number of rows shows that some are gone. If the server or the database isn't the same one any more, whole tables are read
- **Where the server doesn't know,** all rows are read and compared with the copy. Of each row, only two short numbers stay in memory. SQLite's file tells at least whether anything was written at all
- **Putting everything back** makes the indexes and links again afterwards, which is more than four times faster than keeping them
- **Rolling back** happens in one transaction: lock the rows, compare them with what the user saw, write, read again, compare with the checkpoint, and only then make it final. If someone changed the same rows meanwhile, nothing is rolled back
- **Before every roll back** a checkpoint is taken, so that it can be taken back too. It holds every table that the roll back can touch, however large
- **Rolling back one table** brings back what belongs to it as well: its columns, indexes, links and triggers. It is refused if rows of another table would point nowhere afterwards, or if something that was made since, such as a view, can't be made again. **Rolling back single rows** touches nothing else
- **They make room for newer ones:** five that were taken by hand or when an agent began, and a few of the other kinds. Together those of one database take at most 2 GB, then the oldest go earlier. The last one of each kind and those with a name always stay
- **Tables above 1 GB** are only copied if you say so, with `rowcomb checkpoint <database> --large`. Without a copy, Rowcomb says that it doesn't know what changed in them, if the server can't tell either. Everything can't be rolled back then, but the other tables one by one
- **Checkpoints belong to a project.** Two projects can have a database with the same name on the same port, one after the other, and the rows of one must never get into the other
- **A checkpoint holds the structure as well:** schemas, extensions, types, sequences, functions, tables with their constraints, indexes and links, views, triggers, policies, owners, rights and comments. What isn't there any more is made again
- **What isn't covered in PostgreSQL:** aggregates, publications, foreign servers, statistics objects, and rights on single columns. A roll back of everything compares what it knows, so these can be missing without a warning
- **What changed is shown since the last start,** which is a checkpoint by hand or at the beginning of an agent's session, and not since the last single command. Five starts, four from before a command and two from before a roll back are kept for each database

**It is fast enough:** 1 GB is copied in about 3 seconds and put back in about 10. [The measurements](measurements.md) say on which machine, and what they don't show.

**Who changed a row can't be read from the database.** Rowcomb shows which commands ran in that time, and says plainly that this is all it knows.

### PostgreSQL

- **Reading only:** a question runs in a transaction that can't write, as one single statement, and as a cursor, which only a question can be. [A test](../crates/rowcomb-drivers/tests/postgres.rs) tries 43 ways past it
- **A login that may do everything** could do more than read even there. So its questions run as somebody who may only read, in a function, because in there PostgreSQL lets nobody take rights back. Both the function and that somebody are made for one question and never become final. Before version 14 that isn't possible, and questions by such a login are refused. The same goes for databases with an extension or a language that can write past all of this, such as `dblink`
- **What isn't kept back:** a question can end other connections of its own login, and a login with the right to replicate can leave a replication slot behind or remove one. PostgreSQL has no way to forbid either. No row changes by it

### SQLite

- **The file belongs to the project.** It is only open while it is needed, and looking at it leaves nothing behind. Every program can go on writing
- **Reading only:** the file is opened for reading, no other file can be attached, and SQLite's own authorizer refuses every action but reading before a statement runs. A database in write-ahead mode can't be opened for reading without leaving files behind, so there the authorizer and `query_only` stand alone. [A test](../crates/rowcomb-drivers/tests/sqlite.rs) tries 41 ways past them in both modes
- **Every value keeps its type.** In SQLite `5`, `5.0`, `'5'` and `x'35'` are four values, and one column can hold all of them. Where the text alone wouldn't say which one it is, it begins with `\i`, `\r`, `\t` or `\x`
- **A deleted file can be put back,** because the guard knows that `rm dev.db`, `git clean -fdx` and an overwritten file destroy a database
- **What changed** is found by reading everything, unless the file is the same as before
- **Structure is rolled back in the same single step as rows.** Not covered are full-text indexes and other virtual tables. A full-text index that belongs to a table is built again from it

### DuckDB

- **Its own program does the work,** started anew for each request, which takes about 20 milliseconds. Its safe mode keeps it from other files, extensions, the network and the shell, and `-readonly` from writing. Both hold until the program ends, and no question can undo them. What somebody asks goes through its function `query`, which takes one question that reads, and gets a quarter of the memory. [A test](../crates/rowcomb-drivers/tests/duckdb.rs) tries the ways past that
- **Its safe mode leaves one folder open,** the one for what doesn't fit into the memory. So there is none when somebody else's words run, and otherwise it lies in Rowcomb's own folder and not beside your file
- **A trial can write nothing.** Before a statement by hand is written, it is tried, to say how many rows it is about. The system lets that program write to no file at all, whatever stands in the statement. A statement that brings in so many rows that DuckDB would have to write them before the end can't be tried, and Rowcomb says so. Windows has no such limit. There, only the rule that a statement has one end protects a trial, and that rule rather says no too often. A trial of very many rows can make the file larger there, although none of them is in it
- **Nothing goes on without Rowcomb.** If Rowcomb is stopped in the middle of a long question, DuckDB's program ends in the same moment, and the file is free. On Windows it goes on until it has its answer
- **DuckDB lets only one program in when somebody writes.** So Rowcomb has the file open only while it reads or writes. Its own requests for one file queue up, readers together and writers alone. If somebody else has it, Rowcomb waits a few seconds and then says who. It works the other way round as well: a program that opens the file at the very moment in which Rowcomb reads is turned away by DuckDB, and has to try again. A page that only watches a file looks at its size and time, and opens nothing. When somebody writes, it reads again only after half a second of quiet
- **Rows are remembered as text** that DuckDB turns back into the same value. That was tried with 27 types. Where it doesn't hold, as with some unions and with lists of JSON, the table isn't remembered, and Rowcomb says so
- **Structure is rolled back in the same single step as rows.** DuckDB watches over links at every moment, so tables that hang together are made again when their rows can't go one by one. A single table to which others point can then only be rolled back together with them. Not covered are macros, and types of one's own except for lists of words
- [Random changes](../crates/rowcomb-memory/tests/duckdb.rs) to real files come back exactly, structure included

### MySQL and MariaDB

- **We speak their protocol ourselves.** It answers in text, which is what the memory needs, and so a server can be held to exactly one certificate. We never tell it that we could send files or several statements at once, so no server and no question can make us do that
- **Reading only:** the server first only reads a question, on its own and as a part of another question. Only something that has rows to give and can stand there passes, which leaves out every statement that does something, calls a procedure or writes a file. It then runs in a transaction that can't write. [A test](../crates/rowcomb-drivers/tests/mysql.rs) tries 58 ways past it, as `root` and as an ordinary login. What isn't kept back: `load_file()`, with which a login that has the right to can read files of the server
- **Rows are rolled back in one step, structure isn't.** These servers make every change of structure final at once. So Rowcomb says before it starts that such a roll back can be left half done, and if that happens, it names the checkpoint from just before. The same goes for tables with triggers, because a trigger can only be switched off by removing it, and for old kinds of tables such as MyISAM
- **What changed** is found by reading everything, because these servers can't tell which rows are new
- **Times of the type `timestamp` are shown in UTC** in tables and changes, and as the server likes in the answer to a question
- **Not covered:** rights, partitions as something of their own, MariaDB's sequences, and tables without a key can only be rolled back as a whole

### MongoDB

- **A collection is a table with two columns for the memory:** the `_id`, and everything else as one text. A new field is then no change of structure. On the page and in answers, each field is a column of its own, and one that a document doesn't have is shown as "no field", because `null` is a value
- **Every value comes back exactly,** also the difference between `5`, `5.0` and a long 5, the order of fields, and bytes that no program should have written. The text is MongoDB's own Extended JSON. What has no form there is kept as its bytes, under `$bson`
- **Reading only:** Rowcomb reads a question as `mongosh` would, and builds the command itself: `find`, `count`, `distinct` or `aggregate`. The first three can't write. In a pipeline only the last stage can write, and Rowcomb always puts one of its own behind it, so the server refuses the others. [A test](../crates/rowcomb-drivers/tests/mongo.rs) tries 38 ways past it. Code of a question, as in `$where`, runs on the server, where it can't reach the database, and for 30 seconds at most
- **A replica set, also one of a single server,** can show everything as it was at one moment and take back several documents in one step. **A server that runs alone can do neither.** There a document is only written over if it is still what was compared, and Rowcomb says before it starts that a failure on the way leaves the roll back half done
- **A collection is never emptied.** If all of it has to come back, it is built beside the old one, compared with the checkpoint, and only then takes the place of the old one in one step. So for that moment there is twice as much of it
- **Nobody's write is lost.** Before that last step the old collection is compared once more, and meanwhile it refuses what others write, with a rule that no document can keep. MongoDB has no lock for this. A user who may only read and write can't make rules, and then a write in the few milliseconds between is lost
- **More than 10,000 documents of one collection,** or more than a server takes in one step, come back in this way as well
- **Structure:** options, rules for documents, indexes and views come back. Their change is final at once, as in MySQL
- **What changed** is found by reading everything, because the server doesn't tell which documents are new
- **What a person sees** is what they typed into `mongosh`, but numbers keep their kind when a cell is changed: a double that becomes 6 stays a double
- **Without encryption** nothing goes to another computer. MongoDB speaks either way on a port and doesn't say which, so Rowcomb begins with encryption there, whatever the address says
- **Documents that an index removes after some time** aren't missing. One that ends within ten seconds counts as gone, before and afterwards
- **Not covered:** time series, which can be looked at and aren't kept. A checkpoint says so, and so does a roll back if one is gone. Users, rights and stored functions. Load balancers, and logging in with anything but a name and a password
- **Tried with** 4.4, 6.0 and 8.0, alone and as a replica set of one server, and 8.0 as a group of three. Before 4.2 it can't be opened

### Redis and Valkey

- **All keys of a database are one table,** called `keys`, with the columns `key`, `kind`, `expires` and `value`. A value is written as in JSON. Streams, and kinds that a module adds, are kept as the bytes in which the server hands them over
- **Reading only:** the server itself says about each of its commands whether it only reads, and only those are passed on. Scripts are left out, because one that never ends stops the server for everybody. [A test](../crates/rowcomb-drivers/tests/redis.rs) tries 63 ways past it
- **A key that has ended isn't missing.** One that ends within ten seconds counts as gone, before and afterwards
- **A roll back is one step** on the server, and what somebody else changes meanwhile stops it, for databases of up to 20,000 keys. After that step it can't be taken back, except with the checkpoint from just before
- **A server can't hold still.** What others write while a checkpoint is taken can be in it or not
- **Encryption** needs an address that begins with `rediss://`, because Redis can't offer it on the same port
- **Not covered:** the time to live of single fields in a hash, functions, users and settings. Checkpoints need version 7 or newer

### ClickHouse

Rowcomb only looks at it. Its tables have no key that names a single row, and nothing can be taken back in one step, so there are no checkpoints, no comparing and no changes by hand.

- **It speaks HTTP,** at 8123, or at 8443 with encryption. The ports of its own programs are others. Rowcomb doesn't guess the right one from the wrong one, because another port of this computer can lead somewhere else
- **Reading only:** each request says `readonly=1`, and the server refuses to write, to change a setting, to read a file and to reach another server. It would still end the queries of others with `kill query`. So the server first has to accept a question as a part of another one, which only something that reads can be
- **Rows are counted from the start,** as in a view. An answer that would never end stops at the server after the rows that are shown. `describe` isn't answered, because it can go to a file or to another server without the right for it

## The page, and how its port is protected

The page is part of the program: TypeScript, one small library for drawing, and a grid of our own that draws only the rows in view. Rows come in windows by key, never by counting from the start, so a table is never loaded whole.

1. It listens on the local address only
2. Every request is checked for its host name, which stops a website from reaching it by pointing its own name at this computer
3. Every page gets two secrets, once, through a link. One is a cookie that scripts can't read and other sites can't send. The other never is in a cookie: only our own page can read it, and it sends it along with every request
4. A request must come from our own page
5. The page loads nothing from elsewhere and sends nothing elsewhere, and the browser enforces it
6. It stops ten minutes after the last page closed, unless a checkpoint is running
7. A link works once and carries no other secret, so it is of no use to whoever finds it in a history. `rowcomb page --link` prints a new one. That is also how an agent opens the page in its own pane

[A test](../crates/rowcomb-serve/tests/port.rs) tries every wrong way in. Browsers send the cookie of one port to every port of `127.0.0.1`, so another local page's server can see it. It can't use it without the second secret.

**Who opened the page decides what it shows.** A link that a person got in a terminal shows rows of production, after a warning. Any other link shows them only if the user has allowed rows.

## Changing data by hand

- **Nothing is written before it was looked at.** Rows that are changed on the page wait, and are shown once more with their old and new values. A statement is tried first, taken back, and the number of rows that it would change is shown. If that number is another one when it runs for real, nothing is written
- **A checkpoint comes first,** so each change can be taken back
- **Nobody is written over.** A row is only changed if it still holds what was on the screen, and only taken back if it still holds what you wrote. Several rows are written together, or none is
- **A value that doesn't fit is refused,** and never cut off
- **A statement gets a connection of its own,** because it can leave it in another database or with other settings
- **Links and triggers work as they do for everybody.** Only a roll back switches them off
- **What can't be tried:** Redis commands, commands of MongoDB that aren't about counted documents, changes of structure in MySQL and MariaDB, and every statement in a database there that has a table of an old kind such as MyISAM, because those write at once. Trying a statement can move a counter on, and functions that reach out of the database do so
- **Staging and production are never changed from the page,** because an agent may be able to press its buttons. `rowcomb change <database>` opens a sitting in the user's own terminal: it begins with typing the name of the database, asks before each statement, and ends with an empty line. The guard refuses that command when an agent runs it

[A test](../crates/rowcomb-app/tests/change.rs) does this in every family of databases.

**The structure** is changed by forms: columns, indexes, links, new tables, other names. A form does nothing by itself. It writes a statement in the language of the database, which stands in the form and follows every letter, and only that statement runs, on the same way as one that somebody has written. [Each of them is made on a real server](../page/test/shapes.mjs), the server says whether it came out as meant, and all are rolled back in the end. What SQLite can't change in a table that is there isn't offered.

## Comparing two databases

- **The other database is remembered, and this one is compared with that,** by the same code that says what changed since a checkpoint. So nothing is written to either of them, and random differences between two real databases [are found exactly](../crates/rowcomb-memory/tests/postgres.rs)
- **Rows are only compared where a checkpoint may copy them,** which is local and development databases. For all others, only how both are made is compared: no row is read, and none is counted
- **Making one like the other is a roll back** to what the other one held when both were compared. It has the same protections: a checkpoint of now comes first, what somebody has written since isn't lost without a word, and all of it is read again before it is final. MySQL and MariaDB can't do that in one step if the structure differs, and Rowcomb says so before
- **Who owns something, and who may do what, stays as it is here.** That belongs to a server and not to its data, and the logins of the other one may not even be there. So it isn't listed as a difference either
- Only databases of the same kind can be compared

## What others share

- **A connection to PostgreSQL can belong to many programs.** A pooler hands it out for one transaction at a time. So every setting that Rowcomb makes ends with a transaction of its own, and no statement with a name stays behind. [A test](../crates/rowcomb-memory/tests/pooler.rs) does everything that Rowcomb can do through a pooler with a single connection, and looks at that connection after each step
- **A SQLite file can be written by many programs.** On Unix, a program that closes a file loses every lock that it has on it, also through another handle. So Rowcomb opens such a file once to see what it is, and never closes that handle. [A test](../crates/rowcomb-drivers/tests/locks.rs) lets another program try to write in between

## Files, out and in

- **Saving** writes every row that a table or a filter shows, in the order of the page. It is one single statement that is read piece by piece, so each row is there once, whoever writes meanwhile, and [ten million rows](../crates/rowcomb/tests/limits.rs) need no more memory than ten thousand. A file only has its name once it is whole
- **CSV and JSON as others read them.** In CSV, nothing between two commas is NULL, and `""` is an empty text. JSON keeps every digit of a number, and writes MongoDB's own types as Extended JSON
- **Bringing in** reads the whole file once before anything is written: which columns it has, how many rows, and which types would hold all of them. The person sees that, and the statement that makes a new table, and can change it
- **All of it, or nothing.** A checkpoint comes first, and then everything is written in one step. If a row doesn't fit, its number is named, and not even a new table is left. A MongoDB that stands alone has no such step, so there what was written is taken out again, and never a document that somebody else has put there
- **The proof is the round trip:** a table with every type goes out and comes back, and [the database itself says](../crates/rowcomb-app/tests/bring.rs) that it is the same. One thing gets lost, because CSV can't say it: which type a value has in a column of SQLite that has none. JSON can
- **From the page,** a file comes in parts, because a browser doesn't say where it is. It lies in Rowcomb's own folder until the window closes

## Servers on other computers

**Nothing is sent before the server has proved its name.** Its certificate must be valid, made for this name, and signed by somebody whom this computer trusts, or whom the address names with `sslrootcert`. Settings that ask for less, such as `sslmode=require` or `sslmode=disable`, change nothing about that.

- **A server that can't prove it is refused,** with the reason. `rowcomb trust <database>` shows the certificate's fingerprint, and from then on exactly this certificate is accepted for this server. The next one is refused again
- **A server that wants a certificate from the user** gets the one that the address names, such as `sslcert` and `sslkey`. It is read at that moment and never copied
- **A server without encryption is refused as well,** until the user has said with the same command that they know
- **Through `ssh`:** `rowcomb connect <name> <address> --ssh <server>` uses the user's own `ssh`, with its keys, names and known servers. `ssh -W` hands over a single connection, so no port stays open, and it ends when Rowcomb does. Behind the tunnel, encryption is used if the server offers it, and no certificate is asked for, because `ssh` has proved where the way leads
- **A group of MongoDB servers:** all that the address names are asked at once, and the one that is written to is taken. If none is, another one can be looked at, but nothing is remembered, compared or rolled back there, because it can be behind. A server that belongs to another group than the address names isn't taken, and beside others none that runs alone. A server also says where the others of its group are, and Rowcomb doesn't follow that: only the address decides where a password goes. When the group chooses another server, the next connection goes there
- **`mongodb+srv`:** the DNS says which servers there are. Rowcomb asks the name servers that this computer asks anyway. It refuses a server whose name doesn't end like that of the address, and like every server on another computer, each has to prove its name with a certificate. Through `ssh`, encryption is used unless the address says `tls=false`. Such a database is never local by itself
- **On the page, only a person adds a database:** the page must have been opened from a terminal that somebody sits at, and the server checks that for each request. A page that an agent opened shows the command instead. What is added counts as production until its label says otherwise, so this can't be used to loosen anything
- **No project can start `ssh`.** Only a database that the user has added by hand has a tunnel
- **Only a person can add a database, remove it, or accept a certificate**

[One test](../crates/rowcomb-drivers/tests/servers.rs) shows a real server's refused and accepted certificates, and [another](../crates/rowcomb-app/tests/servers.rs) goes through a real SSH server. What isn't there yet: an `ssh` that has to ask for something, and a key of your own that has a password.

## Where things live

| What | Where |
|---|---|
| A password from a project's file | Stays there |
| A password typed into Rowcomb | The system's keychain: on macOS and Windows directly, on Linux through `secret-tool`. Where there is none, only in memory until the program ends, and `PGPASSWORD` and its like can stand in. It is kept once it has opened the database |
| Labels, databases added by hand without their password, accepted certificates, and what the user allowed | Rowcomb's own settings folder |
| DuckDB's own program, if you have fetched it | `addons` in Rowcomb's own state folder |
| Checkpoints and the record | Rowcomb's own state folder, readable by the user only. They hold data as plainly as the development database does |
| In the project | Nothing |

## Limits

These are targets, except where a measurement is named. Each gets a test with the part it belongs to, and a change that breaks one doesn't ship.

| What | Limit | Test |
|---|---|---|
| The program, with all built-in families and the page | 30 MB | [Yes](../crates/rowcomb/tests/limits.rs) |
| Memory of the page's server | 50 MB | [Yes](../page/test/whole.mjs), after work with a million rows |
| Memory with a table of 10 million rows open | 100 MB | [Measured](measurements.md) |
| From Enter to the first rows of a local table | 1 second | [Yes](../page/test/whole.mjs), with a million rows |
| The next window of rows while scrolling, locally | 50 milliseconds | [Yes](../page/test/whole.mjs), with a million rows |
| Memory while ten million rows go to a file | 100 MB | [Yes](../crates/rowcomb/tests/limits.rs) |
| The guard's answer | 50 milliseconds | [Yes](../crates/rowcomb/tests/limits.rs): 2 on a Mac, or 8 when it reads a project |
| A checkpoint of 1 GB, and its roll back, with 4 GB of memory | A minute each | [Measured](measurements.md): 3 and 10 seconds |
| Seeing that nothing changed | 2 seconds per GB | [Measured](measurements.md): 0.3 seconds |
| What changed in a table of a million rows | 2 seconds | [Measured](measurements.md): 1.5 seconds for 4.2 million |

## How it is tested

AI agents write most of the code. The danger we most want to avoid is an agent changing a test to match wrong behaviour, so **the real thing is the referee:**

- **The database.** A test makes random inserts, changes, deletes and changes of structure on a real server, and knows the truth itself. What Rowcomb says changed must equal it. After a roll back, the database must equal the checkpoint
- **The guard** replays the commands of known cases, and a week of ordinary commands that must pass
- **Reading only:** every published way past it runs against real databases
- **The page** is driven by a real browser, with the keyboard alone and with the mouse, 600 pixels wide and wider. On Linux, GitHub does the same in Firefox and in Safari's engine

## What it can't do

It is a seat belt, not a wall:

- It can't see what a program does inside itself, such as a test that empties a table
- It knows the usual tools of hosting companies, and not a click on their page or a call of their interface that will remove a database
- It asks whether a person is typing before it loosens a label, but a determined program can pretend to be one
- An agent that may read rows can be misled by text inside them. Rowcomb marks rows as data, which helps and guarantees nothing
- What you look at in an agent's own pane, the agent can read too
- An agent that may write anywhere in your home folder can replace programs, Rowcomb and its add-on among them. The guard refuses the ordinary ways

## Open questions

- A local database that runs as another user gets no label on macOS. How often does that annoy people? The first release
- Which keys does each place keep for itself? They were tried in Chromium and in the pane of one desktop app. Every action can also be reached without its key
- Is there a check that only a person can pass, and that is kinder than a trip to the terminal?
