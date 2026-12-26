//! Labels: how careful to be with a database.
//!
//! The label decides what a person, an agent and the guard may do. When in doubt there is none, and none means the same as production.
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io, path::Path};

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Label {
    Local,
    Development,
    Staging,
    Production,
}
impl Label {
    pub fn word(self) -> &'static str {
        match self {
            Label::Local => "local",
            Label::Development => "development",
            Label::Staging => "staging",
            Label::Production => "production",
        }
    }
    pub fn from_word(word: &str) -> Option<Label> {
        [Label::Local, Label::Development, Label::Staging, Label::Production].into_iter().find(|l| l.word() == word)
    }
}

/// What the user has said about one database.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub label: Label,
    /// Agents may see its rows, although it is production.
    pub rows: bool,
    /// Checkpoints may copy its rows from another computer to this one.
    pub copies: bool,
    /// Who listened on the port when the user said it. If somebody else is there now, a loose label doesn't hold any more.
    pub behind: Option<String>,
}

/// Everything the user has said, by the identity of the database.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Labels(pub BTreeMap<String, Said>);

impl Labels {
    /// A file that is missing is empty. One that can't be read is an error, because forgetting a label could loosen something.
    pub fn read(file: &Path) -> io::Result<Labels> {
        let text = match fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Labels::default()),
            Err(e) => return Err(e),
        };
        let odd = |why: &str| io::Error::new(io::ErrorKind::InvalidData, format!("{} can't be read: {why}", file.display()));
        let all: Value = serde_json::from_str(&text).map_err(|e| odd(&e.to_string()))?;
        if all["version"] != 1 {
            return Err(odd("it was written by another version of Rowcomb"));
        }
        let one = |(id, v): (&String, &Value)| {
            let label = v["label"].as_str().and_then(Label::from_word).ok_or_else(|| odd("a label isn't known"))?;
            Ok((
                id.clone(),
                Said {
                    label,
                    rows: v["agents_see_rows"] == true,
                    copies: v["checkpoints"] == true,
                    behind: v["behind"].as_str().map(String::from),
                },
            ))
        };
        all["databases"].as_object().ok_or_else(|| odd("it lists no databases"))?.iter().map(one).collect::<io::Result<_>>().map(Labels)
    }

    /// Writes the file in one step, so that a crash can't leave half of it.
    pub fn write(&self, file: &Path) -> io::Result<()> {
        let one = |(id, s): (&String, &Said)| {
            let mut v = json!({"label": s.label.word(), "agents_see_rows": s.rows});
            if s.copies {
                v["checkpoints"] = json!(true);
            }
            if let Some(b) = &s.behind {
                v["behind"] = json!(b);
            }
            (id.clone(), v)
        };
        let all = json!({"version": 1, "databases": self.0.iter().map(one).collect::<serde_json::Map<_, _>>()});
        let dir = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        let next = dir.join(format!(".labels-{}", std::process::id()));
        fs::write(&next, serde_json::to_string_pretty(&all)? + "\n")?;
        fs::rename(&next, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_said_is_kept_and_a_broken_file_is_no_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("deep/labels.json");
        assert_eq!(Labels::read(&file).unwrap(), Labels::default());
        let said = |label, rows, behind: Option<&str>| Said { label, rows, copies: rows, behind: behind.map(String::from) };
        let all = Labels(BTreeMap::from([
            ("a".into(), said(Label::Production, true, None)),
            ("b".into(), said(Label::Development, false, Some("node"))),
        ]));
        all.write(&file).unwrap();
        assert_eq!(Labels::read(&file).unwrap(), all);
        for broken in ["", "{", "{}", r#"{"version": 2, "databases": {}}"#, r#"{"version": 1, "databases": {"a": {"label": "loose"}}}"#] {
            fs::write(&file, broken).unwrap();
            assert!(Labels::read(&file).is_err(), "{broken}");
        }
    }
}
