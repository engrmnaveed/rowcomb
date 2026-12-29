//! How a database answers a question: its own plan, as steps that hold other steps. Each server tells it in its own way, and here all of
//! them get one shape.
use crate::Result;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Step {
    /// What is done, in the words of the database.
    pub what: String,
    /// The table or the index.
    pub on: Option<String>,
    /// What belongs to it, such as a condition.
    pub more: Vec<(String, String)>,
    /// How many rows the server expects, and how many there were.
    pub guess: Option<f64>,
    pub rows: Option<f64>,
    /// What it costs with everything below it, in the server's own measure, and how long that took in milliseconds.
    pub cost: Option<f64>,
    pub time: Option<f64>,
    /// Its own part of the whole, without what is below it, from 0 to 1.
    pub share: Option<f64>,
    /// It reads a table from beginning to end.
    pub whole: bool,
    pub steps: Vec<Step>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// It was really run, and not only thought about.
    pub measured: bool,
    pub time: Option<f64>,
    /// The same as the database itself says it.
    pub text: String,
}

impl Plan {
    pub(crate) fn new(mut steps: Vec<Step>, measured: bool, time: Option<f64>, text: String) -> Plan {
        // The time says more than a cost, if there is one.
        let timed = steps.iter().any(|s| s.time.is_some());
        let of = |s: &Step| if timed { s.time } else { s.cost };
        let all: f64 = steps.iter().filter_map(of).sum();
        fn share(s: &mut Step, all: f64, of: &dyn Fn(&Step) -> Option<f64>) {
            let below: f64 = s.steps.iter().filter_map(of).sum();
            s.share = of(s).filter(|_| all > 0.0).map(|own| ((own - below) / all).clamp(0.0, 1.0));
            s.steps.iter_mut().for_each(|s| share(s, all, of));
        }
        steps.iter_mut().for_each(|s| share(s, all, &of));
        Plan { steps, measured, time, text }
    }
    /// The plan as lines for a terminal.
    pub fn told(&self) -> String {
        fn line(s: &Step, deep: usize, out: &mut String) {
            let n = |v: f64| if v.fract() == 0.0 { format!("{v}") } else { format!("{v:.1}") };
            let mut end = vec![];
            match (s.rows, s.guess) {
                (Some(r), Some(g)) => end.push(format!("{} rows, {} expected", n(r), n(g.round()))),
                (Some(r), None) => end.push(format!("{} rows", n(r))),
                (None, Some(g)) => end.push(format!("about {} rows", n(g.round()))),
                _ => {}
            }
            end.extend(s.time.map(|t| format!("{t:.2} ms")));
            end.extend(s.share.filter(|p| *p >= 0.005).map(|p| format!("{:.0}%", p * 100.0)));
            end.extend(s.whole.then(|| "reads all of it".to_string()));
            let on = s.on.as_ref().map_or(String::new(), |o| format!(" {o}"));
            let end = if end.is_empty() { String::new() } else { format!("  ({})", end.join(", ")) };
            *out += &format!("{}{}{on}{end}\n", "  ".repeat(deep), s.what);
            s.more.iter().for_each(|(k, v)| *out += &format!("{}    {k}: {v}\n", "  ".repeat(deep)));
            s.steps.iter().for_each(|s| line(s, deep + 1, out));
        }
        let mut out = String::new();
        self.steps.iter().for_each(|s| line(s, 0, &mut out));
        if let Some(t) = self.time {
            out += &format!("In all {t:.2} ms\n");
        }
        out.trim_end().to_string()
    }
}

fn read(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| format!("This plan can't be read: {e}"))
}
fn word(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}
/// A value as people write it: a list with commas, a text without quotes.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(all) if all.iter().all(|x| !x.is_object() && !x.is_array()) => all.iter().map(plain).collect::<Vec<_>>().join(", "),
        _ => v.to_string(),
    }
}

