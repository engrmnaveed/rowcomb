# Roadmap

*December 29, 2026. [The product direction](product-direction.md#the-steps) says what each step is for and when we would rethink it. This page breaks the steps into pieces, each about one pull request, and says where each one stands.*

A piece is **done** when it is on `main` and its proof is a test or a written measurement. Until then it is **next**, **in work** or **later**.

## The order

Step 2 goes before step 1. Everything about the memory rests on numbers that nobody has, so we get them first, with code we throw away.

| | Goal | State |
|---|---|---|
| **Foundation** | The plan in public, the rules as tests, one set of checks | Done |
| **Step 2** | Know whether checkpoints are fast enough | Done: [they are](measurements.md) |
| **Step 1** | Know which databases a project can reach, and guard them | Done, with one proof still open: [how often the right database is found](measurements.md#finding-a-projects-databases) |
| **Step 3** | Look, see what changed, roll back, for PostgreSQL | Done |
| **Step 4** | Servers on other computers | Done |
| **First release** | People outside the project can try it | Done, 0.1.0. [How it goes out](releasing.md) |
| **Step 5** | MySQL, SQLite and Redis | Done |
| **Step 6** | Changing data by hand | Done |
| **A page that is one** | What a page can do and a terminal can't: the mouse, menus, columns as you like them | Done |
| **MongoDB,** from step 8 | Documents beside tables | Done, [earlier than planned](decisions.md#14-mongodb-is-built-in-and-comes-before-the-first-release) |
| **The basics, finished** | What people miss in the first minutes | Done |
| **Step 7** | See how a question runs, and names that know the structure | Done |
| **Step 8** | ClickHouse, DuckDB and SQL Server | Done, except for SQL Server |
| **Step 9** | Bring data in, change structure by forms, compare two databases | Done |
| **0.3.0** | All of this goes out together, except for SQL Server | Released on December 30, 2026 |

## Step 2: checkpoints, measured

| Piece | Proof |
|---|---|
| **2.1** A made-up orchard of 1 GB in PostgreSQL, with every common type, links between tables, and tables without a key | The same data every time it is made |
| **2.2** Measure on a server limited to 4 GB: the first copy, a second copy when nothing changed and when 1% did, finding what changed in a million rows, putting everything back, disk space, and what a busy app feels meanwhile | Several runs, with the spread and the machine |
| **2.3** Write down the results, and choose how the memory works | A decision, with the numbers in `docs/measurements.md` |

**It holds if** a copy of 1 GB and its roll back take at most a minute each, and no write of the app waits longer than a second because of us.

**If it doesn't,** the memory covers tables up to the size that fits into a minute. Larger ones are only watched: Rowcomb says that they changed, and can't put them back. The later steps go on with that.

## Step 1: reach and guard

| Piece | Proof |
|---|---|
| **1.1** `rowcomb list` reads `.env` files, compose files and the settings of common frameworks | It names the right databases in 9 of 10 public example projects. Nothing in a project is run, and no password is printed |
| **1.2** Labels, and telling a tunnel from a local database | Tried with real tunnels. What can't be told apart gets no label |
| **1.3** `rowcomb guard` recognises commands that destroy, finds where they land, and decides | The known cases of 2026 are stopped, a long list of ordinary commands passes, and an answer takes less than 50 milliseconds |
| **1.4** The plugin for Claude Code, then the one for Codex | The agent's own tools accept it, and a recorded event is refused from end to end |

## Step 3: look, what changed, roll back

| Piece | Proof |
|---|---|
| **3.1** (done) The PostgreSQL driver, with `structure`, `rows` and `ask` | Every published way past "read-only" fails against a real server |
| **3.2** (done) `checkpoint`, `changes` and `rollback` | Random changes on a real server: what Rowcomb reports equals what was done, and after a roll back the database equals the checkpoint |
| **3.3** (done) The guard takes a checkpoint before a destructive command on a local database | From an agent's command to the roll back in one test |
| **3.4** (done) The local page's server, with every protection of its port | Requests from a foreign site, with a wrong host name or without the secret are refused |
| **3.5** (done) The page: the start, a table, a question | With the keyboard alone, 600 pixels wide and wider, in a real browser, with a million rows |
| **3.6** (done) The page: what changed, reviewing it, rolling back, the record | The same |

## Step 4: servers on other computers

| Piece | Proof |
|---|---|
| **4.1** (done) Connections added by hand, with encryption and a checked certificate | A wrong or expired certificate is refused |
| **4.2** (done) Tunnels through the user's own `ssh` | Against a real SSH server in a container |
| **4.3** (done) Passwords in the system's keychain | They are in no file, answer or log. Tests never touch a person's own keychain |
| **4.4** (done) Production: a marked frame, and structure only for agents | No command and no request from the page gets rows for an agent without the user's word |

## The first release

| Piece | Proof | Who |
|---|---|---|
| **R.1** (done, except for a Mac with Apple's processor, which GitHub can't lend us) Packages for macOS, Linux and Windows, and the install script | Installed on fresh systems by GitHub's machines | Maintainer |
| **R.2** Signing for the Mac, and the check of the name | | Owner |
| **R.5** (done) Installing, updating and removing as in Hexcomb, with the short address `16xlabs.com/rowcomb` | Every system in [the list](releasing.md#what-happens-by-itself) | Maintainer, and the 16xLabs server |
| **R.3** Version 0.1.0 goes out | The install command from the README works on a computer that never had Rowcomb | Owner says yes, maintainer does it |
| **R.4** Ten developers outside the project use it | They open it on most working days, and look at what changed | Owner and maintainer |

## Step 5: MySQL, SQLite and Redis

| Piece | Proof |
|---|---|
| **5.1** (done) SQLite | The same tests as for PostgreSQL, without a change to the core |
| **5.2** (done) MySQL and MariaDB | The same. Where structure can't be taken back, Rowcomb says so before it starts |
| **5.3** (done) Redis: keys of every kind, with their time to live | A key fits beside a table without pretending to be one |

## Step 6: changing by hand

| Piece | Proof |
|---|---|
| **6.1** (done) Change cells, add and remove rows, with a look at the change before it is written | Each change can be rolled back |
| **6.2** (done) Questions that change data, and production locked until the user opens it for one sitting, in their own terminal | An agent can't open it |

## A page that is one

The first page did everything with keys, like a terminal. A page can do more, and the first person who used it missed that at once. The keys all stay.

| Piece | Proof |
|---|---|
| **P.1** (done) The table: filters in the database's language, menus with the right mouse button, columns that can be resized, moved, held and hidden, selecting, copying and saving, links to other tables, and everything still there after a reload | [A test](../page/test/mouse.mjs) uses all of it with the mouse, 600 and 1440 pixels wide |
| **P.2** (done) Finding your way and asking: one search for tables and actions, a light look to choose, questions with colours and a memory | [Another test](../page/test/asking.mjs), and [one](../page/test/languages.mjs) that asks each database whether it understands what the page writes |
| **P.3** (done) What changed: an overview, rolling back a row where it stands, and what will be written as a table | [A test](../page/test/changing.mjs) asks the database after each step whether only the meant rows went back |
| **P.4** (done) The right mouse button answers everywhere, also on empty room, in fields for text and on messages | [A test](../page/test/menus.mjs) asks each thing on the page, in every kind of tab, window and dialog |

## MongoDB, from step 8

| Piece | Proof |
|---|---|
| **8.1** (done) MongoDB: look, ask, checkpoints, rolling back and changing by hand | The same tests as for the others, and a document fits beside a table without becoming one |
| **8.2** (done) Addresses that begin with `mongodb+srv` or name several servers, as hosting companies give them | [Against groups of three servers](../crates/rowcomb-app/tests/servers.rs), also through `ssh` and while the group chooses another one. A real company's wasn't tried yet |

## The basics, finished

Found by holding the product against its own plan on December 29, 2026.

| Piece | Proof |
|---|---|
| **B.1** (done) The structure of a table in full: indexes, links from other tables, rules, triggers, and the text of a view | Each family's real server made them, and what Rowcomb shows makes the same again |
| **B.2** (done) Checkpoints with a name, and forgetting a single one | One with a name isn't cleaned away by itself. Only the user can forget one, in their own terminal, because an agent can press buttons on the page |
| **B.3** (done) What a login may do: how many tables it can read and change. One that can change production is pointed out | Logins with different rights on real servers |
| **B.4** (done) Adding a database on the page | Only on a page that a person has opened. It has no label, so it is treated as production until the user says otherwise |

## Step 7: questions grown up

| Piece | Proof |
|---|---|
| **7.1** (done) How a question runs: the database's own plan, as a tree with its costly parts marked | Each family's plan for the same question, on a table with an index and on one without. Asking for a plan never changes anything |
| **7.2** (done) Names offered while typing that know the structure: columns of the tables in this question, also behind a short name, and links between tables | A list of half-written questions, and what has to be offered first |
| **7.3** (done) Questions with a name, and the last hundred without one | [A test](../page/test/asking.mjs) |

## Step 8: more families

| Piece | Proof |
|---|---|
| **8.3** (done) ClickHouse: look, ask, save | The server itself refuses to write, and every published way past that fails |
| **8.4** (done) DuckDB, as an add-on that is fetched when it is first needed | Its size is shown first, its checksum is part of Rowcomb, and nothing is fetched without a yes. The same tests as for SQLite |
| **8.5** SQL Server | The same tests as for the others. If the server can't keep a question from writing, Rowcomb says so and offers no questions to agents |

**We rethink if** a family needs a core of its own. Then it is only looked at, and Rowcomb says that it remembers nothing there.

## Step 9: moving and comparing

| Piece | Proof |
|---|---|
| **9.1** (done) Bringing in CSV and JSON, into a table that is there or a new one, after a look at what will be written | What was saved from a table and brought back is the same table, for each type of each family. It can be rolled back, and nothing is written if one row doesn't fit |
| **9.2** (done) Saving a whole table or an answer to a file from the command line, however large | Ten million rows, with the program's memory within its limit |
| **9.3** (done) Changing structure by forms: columns, indexes, links, new tables. The statement is always shown before it runs | Each change is made on a real server, and rolled back |
| **9.4** (done) Comparing two databases, in structure and in rows | Random differences between two real databases are found exactly. Nothing is written to either of them |
| **9.5** (done) Making one like the other, for local and development databases | Afterwards they are equal, and it can be rolled back |

## 0.3.0, and after it

All pieces above went out together on December 30, 2026, except for SQL Server. Then the whole product was held against the original plan once more. This is what is still missing.

| Piece | Where it stands | Proof |
|---|---|---|
| **Ten people outside the project** | Nobody has used it for a week yet. This was the proof of step 3, and nothing we build can stand in for it | Ten developers open it on most working days, and say what they miss |
| **Finding databases at the first try** | 55 of 88 projects, where the plan wanted 9 of 10. Widening the readers didn't raise it for new projects. What is missing can be added on the page | [The same measurement](measurements.md#finding-a-projects-databases), with projects that nobody has looked at before |
| **8.5** SQL Server | Not begun. Its test server comes with licence terms of its own, and whether to accept them isn't decided | As above |
| **Tables above 1 GB** | Not copied unless somebody asks. The plan wanted to say at least which rows of them changed, and Rowcomb only says that it doesn't know | A large table is changed, and the rows are named without a copy |
| **Signed packages** for macOS and Windows | Not begun. The install command works without | Saved passwords open without a question after an update |

**Never tried,** so we don't know: a real cluster at MongoDB Atlas, Safari itself (its engine is tested), DuckDB on Windows by hand, and DuckDB's own extensions. **Not there:** keys with a password of their own, for `ssh` and for certificates.

**Small things that we know of**

- In Safari's engine, Enter doesn't send a form while the cursor stands in the field for a type. The button does
- On Windows, a long question to DuckDB goes on if Rowcomb is stopped in the middle, and a trial is kept from writing by a rule about its text alone
- An agent that starts Rowcomb inside a terminal of its own making is taken for a person. The guard stops the usual ways, and not one from Python
- Code that puts the place of a database together in an unusual way can still get a command past the guard, if an `.env` beside it names a local one. [How often](measurements.md#finding-a-projects-databases)

## Where the tests with real databases run

On Linux at GitHub and on the maintainer's computer, in containers. GitHub's Mac and Windows machines can't run them, so there everything else is tested. Anything that was never tried on one of the three systems is said to be so.
