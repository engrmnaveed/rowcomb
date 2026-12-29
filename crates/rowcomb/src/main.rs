//! The `rowcomb` command.
//!
//! It reads the arguments and hands them on. It must never hold behaviour of its own: that belongs in the crates below it,
//! where the page and the commands share it.
mod plugin;

use rowcomb_app::{Answer, App, Result, Window, data::Who, labels::Person};
use rowcomb_serve::Server;
use serde_json::json;
use std::{
    io::{BufRead as _, IsTerminal as _, Read as _, Write as _},
    process::ExitCode,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const HELP: &str = "Rowcomb: a light database application that remembers what changed

This is an early version. It works with PostgreSQL, MySQL, MariaDB, SQLite, MongoDB, Redis and Valkey,
with DuckDB through an add-on, and looks into ClickHouse.
Where it is heading: https://github.com/engrmnaveed/rowcomb

Usage: rowcomb [command]

Without a command, it opens its page in your browser. In the same way:

  page [--link]                   Opens the page. --link only prints a link, which works once
  serve [--port <n>]              Serves the page until nobody needs it any more
  stop                            Ends the servers of all pages, once nothing is in work any more

  list                            The databases that this project's settings lead to
  about <database>                Its server, what your login may do, and its functions, types and the like
  structure <database> [table]    Its tables, or the columns, indexes, links and triggers of one
  rows <database> <table>         Some rows. --limit <n>, --after <key>, --sort <column>, --down, --find <text>,
                                  --where <condition>, such as 'kilos > 5' or, for MongoDB, '{kind: \"Apple\"}'
  ask <database> <question>       Asks in SQL, as in mongosh, or as in redis-cli. It can only read. --limit <n>

  plan <database> <question>      How the database would answer it, step by step. --run really does it, and measures

  save <database> <table or question> <file>
                                  Writes every row to a file, as CSV or JSON. --where <condition>, --over writes over it

  checkpoint <database>           Remembers what it holds now. --large copies tables above 1 GB as well
  checkpoints <database>          Those that are there, with their names
  keep <database> <checkpoint> <name>
                                  Gives one a name, so that it isn't cleaned away
  changes [database] [table]      What changed since the checkpoint. --since <checkpoint>
  compare <database> <other database> [table]
                                  What differs between two of them, in how they are made and in their rows
  status                          What waits for you
  guard <command>                 Whether a command may run, or would destroy data in the wrong place

Only for you, in your own terminal:

  connect <name> <address>        Add a database by hand. --ssh <server> goes through your own ssh
  disconnect <database>           Remove one that you added
  addon [add|remove <name>]       DuckDB's own program, for its files. It is only fetched after you said yes
  trust <database>                Accept a certificate that this computer doesn't know, after a look at it
  label <database> <label>        Say what a database is: development, staging, production or none
  change <database> [statement]   Change data, after a look at how many rows it is about
  bring <database> <table> <file> Bring in the rows of a CSV or JSON file, all or none. --new makes the table,
                                  --leave <column> leaves one out
  allow-rows <database> [no]      Let agents see rows of a production database
  rollback <database> [table]     Put back what changed. --since <checkpoint>
  make-like <database> <other database> [table]
                                  Make the first one like the other. Only for local and development databases
  forget <database> [checkpoint]  Delete its checkpoints, or a single one

For coding agents:

  plugin add [agent]              Adds Rowcomb's plugin to the coding agents on this computer, or to one of them
  plugin remove [agent]           Takes it out again
  plugin offer                    Asks once whether to add it. For the installer
  guard --event [--can-ask]       Answers an event from the standard input. With --can-ask, the agent can ask its user

  -h, --help                      Show this help
  -V, --version                   Show the version

In a terminal, answers are for people. For everything else, they are JSON.";

/// The person at this terminal, if there is one.
struct Terminal;
impl Person for Terminal {
    fn ask(&mut self, question: &str) -> Option<String> {
        if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            return None;
        }
        eprint!("{question}");
        let mut typed = String::new();
        std::io::stdin().lock().read_line(&mut typed).ok()?;
        Some(typed)
    }
    fn secret(&mut self, question: &str) -> Option<String> {
        if self.is_there() { rpassword::prompt_password(question).ok() } else { None }
    }
    fn is_there(&self) -> bool {
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }
}

