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
    // Where each kind of quote stands last. Behind that, one that begins has no end, and nobody has to look for it.
    let last = |q: char| text.rfind(q).map_or(0, |i| text.as_ptr() as usize + i);
    let lasts = [('"', last('"')), ('\'', last('\'')), ('`', last('`'))];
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
                let has_end = lasts.iter().any(|(c, at)| *c == q && *at >= rest.as_ptr() as usize);
                if !whole.contains(q) && has_end {
                    let end = rest.find(q).unwrap_or(0);
                    whole = format!("{whole}\n{}", &rest[..end]);
                    rest = rest[end..].split_once('\n').map_or("", |r| r.1);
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
    /// Every value of this name: its own, or else those that `<<` takes over.
    pub fn all_of(&self, name: &str) -> Vec<&Node> {
        let own: Vec<&Node> = self.map().iter().filter(|(k, _)| k == name).map(|(_, v)| v).collect();
        if !own.is_empty() {
            return own;
        }
        let taken = self.map().iter().filter(|(k, _)| k == "<<").map(|(_, v)| v);
        taken
            .flat_map(|v| if let Node::List(l) = v { l.iter().flat_map(|n| n.all_of(name)).take(1).collect() } else { v.all_of(name) })
            .collect()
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

/// How programs ask for a variable. What follows is its name, in quotes or not.
pub(crate) const ASKS: [&str; 21] = [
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
    "get_env(",
    "fetch_env!(",
    "env.str(",
    "env.int(",
    "env::var(",
    "environ.get(",
    "ENV.fetch(",
    "ENV[",
    "env(",
    "config(",
];
/// What only makes a number or a text of a value.
const TURNS: [&str; 11] = [
    "Number",
    "parseInt",
    "Number.parseInt",
    "Integer.parseInt",
    "int",
    "str",
    "String",
    "Integer",
    "intval",
    "strval",
    "String.to_integer",
];

/// The value of an expression in code, without running it: `process.env.DB_HOST ?? "localhost"` becomes `${DB_HOST:-localhost}`.
///
/// It has one only if everything in the expression is understood. `"localhost" + domain` has none, and neither has `hostOf(region) || "localhost"`:
/// nobody may take a part of it for the whole.
pub fn code_value(code: &str) -> Option<String> {
    let mut code = plain_end(code);
    // Nobody writes longer ones, and each bracket around it makes us read it again.
    if code.len() > 5_000 {
        return None;
    }
    for _ in 0..5 {
        match turned(code) {
            Some(inside) => code = plain_end(inside),
            None => break,
        }
    }
    match code.chars().next()? {
        '`' => {
            let (inside, rest) = ended(code)?;
            // `postgres://${process.env.DB_HOST}/orchard`. What it asks for otherwise stays as it is, and leads nowhere.
            is_nothing(rest).then(|| filled_template(inside))
        }
        '"' | '\'' => {
            let (inside, rest) = ended(code)?;
            // Ruby and Elixir put values into a text with `#{…}`.
            (is_nothing(rest) && !inside.contains("#{")).then(|| inside.to_string())
        }
        _ => asked(code),
    }
}

/// Without what says nothing about the value: `!`, `;`, `as const`.
fn plain_end(code: &str) -> &str {
    let code = code.trim().trim_end_matches([';', ',']).trim_end();
    let code =
        code.split_once(" as ").filter(|(_, t)| t.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ' ')).map_or(code, |c| c.0);
    code.strip_suffix('!').unwrap_or(code).trim_end()
}
/// `Number(…)`, `(int) …`, `(…)`: what stands inside, if nothing follows.
fn turned(code: &str) -> Option<&str> {
    if let Some(rest) = ["(int)", "(string)"].iter().find_map(|c| code.strip_prefix(c)) {
        return Some(rest);
    }
    let (name, inside) = code.split_once('(')?;
    let inside = inside.strip_suffix(')').filter(|_| name.is_empty() || TURNS.contains(&name.trim()))?;
    // The last bracket has to be the one that ends the first.
    let (mut deep, mut quote) = (0i32, None);
    for c in inside.chars() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(') => deep += 1,
            (None, ')') => deep -= 1,
            _ => {}
        }
        if deep < 0 {
            return None;
        }
    }
    let base = inside.trim_end().strip_suffix("10").map(str::trim_end).and_then(|i| i.strip_suffix(','));
    Some(base.unwrap_or(inside))
}
/// A text in quotes, and what follows it.
fn ended(code: &str) -> Option<(&str, &str)> {
    let quote = code.chars().next().filter(|c| ['"', '\'', '`'].contains(c))?;
    let mut escaped = false;
    let (end, _) = code[1..].char_indices().find(|(_, c)| {
        let is_end = !escaped && *c == quote;
        escaped = !escaped && *c == '\\';
        is_end
    })?;
    Some((&code[1..=end], &code[end + 2..]))
}
/// Whether what follows a value changes nothing about it.
fn is_nothing(rest: &str) -> bool {
    let rest = rest.trim();
    rest.is_empty() || [".freeze", ".to_string()", ".into()", ".to_owned()", ".toString()", ".trim()", ".strip"].contains(&rest)
}
fn filled_template(inside: &str) -> String {
    let (mut out, mut rest) = (String::new(), inside);
    while let Some((before, after)) = rest.split_once("${") {
        out += before;
        let mut deep = 1;
        let end = after.char_indices().find(|(_, c)| {
            deep += i32::from(*c == '{') - i32::from(*c == '}');
            deep == 0
        });
        let Some((end, _)) = end else {
            rest = "";
            out += "${}";
            break;
        };
        let own = &after[..end];
        out += &asked(own.trim()).unwrap_or_else(|| format!("${{{own}}}"));
        rest = &after[end + 1..];
    }
    out + rest
}

