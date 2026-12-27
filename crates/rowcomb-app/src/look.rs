//! How somebody has arranged the page of a project: tabs, widths of columns, filters and questions that they used. A browser would forget it,
//! because the page can have another port the next time.
use crate::{App, Result, short_name, top_of};
use serde_json::{Value, json};
use std::{fs, io::Write as _, path::PathBuf};

/// More than anybody arranges by hand. It keeps a page that has gone wild from filling the disk.
const MOST: usize = 1 << 20;

impl App {
    fn look_file(&self) -> PathBuf {
        self.places.state.join("page").join(format!("{}.json", short_name(&top_of(&self.folder).to_string_lossy())))
    }
    /// What the page has kept, or nothing.
    pub fn look(&self) -> Value {
        fs::read(self.look_file()).ok().and_then(|t| serde_json::from_slice(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))
    }
    /// Keeps it for the next time. It can hold a question with somebody's name in it, so nobody else may read the file.
    pub fn keep_look(&self, look: &Value) -> Result<()> {
        let text = look.to_string();
        if !look.is_object() || text.len() > MOST {
            return Err("That is more than the page can keep".into());
        }
        let file = self.look_file();
        let next = file.with_extension(format!("{}.new", std::process::id()));
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(file.parent().unwrap())?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&next)?.write_all(text.as_bytes())?;
            // In one step, so that nobody ever reads a half of it.
            fs::rename(&next, &file)
        };
        write().map_err(|e| format!("{} can't be written: {e}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rowcomb_reach::text::Vars;

    #[test]
    fn a_look_comes_back_and_belongs_to_its_project() {
        let dir = tempfile::tempdir().unwrap();
        let app = |name: &str| {
            let at = dir.path().join(name);
            fs::create_dir_all(at.join(".git")).unwrap();
            App::new(at, Vars::from([("ROWCOMB_HOME".to_string(), dir.path().join("home").to_string_lossy().into_owned())])).unwrap()
        };
        let (one, two) = (app("one"), app("two"));
        assert_eq!(one.look(), json!({}));
        one.keep_look(&json!({"left": 300})).unwrap();
        one.keep_look(&json!({"left": 310})).unwrap();
        assert_eq!((one.look(), two.look()), (json!({"left": 310}), json!({})));
        assert!(one.keep_look(&json!([1])).is_err() && one.keep_look(&json!({"x": "a".repeat(MOST)})).is_err());
        let file = one.look_file();
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "nothing half written stays");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
        fs::write(&file, "half of i").unwrap();
        assert_eq!(one.look(), json!({}), "a broken one is no reason to stop");
    }
}