/// How much has come of what is being fetched, on a line that is written again and again.
fn progress(now: u64, of: u64) {
    let mb = |n: u64| n as f64 / 1e6;
    eprint!("\r{:.0} of {:.0} MB{}", mb(now), mb(of), if now >= of { "\n" } else { "" });
}

/// The words of a command, with the options taken out.
struct Words {
    words: Vec<String>,
    options: Vec<(String, String)>,
    flags: Vec<String>,
}
impl Words {
    /// `valued` are the options that take a value, and `plain` those that don't. Anything else is a mistake.
    fn read(args: &[&str], valued: &[&str], plain: &[&str]) -> std::result::Result<Words, String> {
        let mut w = Words { words: vec![], options: vec![], flags: vec![] };
        let mut i = 0;
        while i < args.len() {
            let a = args[i];
            i += 1;
            if valued.contains(&a) {
                w.options.push((a.into(), args.get(i).ok_or(format!("{a} needs something after it"))?.to_string()));
                i += 1;
            } else if plain.contains(&a) {
                w.flags.push(a.into());
            } else if a.starts_with("--") {
                return Err(format!("There is no option {a} here. Try rowcomb --help"));
            } else {
                w.words.push(a.into());
            }
        }
        Ok(w)
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.options.iter().find(|o| o.0 == name).map(|o| o.1.as_str())
    }
    fn number(&self, name: &str, otherwise: usize) -> std::result::Result<usize, String> {
        self.get(name).map_or(Ok(otherwise), |v| v.parse().map_err(|_| format!("{name} needs a number")))
    }
    fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
}

