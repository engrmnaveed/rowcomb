//! Reads code as if it were settings: `mysql.createPool({ host: "localhost" })` is a setting `host` in a part called `mysql.createPool`.
//!
//! Languages differ in how they write it, and not in what it looks like: brackets inside of brackets, with a name in front of a value. So one
//! reader is enough for JavaScript, Python, PHP, Ruby, Java, Go and their relatives. It runs nothing, and what it can't read stays unread:
//! such a value is `${}`, a variable without a name.
//!
//! What it finds is a hint where databases may be, and never a proof: code can change everything while it runs. So nothing that is only known
//! from here is called local.
use crate::text::{branches, code_value};
use std::{collections::BTreeMap, rc::Rc};

/// A setting: the bracket and the parts of the code that it stands in, its own name, and its value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub block: usize,
    /// Those of one bracket share it.
    pub path: Rc<Vec<String>>,
    pub name: String,
    pub value: String,
    /// The same as it is written there, for what a name says by itself: `driver: PostgreSqlDriver`.
    pub raw: String,
    /// Which use it is for, if the code decides that: `isProd ? a : b`.
    pub stage: Option<&'static str>,
}
#[derive(Debug, Default)]
pub(crate) struct Code {
    pub entries: Vec<Entry>,
    /// For each bracket, the one that it stands in. The first is the file itself.
    pub above: Vec<usize>,
    /// Whether something lies too deep, or behind too much else, to be read.
    pub cut: bool,
}

/// What can't be read.
pub(crate) const UNREAD: &str = "${}";
/// The name of what is filled in from somewhere else: `...rest`, `**config`.
pub(crate) const REST: &str = "…";
/// The part of a path that stands for a condition or a loop. What it holds is only true sometimes.
pub(crate) const SOMETIMES: &str = "if";
/// So many settings are in no file that somebody has written by hand, and so many brackets aren't open at the same time.
const MOST: usize = 100_000;
const DEEP: usize = 40;
const LONGEST: usize = 1_000;
/// How far back a name is looked for.
const BACK: usize = 200;

#[derive(Clone, Copy, PartialEq)]
enum Inside {
    /// Braces, and the file itself: lines and semicolons divide what stands in it.
    Block,
    /// A call or a list: only commas do.
    Call,
    /// What stands in the brackets of a name is a part of that name, and nothing in it is a setting. Nor is anything that lies too deep.
    Name,
    /// What a function takes. Whoever calls it says what that is.
    Parameters,
}
/// A bracket that is open.
struct Open {
    id: usize,
    path: Rc<Vec<String>>,
    inside: Inside,
    /// Where the current part of it began.
    from: usize,
    /// How many parts without a name have come. In a call, their place says what they are.
    count: usize,
    /// How many settings there were when it was opened.
    before: usize,
}
#[derive(Default)]
struct Found {
    all: Vec<Entry>,
    /// What a name was given, to look up `host: HOST`. One that gets several values says nothing. A setting of an object is only known together
    /// with the whole path to it: `places.host`.
    given: BTreeMap<String, Option<String>>,
}
impl Found {
    fn give(&mut self, name: String, value: &str) {
        let same = |v: &mut Option<String>| *v = v.take().filter(|v| v == value);
        self.given.entry(name).and_modify(same).or_insert(Some(value.to_string()));
    }
    /// The names that a function takes aren't what the same names are outside of it.
    fn forget(&mut self, parameters: &str) {
        for name in tail(parameters, LONGEST).split(|c: char| !c.is_alphanumeric() && c != '_').filter(|n| !n.is_empty()) {
            self.given.insert(name.to_string(), None);
        }
    }
    /// The value of `=HOST`, `=this.host` or `=places.host`.
    fn meant(&self, name: &str) -> String {
        let mut names: Vec<&str> = name.split(['.', '>', ':', '-', '$']).filter(|n| !n.is_empty()).collect();
        names.retain(|n| !["this", "self", "cls", "static"].contains(n));
        let of = |n: &str| self.given.get(n).cloned().flatten().filter(|v| !v.starts_with('='));
        // `settings.DB_HOST`
        let constant = |n: &str| n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        let own = |p: &str| ["settings", "config", "conf", "cfg"].contains(&p.to_lowercase().as_str());
        let value = match names[..] {
            [one] => of(one),
            [place, one] if own(place) && constant(one) => of(&format!("{place}.{one}")).or_else(|| of(one)),
            _ => of(&names.join(".")),
        };
        value.unwrap_or(UNREAD.into())
    }
}

