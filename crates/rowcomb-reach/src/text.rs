//! The small readers behind every kind of settings file: variables, `.env` files, YAML and lines of code.
//!
//! Files come from projects that nobody has checked. Nothing here runs anything, and sizes are limited.
use std::collections::BTreeMap;
use yaml_rust2::{
    Event,
    parser::{MarkedEventReceiver, Parser},
    scanner::Marker,
};

pub type Vars = BTreeMap<String, String>;

/// One line of a `.env` file.
#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    pub name: String,
    pub value: String,
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Reads a `.env` file, and fills in the variables that it takes from itself or from `outside`.
pub fn env_file(text: &str, outside: &Vars) -> Vec<Var> {
    let mut found: Vec<Var> = vec![];
    let mut rest = text.trim_start_matches('\u{feff}');
    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        rest = after;
        let line = line.trim().strip_prefix("export ").unwrap_or(line.trim());
        let Some((name, value)) = line.split_once('=') else { continue };
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() || !name.chars().all(|c| is_name(c) || c == '.' || c == '-') {
            continue;
        }
        let quote = value.chars().next().filter(|c| "\"'`".contains(*c));
        let value = match quote {
            Some(q) => {
                // A value in quotes may go on over several lines.
                let mut whole = value[1..].to_string();
                while !whole.contains(q) && !rest.is_empty() {
                    let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
                    whole = format!("{whole}\n{line}");
                    rest = after;
                }
                whole.split(q).next().unwrap_or("").to_string()
            }
            None => value.split(" #").next().unwrap_or("").trim().to_string(),
        };
        let value = if quote == Some('\'') {
            value
        } else {
            fill(&value, &|n| outside.get(n).cloned().or_else(|| found.iter().rev().find(|v| v.name == n).map(|v| v.value.clone())))
        };
        found.push(Var { name: name.to_string(), value });
    }
    found
}

/// Fills in `$NAME`, `${NAME}`, `${NAME:-otherwise}` and Spring's `${NAME:otherwise}`. What nobody knows stays as it is, so that it can be seen.
pub fn fill(text: &str, known: &dyn Fn(&str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::new(), text);
    // Each start without an end makes us read on to the end of the text. Nobody writes many of them.
    let mut open = 0;
    while let Some(i) = rest.find('$').filter(|_| open < 50) {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        if let Some(inner) = rest.strip_prefix('{') {
            // The end that belongs to this start, because what stands inside may have variables of its own.
            let mut deep = 1;
            let Some(end) = inner.char_indices().find(|(_, c)| {
                deep += match c {
                    '{' => 1,
                    '}' => -1,
                    _ => 0,
                };
                deep == 0
            }) else {
                out.push('$');
                open += 1;
                continue;
            };
            let (body, after) = (&inner[..end.0], &inner[end.0 + 1..]);
            let name: String = body.chars().take_while(|c| is_name(*c) || *c == '.').collect();
            let otherwise = &body[name.len()..];
            let otherwise = otherwise
                .strip_prefix(":-")
                .or(otherwise.strip_prefix('-'))
                .or(otherwise.strip_prefix(':').filter(|o| !o.starts_with('?')));
            match (known(&name).filter(|v| !v.is_empty()), otherwise) {
                (Some(v), _) => out.push_str(&v),
                (None, Some(o)) if o.len() < 2000 => out.push_str(&fill(o, known)),
                // Without the message that may stand behind the name, because that can hold any character.
                _ => out.push_str(&format!("${{{name}}}")),
            }
            rest = after;
        } else {
            let name: String = rest.chars().take_while(|c| is_name(*c)).collect();
            match known(&name) {
                Some(v) if !name.is_empty() => out.push_str(&v),
                _ => out.push_str(&format!("${name}")),
            }
            rest = &rest[name.len()..];
        }
    }
    out + rest
}

/// Whether a variable is left that nobody could fill in.
pub fn is_open(text: &str) -> bool {
    text.contains("${")
}

