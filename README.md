# Rowcomb

**A light database application that remembers what changed.** Look at your data, ask questions, see what is new, changed or gone since a checkpoint, whoever changed it, and roll it back. It works beside coding agents and keeps them away from the wrong database.

![A table before and after an agent worked on it: three rows changed, six are new, two are gone](docs/images/changes.png)

> [!IMPORTANT]
> **0.1.0 is the first version.** It works, and it is young: tested a lot, and used by nobody yet. Names, commands and limits may still change.

- **Light:** one program of 9 MB. It shows a local page, beside your agent's chat or in your browser. There is no desktop application
- **Wide:** PostgreSQL, MySQL, MariaDB, SQLite, Redis and Valkey, on your own computer or behind encryption and `ssh`
- **With a memory:** wherever data is shown, a mark says what changed since the checkpoint. One row, one table or everything can be rolled back, with its structure, even a SQLite file that was deleted
- **Safe beside agents:** [a guard](docs/beside-your-agent.md) stops a destructive command before it reaches a production database, and takes a checkpoint before one runs on yours. Agents can look without holding a password
- **Private:** no account, no usage tracking, and no AI of its own. Nothing leaves your computer

It is a seat belt, not a wall. [The architecture](docs/architecture.md#what-it-cant-do) says what it can't do.

## Try it

On macOS and Linux:

```bash
curl -fsSL https://github.com/engrmnaveed/rowcomb/releases/latest/download/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://github.com/engrmnaveed/rowcomb/releases/latest/download/install.ps1 | iex
```

The script asks for no rights and changes no settings. It checks what it has downloaded, and says where it put the program. The packages aren't signed yet, so macOS refuses one that you download with a browser.

If [the releases page](https://github.com/engrmnaveed/rowcomb/releases) is still empty, or if you would rather build it yourself, that needs [Rust](https://rustup.rs) and a C compiler:

```bash
cargo install --locked --git https://github.com/engrmnaveed/rowcomb rowcomb
```

Then go to a project and run `rowcomb`. It finds the databases that the project's own settings lead to, and opens its page. Nothing in the project is run. The same without a page:

```bash
rowcomb list
```

```bash
rowcomb checkpoint orchard_dev
```

```bash
rowcomb changes orchard_dev
```

`rowcomb --help` shows the rest, and [beside your agent](docs/beside-your-agent.md) says how to add the guard to Claude Code and Codex.

## Where it stands

Steps 1 to 6 of [the roadmap](docs/roadmap.md) are built. What has been [measured](docs/measurements.md): 1 GB is copied in about 3 seconds and put back in about 10, and a table of ten million rows opens in less than a tenth of a second. What hasn't been proven: that the databases of 9 in 10 projects are found, and that people who didn't make it like to use it. [The product direction](docs/product-direction.md) says what each step must prove, and when we would stop.

## Read more

- [Product direction](docs/product-direction.md): what we build, for whom, in which order, and what we leave out
- [Roadmap](docs/roadmap.md): the pieces of each step, and where they stand
- [Architecture](docs/architecture.md): the parts, the rules that protect them, safety and limits
- [Beside your agent](docs/beside-your-agent.md): what the guard stops, and what it can't
- [Interface](docs/interface.md): the page, the keys, and the commands for agents
- [Decisions](docs/decisions.md): what was decided, when and why
- [Contributing](CONTRIBUTING.md): how work gets done here

Rowcomb is the sister of [Hexcomb](https://github.com/engrmnaveed/hexcomb), which reviews what agents did to your code. Neither needs the other.

## Licence

[Apache-2.0](LICENSE)