fn main() -> ExitCode {
    // An argument that isn't valid text can't be one of ours, but it must not crash the program either.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        // Whoever has no terminal can't use a page either, and is better served with a list of commands.
        [] if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) => return say(HELP),
        ["-h" | "--help" | "help", ..] => return say(HELP),
        ["-V" | "--version"] => return say(concat!("rowcomb ", env!("CARGO_PKG_VERSION"))),
        ["guard", "--event"] => return event(false),
        ["guard", "--event", "--can-ask"] => return event(true),
        _ => {}
    }
    let (first, rest) = args.split_first().map_or(("page", &args[..]), |(f, r)| (*f, r));
    let done = match command(first, rest) {
        Ok(d) => d,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::from(2);
        }
    };
    match done {
        // What it had to say, it has said already.
        Ok(Answer { text, .. }) if std::io::stdout().is_terminal() && text.is_empty() => ExitCode::SUCCESS,
        Ok(Answer { text, .. }) if std::io::stdout().is_terminal() => say(&text),
        Ok(Answer { json, .. }) => say(&json.to_string()),
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// The outer error is a command that nobody understands, and the inner one something that didn't work.
fn command(name: &str, rest: &[&str]) -> std::result::Result<Result<Answer>, String> {
    // Only somebody with a terminal on both ends is a person. Agents and scripts read what is printed.
    let who = if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() { Who::Person } else { Who::Somebody };
    let read = |valued: &[&str], plain: &[&str]| Words::read(rest, valued, plain);
    let as_text = |all: &[String]| -> Vec<String> { all.to_vec() };
    Ok(match name {
        "page" => {
            let w = read(&[], &["--link"])?;
            app().and_then(|a| {
                // Whoever has installed Rowcomb without its script hasn't been asked yet.
                if who == Who::Person && !w.has("--link") {
                    plugin::offer(&a);
                }
                open_page(&a, who, w.has("--link"))
            })
        }
        "serve" => {
            let w = read(&["--port"], &["--quiet"])?;
            let port = w.get("--port").map(|p| p.parse::<u16>().map_err(|_| "--port needs a number")).transpose()?;
            give_memory_back();
            app().and_then(|a| serve(a, who, port, w.has("--quiet")))
        }
        "stop" if rest.is_empty() => app().map(|a| {
            let (ended, left) = Server::stop_all(&a);
            let mut text = if ended == 0 { "No page was closed".to_string() } else { format!("Ended: {ended}") };
            if left > 0 {
                text += &format!(
                    "\nStill there: {left}. A page of version 0.1.0 ends ten minutes after it is closed, and others when their work is done"
                );
            }
            Answer { json: json!({"version": 1, "ended": ended, "left": left}), text }
        }),
        "plugin" => match rest {
            ["add"] => app().and_then(|a| plugin::add(&a, None)),
            ["add", one] => app().and_then(|a| plugin::add(&a, Some(one))),
            ["remove"] => app().and_then(|a| plugin::remove(&a, None)),
            ["remove", one] => app().and_then(|a| plugin::remove(&a, Some(one))),
            ["offer"] => app().map(|a| {
                plugin::offer(&a);
                Answer { json: json!({"version": 1}), text: String::new() }
            }),
            _ => return Err("Say what to do with it: rowcomb plugin add, or rowcomb plugin remove".into()),
        },
        "list" if rest.is_empty() => app().and_then(|a| a.list()),
        "status" if rest.is_empty() => app().and_then(|a| a.status()),
        "about" => match rest {
            [d] => app().and_then(|a| a.about(d)),
            _ => return Err("Say which database: rowcomb about <database>".into()),
        },
        "structure" => {
            let w = read(&[], &[])?;
            match as_text(&w.words).as_slice() {
                [d] => app().and_then(|a| a.structure(d, None)),
                [d, t] => app().and_then(|a| a.structure(d, Some(t))),
                _ => return Err("Say which database: rowcomb structure <database> [table]".into()),
            }
        }
        "rows" => {
            let w = read(&["--limit", "--after", "--sort", "--find", "--where"], &["--down", "--back"])?;
            let [d, t] = w.words.as_slice() else { return Err("Say which table: rowcomb rows <database> <table>".into()) };
            let window = Window {
                // A key of several parts comes with a tab between them, or with several --after.
                after: w
                    .options
                    .iter()
                    .filter(|o| o.0 == "--after")
                    .flat_map(|o| o.1.split('\t').map(String::from).collect::<Vec<_>>())
                    .collect(),
                back: w.has("--back"),
                limit: w.number("--limit", 50)?,
                sort: w.get("--sort").map(|s| (s.to_string(), w.has("--down"))),
                find: w.get("--find").map(String::from),
                filter: w.get("--where").map(String::from),
            };
            app().and_then(|a| a.rows(d, t, &window, who))
        }
        "ask" => {
            let w = read(&["--limit"], &[])?;
            let [d, q] = w.words.as_slice() else {
                return Err("Give the question as one text: rowcomb ask <database> \"select …\"".into());
            };
            let limit = w.number("--limit", 200)?;
            app().and_then(|a| a.ask(d, q, limit, who))
        }
        "plan" => {
            let w = read(&[], &["--run"])?;
            let [d, q] = w.words.as_slice() else {
                return Err("Give the question as one text: rowcomb plan <database> \"select …\"".into());
            };
            app().and_then(|a| a.plan(d, q, w.has("--run"), who))
        }
        "save" => {
            let w = read(&["--where"], &["--over"])?;
            let [d, what, file] = w.words.as_slice() else {
                return Err("Say what goes where: rowcomb save <database> <table or question> <file.csv or file.json>".into());
            };
            app().and_then(|a| {
                let is_table =
                    a.structure(d, None)?.json["tables"].as_array().is_some_and(|all| all.iter().any(|t| t["name"] == what.as_str()));
                let wish = rowcomb_app::save::Wish { filter: w.get("--where").map(String::from), ..Default::default() };
                let what = if is_table { rowcomb_app::save::What::Table(what, wish) } else { rowcomb_app::save::What::Question(what) };
                let watched = std::io::stderr().is_terminal();
                let mut news = |n: u64| {
                    if watched {
                        eprint!("\r\x1b[K{n} rows")
                    }
                };
                let done = a.save_file(d, &what, std::path::Path::new(file), w.has("--over"), who, &mut news);
                if watched {
                    eprint!("\r\x1b[K");
                }
                let done = done?;
                let more = if done["more"] == true { ". There are more, and only a table is saved whole" } else { "" };
                Ok(Answer { text: format!("{} rows are in {file}{more}", done["rows"]), json: done })
            })
        }
        "compare" | "make-like" => {
            let w = read(&[], &[])?;
            let (here, there, table) = match w.words.as_slice() {
                [a, b] => (a, b, None),
                [a, b, t] => (a, b, Some(t.as_str())),
                _ => return Err(format!("Say which two: rowcomb {name} <database> <other database> [table]")),
            };
            app().and_then(|a| {
                if name == "compare" { a.compare(here, there, table) } else { a.make_like_by_hand(here, there, table, &mut Terminal) }
            })
        }
        "bring" => {
            let w = read(&["--leave"], &["--new"])?;
            let [d, t, file] = w.words.as_slice() else {
                return Err(
                    "Say what goes where: rowcomb bring <database> <table> <file.csv or file.json>, with --new for a new table".into()
                );
            };
            let leave: Vec<String> = w.options.iter().filter(|o| o.0 == "--leave").map(|o| o.1.clone()).collect();
            let into = if w.has("--new") { rowcomb_app::bring::Into::New(t, None) } else { rowcomb_app::bring::Into::Table(t) };
            app().and_then(|a| a.bring_by_hand(d, std::path::Path::new(file), &into, &leave, &mut Terminal))
        }
        "checkpoint" => {
            let w = read(&[], &["--large", "--all"])?;
            match w.words.as_slice() {
                [] if w.has("--all") => app().and_then(|a| a.checkpoint_all()),
                [d] => {
                    let mut news = |t: &rowcomb_app::Table, i: usize, all: usize| {
                        if std::io::stderr().is_terminal() {
                            eprint!("\r\x1b[K{} of {all}: {}", i + 1, t.name);
                        }
                    };
                    let done = app().and_then(|a| a.checkpoint(d, w.has("--large"), &mut Terminal, &mut news));
                    if std::io::stderr().is_terminal() {
                        eprint!("\r\x1b[K");
                    }
                    done
                }
                _ => return Err("Say which database: rowcomb checkpoint <database>".into()),
            }
        }
        "changes" => {
            let w = read(&["--since"], &[])?;
            let of = |i: usize| w.words.get(i).map(String::as_str);
            if w.words.len() > 2 {
                return Err("Say which database and which table: rowcomb changes [database] [table]".into());
            }
            app().and_then(|a| a.changes(of(0), of(1), w.get("--since")))
        }
        "rollback" => {
            let w = read(&["--since"], &[])?;
            let of = |i: usize| w.words.get(i).map(String::as_str);
            match (of(0), w.words.len()) {
                (Some(d), 1 | 2) => app().and_then(|a| a.rollback(d, of(1), w.get("--since"), &mut Terminal)),
                _ => return Err("Say which database: rowcomb rollback <database> [table]".into()),
            }
        }
        "change" => {
            let w = read(&[], &[])?;
            let (d, s) = match w.words.as_slice() {
                [d] => (d, None),
                [d, s] => (d, Some(s.as_str())),
                _ => return Err("Say which database: rowcomb change <database> [\"<statement>\"]".into()),
            };
            app().and_then(|a| a.sitting(d, s, &mut Terminal, &mut |t| println!("{t}")))
        }
        "guard" => match rest {
            [c] if !c.starts_with('-') => app().map(|a| a.guard(c)),
            _ => return Err("Give the whole command as one text: rowcomb guard \"psql orchard -c 'drop table trees'\"".into()),
        },
        "label" => match rest {
            [d, l] => app().and_then(|a| a.label(d, l, &mut Terminal)),
            _ => {
                return Err(
                    "Say which database, and what it is: rowcomb label <database> <development, staging, production or none>".into()
                );
            }
        },
        "connect" => {
            let w = read(&["--ssh"], &[])?;
            let [n, a] = w.words.as_slice() else {
                return Err("Give it a name and an address: rowcomb connect orchard postgres://ann@db.orchard.example/orchard".into());
            };
            app().and_then(|x| x.connect(n, a, w.get("--ssh"), &mut Terminal))
        }
        "addon" => match rest {
            [] => app().map(|a| a.list_addons()),
            ["add", n] => app().and_then(|a| a.add_addon(n, None, &mut Terminal, &mut progress)),
            ["add", n, file] => app().and_then(|a| a.add_addon(n, Some(file.as_ref()), &mut Terminal, &mut progress)),
            ["remove", n] => app().and_then(|a| a.remove_addon(n, &mut Terminal)),
            _ => return Err("Say what to do with it: rowcomb addon add duckdb, or rowcomb addon remove duckdb".into()),
        },
        "disconnect" => match rest {
            [d] => app().and_then(|a| a.disconnect(d, &mut Terminal)),
            _ => return Err("Say which database: rowcomb disconnect <database>".into()),
        },
        "trust" => match rest {
            [d] => app().and_then(|a| a.trust(d, &mut Terminal)),
            _ => return Err("Say which database: rowcomb trust <database>".into()),
        },
        "allow-rows" => match rest {
            [d] => app().and_then(|a| a.allow_rows(d, true, &mut Terminal)),
            [d, "no"] => app().and_then(|a| a.allow_rows(d, false, &mut Terminal)),
            _ => return Err("Say which database: rowcomb allow-rows <database> [no]".into()),
        },
        "forget" => match rest {
            [d] => app().and_then(|a| a.forget(d, None, &mut Terminal)),
            [d, which] => app().and_then(|a| a.forget(d, Some(which), &mut Terminal)),
            _ => return Err("Say which database: rowcomb forget <database> [checkpoint]".into()),
        },
        "checkpoints" => match rest {
            [d] => app().and_then(|a| a.checkpoints(d)),
            _ => return Err("Say which database: rowcomb checkpoints <database>".into()),
        },
        "keep" => match rest {
            [d, which, called] => app().and_then(|a| a.keep(d, which, called, &mut Terminal)),
            _ => return Err("Say which one, and how to call it: rowcomb keep <database> <checkpoint> <name>".into()),
        },
        _ => return Err(format!("Rowcomb doesn't know \"{name}\", or what comes after it. Try rowcomb --help")),
    })
}

/// Whoever asks here takes everything but a clear no for a yes. So whatever goes wrong is a no, with exit code 2 and a reason.
fn event(can_ask: bool) -> ExitCode {
    let judged = std::panic::catch_unwind(|| {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).map_err(|e| format!("Rowcomb's guard can't read its input: {e}"))?;
        let answer = app()?.guard_event(&text, can_ask);
        if text.contains("\"SessionStart\"") {
            remember();
        }
        answer
    });
    match judged {
        Ok(Ok(None)) => ExitCode::SUCCESS,
        Ok(Ok(Some(answer))) => say(&answer.to_string()),
        Ok(Err(why)) => {
            eprintln!("{why}");
            ExitCode::from(2)
        }
        Err(_) => {
            eprintln!("Rowcomb's guard has a fault and can't judge this. Nothing was run. The user can switch the plugin off.");
            ExitCode::from(2)
        }
    }
}