/// YAML with everything as text, because `5432:5432` must not become a number.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text(String),
    List(Vec<Node>),
    Map(Vec<(String, Node)>),
}
impl Node {
    pub fn get(&self, name: &str) -> Option<&Node> {
        let Node::Map(all) = self else { return None };
        // `<<` takes over what isn't said here.
        all.iter().find(|(k, _)| k == name).map(|(_, v)| v).or_else(|| {
            all.iter().filter(|(k, _)| k == "<<").find_map(|(_, v)| match v {
                Node::List(l) => l.iter().find_map(|n| n.get(name)),
                n => n.get(name),
            })
        })
    }
    pub fn text(&self) -> Option<&str> {
        if let Node::Text(t) = self { Some(t) } else { None }
    }
    pub fn at(&self, name: &str) -> Option<&str> {
        self.get(name)?.text()
    }
    pub fn map(&self) -> &[(String, Node)] {
        if let Node::Map(m) = self { m } else { &[] }
    }
    /// Everything in it, with what `<<` takes over. Later ones count more.
    pub fn merged(&self) -> Vec<(&str, &Node)> {
        let taken = self.map().iter().filter(|(k, _)| k == "<<").flat_map(|(_, v)| match v {
            Node::List(l) => l.iter().rev().flat_map(Node::merged).collect(),
            n => n.merged(),
        });
        taken.chain(self.map().iter().filter(|(k, _)| k != "<<").map(|(k, v)| (k.as_str(), v))).collect()
    }
    pub fn list(&self) -> &[Node] {
        if let Node::List(l) = self { l } else { &[] }
    }
    fn size(&self) -> usize {
        1 + match self {
            Node::Text(_) => 0,
            Node::List(l) => l.iter().map(Node::size).sum(),
            Node::Map(m) => m.iter().map(|(_, n)| n.size()).sum(),
        }
    }
    /// Every text in it, with its path: `spring.datasource.url`.
    pub fn flat(&self, path: &str, into: &mut Vec<(String, String)>) {
        let deeper = |name: &str| if path.is_empty() { name.to_string() } else { format!("{path}.{name}") };
        match self {
            Node::Text(t) => into.push((path.to_string(), t.clone())),
            Node::List(l) => l.iter().enumerate().for_each(|(i, n)| n.flat(&deeper(&i.to_string()), into)),
            Node::Map(m) => m.iter().for_each(|(k, n)| n.flat(&deeper(k), into)),
        }
    }
}

/// A small file can repeat its own parts so often that it fills the memory. This many parts are enough for real ones.
const MOST_NODES: usize = 50_000;

#[derive(Default)]
struct Build {
    open: Vec<(Node, usize, Option<String>)>,
    done: Vec<Node>,
    named: BTreeMap<usize, Node>,
    size: usize,
}
impl Build {
    fn add(&mut self, node: Node, name: usize) {
        if name > 0 {
            self.size += node.size();
            self.named.insert(name, node.clone());
        }
        match self.open.last_mut() {
            Some((Node::List(l), ..)) => l.push(node),
            Some((Node::Map(m), _, key)) => match key.take() {
                Some(k) => m.push((k, node)),
                None => *key = Some(node.text().unwrap_or("").to_string()),
            },
            _ => self.done.push(node),
        }
    }
}
impl MarkedEventReceiver for Build {
    fn on_event(&mut self, event: Event, _: Marker) {
        self.size += 1;
        if self.size > MOST_NODES {
            return;
        }
        match event {
            Event::Scalar(text, _, name, _) => self.add(Node::Text(text), name),
            Event::SequenceStart(name, _) => self.open.push((Node::List(vec![]), name, None)),
            Event::MappingStart(name, _) => self.open.push((Node::Map(vec![]), name, None)),
            Event::SequenceEnd | Event::MappingEnd => {
                if let Some((node, name, _)) = self.open.pop() {
                    self.add(node, name)
                }
            }
            Event::Alias(name) => {
                let node = self.named.get(&name).cloned().unwrap_or(Node::Text(String::new()));
                self.size += node.size();
                if self.size <= MOST_NODES {
                    self.add(node, 0)
                }
            }
            _ => {}
        }
    }
}

/// Every document in a YAML file. Nothing, if it can't be read or is too large.
pub fn yaml(text: &str) -> Vec<Node> {
    let mut build = Build::default();
    let fine = Parser::new_from_str(text).load(&mut build, true).is_ok();
    if fine && build.size <= MOST_NODES { build.done } else { vec![] }
}

/// The first text in quotes, and what follows it.
fn quoted(code: &str) -> Option<(&str, &str)> {
    let start = code.find(['"', '\'', '`'])?;
    let quote = code[start..].chars().next()?;
    let (inside, after) = code[start + 1..].split_once(quote)?;
    Some((inside, after))
}

