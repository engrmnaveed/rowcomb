# Rowcomb product direction

*December 26, 2026. [The roadmap](roadmap.md) says what of this exists. [The architecture](architecture.md) says how it will work, and [the interface](interface.md) how it will look.*

## The direction in short

Rowcomb is a database application for local and remote servers that is light, works with the databases people commonly use, and remembers. It does what people open a database client for: look at data, ask questions, and later change data and structure. And it adds what a client usually lacks: it shows what changed since a checkpoint, whoever changed it, and rolls it back.

Looking and asking bring people in on the first day. The memory is the reason to stay.

## Who it is for first

Everybody with a database in their project can use it, and what it shows first is the whole application. The first people we listen to are developers who work with coding agents every day, on projects with a database of their own.

Their day looks like this. An agent has just run a migration, a seed script and a test suite. Something in the development database is different now, and nobody can say what. The same agent can also read the project's `.env` file, which holds the address of production. The developer wants to see what changed, take back what shouldn't have, and be sure that the next command can't land in the wrong place.

## What we hold on to

- **Light is a feature.** Every limit is a number, and a test. [The limits](architecture.md#limits)
- **It starts from the project, not from a list of connections.** Open it in a folder and it already knows that project's databases
- **Everything works from the keyboard alone,** and with the mouse as well. The layout follows the habits of a JetBrains IDE
- **Nothing leaves the computer.** No account, no usage tracking, no AI of its own
- **Useful at every step.** The road is long, so each step has to be worth having by itself

## The form

One program, installed and started from the command line. It answers commands, and it serves one interface as a local page, which opens beside an agent's chat or in a browser. Wide tables and long values need a real grid, and a page gives us one without an application to package for each system.

## Which databases

They come by family, because most products speak one of a few languages.

| When | Family | Also speak this language |
|---|---|---|
| **Built in** | PostgreSQL | CockroachDB, Neon, Supabase and others |
| | MySQL and MariaDB | TiDB, PlanetScale |
| | SQLite | |
| | MongoDB | |
| | Redis | Valkey, Garnet |
| | ClickHouse, only to look | |
| **An add-on, fetched when needed** | DuckDB | |
| **Next** | SQL Server | |
| **Later, if people ask** | Oracle, Elasticsearch, DynamoDB, Cassandra, Snowflake, BigQuery | |

Speaking the same language isn't behaving the same. We name a compatible product only after we have tried it.

The families share **the change, not the grid.** A change is a set of things with a before and an after: rows by their key, documents by their id, keys by their name. Each family keeps its own shape and its own query language.

## The steps

Each step must prove something before the next one is built on it. If it doesn't, we rethink instead of going on.

| Step | What it adds | It must prove | We rethink if |
|---|---|---|---|
| **1. Reach and guard** | Reads a project's settings, says which databases the project can reach, and refuses an agent's destructive command on the wrong one. No database driver yet, so no checkpoint either | It names the right database in 9 of 10 projects, stops the known cases of 2026, and adds less than 50 milliseconds to a command | It guesses wrong more often, or people remove it. Then the guard goes, not the product |
| **2. Checkpoints, measured** | Throwaway code on test databases | 1 GB is copied, and restored, each within a minute with 4 GB of memory, without disturbing a running app | It can't. Then the memory covers small tables only |
| **3. Look, what changed, roll back** | PostgreSQL, as a page | It stays quick with a million rows, and every action has a key. Ten developers outside the project open it on most working days | They never use "what changed". Then the memory isn't our strength, and we say so |
| **4. Remote servers** | Connections added by hand, encryption, tunnels, passwords in the keychain. Agents look safely | Every published way past "read-only" fails against it | One gets through |
| **5. MySQL, SQLite and Redis** | The other built-in families | The core isn't shaped by PostgreSQL, and a key fits beside a table | A family needs a core of its own |
| **6. Changing by hand** | Cells, rows and questions that change data, each after a checkpoint | Every change by hand can be rolled back | |
| **7. Questions grown up** | Names offered while typing, plans, saved questions | A plan never changes anything, and the right name is offered first | People keep a second client open to read plans |
| **8. More families** | MongoDB, which is built. SQL Server, DuckDB, ClickHouse | A document fits beside a table without becoming one, and each database itself keeps a question from writing | A family needs a core of its own, or its server can't enforce reading |
| **9. Moving and comparing** | Import and export, comparing two databases, changing structure | What goes out and comes back is the same, every change can be rolled back, and random differences are found exactly | |

Steps 1 to 4 are the first version. [Steps 7 to 9 no longer wait](decisions.md#17-steps-7-to-9-come-before-ten-people-have-used-it) for the ten developers of step 3.

**Is the guard alone a fair test of demand? Half.** It shows whether we can tell where a command lands, and whether people keep a guard. It can't show whether they want to look at their data in Rowcomb. Step 3 is the real test.

## What is not planned

A desktop application, charts, data generation, a modeller, scheduling, a cloud for teams, managing users and rights, watching a server, checkpoints of staging or production, and an AI of our own. This list guards the product as much as the list of steps does. Adding something from it is a [decision](decisions.md), not a pull request.

## Where we could be wrong

1. **Checkpoints by copying may be too slow or too large.** Then the memory shrinks to small tables. Step 2 decides it, before anything rests on it
2. **People may not review data the way they review code.** Step 3 shows it
3. **The guard guesses,** and can be wrong in both directions
4. **No place where every key is ours.** A browser tab and an agent's pane each keep some keys. Every action has a second way, but it may not feel like an IDE everywhere
5. **The road is long.** It only works if each step is finished before the next begins