fn app() -> Result<App> {
    let folder = std::env::current_dir().map_err(|e| format!("The current folder can't be read: {e}"))?;
    App::new(folder, std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect())
}

/// The usual C library of Linux keeps freed memory for each thread, and the page's server has a thread for each connection. So every one that
/// has ever compared a large table would hold on to some megabytes. The library reads its settings only when a program begins, so this begins
/// once more, as the same process. Our packages for Linux are built with another library, which gives memory back.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_memory_back() {
    use std::os::unix::process::CommandExt as _;
    let ours = [("MALLOC_ARENA_MAX", "1"), ("MALLOC_MMAP_THRESHOLD_", "131072")];
    if ours.iter().any(|(n, _)| std::env::var_os(n).is_some()) {
        return;
    }
    if let Ok(me) = std::env::current_exe() {
        // This only returns if it didn't work. Then it goes on as it is.
        let _ = std::process::Command::new(me).args(std::env::args_os().skip(1)).envs(ours).exec();
    }
}
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn give_memory_back() {}

/// How long the page's server waits for somebody before it ends.
const IDLE: Duration = Duration::from_secs(600);

fn serve(mut app: App, who: Who, port: Option<u16>, quiet: bool) -> Result<Answer> {
    app.patience = Duration::from_secs(3);
    let app_idle = app.shell.get("ROWCOMB_IDLE").and_then(|s| s.parse().ok()).map(Duration::from_secs);
    let server = Server::new(app, port)?;
    if !quiet {
        let link = server.link(who)?;
        println!("Rowcomb's page, once: {link}\nIt ends ten minutes after the last page is closed.");
        let _ = std::io::stdout().flush();
    }
    // On Windows, nobody can delete or rename a folder that a program works in, and this one goes on for a while.
    if quiet && let Some(own) = std::env::current_exe().ok().as_deref().and_then(|p| p.parent()) {
        let _ = std::env::set_current_dir(own);
    }
    // Tests don't want to wait for ten minutes.
    let idle = app_idle.unwrap_or(IDLE);
    server.run(idle)?;
    Ok(Answer { json: json!({"version": 1}), text: "Nobody needed the page any more".into() })
}

