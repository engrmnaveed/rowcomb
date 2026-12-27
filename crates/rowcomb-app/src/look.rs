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
    /// Forgets the tabs, filters and questions of a database. They can hold somebody's name, and about production nothing like that is kept.
    pub(crate) fn forget_look(&self, name: &str) -> Result<()> {
        let mut look = self.look();
        let before = look.clone();
        for all in ["tabs", "open"] {
            if let Some(all) = look.get_mut(all).and_then(Value::as_array_mut) {
                all.retain(|t| t["db"] != name && t != name);
            }
        }
        for all in ["filters", "asked"] {
            if let Some(all) = look.get_mut(all).and_then(Value::as_object_mut) {
                all.retain(|id, _| id.split('\n').next() != Some(name));
            }
        }
        // Which tab was open is only a number, and that can mean another one now.
        if look != before {
            look["tab"] = json!(0);
            self.keep_look(&look)?;
        }
        Ok(())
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
    fn a_database_is_gone_through_once_at_a_time() {
        use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".env"), "A_URL=sqlite:///a.db\nB_URL=sqlite:///b.db\n").unwrap();
        let home = dir.path().join("home").to_string_lossy().into_owned();
        let app = App::new(dir.path().into(), Vars::from([("ROWCOMB_HOME".to_string(), home)])).unwrap();
        let all = app.databases(true).unwrap();
        let (now, most) = ([AtomicU32::new(0), AtomicU32::new(0)], AtomicU32::new(0));
        let both = AtomicU32::new(0);
        std::thread::scope(|s| {
            for i in 0..12 {
                let (app, d, now, most, both) = (&app, &all[i % 2], &now, &most, &both);
                s.spawn(move || {
                    app.one_at_a_time(d, || {
                        most.fetch_max(now[i % 2].fetch_add(1, SeqCst) + 1, SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        both.fetch_max(now[0].load(SeqCst) + now[1].load(SeqCst), SeqCst);
                        now[i % 2].fetch_sub(1, SeqCst);
                        Ok(())
                    })
                    .unwrap()
                });
            }
        });
        assert_eq!((most.into_inner(), both.into_inner()), (1, 2), "one for each database, and no waiting for another one");
        // Whoever is behind somebody who never comes back is told so.
        let short = std::time::Duration::from_millis(50);
        let why = app.one_at_a_time(&all[0], || app.one_within(&all[0], short, || Ok(()))).unwrap_err();
        assert!(why.contains(&all[0].name) && why.contains("still going through"), "{why}");
        app.one_within(&all[0], short, || Ok(())).unwrap();
    }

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
        let kept = json!({"open": ["live", "dev"], "tab": 2, "tabs": [{"db": "live", "table": "people"}, {"db": "dev", "table": "trees"}],
            "filters": {"live\npeople": ["name = 'Ann'"], "dev\ntrees": ["id > 5"]}, "asked": {"live": [{"text": "select 'Ann'"}], "dev": []}, "left": 5});
        two.keep_look(&kept).unwrap();
        two.forget_look("live").unwrap();
        assert_eq!(
            two.look(),
            json!({"open": ["dev"], "tab": 0, "tabs": [{"db": "dev", "table": "trees"}], "filters": {"dev\ntrees": ["id > 5"]}, "asked": {"dev": []}, "left": 5})
        );
        fs::remove_file(two.look_file()).unwrap();
        two.forget_look("live").unwrap();
        assert!(!two.look_file().exists(), "nothing is written about nothing");
        let file = one.look_file();
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "nothing half written stays");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
        fs::write(&file, "half of i").unwrap();
        assert_eq!(one.look(), json!({}), "a broken one is no reason to stop");
    }
}