/// How programs ask for a variable. What follows is its name, in quotes or not.
pub(crate) const ASKS: [&str; 18] = [
    "_ENV[",
    "_SERVER[",
    "Environment.get(",
    "process.env.",
    "process.env[",
    "import.meta.env.",
    "Deno.env.get(",
    "os.environ.get(",
    "os.environ[",
    "os.getenv(",
    "getenv(",
    "env.str(",
    "env.int(",
    "environ.get(",
    "ENV.fetch(",
    "ENV[",
    "env(",
    "config(",
];

/// The value of an expression in code, without running it: `process.env.DB_HOST ?? "localhost"` becomes `${DB_HOST:-localhost}`.
pub fn code_value(code: &str) -> Option<String> {
    let code = code.trim();
    // A template: `postgres://${process.env.DB_HOST}/orchard`
    if let Some(inside) = code.strip_prefix('`').and_then(|c| c.split_once('`')).map(|c| c.0) {
        return Some(ASKS.iter().fold(inside.to_string(), |s, a| s.replace(&format!("${{{a}"), "${")));
    }
    let asked = ASKS.iter().filter_map(|a| code.find(a).map(|i| (i, a.len()))).min();
    let Some((i, long)) = asked.filter(|(i, _)| quoted(code).is_none_or(|(q, _)| q.as_ptr() as usize - code.as_ptr() as usize > *i)) else {
        return quoted(code).map(|(q, _)| q.to_string());
    };
    let after = &code[i + long..];
    let (name, rest) = if after.starts_with(['"', '\'']) {
        quoted(after)?
    } else {
        let end = after.find(|c| !is_name(c)).unwrap_or(after.len());
        after.split_at(end)
    };
    // Something else than a plain value can stand in for it, such as another variable. Then only the first one counts.
    let more = ASKS.iter().any(|a| rest.contains(a));
    // `ENV["DB_PORT"] || 5432`, `ENV.fetch("DB_PORT", 5432)`, `ENV.fetch("DB_PORT") { 5432 }`
    let number = || {
        let start = ["||", "??", ",", "{"].iter().filter_map(|m| rest.find(m).map(|i| i + m.len())).min()?;
        let digits = rest[start..].trim_start().split(|c: char| !c.is_ascii_digit()).next()?;
        (!digits.is_empty()).then_some(digits)
    };
    Some(match quoted(rest).map(|q| q.0).or_else(number) {
        Some(otherwise) if !name.is_empty() && !more => format!("${{{name}:-{otherwise}}}"),
        _ => format!("${{{name}}}"),
    })
}

/// What stands behind each `name:` or `name =` in code, also over several lines, as it is written there.
fn behind<'a>(code: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    code.match_indices(name).filter_map(move |(i, _)| {
        if code[..i].chars().next_back().is_some_and(is_name) {
            return None;
        }
        let after = code[i + name.len()..].trim_start_matches(['"', '\'']).trim_start();
        Some(one_value(after.strip_prefix(':').or(after.strip_prefix('='))?.trim_start()))
    })
}
/// The first of them, whether it can be read or not.
pub fn written_in_code<'a>(code: &'a str, name: &'a str) -> Option<&'a str> {
    behind(code, name).next()
}
/// The value of the first one that can be read.
pub fn in_code(code: &str, name: &str) -> Option<String> {
    behind(code, name).find_map(code_value)
}

/// Up to the end of this value: a comma or a line's end that isn't inside of brackets or quotes.
pub fn one_value(code: &str) -> &str {
    let (mut deep, mut quote) = (0i32, None);
    let end = code.char_indices().find(|(_, c)| {
        match (quote, c) {
            (Some(q), c) if q == *c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(*c),
            (None, '(' | '[' | '{') => deep += 1,
            (None, ')' | ']' | '}') => deep -= 1,
            _ => {}
        }
        quote.is_none() && (deep < 0 || deep == 0 && matches!(c, ',' | '\n' | ';'))
    });
    &code[..end.map_or(code.len(), |e| e.0)]
}