/// Every setting in a piece of code. Comments have to be gone already.
pub(crate) fn read(code: &str) -> Code {
    let mut found = Found::default();
    let mut above = vec![0];
    let mut cut = false;
    let mut open = vec![Open { id: 0, path: Rc::default(), inside: Inside::Block, from: 0, count: 0, before: 0 }];
    let mut quote: Option<char> = None;
    // The end of the last thing that is no space, and whether a line has ended since.
    let (mut solid, mut ended) = (0, false);
    let mut chars = code.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if let Some(q) = quote {
            match c {
                '\\' => drop(chars.next()),
                c if c == q || c == '\n' && q != '`' => quote = None,
                _ => {}
            }
            solid = i + c.len_utf8();
            continue;
        }
        if c.is_whitespace() {
            ended |= c == '\n';
            continue;
        }
        if found.all.len() >= MOST {
            cut = true;
            break;
        }
        // Only now it can be seen whether the line before was a whole one.
        if std::mem::take(&mut ended)
            && let Some(here) = open.last_mut().filter(|h| h.inside == Inside::Block && h.from < solid)
            && is_whole(&code[here.from..solid], &code[i..])
        {
            part(&code[here.from..solid], here, &mut found);
            (here.from, here.count) = (i, 0);
        }
        if c == '/'
            && let Some(end) = pattern(&code[..solid], &code[i..])
        {
            while chars.peek().is_some_and(|(j, _)| *j < i + end) {
                chars.next();
            }
            solid = i + end;
            continue;
        }
        let deep = open.len();
        let Some(here) = open.last_mut() else { break };
        let reads = matches!(here.inside, Inside::Block | Inside::Call);
        match c {
            '"' | '\'' | '`' => quote = Some(c),
            '(' | '[' | '{' => {
                let head = tail(&code[here.from..i], BACK).trim_end();
                cut |= deep == DEEP;
                let inside = match c {
                    _ if deep >= DEEP || here.inside == Inside::Name => Inside::Name,
                    // `$db['default']` and `process.env["X"]` go on with the name. So does `string[]`, but not `return [`.
                    '[' if goes_on(head) => Inside::Name,
                    '(' if takes_parameters(head) => Inside::Parameters,
                    '{' => Inside::Block,
                    _ => Inside::Call,
                };
                let mut path = Rc::default();
                if matches!(inside, Inside::Block | Inside::Call) {
                    let mut names_so_far = here.path.to_vec();
                    let line = last_line(head);
                    let (sometimes, head) = condition(line);
                    // `if prod {` in Go, Rust and Swift: all of it is the condition. What a function is called says nothing about its inside.
                    let bare = |w: &str| {
                        line.trim_start_matches(['}', ' '])
                            .strip_prefix(w)
                            .is_some_and(|r| r.starts_with(' ') && !r.trim_start().starts_with('('))
                    };
                    let is_condition = ["if", "for", "while", "switch", "match", "else if"].iter().any(|w| bare(w));
                    let head = if c == '{' && (takes_parameters(line) || is_condition) { "" } else { head };
                    let names = names_in(head);
                    names_so_far.extend(sometimes.then(|| SOMETIMES.to_string()));
                    // `export default { … }`, `return [ … ]`
                    if names.is_empty() && !head.is_empty() && c != '(' {
                        names_so_far.push("default".into());
                    }
                    names_so_far.extend(names);
                    path = Rc::new(names_so_far);
                }
                let id = above.len();
                above.push(here.id);
                open.push(Open { id, path, inside, from: i + 1, count: 0, before: found.all.len() });
            }
            ')' | ']' | '}' => {
                // One bracket too many: this isn't the code that it seems to be.
                if deep == 1 {
                    here.from = i + 1;
                    solid = i + 1;
                    continue;
                }
                let text = &code[here.from..i];
                if reads {
                    part(text, here, &mut found);
                }
                if c == ')' {
                    let next = code[i + 1..].trim_start_matches([' ', '\t']);
                    // `(host = "localhost") => …` and `open(host = "localhost") { … }` take something, and give nothing.
                    if next.starts_with("=>") {
                        found.all.truncate(here.before);
                    }
                    if next.starts_with("=>") || next.starts_with('{') || here.inside == Inside::Parameters {
                        found.forget(text);
                    }
                }
                open.pop();
            }
            ',' if reads => {
                part(&code[here.from..i], here, &mut found);
                here.from = i + 1;
            }
            ';' if here.inside == Inside::Block => {
                part(&code[here.from..i], here, &mut found);
                (here.from, here.count) = (i + 1, 0);
            }
            _ => {}
        }
        solid = i + c.len_utf8();
    }
    // What the file ends in the middle of counts as well.
    while let Some(mut here) = open.pop() {
        if matches!(here.inside, Inside::Block | Inside::Call) {
            let from = here.from;
            part(&code[from..], &mut here, &mut found);
        }
    }
    // `host: HOST` and `host: this.host`
    let mut entries = std::mem::take(&mut found.all);
    for e in entries.iter_mut().filter(|e| e.value.starts_with('=')) {
        e.value = found.meant(&e.value[1..]);
    }
    Code { entries, above, cut }
}

