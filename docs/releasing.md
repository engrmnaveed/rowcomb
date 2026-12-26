# Releasing

*December 27, 2026. Nothing has been released yet. 0.1.0 is prepared: its number and its notes are in place, and steps 2 and 3 below are left.*

## What happens by itself

`.github/workflows/packages.yml` builds a package for each system, installs it on fresh machines, and tries it: macOS for Intel, Windows, and Linux on Ubuntu, Ubuntu for ARM, Alpine and Debian 11. It runs for every pull request that touches the packages, and when somebody starts it by hand. For a tag it also makes a draft of a release.

| Package | Built on | Tried on a fresh machine |
|---|---|---|
| `x86_64-unknown-linux-musl` | Ubuntu | Yes, on Ubuntu, Alpine and Debian 11 |
| `aarch64-unknown-linux-musl` | Ubuntu for ARM | Yes |
| `x86_64-apple-darwin` | macOS for Intel | Yes |
| `aarch64-apple-darwin` | macOS for Intel | No. GitHub is short of these Macs, so the maintainer tries it on theirs |
| `x86_64-pc-windows-msvc` | Windows | Yes |

## What the maintainer does before

**Somebody who hasn't written the code reviews it,** a person or an agent with a fresh start. They look for ways to lose data, to get past the rules, and to make Rowcomb say something untrue. Each finding gets a test that fails without its fix. Before the first release there were three of them, and every one found faults that all our tests had missed: roll backs that said "done" and weren't, and more than a hundred ordinary commands that went past the guard.

## What only the owner does

1. **Decide that there is a release,** and with which number. The number is in `Cargo.toml` and in the two `plugin.json` files, and what people notice is in `CHANGELOG.md`. They change in a pull request like any other
2. **Make the tag,** on what is on `main` at GitHub and not on what is checked out here: `git fetch origin && git tag v0.1.0 origin/main && git push origin v0.1.0`. The workflow then makes a draft with the packages, their checksums, and a statement from which commit they were built
3. **Look at the draft and publish it,** on [the releases page](https://github.com/engrmnaveed/rowcomb/releases). Until then, nobody else sees it, and the install scripts find nothing

## What a first release doesn't have yet

- **The packages for macOS aren't signed by Apple.** Installed with the script they run, because `curl` leaves no mark on them. Downloaded with a browser, macOS refuses them. Signing needs an account with Apple
- **Without a lasting signature, macOS asks again after an update** whether Rowcomb may use its own passwords in the keychain
- **The packages for Windows aren't signed either,** so SmartScreen may warn
- **The page needs a browser.** On a server without one, `rowcomb page --link` prints a link for a browser elsewhere, through a tunnel to the same port
