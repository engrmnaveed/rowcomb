//! The `rowcomb` command.
//!
//! It reads the arguments and hands them on. It must never hold behaviour of its own: that belongs in the crates below it,
//! where the page and the commands share it.
use std::{io::Write as _, process::ExitCode};

const HELP: &str = "Rowcomb: a light database application that remembers what changed

This is an early version. It can't reach a database yet.
Where it is heading: https://github.com/engrmnaveed/rowcomb

Usage: rowcomb [option]

  -h, --help       Show this help
  -V, --version    Show the version";

fn main() -> ExitCode {
    // An argument that isn't valid text can't be one of ours, but it must not crash the program either.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] | ["-h" | "--help"] => say(HELP),
        ["-V" | "--version"] => say(concat!("rowcomb ", env!("CARGO_PKG_VERSION"))),
        [first, ..] => {
            eprintln!("Rowcomb doesn't know \"{first}\", or what comes after it. Try rowcomb --help");
            ExitCode::from(2)
        }
    }
}

/// Unlike `println!`, this doesn't crash when the reader has gone, as in `rowcomb --help | head -1`.
fn say(text: &str) -> ExitCode {
    match writeln!(std::io::stdout(), "{text}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