/// PostgreSQL: `explain (format json)`.
pub(crate) fn postgres(text: &str) -> Result<Plan> {
    let all = read(text)?;
    fn step(v: &Value) -> Step {
        let what = word(&v["Node Type"]).unwrap_or_default();
        let table = word(&v["Relation Name"]).or_else(|| word(&v["Function Name"])).or_else(|| word(&v["CTE Name"]));
        let on = match (table, word(&v["Index Name"])) {
            (Some(t), Some(i)) => Some(format!("{t} by {i}")),
            (t, i) => t.or(i),
        };
        let shown = [
            "Join Type",
            "Hash Cond",
            "Merge Cond",
            "Join Filter",
            "Index Cond",
            "Recheck Cond",
            "Filter",
            "Rows Removed by Filter",
            "Sort Key",
            "Group Key",
            "Strategy",
            "Sort Method",
            "One-Time Filter",
            "Subplan Name",
            "Workers Planned",
        ];
        let loops = v["Actual Loops"].as_f64().unwrap_or(1.0);
        Step {
            whole: what.ends_with("Seq Scan"),
            what,
            on,
            more: shown.iter().filter(|n| !v[**n].is_null()).map(|n| (n.to_string(), plain(&v[*n]))).collect(),
            guess: v["Plan Rows"].as_f64(),
            // The server counts these for one round, and there can be many.
            rows: v["Actual Rows"].as_f64().map(|r| r * loops),
            time: v["Actual Total Time"].as_f64().map(|t| t * loops),
            cost: v["Total Cost"].as_f64(),
            share: None,
            steps: v["Plans"].as_array().into_iter().flatten().map(step).collect(),
        }
    }
    let top = &all[0];
    let time = top["Execution Time"].as_f64();
    Ok(Plan::new(vec![step(&top["Plan"])], time.is_some(), time, text.into()))
}

/// MySQL: `explain format=tree` and `explain analyze`. Each line is a step, and what stands further to the right belongs to it.
pub(crate) fn mysql(text: &str, measured: bool) -> Plan {
    let mut stack: Vec<(usize, Step)> = vec![];
    let mut top = vec![];
    fn close(stack: &mut Vec<(usize, Step)>, top: &mut Vec<Step>, deep: usize) {
        while stack.last().is_some_and(|s| s.0 >= deep) {
            let Some((_, done)) = stack.pop() else { return };
            match stack.last_mut() {
                Some(above) => above.1.steps.push(done),
                None => top.push(done),
            }
        }
    }
    for line in text.lines() {
        let deep = line.len() - line.trim_start().len();
        let Some(words) = line.trim_start().strip_prefix("-> ") else {
            // A long condition can go on in the next line.
            if let Some((_, s)) = stack.last_mut() {
                s.what += &format!(" {}", line.trim());
            }
            continue;
        };
        close(&mut stack, &mut top, deep);
        let number = |part: &str, name: &str| {
            let from = part.find(name)? + name.len();
            let end = part[from..].find([' ', ')']).map_or(part.len(), |e| from + e);
            // From the first row to the last.
            part[from..end].rsplit("..").next()?.parse::<f64>().ok()
        };
        let cut = [words.find("  (cost="), words.find(" (actual time="), words.find("  (actual"), words.find(" (never executed)")]
            .into_iter()
            .flatten()
            .min();
        let (says, rest) = words.split_at(cut.unwrap_or(words.len()));
        let (cost, actual) = rest.split_at(rest.find("(actual").unwrap_or(rest.len()));
        let (what, on, more) = match says.split_once(" on ") {
            Some((w, on)) if w.contains("scan") || w.contains("lookup") => {
                let (on, by) = on.split_once(" using ").map_or((on, None), |(t, i)| (t, Some(i)));
                let (index, how) = by.map_or((None, None), |b| {
                    b.split_once(" (").map_or((Some(b), None), |(i, h)| (Some(i), Some(h.trim_end_matches(')'))))
                });
                (
                    w.to_string(),
                    Some(index.map_or(on.to_string(), |i| format!("{on} by {i}"))),
                    how.map(|h| ("Where".to_string(), h.to_string())).into_iter().collect(),
                )
            }
            _ => match says.split_once(": ") {
                Some((w, m)) => (w.to_string(), None, vec![("Which".to_string(), m.to_string())]),
                None => (says.trim().to_string(), None, vec![]),
            },
        };
        let loops = number(actual, "loops=").unwrap_or(1.0);
        let step = Step {
            whole: what == "Table scan",
            what,
            on,
            more,
            guess: number(cost, "rows="),
            cost: number(cost, "cost="),
            rows: number(actual, "rows=").map(|r| r * loops),
            time: number(actual, "time=").map(|t| t * loops),
            ..Step::default()
        };
        stack.push((deep, step));
    }
    close(&mut stack, &mut top, 0);
    let time = top.iter().filter_map(|s| s.time).reduce(|a, b| a + b);
    Plan::new(top, measured, time, text.into())
}

