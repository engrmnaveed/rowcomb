# What changed

What people notice, version by version. Everything else is in the pull requests.

## 0.1.0

Not released yet. The first version:

- **Look and ask:** PostgreSQL, MySQL, MariaDB, SQLite, Redis and Valkey, on a local page and as commands. Questions can only read
- **Remember:** checkpoints of local and development databases, what is new, changed or gone since then, and rolling back a row, a table or everything
- **Guard:** plugins for Claude Code and Codex stop commands that would destroy data in production, and take a checkpoint before those that destroy data on your own computer
- **Other computers:** certificates that are checked, tunnels through your own `ssh`, passwords in the system's keychain
- **Change by hand:** cells, rows and statements, after a second look and a checkpoint. Staging and production only in your own terminal
