//! Options with their values, and the words that stand alone.

pub(super) struct Options {
    flags: Vec<(String, Option<String>)>,
    pub alone: Vec<String>,
}

/// `-abc` can be three options, or `-a` with the value `bc`. This says which letter takes a value, and whether that is the next word.
fn letters(word: &str, valued: &[&str]) -> (Vec<String>, Option<(String, Option<String>)>) {
    let mut plain = vec![];
    for (i, c) in word.char_indices().skip(1) {
        let one = format!("-{c}");
        if valued.contains(&one.as_str()) {
            let rest = &word[i + c.len_utf8()..];
            return (plain, Some((one, (!rest.is_empty()).then(|| rest.to_string()))));
        }
        plain.push(one);
    }
    (plain, None)
}

fn is_short(word: &str) -> bool {
    word.starts_with('-') && !word.starts_with("--") && word.len() > 2
}

impl Options {
    /// As most programs read them. `valued` are the options that take the next word.
    pub fn read(words: &[String], valued: &[&str]) -> Options {
        Options::all(words, valued, true)
    }
    /// For programs with long names behind a single dash, such as `-database`.
    pub fn plain(words: &[String], valued: &[&str]) -> Options {
        Options::all(words, valued, false)
    }

    fn all(words: &[String], valued: &[&str], short: bool) -> Options {
        let (mut flags, mut alone, mut i) = (vec![], vec![], 0);
        while i < words.len() {
            let w = &words[i];
            i += 1;
            if w == "--" {
                alone.extend(words[i..].iter().cloned());
                break;
            }
            let given = w.split_once('=').filter(|(n, _)| w.starts_with("--") || w.starts_with('-') && (!short || valued.contains(n)));
            if let Some((name, value)) = given {
                flags.push((name.to_string(), Some(value.to_string())));
            } else if valued.contains(&w.as_str()) {
                flags.push((w.clone(), words.get(i).cloned()));
                i += 1;
            } else if short && is_short(w) {
                let (plain, last) = letters(w, valued);
                flags.extend(plain.into_iter().map(|p| (p, None)));
                if let Some((name, value)) = last {
                    i += usize::from(value.is_none());
                    flags.push((name, value.or_else(|| words.get(i - 1).cloned())));
                }
            } else if w.starts_with('-') && w.len() > 1 {
                flags.push((w.clone(), None));
            } else {
                alone.push(w.clone());
            }
        }
        Options { flags, alone }
    }

    pub fn value(&self, names: &[&str]) -> Option<String> {
        self.flags.iter().rev().find(|(n, _)| names.contains(&n.as_str())).and_then(|(_, v)| v.clone())
    }
    pub fn values(&self, names: &[&str]) -> Vec<String> {
        self.flags.iter().filter(|(n, _)| names.contains(&n.as_str())).filter_map(|(_, v)| v.clone()).collect()
    }
    pub fn has(&self, names: &[&str]) -> bool {
        self.flags.iter().any(|(n, _)| names.contains(&n.as_str()))
    }
}

/// Drops options at the front, together with the values of those that take one.
pub(super) fn skip_options(words: &[String], valued: &[&str]) -> Vec<String> {
    let mut i = 0;
    while let Some(w) = words.get(i).filter(|w| w.starts_with('-') && w.len() > 1) {
        i += 1;
        if w == "--" {
            break;
        }
        let takes = valued.contains(&w.as_str()) || is_short(w) && matches!(letters(w, valued).1, Some((_, None)));
        i += usize::from(takes);
    }
    words[i.min(words.len())..].to_vec()
}