/// The last part of a text, however long that is.
fn tail(text: &str, long: usize) -> &str {
    let from = text.len().saturating_sub(long);
    &text[(from..=text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len())..]
}
/// The last line of what stands in front of something. What came before it was something else.
fn last_line(head: &str) -> &str {
    let mut rest = head;
    loop {
        let from = rest.rfind('\n').max(rest.rfind(';')).map_or(0, |i| i + 1);
        let line = rest[from..].trim();
        if !line.is_empty() || from == 0 {
            return line;
        }
        rest = &rest[..from - 1];
    }
}
/// Whether a bracket belongs to the name in front of it.
fn goes_on(head: &str) -> bool {
    let word = head.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
    let begins = ["return", "in", "of", "case", "yield", "await", "and", "or", "not", "else"].contains(&word);
    !begins && head.ends_with(|c: char| c.is_alphanumeric() || ['_', ']', '$', ')'].contains(&c))
}
/// `def open`, `function open`, `func (d *Db) Open`
fn takes_parameters(head: &str) -> bool {
    last_line(head).split_whitespace().any(|w| ["def", "function", "func", "fn", "fun"].contains(&w))
}
/// How long a regular expression is that begins here, if one does. In no language a value can begin with a slash otherwise.
pub(crate) fn pattern(before: &str, rest: &str) -> Option<usize> {
    let begins = |c: char| ['(', '=', ':', ',', '[', '!', '&', '|', '?', '{', ';'].contains(&c);
    if !before.trim_end().ends_with(begins) || rest.starts_with("//") || rest.starts_with("/*") {
        return None;
    }
    let (mut escaped, mut listed) = (false, false);
    for (i, c) in rest.char_indices().skip(1).take(LONGEST) {
        match c {
            '\n' => return None,
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => listed = true,
            ']' => listed = false,
            '/' if !listed => return Some(i + 1),
            _ => {}
        }
    }
    None
}
/// Whether a line begins with a condition, and what stands behind it: `if (isProd) db.host` is `db.host`.
fn condition(line: &str) -> (bool, &str) {
    const WORDS: [&str; 15] = [
        "if", "else", "elif", "elsif", "elseif", "for", "foreach", "while", "switch", "try", "catch", "finally", "unless", "case", "match",
    ];
    let (mut line, mut sometimes) = (line, false);
    loop {
        line = line.trim_start_matches(['}', ' ']);
        let end = line.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(line.len());
        let (word, rest) = line.split_at(end);
        if !WORDS.contains(&word) {
            return (sometimes, line);
        }
        sometimes = true;
        line = rest.trim_start();
        if line.starts_with('(') {
            let mut deep = 0;
            let closed = line.char_indices().find(|(_, c)| {
                deep += i32::from(*c == '(') - i32::from(*c == ')');
                deep == 0
            });
            line = closed.map_or("", |(i, _)| &line[i + 1..]);
        }
    }
}

/// Whether a part ends with this line. `a =` goes on in the next one, and so does what the next one begins with a sign.
fn is_whole(part: &str, next: &str) -> bool {
    let goes_on = ["=", "=>", ":", "+", ".", "?", "|", "&", "(", ",", "->", "\\"].iter().any(|s| part.ends_with(s));
    // What Python begins with such a line stands in the next ones.
    let begins = ["class ", "def ", "if ", "elif ", "else", "for ", "while ", "with ", "try", "except", "finally", "async "];
    if part.ends_with(':') && !tail(part, LONGEST).contains('{') && begins.iter().any(|b| part.trim_start().starts_with(b)) {
        return true;
    }
    !goes_on && !["?", ":", ".", "+", "||", "&&", "->", "=>", "=", "or ", "{"].iter().any(|s| next.starts_with(s))
}

