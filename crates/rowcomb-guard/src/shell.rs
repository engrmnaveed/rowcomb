//! Takes a line for a shell apart into the plain commands in it, without running anything.
//!
//! It doesn't know everything a shell can do. What it can't work out stays visible as `$NAME` or `$(…)`, so that nobody takes it for a value.

/// One plain command: a program, its words, and what surrounds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plain {
    /// `NAME=value` in front of the program.
    pub set: Vec<(String, String)>,
    pub words: Vec<String>,
    /// Text that is given on the standard input, by `<<` or `<<<`.
    pub input: Option<String>,
    /// Whether the shell leaves that text as it is, because its mark stands in quotes.
    pub as_it_is: bool,
    /// A file that is read from by `<`.
    pub input_file: Option<String>,
    /// Files that are written to by `>`.
    pub output_files: Vec<String>,
    /// Those of them that are only added to, by `>>`.
    pub added_to: Vec<String>,
    /// The output of the command before it goes into this one.
    pub piped: bool,
    /// How many commands before it send their output into this one. More than one, if they stand in brackets.
    pub from: usize,
    /// How many brackets or `$(…)` it stands in. What a command changes for later ones stays inside of them.
    pub deep: usize,
    /// Its place in the line, to give it the text of a `<<` that comes later.
    number: usize,
}

struct Reader<'a> {
    text: &'a [char],
    at: usize,
    /// Commands found inside of `$(…)` and backticks.
    inner: Vec<Plain>,
    deep: usize,
}

const MOST_DEEP: usize = 8;

/// All plain commands, in the order in which they stand there. Those inside of `$(…)` come before the one that uses them.
pub fn split(text: &str) -> Vec<Plain> {
    split_in(text, 0)
}

fn split_in(text: &str, deep: usize) -> Vec<Plain> {
    if deep > MOST_DEEP {
        return vec![];
    }
    let text: Vec<char> = text.replace("\\\n", " ").replace("\r\n", "\n").chars().collect();
    Reader { text: &text, at: 0, inner: vec![], deep }.all()
}

