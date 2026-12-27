//! `rowcomb plugin`: adding the plugin to coding agents, at once or after a question, which is what the installer does.
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use rowcomb_app::{
    Answer, App, Result,
    beside::{self, Computer, Found, GUIDE, WHY},
};
use serde_json::json;
use std::{
    io::{IsTerminal as _, Write as _},
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

/// Whoever has gone away by then is asked some other time.
const PATIENCE: Duration = Duration::from_secs(120);
/// What was typed or pasted before the question was there is no answer to it.
const EARLIER: Duration = Duration::from_millis(300);

struct Look {
    honey: &'static str,
    green: &'static str,
    dim: &'static str,
    bold: &'static str,
    off: &'static str,
}
fn look() -> Look {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return Look { honey: "", green: "", dim: "", bold: "", off: "" };
    }
    Look { honey: "\x1b[33m", green: "\x1b[32m", dim: "\x1b[2m", bold: "\x1b[1m", off: "\x1b[0m" }
}
/// Tells a person what happens. Everybody else gets one answer at the end.
fn say(text: &str) {
    if std::io::stdout().is_terminal() {
        println!("{text}");
    }
}
fn chosen(c: &Computer, only: Option<&str>) -> Result<Vec<Found>> {
    let only = only.map(beside::named).transpose()?;
    Ok(c.agents().into_iter().filter(|f| only.as_ref().is_none_or(|n| *n == f.agent.name)).collect())
}
fn list(all: &[(String, Result<()>)], good: bool) -> Vec<&str> {
    all.iter().filter(|a| a.1.is_ok() == good).map(|a| a.0.as_str()).collect()
}

/// Adds the plugin wherever it is missing, or to one agent.
pub fn add(app: &App, only: Option<&str>) -> Result<Answer> {
    let c = Computer::new(&app.shell)?;
    let all = chosen(&c, only)?;
    if all.is_empty() {
        return Err(format!("There is no coding agent on this computer that Rowcomb has a plugin for. By hand: {GUIDE}"));
    }
    let (there, new): (Vec<Found>, Vec<Found>) = all.into_iter().partition(|f| f.added);
    if !there.is_empty() {
        say(&format!("  Rowcomb is in {} already.", beside::names(&there)));
    }
    for f in there.iter().filter(|f| !f.allowed) {
        say(&format!("\n  {}", f.agent.next.replace('\n', "\n  ")));
    }
    let done = add_to(&c, &new);
    if !list(&done, false).is_empty() {
        return Err(format!("It wasn't added to {}. By hand: {GUIDE}", list(&done, false).join(" and ")));
    }
    let json = json!({"version": 1, "added": list(&done, true), "already": there.iter().map(|f| &f.agent.name).collect::<Vec<_>>()});
    Ok(Answer { json, text: String::new() })
}
fn add_to(c: &Computer, all: &[Found]) -> Vec<(String, Result<()>)> {
    let l = look();
    let one = |f: &Found| {
        let name = &f.agent.name;
        say(&format!("  {}Adding Rowcomb to {name}…{}", l.dim, l.off));
        let done = c.add(f);
        match &done {
            Ok(()) => say(&format!("  {}✓{} Rowcomb is in {name} now\n\n  {}", l.green, l.off, f.agent.next.replace('\n', "\n  "))),
            Err(e) => say(&format!("  {}!{} It couldn't be added to {name}: {e}\n    By hand: {GUIDE}", l.honey, l.off)),
        }
        (name.clone(), done)
    };
    all.iter().map(one).collect()
}

/// Takes the plugin out again. Nothing to take out is fine.
pub fn remove(app: &App, only: Option<&str>) -> Result<Answer> {
    let c = Computer::new(&app.shell)?;
    let l = look();
    let one = |f: &Found| {
        let done = c.remove(f);
        match &done {
            Ok(()) => say(&format!("  {}✓{} Rowcomb is no longer in {}", l.green, l.off, f.agent.name)),
            Err(e) => say(&format!("  {}!{} It couldn't be taken out of {}: {e}", l.honey, l.off, f.agent.name)),
        }
        (f.agent.name.clone(), done)
    };
    let done: Vec<_> = chosen(&c, only)?.iter().filter(|f| f.added).map(one).collect();
    if only.is_none() {
        beside::forget(&app.places);
    }
    if !list(&done, false).is_empty() {
        return Err(format!("It is still in {}. By hand: {GUIDE}", list(&done, false).join(" and ")));
    }
    Ok(Answer { json: json!({"version": 1, "removed": list(&done, true)}), text: String::new() })
}

