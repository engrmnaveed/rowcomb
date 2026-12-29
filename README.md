![Rowcomb. See what changed in your database, and roll it back. A table with three changed rows, six new and two gone](docs/images/hero.png)

# Rowcomb

**Your coding agent has just worked on your database. What did it change?** Rowcomb shows you row by row, and puts back what shouldn't have happened.

It is a light database application: one program of 10 MB that opens a page beside your agent's chat, or in your browser. It works with **PostgreSQL, MySQL, MariaDB, SQLite, MongoDB, Redis and Valkey,** and looks into **ClickHouse.**

[Install](#install) · [First steps](#first-steps) · [Add it to your agent](docs/beside-your-agent.md) · [What it can't do](#good-to-know)

> [!IMPORTANT]
> **This is an early version.** It is tested a lot, and used by nobody yet. Names, commands and limits may still change.

## See what changed

![The page of Rowcomb: what was and what is in the table harvests, with three changed rows, six new ones and two that are gone. Two rows are ticked, and a button rolls them back](docs/images/page.png)

A **checkpoint** remembers what your database holds. From then on, every table shows what is new, changed or gone, whoever did it: your agent, a migration, or you. Changes of structure show up as well.

## Roll it back

Tick the rows that shouldn't have changed and put them back. Or a whole table, or everything, with its structure. A dropped table comes back with its rows, and so does a SQLite file that was deleted. Before anything is rolled back, Rowcomb remembers what is there now, so you can also go the other way.

**This is for development:** it works for databases on your own computer, and for those that you label as development.

## Keep agents away from production

With [the plugin](docs/beside-your-agent.md) for Claude Code or Codex, Rowcomb looks at each command before your agent runs it, and stops those that would destroy data in production:

```text
Blocked by Rowcomb: this command would empty tables in "orchard"
at postgresql://db.orchard.example:5432/orchard, which is
labelled production.
Nothing was run. Do not try another way to run it.
If the user wants this on production, they will run it themselves.
```

On your own computer the same command runs, and Rowcomb takes a checkpoint first. A database that nobody has labelled is treated as production.

## Look, ask and change

![A table with the filter kilos > 9 and picker = 'Ann', and the menu that the right mouse button opens on a value](docs/images/table.png)

- **Look:** a table with ten million rows opens [in less than a tenth of a second](docs/measurements.md#a-large-table-on-the-page). Filter it in the language of your database, or with a right click on a value. Resize, move and hide columns, follow links to other tables, and copy or save what you see. Every action has a key, too
- **Ask:** in SQL, in MongoDB's own language, or with a command of Redis. A question can only read, whatever it says. What you asked is kept, and can have a name
- **Change:** cells, rows and statements, after you have seen how many rows it is about
- **Shape and move:** change columns, indexes and tables with forms that show their statement, bring in CSV and JSON, save tables of any size, and compare two databases or make one like the other
- **For agents too:** they get the same answers from commands, without ever holding a password. They see no rows of production unless you allow it

## Install

On **macOS and Linux**:

```bash
curl -fsSL https://16xlabs.com/rowcomb | sh
```

On **Windows**, in PowerShell:

```powershell
irm https://16xlabs.com/rowcomb.ps1 | iex
```

Then open a new terminal and **start it** in one of your projects:

```bash
rwc
```

That is short for `rowcomb`, which works too. It runs on 64-bit Intel, AMD and ARM computers, and needs no sudo and no administrator rights.

**Do you use Claude or Codex?** The installer asks whether to add Rowcomb to it, so that it [stops commands that would destroy data](docs/beside-your-agent.md).

**To update,** run the install command again.

**To remove it,** on macOS and Linux:

```bash
curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --uninstall
```

On Windows, in PowerShell:

```powershell
& ([scriptblock]::Create((irm https://16xlabs.com/rowcomb.ps1))) -Uninstall
```

This also takes the plugin out again. Your checkpoints and labels stay, and the command says where they are. [The install guide](docs/installing.md) has other ways, options, and what you need.

## First steps

**1. Open it.** Go to a project and run `rowcomb`. It finds the databases that the project's own settings lead to, and opens its page. Nothing in the project is run.

```bash
rowcomb
```

**2. Say which one is production.** An agent can't loosen a label. Only you can, in your own terminal.

```bash
rowcomb label orchard production
```

**3. Remember what is there.** With the plugin, this happens by itself at the start of each session.

```bash
rowcomb checkpoint orchard_dev
```

**4. Let your agent work, and look at what it did.** On the page, or in the terminal:

```bash
rowcomb changes orchard_dev harvests
```

```text
orchard_dev, since the checkpoint 12 minutes ago (by hand):
  harvests  +6  ~3  −2
  ~ 12471  kilos: 8 → 9
  ~ 12474  kilos: 9.9 → 0
  …
```

**5. Put it back, if you want.** You see what will happen before it does.

```bash
rowcomb rollback orchard_dev harvests
```

`rowcomb --help` shows the rest. Every action of the page has a key, and [the interface](docs/interface.md) lists them.

## Good to know

- **It is private.** No account, no usage tracking, and no AI of its own. Nothing leaves your computer, and checkpoints lie in a folder that only you can read
- **It is a seat belt, not a wall.** The guard follows ordinary commands. It can't see what a program does inside of itself, and somebody who tries can get past it. [All limits](docs/architecture.md#what-it-cant-do)
- **Checkpoints are copies.** 1 GB took about 3 seconds to copy and 10 to put back, [on a fast Mac](docs/measurements.md#checkpoints-by-copying). A table above 1 GB is only copied if you ask for it
- **On another computer,** a database is reached through encryption with a certificate that is checked, or through your own `ssh`. Passwords stay in the system's keychain
- **The packages aren't signed yet.** The install command works. macOS refuses a package that you download with a browser
- **It doesn't find every database.** Among 69 public projects it found the right ones in [about two of three](docs/measurements.md#finding-a-projects-databases) at its first try, and learned from the others. You can add one on the page, or with `rowcomb connect`

## Read more

| For you | For those who build it |
|---|---|
| [Beside your agent](docs/beside-your-agent.md): what the guard stops, and what it can't | [Contributing](CONTRIBUTING.md): how work gets done here |
| [The interface](docs/interface.md): the page, the keys and the commands | [Architecture](docs/architecture.md): the parts, the rules, safety and limits |
| [What changed](CHANGELOG.md), version by version | [Decisions](docs/decisions.md): what was decided, and why |
| [Roadmap](docs/roadmap.md) and [product direction](docs/product-direction.md): what comes next | [Brand](docs/brand.md): the logo, the colours and the words |

Questions, and databases that Rowcomb didn't find: [open an issue](https://github.com/engrmnaveed/rowcomb/issues).

Rowcomb is the sister of [Hexcomb](https://github.com/engrmnaveed/hexcomb), which reviews what agents did to your code. Neither needs the other.

## Licence

[Apache-2.0](LICENSE)