impl Reader<'_> {
    fn peek(&self, more: usize) -> Option<char> {
        self.text.get(self.at + more).copied()
    }
    fn starts(&self, what: &str) -> bool {
        what.chars().enumerate().all(|(i, c)| self.peek(i) == Some(c))
    }

    fn all(&mut self) -> Vec<Plain> {
        let mut done: Vec<Plain> = vec![];
        let mut now = Plain { deep: self.deep, ..Plain::default() };
        let mut brackets = 0;
        // Where the text of a `<<` begins is only known at the end of the line.
        // It belongs to the command that asked for it, which may have ended before the line did: `psql <<EOF | tee log`.
        let mut waiting: Vec<(String, bool, bool, usize)> = vec![];
        // Where each bracket began, and how many commands stood in the one that has just ended.
        let (mut open, mut closed): (Vec<usize>, usize) = (vec![], 0);
        let end = |now: &mut Plain, done: &mut Vec<Plain>, inner: &mut Vec<Plain>, piped: bool, deep: usize| {
            done.extend(inner.drain(..).map(|p| Plain { number: usize::MAX, ..p }));
            let next = Plain { piped, deep, number: now.number + 1, ..Plain::default() };
            let one = std::mem::replace(now, next);
            if !one.words.is_empty() || !one.set.is_empty() || !one.output_files.is_empty() {
                done.push(one);
            }
        };
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' => self.at += 1,
                '\n' => {
                    self.at += 1;
                    for (mark, tabs, plain, asked) in waiting.drain(..) {
                        let text = self.until_line(&mark, tabs);
                        if !plain {
                            let nested = inside(&text, self.deep);
                            self.inner.extend(nested);
                        }
                        match done.iter_mut().find(|p| p.number == asked) {
                            Some(p) => (p.input, p.as_it_is) = (Some(text), plain),
                            None => (now.input, now.as_it_is) = (Some(text), plain),
                        }
                    }
                    end(&mut now, &mut done, &mut self.inner, false, self.deep + brackets);
                }
                '#' => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                ';' | '&' | '|' => {
                    let pipe = c == '|' && self.peek(1) != Some('|');
                    if c == '&' && self.peek(1) == Some('>') {
                        self.at += 2;
                        self.redirect_to(&mut now);
                        continue;
                    }
                    while self.peek(0).is_some_and(|c| ";&|".contains(c)) {
                        self.at += 1;
                    }
                    // A pipe right behind a bracket takes what all of them print.
                    let from = if now.words.is_empty() && now.set.is_empty() { closed } else { 1 };
                    end(&mut now, &mut done, &mut self.inner, pipe, self.deep + brackets);
                    now.from = if pipe { from.max(1) } else { 0 };
                    closed = 0;
                }
                '(' => {
                    self.at += 1;
                    let (piped, from) = (now.piped && now.words.is_empty(), now.from);
                    end(&mut now, &mut done, &mut self.inner, piped, self.deep + brackets + 1);
                    now.from = from;
                    open.push(done.len());
                    brackets += 1;
                    now.deep = self.deep + brackets;
                }
                ')' => {
                    self.at += 1;
                    brackets = brackets.saturating_sub(1);
                    end(&mut now, &mut done, &mut self.inner, false, self.deep + brackets);
                    closed = done.len() - open.pop().unwrap_or(done.len()).min(done.len());
                }
                '<' if self.starts("<<<") => {
                    self.at += 3;
                    self.blanks();
                    now.input = Some(self.word().0);
                }
                '<' if self.starts("<<") => {
                    self.at += 2;
                    let tabs = self.peek(0) == Some('-');
                    self.at += usize::from(tabs);
                    self.blanks();
                    let (mark, quoted) = self.mark();
                    waiting.push((mark, tabs, quoted, now.number));
                }
                '<' if self.starts("<(") => {
                    self.at += 1;
                    let text = self.bracket();
                    let commands = split_in(&text, self.deep + 1);
                    now.words.push(printed(&text, &commands));
                    self.inner.extend(commands);
                }
                '<' => {
                    self.at += 1;
                    self.blanks();
                    now.input_file = Some(self.word().0);
                }
                '>' => {
                    self.at += 1;
                    self.redirect_to(&mut now);
                }
                c if c.is_ascii_digit() && self.number_before_redirect() => {
                    while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                        self.at += 1;
                    }
                    self.at += 1;
                    self.redirect_to(&mut now);
                }
                _ => {
                    let (word, quoted) = self.word();
                    // `NAME+=more` keeps its sign, so that whoever reads it can add to what is there.
                    let assigns = word.split_once('=').filter(|(n, _)| {
                        let n = n.strip_suffix('+').unwrap_or(n);
                        !n.is_empty()
                            && !n.starts_with(|c: char| c.is_ascii_digit())
                            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    });
                    match assigns {
                        Some((name, value)) if now.words.is_empty() => now.set.push((name.into(), value.into())),
                        _ if now.words.is_empty() && !quoted && word == "{" => open.push(done.len()),
                        _ if now.words.is_empty() && !quoted && word == "}" => {
                            closed = done.len() - open.pop().unwrap_or(done.len()).min(done.len());
                        }
                        // `function name {`
                        _ if now.words.is_empty() && !quoted && word == "function" => {
                            self.blanks();
                            self.word();
                            self.at += if self.starts("()") { 2 } else { 0 };
                        }
                        // Words that only give structure to a script.
                        _ if now.words.is_empty() && !quoted && KEYWORDS.contains(&word.as_str()) => {}
                        _ => now.words.push(word),
                    }
                }
            }
        }
        // A `<<` whose text never came.
        end(&mut now, &mut done, &mut self.inner, false, self.deep);
        done
    }

    fn number_before_redirect(&self) -> bool {
        let mut i = 0;
        while self.peek(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        matches!(self.peek(i), Some('>' | '<')) && (self.at == 0 || " \t".contains(self.text[self.at - 1]))
    }

    fn blanks(&mut self) {
        while self.peek(0).is_some_and(|c| c == ' ' || c == '\t') {
            self.at += 1;
        }
    }

    fn redirect_to(&mut self, now: &mut Plain) {
        let adds = self.peek(0) == Some('>');
        while self.peek(0).is_some_and(|c| ">|".contains(c)) {
            self.at += 1;
        }
        if self.peek(0) == Some('&') {
            self.at += 1;
            self.word();
            return;
        }
        self.blanks();
        let file = self.word().0;
        if adds {
            now.added_to.push(file.clone());
        }
        now.output_files.push(file);
    }

    /// The mark behind `<<`. A shell takes it as it stands there, and fills nothing in.
    fn mark(&mut self) -> (String, bool) {
        let (mut mark, mut quoted) = (String::new(), false);
        while let Some(c) = self.peek(0).filter(|c| !" \t\n;&|<>()".contains(*c)) {
            self.at += 1;
            match c {
                '\'' | '"' | '\\' => quoted = true,
                c => mark.push(c),
            }
        }
        (mark, quoted)
    }

    fn until_line(&mut self, mark: &str, tabs: bool) -> String {
        let mut text = String::new();
        while self.at < self.text.len() {
            let start = self.at;
            while self.peek(0).is_some_and(|c| c != '\n') {
                self.at += 1;
            }
            let line: String = self.text[start..self.at].iter().collect();
            self.at += 1;
            let line = if tabs { line.trim_start_matches('\t') } else { &line };
            if line == mark {
                break;
            }
            text.push_str(line);
            text.push('\n');
        }
        self.at = self.at.min(self.text.len());
        text
    }

    /// What stands between brackets, with the place after them.
    fn bracket(&mut self) -> String {
        let (mut deep, mut quote, start) = (0, None, self.at + 1);
        let mut waiting: Vec<(String, bool)> = vec![];
        while let Some(c) = self.peek(0) {
            // The text of a `<<` is no part of the shell's own language. An apostrophe in it opens nothing.
            if quote.is_none() && self.starts("<<") && !self.starts("<<<") {
                self.at += 2;
                let tabs = self.peek(0) == Some('-');
                self.at += usize::from(tabs);
                self.blanks();
                waiting.push((self.mark().0, tabs));
                continue;
            }
            if quote.is_none() && c == '\n' && !waiting.is_empty() {
                self.at += 1;
                for (mark, tabs) in waiting.drain(..) {
                    self.until_line(&mark, tabs);
                }
                continue;
            }
            match (quote, c) {
                (Some('\''), '\'') | (Some('"'), '"') => quote = None,
                (Some('\''), _) => {}
                (_, '\\') => self.at += 1,
                (Some(_), _) => {}
                (None, '\'' | '"') => quote = Some(c),
                (None, '(') => deep += 1,
                (None, ')') => deep -= 1,
                _ => {}
            }
            self.at += 1;
            if deep == 0 {
                break;
            }
        }
        self.at = self.at.min(self.text.len());
        let end = self.at.saturating_sub(1).max(start.min(self.text.len()));
        self.text[start.min(self.text.len())..end].iter().collect()
    }

    /// One word without its quotes, and whether it had any. Variables stay as they are.
    fn word(&mut self) -> (String, bool) {
        let (mut word, mut quoted) = (String::new(), false);
        while let Some(c) = self.peek(0) {
            match c {
                '\'' => {
                    quoted = true;
                    self.at += 1;
                    while let Some(c) = self.peek(0) {
                        self.at += 1;
                        if c == '\'' {
                            break;
                        }
                        // A dollar in single quotes is just a dollar, but here it must not look like a variable that is known.
                        word.push(c);
                    }
                }
                '"' => {
                    quoted = true;
                    self.at += 1;
                    while let Some(c) = self.peek(0) {
                        match c {
                            '"' => {
                                self.at += 1;
                                break;
                            }
                            '\\' if self.peek(1).is_some_and(|c| "\"\\$`\n".contains(c)) => {
                                word.push(self.peek(1).unwrap());
                                self.at += 2;
                            }
                            '$' | '`' => self.dollar(&mut word),
                            c => {
                                word.push(c);
                                self.at += 1;
                            }
                        }
                    }
                }
                '\\' => {
                    if let Some(c) = self.peek(1) {
                        word.push(c);
                    }
                    self.at += 2;
                }
                '$' if self.peek(1) == Some('\'') => {
                    quoted = true;
                    self.at += 2;
                    while let Some(c) = self.peek(0) {
                        self.at += 1;
                        match c {
                            '\'' => break,
                            '\\' => {
                                let next = self.peek(0).unwrap_or('\\');
                                self.at += 1;
                                word.push(match next {
                                    'n' => '\n',
                                    't' => '\t',
                                    'r' => '\r',
                                    other => other,
                                });
                            }
                            c => word.push(c),
                        }
                    }
                }
                '$' | '`' => self.dollar(&mut word),
                c if " \t\n;&|()<>".contains(c) => break,
                c => {
                    word.push(c);
                    self.at += 1;
                }
            }
        }
        self.at = self.at.min(self.text.len());
        (word, quoted)
    }

    fn dollar(&mut self, word: &mut String) {
        if self.peek(0) == Some('`') {
            self.at += 1;
            let start = self.at;
            while self.peek(0).is_some_and(|c| c != '`') {
                self.at += 1;
            }
            let text: String = self.text[start..self.at].iter().collect();
            self.at = (self.at + 1).min(self.text.len());
            self.inner.extend(split_in(&text, self.deep + 1));
            word.push_str("$(…)");
        } else if self.peek(1) == Some('(') {
            self.at += 1;
            let text = self.bracket();
            let commands = split_in(&text, self.deep + 1);
            word.push_str(&printed(&text, &commands));
            self.inner.extend(commands);
        } else {
            word.push('$');
            self.at += 1;
            if self.peek(0) == Some('{') {
                while let Some(c) = self.peek(0) {
                    word.push(c);
                    self.at += 1;
                    if c == '}' {
                        break;
                    }
                }
            }
        }
    }
}