/// Gets a link from the server of this project, and starts it first if it doesn't run.
fn open_page(app: &App, who: Who, only_link: bool) -> Result<Answer> {
    let list = app.list()?.text;
    let link = match Server::running(app, who) {
        Some(l) => l,
        None => {
            in_background("serve --quiet").map_err(|e| format!("The page's server can't be started: {e}"))?;
            let start = Instant::now();
            loop {
                if let Some(l) = Server::running(app, who) {
                    break l;
                }
                if start.elapsed() > Duration::from_secs(10) {
                    return Err("The page's server doesn't answer. Try it by hand with: rowcomb serve".into());
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
    };
    let opened = !only_link && who == Who::Person && browser(&link);
    let list = format!("rowcomb {}\n\n{list}", env!("CARGO_PKG_VERSION"));
    let text = if opened {
        format!("{list}\n\nThe page is open in your browser.")
    } else {
        format!("{list}\n\nOpen this link, which works once: {link}")
    };
    Ok(Answer { json: json!({"version": 1, "url": link, "note": "This link works once"}), text })
}

fn browser(link: &str) -> bool {
    let (program, before): (&str, &[&str]) = match () {
        _ if cfg!(target_os = "macos") => ("open", &[]),
        _ if cfg!(windows) => ("rundll32", &["url.dll,FileProtocolHandler"]),
        _ => ("xdg-open", &[]),
    };
    Command::new(program)
        .args(before)
        .arg(link)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Takes checkpoints in the background while the agent begins to work.
fn remember() {
    let _ = in_background("checkpoint --all");
}

/// Starts Rowcomb itself once more, and waits for nothing. It goes on when this terminal is closed, and doesn't hear a Ctrl+C that is
/// meant for something else.
#[cfg(not(windows))]
fn in_background(what: &str) -> std::io::Result<()> {
    let mut c = Command::new(std::env::current_exe()?);
    c.args(what.split(' ')).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    c.spawn().map(|_| ())
}

/// The same for Windows. There, a child also gets what its parent has open, and whoever reads our answer would wait until the child ends.
/// Only a program that the shell starts gets nothing.
#[cfg(windows)]
fn in_background(what: &str) -> std::io::Result<()> {
    let start = "Start-Process -WindowStyle Hidden -FilePath $env:ROWCOMB_SELF -ArgumentList $env:ROWCOMB_WITH";
    let mut c = Command::new("powershell.exe");
    c.args(["-NoProfile", "-NonInteractive", "-Command", start]).env("ROWCOMB_SELF", std::env::current_exe()?).env("ROWCOMB_WITH", what);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    const NO_WINDOW: u32 = 0x0800_0000;
    std::os::windows::process::CommandExt::creation_flags(&mut c, NO_WINDOW);
    if c.status()?.success() { Ok(()) } else { Err(std::io::Error::other("Windows didn't start it")) }
}

/// Unlike `println!`, this doesn't crash when the reader has gone, as in `rowcomb --help | head -1`.
fn say(text: &str) -> ExitCode {
    match writeln!(std::io::stdout(), "{text}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
