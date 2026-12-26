//! The `rowcomb` command.
//!
//! It reads the arguments and hands them on. It must never hold behaviour of its own: that belongs in the crates below it,
//! where the page and the commands share it.
use rowcomb_app::{Answer, App, Result, labels::Person};
use std::{
    io::{BufRead as _, IsTerminal as _, Write as _},
    process::ExitCode,
};

const HELP: &str = "Rowcomb: a light database application that remembers what changed

This is an early version. It finds databases, and can't open them yet.
Where it is heading: https://github.com/engrmnaveed/rowcomb

Usage: rowcomb <command>

  list                        The databases that this project's settings lead to
  label <database> <label>    Say what a database is: development, staging, production or none

  -h, --help                  Show this help
  -V, --version               Show the version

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
}

fn main() -> ExitCode {
    // An argument that isn't valid text can't be one of ours, but it must not crash the program either.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        [] | ["-h" | "--help" | "help", ..] => return say(HELP),
        ["-V" | "--version"] => return say(concat!("rowcomb ", env!("CARGO_PKG_VERSION"))),
        ["list"] => app().and_then(|a| a.list()),
        ["label", database, label] => app().and_then(|a| a.label(database, label, &mut Terminal)),
        ["label", ..] => {
            return unknown("Say which database, and what it is: rowcomb label <database> <development, staging, production or none>");
        }
        [first, ..] => return unknown(&format!("Rowcomb doesn't know \"{first}\", or what comes after it. Try rowcomb --help")),
    };
    match done {
        Ok(Answer { text, .. }) if std::io::stdout().is_terminal() => say(&text),
        Ok(Answer { json, .. }) => say(&json.to_string()),
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn app() -> Result<App> {
    let folder = std::env::current_dir().map_err(|e| format!("The current folder can't be read: {e}"))?;
    App::new(folder, std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect())
}

fn unknown(why: &str) -> ExitCode {
    eprintln!("{why}");
    ExitCode::from(2)
}

/// Unlike `println!`, this doesn't crash when the reader has gone, as in `rowcomb --help | head -1`.
fn say(text: &str) -> ExitCode {
    match writeln!(std::io::stdout(), "{text}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
