//! The record: what agents and the user did that matters for the data.
use crate::{App, Result};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write as _,
    time::{SystemTime, UNIX_EPOCH},
};

/// The file is cut in half when it gets larger than this.
const MOST_BYTES: u64 = 2 << 20;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// How long ago something was, in words.
pub fn ago(then: u64) -> String {
    let s = now().saturating_sub(then);
    let of = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match s {
        0..60 => "just now".into(),
        60..3600 => of(s / 60, "minute"),
        3600..86_400 => of(s / 3600, "hour"),
        _ => of(s / 86_400, "day"),
    }
}

/// A command without the passwords in it.
pub fn without_passwords(command: &str) -> String {
    let mut out = String::new();
    // `://name:password@`
    let mut rest = command;
    while let Some((front, after)) = rest.split_once("://") {
        out += front;
        out += "://";
        let end = after.find(|c: char| c.is_whitespace() || c == '\'' || c == '"').unwrap_or(after.len());
        let (url, more) = after.split_at(end);
        match url.rsplit_once('@') {
            Some((who, host)) if who.contains(':') => out += &format!("{}:…@{host}", who.split(':').next().unwrap_or("")),
            _ => out += url,
        }
        rest = more;
    }
    out += rest;
    // `PGPASSWORD=…`, `--password=…`, `password=…`
    let mut done = String::new();
    let mut rest = out.as_str();
    while let Some(i) = rest.to_lowercase().find("password=").or(rest.to_lowercase().find("pwd=")).filter(|i| rest.is_char_boundary(*i)) {
        let Some(at) = rest[i..].find('=').map(|e| i + e + 1) else { break };
        done += &rest[..at];
        done += "…";
        let value = &rest[at..];
        let quote = value.chars().next().filter(|c| "\"'".contains(*c));
        rest = match quote {
            Some(q) => value[1..].split_once(q).map_or("", |v| v.1),
            None => &value[value.find(|c: char| c.is_whitespace() || c == ';' || c == '\'' || c == '"').unwrap_or(value.len())..],
        };
    }
    done + rest
}

impl App {
    /// Writes something down. That it can't be written must never stop what is being done.
    pub fn note(&self, what: &str, database: Option<&str>, command: Option<&str>, more: &str) {
        let line = json!({"time": now(), "folder": self.folder, "what": what, "database": database, "command": command.map(without_passwords), "more": without_passwords(more)});
        let file = self.places.state.join("record.jsonl");
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(&self.places.state)?;
            if fs::metadata(&file).is_ok_and(|m| m.len() > MOST_BYTES) {
                let text = fs::read_to_string(&file)?;
                let lines: Vec<&str> = text.lines().collect();
                fs::write(&file, lines[lines.len() / 2..].join("\n") + "\n")?;
            }
            // One write for the whole line, so that two programs don't mix theirs.
            let mut options = fs::OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&file)?.write_all(format!("{line}\n").as_bytes())
        };
        let _ = write();
    }

    /// The newest entries about this project, the newest first.
    pub fn record(&self, most: usize) -> Result<Vec<Value>> {
        let text = fs::read_to_string(self.places.state.join("record.jsonl")).unwrap_or_default();
        let top = rowcomb_reach::project::top_of(&self.folder);
        let here = |v: &Value| v["folder"].as_str().is_some_and(|f| rowcomb_reach::project::top_of(std::path::Path::new(f)) == top);
        Ok(text.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(here).take(most).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_taken_out() {
        for (command, want) in [
            ("psql postgres://ann:s3cret@db/x -c 'a'", "psql postgres://ann:…@db/x -c 'a'"),
            ("psql \"postgres://ann:s3@cret@db/x\"", "psql \"postgres://ann:…@db/x\""),
            ("PGPASSWORD=s3cret psql x", "PGPASSWORD=… psql x"),
            ("PGPASSWORD='s3 cret' psql x", "PGPASSWORD=… psql x"),
            ("psql 'host=db password=s3cret user=ann'", "psql 'host=db password=… user=ann'"),
            ("Server=db;Pwd=s3cret;Database=x", "Server=db;Pwd=…;Database=x"),
            ("curl https://orchard.example/a:b", "curl https://orchard.example/a:b"),
            ("echo é password= é", "echo é password=… é"),
        ] {
            assert_eq!(without_passwords(command), want);
        }
    }
}