/// Notes what stands between two commas, or in one line.
fn part(text: &str, here: &mut Open, found: &mut Found) {
    // A value that goes on for pages is none that could be read. That it is there still counts.
    let text = text.trim_start();
    let long = text.len() > LONGEST;
    let text = if long { &text[..(0..=LONGEST).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0)] } else { text }.trim_end();
    if text.is_empty() {
        return;
    }
    let entry = |path: &Rc<Vec<String>>, name: String, code: &str, stage: Option<&'static str>| {
        let raw = code.chars().take(80).collect();
        Entry { block: here.id, path: path.clone(), name, value: value_of(code), raw, stage }
    };
    let Some((name, sign, code)) = divided(text) else {
        let count = here.count;
        here.count += 1;
        let is_word = text.chars().all(|c| c.is_alphanumeric() || c == '_') && !OF_THE_LANGUAGE.contains(&text);
        if ["...", "**", "*", "<<"].iter().any(|s| text.starts_with(s)) {
            found.all.push(Entry { value: UNREAD.into(), ..entry(&here.path, REST.into(), text, None) });
        } else if here.inside == Inside::Call && !here.path.is_empty() && !is_opened(text) {
            // Only a call says by the place of a value what it is. An object in it isn't one of its values: what it holds belongs to the call.
            found.all.push(entry(&here.path, count.to_string(), if long { "" } else { text }, None));
        } else if here.inside == Inside::Block && is_word {
            // `{ host, port }` is `{ host: host, port: port }`.
            found.all.push(entry(&here.path, text.to_string(), text, None));
        }
        return;
    };
    let (sometimes, name) = condition(name);
    let mut names = names_in(name);
    // `type: "postgres"` is a setting, although `type` is a word of the language as well.
    let last =
        name.trim_end_matches(['"', '\'', '`', ']', ' ', '?']).rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
    if OF_THE_LANGUAGE.contains(&last) && names.last().is_none_or(|n| n != last) {
        names.push(last.to_string());
    }
    let Some(own) = names.pop() else { return };
    let mut path = here.path.clone();
    if sometimes || !names.is_empty() {
        let more = sometimes.then(|| SOMETIMES.to_string()).into_iter().chain(names);
        path = Rc::new(here.path.iter().cloned().chain(more).collect());
    }
    // What it opens is a part of its own, and was read there.
    if is_opened(code) {
        return;
    }
    let several = match branches(code).filter(|_| !long) {
        Some((first, a, b)) => {
            let stage = |yes: bool| first.map(|f| if f == yes { "production" } else { "development" });
            vec![(a, stage(true)), (b, stage(false))]
        }
        None => vec![(if long { "" } else { code }, None)],
    };
    for (code, stage) in several {
        let e = entry(&path, own.clone(), code, stage);
        if !path.is_empty() {
            found.give(format!("{}.{own}", path.join(".")), &e.value);
        }
        // `HOST = …` gives the name a value. `host: …` only says something about the object, and `open(host=…)` about the call.
        if sign == '=' && here.inside == Inside::Block {
            found.give(own.clone(), &e.value);
        }
        found.all.push(e);
    }
}
/// Whether a value is a part with settings inside: `{ … }`, `[ … ]`, `array( … )`, `new Pool({ … })`, `mysql.Config{ … }`.
fn is_opened(code: &str) -> bool {
    let code = code.trim();
    let front = code.split(['(', '{', '[']).next().unwrap_or("").trim();
    let is_name = front.chars().all(|c| c.is_alphanumeric() || " _.:<>@&".contains(c));
    let inside = code[front.len()..].trim_start();
    is_name
        && (inside.starts_with('{')
            || front.is_empty() && inside.starts_with('[')
            || front.ends_with("array")
            || front.ends_with("dict")
            || { inside.strip_prefix('(').map(str::trim_start).is_some_and(|i| i.starts_with('{') || i.starts_with('[')) })
}

