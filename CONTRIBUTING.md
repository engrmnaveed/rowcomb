# How work gets done here

For people and for coding agents alike. It is short on purpose: a rule that a test can check is a test, not a sentence here.

## From an idea to `main`

1. **Know which step it belongs to.** [The product direction](docs/product-direction.md#the-steps) has the steps and what each must prove. Work that belongs to no step, or to the list of what isn't planned, needs a decision first
2. **Branch from `main`,** with a short name that says what it is about, such as `reach-env-files`
3. **Make one change at a time.** If the summary needs an "and", it is probably two
4. **Run the checks:**

   ```bash
   scripts/check.sh
   ```

   It needs Rust. With Docker it also tests real databases, and with Node.js the page. What is missing is left out and named, and GitHub does all of it. After a change in `page/src`, commit what `npm run build` in `page` makes of it as well

5. **Open a pull request.** Say what someone can do now that they couldn't before, how it was checked, and what is still open or not tried
6. **The maintainer merges it** with a merge commit when every check is green. A red check is never merged, and never switched off to get there

`main` always works. Nothing is pushed to it directly.

## Done means

- The checks pass on macOS, Linux and Windows
- New behaviour has a test that fails without it
- The documents say what is true now. A part that was a plan becomes a fact in the same pull request
- A choice that would be expensive to take back is in [the decisions](docs/decisions.md)

## Tests

- **The real thing is the referee.** Compare with a real database, never with what our own code said yesterday
- **A changed expectation stands out.** If a change edits what an existing test expects, the pull request says why
- **Limits are tests.** A change that breaks [a limit](docs/architecture.md#limits) doesn't ship. Raising a limit is a decision
- **A number has a date and a machine.** Without them it is a target, and is called one
- **Only the made-up orchard.** `trees`, `rows` and `harvests`, never data, names or addresses from a real project. Hosts end in `.example`. Files such as `.env` are written by the test that needs them, because Git ignores them here

### Test databases

They run in Docker containers and nowhere else. Each is named `rowcomb-test-…`, gets a limit on its memory, and is removed by whatever started it. A test never connects to a database that it didn't start, and never reads the settings of a project outside its own temporary folder.

## Code

- **Every crate starts with a few lines** on what it does and what it must never do
- **A new crate comes with its first code,** not before
- **A new dependency needs a reason** in the pull request: what it saves us, what it adds to the size, and its licence
- **Never copy code or text from other products,** whatever their licence. Learn from their public documentation
- **Error messages say what to do next,** in plain words, and never contain a password

## Words

Short, plain English, with British spelling: licence, colour, labelled. Say what something does, not how good it is. Commit messages say what changes for the person using Rowcomb: "Show which file a database was found in", not "Refactor reach module".

## A release

After the owner's yes:

1. **Set the version** in `Cargo.toml`, in every `rowcomb-…` dependency and in both plugins, and give the part "Next" of `CHANGELOG.md` its number. That is a pull request like any other
2. **Push a tag** such as `v0.3.2`. GitHub builds the packages, installs them on fresh machines and makes a draft
3. **Try the draft, then publish it.** That also starts [Crates](.github/workflows/crates.yml), which puts the seven crates on crates.io. If it stops halfway, run it again for the same tag

Crates needs a token from crates.io that may publish new crates and new versions of `rowcomb*`. It is the secret `CARGO_REGISTRY_TOKEN` in the environment `release` of the repository, which only tags like `v*` may use. Nobody puts it into a file, a chat or a pull request.

## What needs the owner's yes

Everything else is the maintainer's to decide. These are not:

- A release, or publishing a package anywhere
- Changing the licence, the name, the order of the steps, or the list of what isn't planned
- The repository's settings and who can see it
- New accounts, domains and anything that costs money
- Installing something on the owner's computer
- Sending anything about the project to an outside service or person