/// MariaDB: `explain format=json` and `analyze format=json`. What holds other steps is a part with parts in it.
pub(crate) fn mariadb(text: &str, measured: bool) -> Result<Plan> {
    let all = read(text)?;
    fn table(v: &Value) -> Step {
        let how = v["access_type"].as_str().unwrap_or("");
        let what = match how {
            "ALL" => "Table scan",
            "index" => "Index scan",
            "range" | "index_merge" => "Index range",
            "ref" | "ref_or_null" => "Index lookup",
            "eq_ref" | "const" | "system" => "Single row lookup",
            "fulltext" => "Full-text lookup",
            other => other,
        };
        let name = word(&v["table_name"]).unwrap_or_default();
        let loops = v["r_loops"].as_f64().unwrap_or(1.0);
        // It counts the rows that are read, and how many percent of them fit. Everybody else counts what comes out.
        let out = |read: &str, fit: &str| Some(v[read].as_f64()? * v[fit].as_f64().unwrap_or(100.0) / 100.0);
        let shown =
            [("attached_condition", "Filter"), ("ref", "Compared with"), ("used_key_parts", "Columns of the index"), ("message", "Says")];
        let mut more: Vec<_> = shown.iter().filter(|(n, _)| !v[*n].is_null()).map(|(n, t)| (t.to_string(), plain(&v[*n]))).collect();
        let (rows, guess) = (out("r_rows", "r_filtered").map(|r| r * loops), out("rows", "filtered"));
        if let Some(read) = v["r_rows"].as_f64().or(v["rows"].as_f64()).filter(|r| Some(*r) != rows.or(guess)) {
            more.push(("Rows read".into(), format!("{}", (read * if rows.is_some() { loops } else { 1.0 }).round())));
        }
        Step {
            what: what.into(),
            on: Some(word(&v["key"]).map_or(name.clone(), |k| format!("{name} by {k}"))).filter(|n| !n.is_empty()),
            more,
            guess,
            rows,
            time: v["r_table_time_ms"].as_f64().map(|t| t + v["r_other_time_ms"].as_f64().unwrap_or(0.0)),
            cost: v["cost"].as_f64(),
            whole: how == "ALL",
            steps: below(v),
            ..Step::default()
        }
    }
    /// Whatever holds a step, by its name, however deep it is.
    fn below(v: &Value) -> Vec<Step> {
        let Value::Object(all) = v else { return vec![] };
        let mut steps = vec![];
        for (name, v) in all {
            let one = |v: &Value| -> Vec<Step> {
                match name.as_str() {
                    "table" => vec![table(v)],
                    // These only say how the others stand.
                    "nested_loop" | "query_specifications" | "subqueries" | "query_block" | "expression_cache" => below(v),
                    _ => {
                        let steps = below(v);
                        // A part without a step in it says something about the one above.
                        if steps.is_empty() { vec![] } else { vec![Step { what: name.replace(['_', '-'], " "), steps, ..Step::default() }] }
                    }
                }
            };
            match v {
                Value::Array(all) => steps.extend(all.iter().flat_map(one)),
                Value::Object(_) => steps.extend(one(v)),
                _ => {}
            }
        }
        steps
    }
    /// A step without a time of its own took as long as those below it.
    fn add_up(s: &mut Step) {
        s.steps.iter_mut().for_each(add_up);
        let sum = |f: fn(&Step) -> Option<f64>, all: &[Step]| all.iter().filter_map(f).reduce(|a, b| a + b);
        s.time = s.time.or(sum(|s| s.time, &s.steps));
        s.cost = s.cost.or(sum(|s| s.cost, &s.steps));
    }
    let mut steps = below(&all);
    steps.iter_mut().for_each(add_up);
    let time = all["query_block"]["r_total_time_ms"].as_f64();
    Ok(Plan::new(steps, measured, time, text.into()))
}

