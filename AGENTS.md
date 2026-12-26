# For coding agents

Rowcomb is a light database application that remembers what changed. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: it is how work gets done here, and it applies to you in full.

Then read what your task touches:

- [What we build, in which order, and what we leave out](docs/product-direction.md)
- [The parts, the rules, safety and limits](docs/architecture.md)
- [The page, the keys and the commands](docs/interface.md)
- [What was decided, and why](docs/decisions.md)

Before you say that something is finished, run `scripts/check.sh` and read what it prints.

## Never

- **Never loosen a rule, a limit or a test to make a change pass.** If the rule is wrong, say so and stop
- **Never touch a database, container or server that you didn't start for this task.** Ours are named `rowcomb-test-…`
- **Never read or print the secrets of a real project,** also not to try Rowcomb on it. Make up an orchard
- **Never write that something works, or how fast it is, without having seen it.** Say what you didn't try
- **Never put private material in the repository.** It is public, and so are its pull requests. Notes that Git ignores stay ignored

## Easy to get wrong

- `localhost` doesn't mean local. [Why](docs/architecture.md#not-everything-on-this-computer-is-local)
- When an address is unclear, the answer is "no label", never a guess
- Whether a question only reads is for the database to enforce. Don't check its text
- An agent takes silence for a yes. A command that can't answer must fail with a message
- The core names no agent. What is particular to one belongs in its plugin