/// `process.env.DB_HOST`, `os.environ.get("DB_HOST", "localhost")`, `ENV.fetch("DB_HOST") { "localhost" }`
fn asked(code: &str) -> Option<String> {
    let (i, long) = asks_at(code)?;
    let after = &code[i + long..];
    let quoted = after.trim_start().starts_with(['"', '\'', '`']);
    let (name, rest) = if quoted { ended(after.trim_start())? } else { after.split_at(after.find(|c| !is_name(c)).unwrap_or(after.len())) };
    if name.is_empty() || !name.chars().all(|c| is_name(c) || c == '.' || c == '-') {
        return None;
    }
    // What closes the question itself, and what the rest is made of.
    let rest = rest.trim_start().trim_start_matches([']', ')', '!']).trim_start();
    let or = ["||", "??", "?:", "or ", ",", "{", ".unwrap_or(", ".unwrap_or_else(|_|", ".unwrap_or_else(|_| "];
    let Some(op) = or.iter().find(|o| rest.starts_with(**o)) else {
        return is_nothing(rest.trim_end_matches([']', ')', ' '])).then(|| format!("${{{name}}}"));
    };
    let mut other = rest[op.len()..].trim_start();
    // `config("DB_HOST", default="localhost", cast=str)`
    if let Some(d) = other.strip_prefix("default") {
        other = d.trim_start().trim_start_matches([':', '=']).trim_start();
    } else if other.starts_with("cast") {
        return Some(format!("${{{name}}}"));
    }
    other = other.strip_prefix("String::from(").unwrap_or(other);
    // Something else can stand in for it, such as another variable. Then nobody knows what it is when the variable isn't set.
    let open = Some(format!("${{{name}:-${{}}}}"));
    let (otherwise, end) = if other.starts_with(['"', '\'', '`']) {
        match ended(other) {
            Some((d, end)) => (d, end),
            None => return open,
        }
    } else {
        other.split_at(other.find(|c: char| !c.is_ascii_digit()).unwrap_or(other.len()))
    };
    // What comes behind it may only close what is open.
    let end = end.trim();
    let end = end.split_once("cast").filter(|(b, _)| b.trim() == ",").map_or(end, |_| "");
    let closes = |e: &str| e.chars().all(|c| [')', ']', '}', ' ', ';', ','].contains(&c));
    let plain = closes(end) || [".into()", ".to_string()", ".to_owned()"].iter().any(|m| end.strip_prefix(m).is_some_and(closes));
    let said = !otherwise.is_empty() || other.starts_with(['"', '\'']);
    let is_known = plain && said && !otherwise.contains(['$', '{', '#']);
    if is_known { Some(format!("${{{name}:-{otherwise}}}")) } else { open }
}
/// Where the question begins that the whole expression is, and how long it is up to the name.
fn asks_at(code: &str) -> Option<(usize, usize)> {
    let is_path = |f: &str| f.chars().all(|c| c.is_alphanumeric() || "_.:$&".contains(c));
    let found = ASKS.iter().filter_map(|a| code.find(a).map(|i| (i, a.len()))).min_by_key(|(i, long)| (*i, usize::MAX - long));
    if let Some((i, long)) = found.filter(|(i, _)| {
        let front = &code[..*i];
        is_path(front) && (front.is_empty() || front.ends_with(['.', ':', '$']))
    }) {
        return Some((i, long));
    }
    // `configService.get<string>("DB_HOST", "localhost")`, `getEnvOr("DB_HOST", "localhost")`. `hosts.get("EAST")` asks a list of the program's own.
    let open = code.find('(')?;
    let front = code[..open].split('<').next().unwrap_or("");
    let mut parts = front.rsplit(['.', ':']);
    let (call, of) = (parts.next()?.to_lowercase(), parts.next().unwrap_or("").to_lowercase());
    let own = ["config", "configservice", "conf", "cfg", "env", "environ", "environment", "settings", "secrets", "configuration"];
    let is_ask = is_path(front) && (call.contains("env") || call.starts_with("get") && own.contains(&of.as_str()));
    let name = code[open + 1..].trim_start();
    let is_name =
        ended(name).is_some_and(|(n, _)| n.len() > 2 && n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
    (is_ask && is_name).then_some((open, 1))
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
/// All of them, whether they can be read or not.
pub fn all_in_code<'a>(code: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    behind(code, name)
}
/// The first of them, whether it can be read or not.
pub fn written_in_code<'a>(code: &'a str, name: &'a str) -> Option<&'a str> {
    behind(code, name).next()
}
/// The value of the first one that can be read.
pub fn in_code(code: &str, name: &str) -> Option<String> {
    behind(code, name).take(MOST_ASKED).find_map(code_value)
}
const MOST_ASKED: usize = 50;
/// The value of the first one, and `${}` if it is there and can't be read.
pub fn said_in_code(code: &str, name: &str) -> Option<String> {
    let code = written_in_code(code, name)?;
    Some(code_value(code).unwrap_or_else(|| if code.bytes().all(|b| b.is_ascii_digit()) { code.into() } else { "${}".into() }))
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
            // `/'/g`: what a regular expression holds begins no text.
            None if !python
                && c == '/'
                && let Some(end) = crate::code::pattern(&code[..i], rest) =>
            {
                while all.peek().is_some_and(|(j, _)| *j < i + end) {
                    all.next();
                }
                continue;
            }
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
            ("process.env.A ?? process.env.B ?? 'x'", "${A:-${}}"),
            ("ENV['DB_PORT'] || 5432", "${DB_PORT:-5432}"),
            ("Number(process.env.DB_PORT ?? 5432)", "${DB_PORT:-5432}"),
            ("ENV.fetch(\"DB_PORT\") { 5432 }", "${DB_PORT:-5432}"),
            ("parseInt(process.env.DB_PORT || '5432', 10)", "${DB_PORT:-5432}"),
            ("(int) env('DB_PORT', 3306)", "${DB_PORT:-3306}"),
            ("config('DB_HOST', default='localhost', cast=str)", "${DB_HOST:-localhost}"),
            ("getenv('DB_HOST') ?: 'localhost'", "${DB_HOST:-localhost}"),
            ("os.getenv('DB_HOST', '')", "${DB_HOST:-}"),
            ("this.configService.get<string>('DB_HOST', 'localhost')", "${DB_HOST:-localhost}"),
            ("getEnv(\"DB_HOST\", \"localhost\")", "${DB_HOST:-localhost}"),
            ("std::env::var(\"DB_HOST\").unwrap_or(\"localhost\".into())", "${DB_HOST:-localhost}"),
            ("String.to_integer(System.get_env(\"DB_PORT\") || \"5432\")", "${DB_PORT:-5432}"),
            ("'localhost' as const", "localhost"),
            ("`postgres://${process.env.DB_HOST || 'localhost'}/x`", "postgres://${DB_HOST:-localhost}/x"),
            // The variable is known, and what stands in for it isn't.
            ("process.env.DB_HOST || far.host || 'localhost'", "${DB_HOST:-${}}"),
            ("process.env.DB_HOST || hostOf('localhost')", "${DB_HOST:-${}}"),
            ("System.get_env(\"DB_HOST\") || host_of(region) || \"localhost\"", "${DB_HOST:-${}}"),
            ("System.get_env(\"DB_HOST\") || raise \"localhost is missing\"", "${DB_HOST:-${}}"),
        ] {
            assert_eq!(code_value(code).as_deref(), Some(want), "{code}");
        }
        // A part of it is never taken for the whole.
        for code in [
            "'localhost' + domain",
            "'localhost' . $domain",
            "\"localhost\" <> domain",
            "\"db-#{region}\"",
            "f'{region}.localhost'",
            "hostOf('localhost')",
            "host_of(region) or 'localhost'",
            "hostOf(region) || 'localhost'",
            "hosts.get('ORCHARD', 'localhost')",
            "serverConfigs.get('ORCHARD_EAST', 'localhost')",
            "'x.localhost'.replace('x.', far)",
            "ENV['LOCAL_DB'] ? 'localhost' : 'db.orchard.example'",
            "process.env.NEAR ? near : far",
            "process.env.A + 'localhost'",
            "getenv('A') . 'localhost'",
            "far",
        ] {
            assert_eq!(code_value(code), None, "{code}");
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
