//! `rowcomb list`: the databases that a project can reach.
use crate::{Answer, App, Result, VERSION, columns};
use rowcomb_reach::{Database, address::Kind, labels::Label};
use serde_json::{Value, json};

/// A database for programs. Every answer about a database uses these words.
pub fn describe(d: &Database) -> Value {
    json!({
        "name": d.name,
        "kind": d.address.kind.word(),
        "address": d.address.shown(),
        "label": d.label.map(Label::word),
        "treated_as_production": d.is_production(),
        "why": d.why,
        "hint": d.hint,
        "added": d.added,
        "found": d.found.iter().map(|(file, name)| json!({"file": file, "name": name})).collect::<Vec<_>>(),
    })
}

impl App {
    pub fn list(&self) -> Result<Answer> {
        let reach = self.reach()?;
        let all = &reach.databases;
        let json = json!({"version": VERSION, "folder": reach.project.top, "databases": all.iter().map(describe).collect::<Vec<_>>()});
        if all.is_empty() {
            let text = "Rowcomb found no database in this project's settings.\nIt reads .env and compose files, and the settings of common frameworks.";
            return Ok(Answer { json, text: text.into() });
        }
        let mut rows = vec![["Name", "Label", "Address", "Found in"].map(String::from).to_vec()];
        for d in all {
            let more = if d.found.len() > 1 { format!(" and {} more", d.found.len() - 1) } else { String::new() };
            let first = d.found.first().map(|f| f.0.clone()).unwrap_or_default();
            rows.push(vec![d.name.clone(), d.label.map_or("? no label", Label::word).into(), d.address.shown(), first + &more]);
        }
        let mut text = columns(&rows);
        if self.duckdb().is_none()
            && let Some(d) = all.iter().find(|d| d.address.kind == Kind::DuckDb)
        {
            text += &format!("\n\n{} is a file of DuckDB. Rowcomb opens those with an add-on: rowcomb addon add duckdb", d.name);
        }
        let open: Vec<_> = all.iter().filter(|d| d.label.is_none()).collect();
        if !open.is_empty() {
            text += "\n\nWithout a label, a database is treated as production:\n";
            for d in &open {
                text += &format!("  {}: {}\n", d.name, d.why);
            }
            text += &format!("\nTo say what it is: rowcomb label {} <production, staging or development>", open[0].name);
        }
        Ok(Answer { json, text })
    }
}