/// SQLite: `explain query plan` gives a number for each step, and that of the one above it.
pub(crate) fn sqlite(rows: &[Vec<Option<String>>]) -> Plan {
    let of = |r: &[Option<String>], i: usize| r.get(i).cloned().flatten().unwrap_or_default();
    fn under(id: &str, rows: &[Vec<Option<String>>], of: &dyn Fn(&[Option<String>], usize) -> String) -> Vec<Step> {
        let mine = rows.iter().filter(|r| of(r, 1) == id && of(r, 0) != id);
        mine.map(|r| {
            let says = of(r, 3);
            let (first, rest) = says.split_once(' ').unwrap_or((&says, ""));
            let steps = under(&of(r, 0), rows, of);
            if !["SCAN", "SEARCH"].contains(&first) {
                return Step { what: says.clone(), steps, ..Step::default() };
            }
            let (table, by) = rest.split_once(" USING ").map_or((rest, None), |(t, b)| (t, Some(b)));
            let how = by.map(|b| ("With".to_string(), b.to_string()));
            // Without an index it goes through the table, and with one through the whole index.
            let whole = first == "SCAN" && by.is_none() && !rest.contains("CONSTANT ROW");
            Step {
                what: first[..1].to_string() + &first[1..].to_lowercase(),
                on: Some(table.into()),
                more: how.into_iter().collect(),
                whole,
                steps,
                ..Step::default()
            }
        })
        .collect()
    }
    let text = rows.iter().map(|r| of(r, 3)).collect::<Vec<_>>().join("\n");
    Plan::new(under("0", rows, &of), false, None, text)
}

/// MongoDB: what `explain` says about `find` and `aggregate`. `said` holds its parts by name.
pub(crate) fn mongodb(said: &Value, measured: bool, text: String) -> Plan {
    fn stage(v: &Value) -> Step {
        // Newer servers put the plan into a part of its own.
        let v = if v["queryPlan"].is_object() { &v["queryPlan"] } else { v };
        let what = word(&v["stage"]).unwrap_or_default();
        let mut steps: Vec<Step> = [&v["inputStage"], &v["thenStage"], &v["elseStage"], &v["outerStage"], &v["innerStage"]]
            .into_iter()
            .filter(|s| s.is_object())
            .map(stage)
            .collect();
        steps.extend(v["inputStages"].as_array().into_iter().flatten().map(stage));
        steps.extend(
            v["shards"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| stage(if s["winningPlan"].is_object() { &s["winningPlan"] } else { &s["executionStages"] })),
        );
        let shown = [
            ("filter", "Filter"),
            ("keyPattern", "Index over"),
            ("sortPattern", "Sort by"),
            ("indexBounds", "From and to"),
            ("docsExamined", "Documents looked at"),
            ("keysExamined", "Keys looked at"),
            ("limitAmount", "At most"),
        ];
        Step {
            whole: what == "COLLSCAN",
            on: word(&v["indexName"]),
            more: shown.iter().filter(|(n, _)| !v[*n].is_null()).map(|(n, t)| (t.to_string(), plain(&v[*n]))).collect(),
            rows: v["nReturned"].as_f64(),
            time: v["executionTimeMillisEstimate"].as_f64(),
            what,
            steps,
            ..Step::default()
        }
    }
    let top = |v: &Value| {
        let ran = &v["executionStats"]["executionStages"];
        let plan = &v["queryPlanner"]["winningPlan"];
        // The stages of the newer way to run it have other names than the plan, and say less to people.
        if ran["stage"].as_str().is_some_and(|s| s.chars().all(|c| c.is_ascii_uppercase() || c == '_')) {
            Some(stage(ran))
        } else {
            plan.is_object().then(|| stage(plan))
        }
    };
    let time = said["executionStats"]["executionTimeMillis"].as_f64();
    if let Some(list) = said["stages"].as_array() {
        // Each stage of a pipeline works on what the one before it gives.
        let mut before: Option<Step> = None;
        for s in list {
            let Some((name, v)) = s.as_object().and_then(|o| o.iter().find(|(n, _)| n.starts_with('$'))) else { continue };
            let mut step = if name == "$cursor" {
                top(v).unwrap_or_default()
            } else {
                Step { what: name.clone(), more: vec![("Does".into(), plain(v))], ..Step::default() }
            };
            step.rows = step.rows.or(s["nReturned"].as_f64());
            step.time = step.time.or(s["executionTimeMillisEstimate"].as_f64());
            step.steps.extend(before.take());
            before = Some(step);
        }
        return Plan::new(before.into_iter().collect(), measured, time, text);
    }
    Plan::new(top(said).into_iter().collect(), measured, time, text)
}