/// `name: value`, `name = value`, `'name' => value`, `name := value`. With a type, `name: string = value` as well. Between them, `=` stands for a
/// name that gets a value, and `:` for a setting.
fn divided(text: &str) -> Option<(&str, char, &str)> {
    let (mut deep, mut quote) = (0i32, None);
    let mut all = text.char_indices().peekable();
    while let Some((i, c)) = all.next() {
        match (quote, c) {
            (Some(q), c) => {
                if c == '\\' {
                    all.next();
                } else if c == q {
                    quote = None;
                }
                continue;
            }
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(' | '[' | '{') => deep += 1,
            (None, ')' | ']' | '}') => deep -= 1,
            _ => {}
        }
        if deep != 0 || quote.is_some() {
            continue;
        }
        let rest = &text[i..];
        let sign = match c {
            // `a::b`, `a ? b : c`
            ':' if rest.starts_with("::") => {
                all.next();
                continue;
            }
            ':' if rest.starts_with(":=") => 2,
            ':' => 1,
            '=' if rest.starts_with("==") => return None,
            '=' if rest.starts_with("=>") => 2,
            '=' => 1,
            '?' | '<' | '>' | '!' | '+' | '|' | '&' if !(c == '>' && text[..i].ends_with('-')) => return None,
            _ => continue,
        };
        let (name, value) = (text[..i].trim(), text[i + sign..].trim());
        if name.is_empty() || value.is_empty() {
            return None;
        }
        // `host: string = "localhost"`, `port: int | None = 5432`
        if c == ':' && sign == 1 {
            let kind = value.split('=').next().unwrap_or("");
            let is_type = !kind.trim().is_empty()
                && kind.chars().all(|c| c.is_alphanumeric() || " _.<>[]|,?".contains(c))
                && value.len() > kind.len()
                && !value[kind.len()..].starts_with("==")
                && !value[kind.len()..].starts_with("=>");
            if is_type {
                return Some((name, '=', value[kind.len() + 1..].trim()));
            }
        }
        return Some((name, if rest.starts_with(":=") || sign == 1 && c == '=' { '=' } else { ':' }, value));
    }
    None
}

/// Words that stand in front of a name and aren't one.
const OF_THE_LANGUAGE: [&str; 41] = [
    "export",
    "default",
    "const",
    "let",
    "var",
    "public",
    "private",
    "protected",
    "static",
    "final",
    "readonly",
    "return",
    "new",
    "await",
    "async",
    "function",
    "class",
    "array",
    "extends",
    "implements",
    "def",
    "func",
    "fn",
    "pub",
    "string",
    "String",
    "val",
    "lateinit",
    "override",
    "self",
    "this",
    "dict",
    "Object",
    "freeze",
    "module",
    "exports",
    "mut",
    "impl",
    "struct",
    "type",
    "defineConfig",
];

/// The names that lead to a value or a bracket: `$databases['default']['main'] = array` is `databases`, `default`, `main`. Words of the language
/// itself, such as `export const`, aren't among them, and a call is one as well, because it often says what it is about.
fn names_in(head: &str) -> Vec<String> {
    let head = last_line(head);
    // Most brackets have only signs in front of them.
    if !head.contains(|c: char| c.is_alphanumeric() || ['_', '"', '\'', '`'].contains(&c)) {
        return vec![];
    }
    let mut all: Vec<String> = vec![];
    let (mut word, mut quote) = (String::new(), None);
    // In quotes, every word is a name.
    let mut end = |word: &mut String, quoted: bool| {
        let word = std::mem::take(word);
        if !word.is_empty() && (quoted || !OF_THE_LANGUAGE.contains(&word.as_str())) {
            all.push(word);
        }
    };
    for c in head.chars() {
        match quote {
            Some(q) if c == q => {
                quote = None;
                end(&mut word, true);
            }
            Some(_) => word.push(c),
            None if ['"', '\'', '`'].contains(&c) => {
                end(&mut word, false);
                quote = Some(c);
            }
            None if c.is_alphanumeric() || c == '_' => word.push(c),
            None => end(&mut word, false),
        }
    }
    end(&mut word, false);
    // A long line is no name but a sentence of code. Its end says most.
    let skip = all.len().saturating_sub(6);
    all.split_off(skip)
}

/// Where a file lies, put together from a folder and a name: `path.join(__dirname, "data", "orchard.db")`, `BASE_DIR / "orchard.db"`.
pub(crate) fn path_of(code: &str) -> Option<String> {
    let parts: Vec<&str> = code.split(['"', '\'']).collect();
    let signs = |p: &str| p.chars().all(|c| c.is_alphanumeric() || " _./(),$\\".contains(c));
    // Not every call with a text in it: `data_get(model, "place.server")` is none.
    let joins = |p: &str| {
        ["join(", "resolve(", "expand(", "database_path(", "Combine("].iter().any(|j| p.contains(j))
            || p.contains(" / ")
            || p.trim_end().ends_with('/')
    };
    let whole = parts.len() > 2 && parts.len() % 2 == 1 && parts.iter().step_by(2).all(|p| signs(p)) && joins(parts[0]);
    let all: Vec<&str> = parts.iter().skip(1).step_by(2).map(|p| p.trim_matches('/')).filter(|p| !p.is_empty()).collect();
    (whole && !all.is_empty()).then(|| all.join("/"))
}

/// The value of a piece of code: a plain one, a variable with what stands in for it, `=name` for another name, or [`UNREAD`].
pub(crate) fn value_of(code: &str) -> String {
    let code = code.trim().trim_end_matches([';', ',']).trim_end();
    if ["None", "null", "nil", "undefined", "NULL"].contains(&code) {
        return String::new();
    }
    if !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()) {
        return code.into();
    }
    if let Some(value) = code_value(code) {
        return value;
    }
    if let Some(path) = path_of(code) {
        return path;
    }
    // `process.env.X` was looked at above. Here it can only be a name that the code itself gives a value.
    let is_name = !code.is_empty() && !code.contains("env") && code.chars().all(|c| c.is_alphanumeric() || "_.$>-:".contains(c));
    if is_name { format!("={code}") } else { UNREAD.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What can be read in it.
    fn said(code: &str) -> Vec<String> {
        read(code).entries.iter().filter(|e| e.value != UNREAD).map(|e| format!("{}.{}={}", e.path.join("."), e.name, e.value)).collect()
    }

    #[test]
    fn settings_in_many_languages() {
        for (code, want) in [
            (
                "module.exports = mysql.createPool({ host: 'localhost', user: 'ann' });",
                vec!["mysql.createPool.host=localhost", "mysql.createPool.user=ann"],
            ),
            (
                "const s = new Sequelize('orchard', 'ann', 'x', { host: 'db', dialect: 'postgres' });",
                vec![
                    "s.Sequelize.0=orchard",
                    "s.Sequelize.1=ann",
                    "s.Sequelize.2=x",
                    "s.Sequelize.host=db",
                    "s.Sequelize.dialect=postgres",
                ],
            ),
            (
                "$databases['default']['main'] = array (\n  'database' => 'orchard',\n  'host' => getenv('DB_HOST') ?: 'localhost',\n);",
                vec![
                    "databases.default.main.database=orchard",
                    "databases.default.main.host.getenv.0=DB_HOST",
                    "databases.default.main.host=${DB_HOST:-localhost}",
                ],
            ),
            (
                "class JConfig {\n\tpublic $host = 'localhost';\n\tpublic $db = 'orchard';\n}",
                vec!["JConfig.host=localhost", "JConfig.db=orchard"],
            ),
            ("$CFG->dbhost = 'localhost';\n$wgDBname = \"orchard\";", vec!["CFG.dbhost=localhost", ".wgDBname=orchard"]),
            (
                "db = PostgresqlDatabase('orchard', user='ann', port=5433)",
                vec!["db.PostgresqlDatabase.0=orchard", "db.PostgresqlDatabase.user=ann", "db.PostgresqlDatabase.port=5433"],
            ),
            (
                "class Settings(BaseSettings):\n    POSTGRES_SERVER: str = 'localhost'\n    PORT: int | None = 5432\n",
                vec![".POSTGRES_SERVER=localhost", ".PORT=5432"],
            ),
            (
                "cfg := mysql.Config{User: \"ann\", Addr: \"127.0.0.1:3306\", DBName: \"orchard\"}",
                vec!["cfg.mysql.Config.User=ann", "cfg.mysql.Config.Addr=127.0.0.1:3306", "cfg.mysql.Config.DBName=orchard"],
            ),
            ("define( 'DB_HOST', 'localhost' );", vec!["define.0=DB_HOST", "define.1=localhost"]),
            ("x = { a: 1,\n  b: { c: \"d\" } }", vec!["x.a=1", "x.b.c=d"]),
        ] {
            assert_eq!(said(code), want, "{code}");
        }
    }

    #[test]
    fn what_cannot_be_read_says_so() {
        let host = |code: &str| {
            let all = read(&format!("const a = {{ host: {code}, port: 1 }}")).entries;
            all.iter().filter(|e| e.name == "host").map(|e| (e.value.clone(), e.stage)).collect::<Vec<_>>()
        };
        for (code, want) in [
            ("process.env.DB_HOST", "${DB_HOST}"),
            ("process.env.DB_HOST ?? 'localhost'", "${DB_HOST:-localhost}"),
            ("config.get('DB_HOST')", "${DB_HOST}"),
            ("far.db.host", UNREAD),
            ("config.get<string>('DB_HOST', 'localhost')", "${DB_HOST:-localhost}"),
            ("hosts.get('ORCHARD', 'localhost')", UNREAD),
            ("getEnv(\"DB_HOST\", \"localhost\")", "${DB_HOST:-localhost}"),
            ("Environment.get(\"DB_HOST\") ?? \"localhost\"", "${DB_HOST:-localhost}"),
            ("config('DB_HOST', default='localhost')", "${DB_HOST:-localhost}"),
            ("config.get('database.host')", UNREAD),
            ("hostOf(region)", UNREAD),
            ("'db-' + region", UNREAD),
            ("somewhere", UNREAD),
            ("this.somewhere", UNREAD),
            ("data_get(model, 'place.server')", UNREAD),
            ("null", ""),
        ] {
            assert_eq!(host(code), [(want.to_string(), None)], "{code}");
        }
        assert_eq!(host("isProd ? 'far' : 'localhost'"), [("far".into(), Some("production")), ("localhost".into(), Some("development"))]);
        let named = |code: &str| read(code).entries.into_iter().rfind(|e| e.name == "host").unwrap().value;
        assert_eq!(named("const HOST = 'localhost';\nconst a = { host: HOST };"), "localhost");
        for unread in [
            "let HOST = 'localhost';\nHOST = 'far';\nconst a = { host: HOST };",
            "const HOST = 'localhost';\nif (isProd) HOST = far();\nconst a = { host: HOST };",
            "const web = { host: 'localhost' };\nconst a = { host };",
            "const host = 'localhost';\nconst a = { host: far.host };",
            "function open(host = 'localhost') { return new Pool({ host }); }",
            "const open = (host = 'localhost') => new Pool({ host });",
            "class A { open(host = 'localhost') { return new Pool({ host }); } }",
            "def open(host='localhost'):\n    return connect(host=host)\n",
            "const { host } = whole();\nconst a = { host };",
        ] {
            assert_eq!(named(unread), UNREAD, "{unread}");
        }
        assert_eq!(named("const places = { host: 'localhost' };\nconst a = { host: places.host };"), "localhost");
        assert_eq!(named("class A {\n  host = 'localhost';\n  open() { return new Pool({ host: this.host }); }\n}"), "localhost");
        let rest = |code: &str| read(code).entries.iter().any(|e| e.name == REST);
        for code in ["const a = { ...rest, port: 1 };", "connect(**config, port=1)", "$a = open(...$all);", "a = {**rest, 'port': 1}"] {
            assert!(rest(code), "{code}");
        }
    }

    #[test]
    fn odd_code_ends_as_well() {
        let odd = ["(", ")", "{", "}", "[", "]", "'", "\"", "`", ":", "=", "=>", ",", ";", "\n", "é", "\\", "a", "$", "?", "||"];
        for a in odd {
            for b in odd {
                for c in odd {
                    read(&format!("x{a}{b}{c}'d'{a}{c}"));
                }
            }
        }
        let begin = std::time::Instant::now();
        let all = [
            "{", "a(", "a:[", "a='", "a,", "x = y ? ", "f('A', ", "a\n", "a =\n", "'\\", "a: b,\n", "\n", " ", "else ", "f()+", "[]+",
            "{}+", "a:\n", "/", "= /", "if (", "...", "\"", "`",
        ];
        for text in all {
            let one = std::time::Instant::now();
            read(&format!("x = 1\n{}", text.repeat(100_000 / text.len())));
            assert!(one.elapsed().as_secs() < 5, "{text}: {:?}", one.elapsed());
        }
        assert!(begin.elapsed().as_secs() < 60, "{:?}", begin.elapsed());
    }
}
