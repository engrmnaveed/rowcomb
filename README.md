# Rowcomb

**A light database application that remembers what changed.** Look at your data, ask questions, see what is new, changed or gone since a checkpoint, whoever changed it, and roll it back. It works beside coding agents and keeps them away from the wrong database.

> [!IMPORTANT]
> **There is nothing to install yet.** This repository holds the plan and the first foundations. What you read below is what we are building, not what exists. Names, commands and limits may still change.

## What it will be

- **Light:** one small Rust program, installed with one command. It shows a local page, beside your agent's chat or in your browser. There is no desktop application
- **Wide:** PostgreSQL first, then MySQL, SQLite and Redis built in, and others downloaded when you need them
- **With a memory:** wherever data is shown, a mark says what changed since the checkpoint. One row, one table or everything can be rolled back
- **Safe beside agents:** a guard stops a destructive command before it reaches a production database. Agents can look without holding a password
- **Private:** no account, no usage tracking, and no AI of its own. Nothing leaves your computer

It is a seat belt, not a wall. [The architecture](docs/architecture.md#what-it-cant-do) says what it can't do.

## Where it stands

Checkpoints were measured first, and they are fast enough: 1 GB is copied in about 3 seconds and put back in about 10. [The measurements](docs/measurements.md) say what that shows and what it doesn't. For PostgreSQL, MySQL, MariaDB, SQLite, Redis and Valkey, on your own computer or behind encryption and `ssh`, the commands work: look, ask, remember, see what changed, and roll back. So does [the guard for coding agents](docs/beside-your-agent.md). And `rowcomb` opens its page, where everything works from the keyboard. There is no release yet, so you have to build it yourself. The other databases are next. [The roadmap](docs/roadmap.md) shows every piece and where it stands.

[The product direction](docs/product-direction.md) has all the steps, what each must prove, and when we would stop.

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