/// ClickHouse: `explain json = 1, indexes = 1`.
/// DuckDB tells its plan as JSON, with everything about a step as a list of words. Each step says how long it took by itself.
pub(crate) fn duck(text: &str, run: bool) -> Result<Plan> {
    fn step(v: &Value) -> Step {
        let about = v["extra_info"].as_object();
        let of = |n: &str| about.and_then(|a| a.get(n));
        let shown = |v: &Value| match v {
            Value::Array(all) => all.iter().filter_map(word).collect::<Vec<_>>().join(", "),
            v => word(v).unwrap_or_default(),
        };
        let steps: Vec<Step> = v["children"].as_array().into_iter().flatten().map(step).collect();
        let table = of("Table").and_then(word);
        let own = ["Table", "Type", "Estimated Cardinality", "Projections"];
        let kind = of("Type").and_then(word);
        // Only its own name for the outermost steps, which hold the answer and nothing else.
        let time = v["timing"].as_f64().map(|t| t * 1000.0 + steps.iter().filter_map(|s| s.time).sum::<f64>());
        Step {
            // `SEQ_SCAN`
            what: {
                let name = word(&v["name"]).unwrap_or_default().trim().replace('_', " ").to_lowercase();
                name[..1.min(name.len())].to_uppercase() + name.get(1..).unwrap_or("")
            },
            whole: table.is_some() && kind.as_deref() == Some("Sequential Scan") && of("Filters").is_none(),
            // Without the name of the database in front, which is always the same.
            on: table.map(|t| t.split_once('.').map_or(t.clone(), |t| t.1.trim_start_matches("main.").to_string())),
            more: about
                .into_iter()
                .flatten()
                .filter(|(k, _)| !own.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), shown(v)))
                .filter(|(_, v)| !v.is_empty())
                .collect(),
            guess: of("Estimated Cardinality").and_then(word).and_then(|n| n.parse().ok()),
            rows: v["rows_scanned"].as_f64().filter(|_| of("Filters").is_none()).or(v["intermediate_rows"].as_f64()),
            time,
            steps,
            ..Step::default()
        }
    }
    let all = read(text)?;
    let top = if run { &all["operator"] } else { &all };
    let mut steps: Vec<Step> = top.as_array().into_iter().flatten().map(step).collect();
    // What collects the answer and what measures are no steps of the question.
    while run && steps.len() == 1 && ["result collector", "explain analyze"].contains(&steps[0].what.to_lowercase().as_str()) {
        steps = steps.remove(0).steps;
    }
    Ok(Plan::new(steps, run, all["query"]["total_time"].as_f64().map(|t| t * 1000.0), text.into()))
}

pub(crate) fn clickhouse(text: &str) -> Result<Plan> {
    fn step(v: &Value) -> Step {
        let what = word(&v["Node Type"]).unwrap_or_default();
        let indexes: Vec<&Value> = v["Indexes"].as_array().into_iter().flatten().collect();
        let of = |i: &Value, n: &str| i[n].as_f64().unwrap_or(0.0);
        // It reads parts of a table, and an index is good for leaving some out.
        let left_out = indexes
            .iter()
            .any(|i| of(i, "Selected Granules") < of(i, "Initial Granules") || of(i, "Selected Parts") < of(i, "Initial Parts"));
        let told = |i: &&Value| {
            let name = word(&i["Name"]).map_or(String::new(), |n| format!(" {n}"));
            let says = format!(
                "{} of {} parts, {} of {} blocks of rows",
                i["Selected Parts"], i["Initial Parts"], i["Selected Granules"], i["Initial Granules"]
            );
            (
                format!("{}{name}", plain(&i["Type"])),
                format!("{says}{}", word(&i["Condition"]).filter(|c| c != "true").map_or(String::new(), |c| format!(", where {c}"))),
            )
        };
        Step {
            whole: what.starts_with("ReadFrom") && what.contains("MergeTree") && !left_out,
            on: word(&v["Description"]).filter(|_| what.starts_with("ReadFrom")),
            more: word(&v["Description"])
                .filter(|d| !what.starts_with("ReadFrom") && !d.is_empty())
                .map(|d| ("For".to_string(), d))
                .into_iter()
                .chain(indexes.iter().map(told))
                .collect(),
            steps: v["Plans"].as_array().into_iter().flatten().map(step).collect(),
            what,
            ..Step::default()
        }
    }
    let all = read(text)?;
    Ok(Plan::new(vec![step(&all[0]["Plan"])], false, None, text.into()))
}
