# Installing Rowcomb

The short version, for **macOS and Linux**. Both commands do the same, so use the one you have:

```bash
curl -fsSL https://16xlabs.com/rowcomb | sh
```

```bash
wget -qO- https://16xlabs.com/rowcomb | sh
```

For **Windows**, in PowerShell:

```powershell
irm https://16xlabs.com/rowcomb.ps1 | iex
```

Or in Command Prompt:

```bat
powershell -c "irm https://16xlabs.com/rowcomb.ps1 | iex"
```

## What the command does

1. It finds out which system and processor you have.
2. It downloads the latest version from [GitHub](https://github.com/engrmnaveed/rowcomb/releases) and checks it against its SHA-256 checksum.
3. It puts one file, `rowcomb`, in `~/.local/bin`. On Windows, that is `rowcomb.exe` in `%LOCALAPPDATA%\Programs\Rowcomb`.
4. It adds `rwc` as a short name for the same program, unless something else on your computer already uses that name.
5. If your terminal doesn't look there for programs yet, it adds one line to your shell's settings file and tells you which file. On Windows, it adds the folder to your own PATH.
6. If you use Claude or Codex, it asks once whether to add [the plugin](beside-your-agent.md). Without a yes, it doesn't touch them.

It never asks for sudo or administrator rights. You can read the scripts first: [macOS and Linux](../install.sh), [Windows](../install.ps1).

## What you need

| | |
|---|---|
| **System** | macOS 11 or newer, any 64-bit Linux, or Windows 11. Windows 10 should work too, but we haven't tried it |
| **Processor** | 64-bit Intel or AMD, or ARM |
| **A browser** | For the page: Chrome, Edge, Firefox or Safari, from 2023 or newer. The commands work without one |

The Linux program contains everything it needs, so the same file runs on Debian, Ubuntu, Fedora, Arch, Alpine and others. For a database that you reach through a tunnel, Rowcomb uses your own `ssh`.

## Updating

Run the install command again. It replaces the old version, also while a page is open. The next `rowcomb` then opens the page of the new version. If anything goes wrong on the way, the old version stays.

## Removing

On macOS and Linux:

```bash
curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --uninstall
```

Or with wget:

```bash
wget -qO- https://16xlabs.com/rowcomb | sh -s -- --uninstall
```

On Windows, in PowerShell:

```powershell
& ([scriptblock]::Create((irm https://16xlabs.com/rowcomb.ps1))) -Uninstall
```

This closes the page once nothing is in work any more, removes add-ons such as DuckDB, takes the plugin out of your coding agents, and removes the program and the line in your shell's settings. If there are other programs in the same folder, such as Hexcomb, the line stays, because they are found by it as well.

If Rowcomb is in another folder, nothing is removed, and the command says where it is.

**What stays, and where.** The command names the folders that are left. If you don't need them any more, delete them:

| | macOS and Linux | Windows |
|---|---|---|
| Your checkpoints, which are copies of your data, and the record | `~/.local/state/rowcomb` | `%LOCALAPPDATA%\rowcomb` |
| Your labels, and the connections that you have added | `~/.config/rowcomb` | `%APPDATA%\rowcomb` |
| Passwords that you gave to Rowcomb, for connections that you have added | In your keychain, under `rowcomb` | In the Credential Manager, with `rowcomb` in their name |

`rowcomb disconnect <database>` removes a connection with its password, so do that before you remove Rowcomb.

## Options

On macOS and Linux, options go after `sh -s --`. To install a certain version:

```bash
curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --version 0.2.1
```

To put it in another folder:

```bash
curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --to ~/tools
```

On Windows, the same options are called `-Version` and `-To`:

```powershell
& ([scriptblock]::Create((irm https://16xlabs.com/rowcomb.ps1))) -To C:\Tools
```

If you chose a folder, name it again when you update or remove Rowcomb.

## With Cargo

If you have [Rust](https://rustup.rs) 1.100 or newer and a C compiler, you can build it yourself. This also works on processors without a ready-made version:

```bash
cargo install --locked --git https://github.com/engrmnaveed/rowcomb rowcomb
```

This gives you `rowcomb`, without the short name `rwc`.

## By hand

Download the file for your system from [the latest release](https://github.com/engrmnaveed/rowcomb/releases/latest), unpack it, and put `rowcomb` in any folder on your PATH. The packages aren't signed yet, so macOS refuses one that was downloaded with a browser. The install command doesn't have this problem.

With the [GitHub command line](https://cli.github.com), you can also check that a download was built from this repository:

```bash
gh attestation verify rowcomb-x86_64-unknown-linux-musl.tar.gz --repo engrmnaveed/rowcomb
```
