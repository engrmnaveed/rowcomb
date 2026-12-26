//! What people and agents meet when they call the program.
use std::process::{Command, Output};

fn rowcomb(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rowcomb")).args(args).output().unwrap()
}

#[test]
fn it_says_what_it_is() {
    for args in [&[][..], &["-h"], &["--help"]] {
        let out = rowcomb(args);
        assert!(out.status.success());
        assert!(String::from_utf8(out.stdout).unwrap().contains("Usage: rowcomb"));
    }
    for args in [["-V"], ["--version"]] {
        let out = rowcomb(&args);
        assert!(out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), concat!("rowcomb ", env!("CARGO_PKG_VERSION")));
    }
}

/// An agent takes silence, or a success, for a yes. So what isn't known must fail loudly, and say nothing on the standard output.
#[test]
fn what_it_does_not_know_is_an_error() {
    for args in [&["guard"][..], &["--nonsense"], &["--version", "guard"]] {
        let out = rowcomb(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(String::from_utf8(out.stderr).unwrap().contains("Rowcomb doesn't know"), "{args:?}");
    }
}
