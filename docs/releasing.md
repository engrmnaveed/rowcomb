# Releasing

*December 27, 2026. 0.1.0 was the first version that went out.*

## How people get it

One short command: with curl or wget on macOS and every Linux, and with PowerShell on Windows. The parts behind it:

| Part | Where it is |
|---|---|
| Short address, `16xlabs.com/rowcomb` | A redirect on the 16xLabs server, to `https://github.com/engrmnaveed/rowcomb/releases/latest/download/install.sh` |
| Short address for Windows, `16xlabs.com/rowcomb.ps1` | The same kind of redirect, to `https://github.com/engrmnaveed/rowcomb/releases/latest/download/install.ps1` |
| Installers | [`install.sh`](../install.sh) and [`install.ps1`](../install.ps1), published with every release |
| Programs | Six per release: macOS, Linux and Windows, each for Intel or AMD and for ARM |

The redirects always lead to the latest release, so they never need changing. **Check them before you share a command.** The site answers unknown addresses with its home page, and a shell can't run that. This must show `#!/bin/sh`:

```bash
curl -fsSL https://16xlabs.com/rowcomb | head -1
```

And this must show `# Installs Rowcomb on Windows`:

```bash
curl -fsSL https://16xlabs.com/rowcomb.ps1 | head -1
```

## What happens by itself

`.github/workflows/packages.yml` builds the six packages. Then it installs, updates, uses and removes each on fresh machines, in the way that people do it. It runs for every pull request that touches the packages, and when somebody starts it by hand. For a tag it also makes a draft of a release.

| Package | Tried on |
|---|---|
| Linux for Intel or AMD | Debian 11, 12 and 13, Ubuntu 24.04 and 26.04, Fedora, Alpine and Arch |
| Linux for ARM | Debian 13 |
| macOS for Intel | macOS 15 |
| macOS for Apple's processor | Not by GitHub, which is short of these Macs. The maintainer runs `scripts/serve.sh` and `scripts/check-install.sh` on theirs |
| Windows for Intel or AMD, and for ARM | Windows PowerShell, PowerShell 7 and Command Prompt |

## What the maintainer does before

**Somebody who hasn't written the code reviews it,** a person or an agent with a fresh start. They look for ways to lose data, to get past the rules, and to make Rowcomb say something untrue. Each finding gets a test that fails without its fix. Before the first release there were three of them, and every one found faults that all our tests had missed: roll backs that said "done" and weren't, and more than a hundred ordinary commands that went past the guard.

## The steps

The owner decides that there is a release. Everything after that is the maintainer's work.

1. **The owner says yes** to a release and its number. The number is in `Cargo.toml` and in the two `plugin.json` files, and what people notice is in `CHANGELOG.md`. They change in a pull request like any other
2. **Make the tag,** on what is on `main` at GitHub and not on what is checked out here: `git fetch origin && git tag v0.1.0 origin/main && git push origin v0.1.0`. The workflow then makes a draft with the packages, their checksums, and a statement from which commit they were built
3. **Try the draft and publish it.** The package for a Mac with Apple's processor is tried by hand, because nobody else has done it. Then the draft is published on [the releases page](https://github.com/engrmnaveed/rowcomb/releases). Until then, nobody else sees it, and the install scripts find nothing
4. **Install it as everybody does,** with the command from the README, and open a project with several databases

If a fault turns up before step 3, the draft and the tag go, and the same number is used again. After step 3 a tag never moves, and a fault gets a new number

## What a first release doesn't have yet

- **The packages for macOS aren't signed by Apple.** Installed with the script they run, because `curl` leaves no mark on them. Downloaded with a browser, macOS refuses them. Signing needs an account with Apple
- **Without a lasting signature, macOS asks again after an update** whether Rowcomb may use its own passwords in the keychain
- **The packages for Windows aren't signed either,** so SmartScreen may warn
- **The page needs a browser.** On a server without one, `rowcomb page --link` prints a link for a browser elsewhere, through a tunnel to the same port