/// What stands for the output of commands in `$(…)`. `$(cat <<'EOF' … EOF)` is a way to write a text, and that can be known. The text of
/// `$(cat file)` is read later, and `$(grep NAME .env)` brings the settings of a file, or one of them. Everything else can't be seen.
fn printed(text: &str, commands: &[Plain]) -> String {
    let is_env = |w: &&String| w.rsplit('/').next().is_some_and(|n| n.starts_with(".env") || n.ends_with(".env"));
    let words = || commands.iter().flat_map(|c| c.words.iter().skip(1).chain(&c.input_file));
    if let Some(file) = words().find(is_env) {
        let name = |w: &String| {
            let names = w.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            names
                .into_iter()
                .find(|n| n.len() > 3 && n.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
                .map(String::from)
        };
        return match words().find_map(name) {
            Some(name) => format!("$(env {file} {name})"),
            None => format!("$(env {file})"),
        };
    }
    match commands {
        [one] if one.words == ["cat"] && one.input.is_some() => one.input.as_deref().unwrap().trim_end().to_string(),
        [one] if one.words.len() == 2 && one.words[0] == "cat" => format!("$(cat {})", one.words[1]),
        [one] if one.words == ["git", "rev-parse", "--show-toplevel"] => "$(top)".to_string(),
        _ if let Some(file) = text.trim().strip_prefix('<') => format!("$(cat {})", file.trim()),
        _ => "$(…)".to_string(),
    }
}

/// The commands inside of `$(…)` in a text that a shell fills in.
fn inside(text: &str, deep: usize) -> Vec<Plain> {
    let text: Vec<char> = text.chars().collect();
    let mut r = Reader { text: &text, at: 0, inner: vec![], deep };
    let mut word = String::new();
    while let Some(c) = r.peek(0) {
        if c == '$' || c == '`' { r.dollar(&mut word) } else { r.at += 1 }
    }
    r.inner
}

const KEYWORDS: [&str; 17] =
    ["if", "then", "else", "elif", "fi", "while", "until", "do", "done", "{", "}", "!", "time", "case", "esac", "in", "function"];

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Vec<String>> {
        split(text).into_iter().map(|p| p.words).collect()
    }
    fn want(all: &[&[&str]]) -> Vec<Vec<String>> {
        all.iter().map(|w| w.iter().map(|s| s.to_string()).collect()).collect()
    }

    #[test]
    fn plain_commands_are_found() {
        assert_eq!(
            words("a b && c 'd e' | f \"g h\"; i & j || k"),
            want(&[&["a", "b"], &["c", "d e"], &["f", "g h"], &["i"], &["j"], &["k"]])
        );
        assert_eq!(words("(cd x; a) # not this; b\nc"), want(&[&["cd", "x"], &["a"], &["c"]]));
        assert_eq!(words("if true; then a; fi"), want(&[&["true"], &["a"]]));
        assert_eq!(words("echo $(a b) `c`"), want(&[&["a", "b"], &["c"], &["echo", "$(…)", "$(…)"]]));
        assert_eq!(words("a \"$(b \"c d\")\""), want(&[&["b", "c d"], &["a", "$(…)"]]));
        assert_eq!(words("a \\\n b"), want(&[&["a", "b"]]));
        assert_eq!(words("a 2>&1 >out 2>/dev/null b"), want(&[&["a", "b"]]));
        assert_eq!(words("a b\\ c d\\;e"), want(&[&["a", "b c", "d;e"]]));
    }

    #[test]
    fn what_surrounds_a_command_is_kept() {
        let one = |t: &str| split(t).pop().unwrap();
        assert_eq!(one("A=1 B='x y' run").set, [("A".into(), "1".into()), ("B".into(), "x y".to_string())]);
        assert_eq!(one("psql <<EOF\nDROP TABLE x;\nEOF\n").input.as_deref(), Some("DROP TABLE x;\n"));
        assert_eq!(one("psql <<'EOF' -d a\nDROP TABLE x;\nEOF").words, ["psql", "-d", "a"]);
        let both = split("psql <<EOF | tee log\nDROP TABLE x;\nEOF\nls");
        assert_eq!((both[0].input.as_deref(), both[1].input.as_deref(), both.len()), (Some("DROP TABLE x;\n"), None, 3));
        assert_eq!(one("psql <<< \"DROP TABLE x\"").input.as_deref(), Some("DROP TABLE x"));
        assert_eq!(one("psql < x.sql").input_file.as_deref(), Some("x.sql"));
        assert_eq!(one("echo a > b.txt").output_files, ["b.txt"]);
        assert!(one("echo a | psql").piped && !one("echo a; psql").piped);
        assert_eq!(one("psql -c \"$(cat <<'EOF'\nDROP TABLE x\nEOF\n)\"").words[2], "DROP TABLE x");
        assert_eq!(one("psql \"$DATABASE_URL\"").words[1], "$DATABASE_URL");
    }

    /// Whatever an agent types, the guard has to answer.
    #[test]
    fn strange_text_never_crashes_or_hangs() {
        let odd = [
            "'", "\"", "$(", "`", "<<", "<<EOF", "<<<", "\\", "${", ")", "((", "&>", ">|", "2>", "\n", "é", "$", "#", "<(", "$'", "{",
            "A=", "|&", ";;", "\u{0}",
        ];
        for a in odd {
            for b in odd {
                for c in odd {
                    split(&format!("{a}{b}{c}"));
                    split(&format!("x {a} y{b} z{c}\nw"));
                }
            }
        }
        split(&"$(".repeat(5000));
        split(&"(".repeat(5000));
    }
}