/// Asks once whether to add the plugin, if there is anything to ask and somebody to answer.
pub fn offer(app: &App) {
    // A trial leaves everything outside of its own folder alone.
    let (Ok(c), true, false) = (Computer::new(&app.shell), std::io::stdout().is_terminal(), app.places.trial) else { return };
    let asked = beside::asked(&app.places);
    let new: Vec<Found> = c.agents().into_iter().filter(|f| !f.added && !asked.contains(&f.agent.name)).collect();
    if new.is_empty() {
        return;
    }
    let l = look();
    // The installer hides the cursor while it draws.
    print!("\x1b[?25h");
    println!(
        "  {}{}You use {}. Add Rowcomb to {}?{}",
        l.bold,
        l.honey,
        beside::names(&new),
        if new.len() == 1 { "it" } else { "them" },
        l.off
    );
    println!("  {}", WHY.replace(", and remembers", ",\n  and remembers"));
    println!("  {}Its plugin comes from Rowcomb's page on GitHub, and you can remove it at any time.{}\n", l.dim, l.off);
    let Some(keys) = keys() else { return };
    let mut no = false;
    for f in &new {
        let to = if new.len() == 1 { String::new() } else { format!("Add to {}? ", f.agent.name) };
        print!("  {to}Press {}y{} for yes or {}n{} for no: ", l.bold, l.off, l.bold, l.off);
        let _ = std::io::stdout().flush();
        let answer = answer(&keys);
        println!("{}\n", answer.map_or("", |a| if a { "yes" } else { "no" }));
        match answer {
            None => return,
            Some(yes) => {
                beside::remember(&app.places, &f.agent.name);
                no |= !yes;
                if yes {
                    add_to(&c, std::slice::from_ref(f));
                    println!();
                }
            }
        }
    }
    if no {
        println!("  If you change your mind: {}rowcomb plugin add{}\n", l.bold, l.off);
    }
}

/// Waits for y or n. Nothing else is an answer.
fn answer(keys: &Receiver<char>) -> Option<bool> {
    enable_raw_mode().ok()?;
    std::thread::sleep(EARLIER);
    while keys.try_recv().is_ok() {}
    let end = Instant::now() + PATIENCE;
    let said = loop {
        match keys.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok('y' | 'Y') => break Some(true),
            // Ctrl+C and Esc are a no as well.
            Ok('n' | 'N' | '\u{3}' | '\u{1b}') => break Some(false),
            Ok(_) => {}
            Err(_) => break None,
        }
    };
    let _ = disable_raw_mode();
    said
}
/// The keys that are pressed. The script that installs Rowcomb comes through the standard input, so the terminal itself is asked.
#[cfg(unix)]
fn keys() -> Option<Receiver<char>> {
    let mut tty = std::fs::File::open("/dev/tty").ok()?;
    let (send, keys) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut b = [0; 64];
        while let Ok(n @ 1..) = std::io::Read::read(&mut tty, &mut b) {
            // An arrow key begins like Esc, but more follows at once.
            let all = if n > 1 && b[0] == 0x1b { &[] } else { &b[..n] };
            if all.iter().any(|c| send.send(*c as char).is_err()) {
                return;
            }
        }
    });
    Some(keys)
}
#[cfg(windows)]
fn keys() -> Option<Receiver<char>> {
    use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, read};
    if !std::io::stdin().is_terminal() {
        return None;
    }
    let (send, keys) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(e) = read() {
            let Event::Key(k) = e else { continue };
            let c = match k.code {
                _ if k.kind != KeyEventKind::Press => continue,
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => '\u{3}',
                KeyCode::Char(c) => c,
                KeyCode::Esc => '\u{1b}',
                _ => continue,
            };
            if send.send(c).is_err() {
                return;
            }
        }
    });
    Some(keys)
}