/// `a ? b : c`, and `b if a else c` in Python: whether the first value is the one for production, as far as the question says so, and both.
pub fn branches(code: &str) -> Option<(Option<bool>, &str, &str)> {
    let (mut deep, mut quote, mut ask) = (0i32, None, None);
    for (i, c) in code.char_indices() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => continue,
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(' | '[' | '{') => deep += 1,
            (None, ')' | ']' | '}') => deep -= 1,
            _ => {}
        }
        if quote.is_some() || deep != 0 {
            continue;
        }
        let (before, rest) = code.split_at(i);
        match ask {
            // Not `a ?? b`, not `a?.b`, and not PHP's `a ?: b`.
            None if c == '?' && !rest.starts_with("??") && !rest.starts_with("?.") && !rest.starts_with("?:") && !before.ends_with('?') => {
                ask = Some((i, false))
            }
            None if rest.starts_with(" if ") => ask = Some((i, true)),
            Some((at, false)) if c == ':' => return Some((is_for_production(&code[..at]), code[at + 1..i].trim(), rest[1..].trim())),
            Some((at, true)) if rest.starts_with(" else ") => {
                return Some((is_for_production(&code[at + 4..i]), code[..at].trim(), rest[6..].trim()));
            }
            _ => {}
        }
    }
    None
}
/// Whether a question such as `NODE_ENV === "production"` or `!isDev` is true in production.
fn is_for_production(question: &str) -> Option<bool> {
    let (mut words, mut before) = (String::new(), ' ');
    for c in question.chars() {
        // `isDev`
        if c.is_uppercase() && before.is_lowercase() {
            words.push(' ');
        }
        words.push(if c.is_alphanumeric() { c.to_ascii_lowercase() } else { ' ' });
        before = c;
    }
    let has = |all: &[&str]| words.split_whitespace().any(|w| all.contains(&w));
    let not = question.contains("!=") || question.trim_start().starts_with(['!']) || question.trim_start().starts_with("not ");
    match (has(&["production", "prod"]), has(&["development", "dev", "debug", "test", "testing", "local"])) {
        (true, false) => Some(!not),
        (false, true) => Some(not),
        _ => None,
    }
}

/// What ends the text for people that begins here, if one does.
fn block_end(rest: &str, python: bool) -> Option<&'static str> {
    match python {
        true => ["\"\"\"", "\'\'\'"].into_iter().find(|q| rest.starts_with(q)),
        false => rest.starts_with("/*").then_some("*/"),
    }
}
/// Code without its comments, whatever stands in them. `mark` begins one that goes to the end of the line.
pub fn without_texts(code: &str, mark: &str) -> String {
    let python = mark == "#";
    let (mut out, mut from, mut quote) = (String::with_capacity(code.len()), 0, None);
    // What has no end further on isn't looked for again and again.
    let mut endless: Vec<&str> = vec![];
    let mut all = code.char_indices().peekable();
    while let Some((i, c)) = all.next() {
        let rest = &code[i..];
        let end = match quote {
            Some(q) => {
                if c == '\\' {
                    all.next();
                } else if c == q || c == '\n' && q != '`' {
                    quote = None;
                }
                continue;
            }
            None if rest.starts_with(mark) && !code[..i].ends_with(':') => rest.find('\n').unwrap_or(rest.len()),
            None if let Some(end) = block_end(rest, python).filter(|e| !endless.contains(e)) => {
                let begin = if python { 3 } else { 2 };
                match rest[begin..].find(end) {
                    Some(e) => begin + e + end.len(),
                    None => {
                        endless.push(end);
                        continue;
                    }
                }
            }
            None => {
                if ['"', '\'', '`'].contains(&c) {
                    quote = Some(c);
                }
                continue;
            }
        };
        out += &code[from..i];
        from = i + end;
        while all.peek().is_some_and(|(j, _)| *j < from) {
            all.next();
        }
    }
    out + &code[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(all: &[(&str, &str)]) -> Vars {
        all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn comments_go_and_nothing_else_does() {
        let js = "// all of /api/* needs a login\nconst a = 'http://b/*'; // it's\n/* 'c' */ const d = `x // y`;\nlet e = 'it\\'s // f';\n";
        assert_eq!(without_texts(js, "//"), "\nconst a = 'http://b/*'; \n const d = `x // y`;\nlet e = 'it\\'s // f';\n");
        assert_eq!(without_texts("# assets/*\na = 'b#c' # d\n\"\"\"e\n'f\"\"\"\ng = 1", "#"), "\na = 'b#c' \n\ng = 1");
        assert_eq!(without_texts("let a = 1; /* b", "//"), "let a = 1; /* b");
    }

    #[test]
    fn a_condition_has_two_values() {
        for (code, want) in [
            ("isDev ? 'a' : process.env.B!", Some((Some(false), "'a'", "process.env.B!"))),
            ("process.env.NODE_ENV === 'production' ? b : c", Some((Some(true), "b", "c"))),
            ("process.env.NODE_ENV !== 'production' ? b : c", Some((Some(false), "b", "c"))),
            ("!isProd ? b : c", Some((Some(false), "b", "c"))),
            ("region ? b : c", Some((None, "b", "c"))),
            ("'localhost' if DEBUG else os.environ['A']", Some((Some(false), "'localhost'", "os.environ['A']"))),
            ("process.env.A ?? 'b:c'", None),
            ("config?.a", None),
            ("f(a ? b : c)", None),
        ] {
            assert_eq!(branches(code), want, "{code}");
        }
    }

    #[test]
    fn env_files_are_read_as_programs_read_them() {
        let text = "# a comment\nexport A=1\nB = two words # why\nC=\"x # y\" # z\nD='$A stays'\nE=\"${A}0\"\nF=\"first\nsecond\"\nG=${NOBODY}\nH=${NOBODY:-else}\nnot a line\nI=a=b\r\nJ=${OUTSIDE}";
        let found: Vec<_> = env_file(text, &vars(&[("OUTSIDE", "yes")])).into_iter().map(|v| (v.name, v.value)).collect();
        let want = [
            ("A", "1"),
            ("B", "two words"),
            ("C", "x # y"),
            ("D", "$A stays"),
            ("E", "10"),
            ("F", "first\nsecond"),
            ("G", "${NOBODY}"),
            ("H", "else"),
            ("I", "a=b"),
            ("J", "yes"),
        ];
        assert_eq!(found, want.map(|(a, b)| (a.to_string(), b.to_string())));
    }

    #[test]
    fn code_is_understood_without_running_it() {
        for (code, want) in [
            ("process.env.DATABASE_URL!", "${DATABASE_URL}"),
            ("process.env.DB_HOST ?? 'localhost'", "${DB_HOST:-localhost}"),
            ("process.env[\"DB_HOST\"] || \"localhost\"", "${DB_HOST:-localhost}"),
            ("os.environ.get('DB_HOST', 'localhost')", "${DB_HOST:-localhost}"),
            ("env(\"DATABASE_URL\")", "${DATABASE_URL}"),
            ("ENV.fetch(\"DB_HOST\") { \"localhost\" }", "${DB_HOST:-localhost}"),
            ("'localhost'", "localhost"),
            ("`postgres://${process.env.DB_HOST}/x`", "postgres://${DB_HOST}/x"),
            ("process.env.A ?? process.env.B ?? 'x'", "${A}"),
            ("ENV['DB_PORT'] || 5432", "${DB_PORT:-5432}"),
            ("Number(process.env.DB_PORT ?? 5432)", "${DB_PORT:-5432}"),
            ("ENV.fetch(\"DB_PORT\") { 5432 }", "${DB_PORT:-5432}"),
        ] {
            assert_eq!(code_value(code).as_deref(), Some(want), "{code}");
        }
        let code = "export default { dialect: 'postgresql', dbCredentials: { url: process.env.DATABASE_URL!, ssl: true } }";
        assert_eq!(in_code(code, "url").as_deref(), Some("${DATABASE_URL}"));
        assert_eq!(in_code(code, "dialect").as_deref(), Some("postgresql"));
        assert_eq!(in_code("curl: 'a', url: 'b'", "url").as_deref(), Some("b"));
    }

    #[test]
    fn a_file_that_repeats_itself_cannot_fill_the_memory() {
        let mut bomb = "a0: &a0 [x, x, x, x, x, x, x, x, x]\n".to_string();
        for i in 1..12 {
            bomb += &format!("a{i}: &a{i} [{}]\n", vec![format!("*a{}", i - 1); 9].join(", "));
        }
        assert_eq!(yaml(&bomb), vec![]);
        let real = yaml("x: &d {a: 1}\ny: {<<: *d, b: '5432:5432'}\n");
        assert_eq!((real[0].get("y").unwrap().at("a"), real[0].get("y").unwrap().at("b")), (Some("1"), Some("5432:5432")));
    }

    #[test]
    fn strange_text_never_crashes() {
        let odd = [
            "$",
            "${",
            "${}",
            "$$",
            "A=\"",
            "A='",
            "`",
            "${A:-${B:-${C}}}",
            "é=ü",
            "process.env.",
            "env(",
            "\u{0}\u{feff}",
            "${é}",
            "a: [",
            "- - -\n&",
            "*x",
        ];
        for a in odd {
            for b in odd {
                let t = format!("{a}{b}");
                let _ = (env_file(&t, &Vars::new()), fill(&t, &|_| None), yaml(&t), code_value(&t), in_code(&t, "A"));
            }
        }
    }
}
