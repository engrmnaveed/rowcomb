//! `rowcomb guard`: may this command run?
//!
//! Hooks of coding agents call it before every command, so it has to be quick, and it must never fail silently: whoever asks takes
//! silence for a yes.
use crate::{Answer, App, VERSION, list::describe};
use rowcomb_guard::{Answer as Say, Own, Verdict, judge, judge_question};
use rowcomb_reach::labels::Label;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

impl App {
    fn own(&self) -> Own {
        Own { settings: self.places.settings.clone(), state: self.places.state.clone() }
    }

    /// The same Rowcomb in another folder.
    fn in_folder(&self, dir: &Path) -> App {
        App::with(dir.to_path_buf(), self.shell.clone(), self.places.clone())
    }

    fn judge(&self, command: &str, dir: &Path) -> Verdict {
        judge(command, dir, &self.own(), &self.shell, &|d| self.in_folder(d).reach(), &*self.here)
    }

    /// For anyone who wants to know before running something.
    pub fn guard(&self, command: &str) -> Answer {
        let v = self.judge(command, &self.folder);
        let touched: Vec<_> = v.touched.iter().map(|t| describe(t)).collect();
        let text = match v.answer {
            Say::Allow if v.touched.is_empty() => "This may run".to_string(),
            Say::Allow => {
                format!("This may run. It destroys data in {}", v.touched.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(" and "))
            }
            _ => v.reason.clone(),
        };
        Answer { json: json!({"version": VERSION, "answer": v.answer.word(), "reason": v.reason, "touches": touched}), text }
    }

    /// Answers an event as agents hand it to their hooks, in the form that they share. `can_ask` says that this agent can ask its user.
    /// Without anything to say, there is no answer, and the agent goes on as usual.
    pub fn guard_event(&self, event: &str, can_ask: bool) -> Result<Option<Value>, String> {
        let event: Value = serde_json::from_str(event).map_err(|e| format!("Rowcomb's guard can't read what this agent sent it: {e}"))?;
        let kind = event["hook_event_name"].as_str().unwrap_or("");
        let dir = event["cwd"].as_str().map(PathBuf::from).unwrap_or(self.folder.clone());
        let input = &event["tool_input"];
        let text = |name: &str| input[name].as_str().unwrap_or("");
        let verdict = match (kind, event["tool_name"].as_str().unwrap_or("")) {
            ("SessionStart", _) => return Ok(self.introduce(&dir)),
            ("PreToolUse", tool) if tool.starts_with("mcp__") => {
                // Servers for databases take questions under different names.
                let questions = input
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| ["sql", "query", "statement", "command", "queries"].contains(&k.to_lowercase().as_str()));
                let all = questions.map(|(_, v)| v.as_str().map_or(v.to_string(), String::from)).collect::<Vec<_>>().join(";\n");
                judge_question(&all, &dir, &|d| self.in_folder(d).reach())
            }
            ("PreToolUse", _) => {
                // Files that an agent's own tools write, and patches that name them.
                let own = |path: &str| !path.is_empty() && rowcomb_guard::is_inside(&dir.join(path), &self.places.settings);
                let written = ["file_path", "notebook_path", "path"].iter().any(|n| own(text(n)));
                let command = text("command");
                let mut patched = command.lines().filter_map(|l| l.trim().strip_prefix("*** ")?.split_once(": ")).map(|l| l.1.trim());
                if written || command.contains("*** Begin Patch") && patched.any(own) {
                    let why = "Blocked by Rowcomb: this is the folder where it keeps what the user has said. Only the user may change it, with rowcomb label.";
                    return Ok(Some(decision("deny", why)));
                }
                self.judge(command, &dir)
            }
            _ => return Ok(None),
        };
        let here = self.in_folder(&dir);
        let command = text("command");
        if verdict.answer != Say::Allow {
            here.note(
                if verdict.answer == Say::Ask && can_ask { "asked" } else { "stopped" },
                None,
                Some(command),
                verdict.reason.lines().next().unwrap_or(""),
            );
        }
        Ok(match verdict.answer {
            // What is destroyed on purpose can be brought back. The agent goes on as usual and hears about it.
            Say::Allow if !verdict.touched.is_empty() => {
                let told: Vec<_> = verdict.touched.iter().filter_map(|t| self.in_folder(&t.folder).before_command(t, command)).collect();
                verdict.touched.iter().for_each(|t| self.in_folder(&t.folder).note("let through", Some(&t.name), Some(command), ""));
                (!told.is_empty())
                    .then(|| json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": told.join("\n")}}))
            }
            Say::Allow => None,
            Say::Ask if can_ask => Some(decision("ask", &verdict.reason)),
            Say::Ask => Some(decision(
                "deny",
                &format!(
                    "{} Nothing was run. The user has to run it themselves, because this agent's guard can't ask them.",
                    verdict.reason
                ),
            )),
            Say::Refuse => Some(decision("deny", &verdict.reason)),
        })
    }

    /// Tells an agent at the start which databases there are, so that it doesn't have to find out by being stopped.
    fn introduce(&self, dir: &Path) -> Option<Value> {
        let reach = self.in_folder(dir).reach().ok()?;
        if reach.databases.is_empty() {
            return None;
        }
        let mut text = "Rowcomb guards this project's databases:\n".to_string();
        for d in reach.databases.iter().take(20) {
            let label = d.label.map_or("no label, treated as production", Label::word);
            text += &format!("- {} at {}: {label}\n", d.name, d.address.shown());
        }
        text += "Commands that destroy data are refused on production and where it isn't clear which database they reach. If one is refused, don't look for another way. Tell the user.";
        Some(json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}}))
    }
}

fn decision(word: &str, why: &str) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": word, "permissionDecisionReason": why}})
}
