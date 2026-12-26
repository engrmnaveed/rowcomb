//! One row as one line of bytes: values with tabs between them, as PostgreSQL's `COPY` writes them.
//!
//! `\N` is NULL, and a backslash stands in front of what would end a value or a line. So every row is exactly one line, and two rows are
//! equal exactly when their lines are.

/// Writes a value at the end of a line. This runs for every value of every row, so nothing is copied twice.
pub fn push(line: &mut Vec<u8>, value: &[u8]) {
    let odd = |b: &u8| matches!(b, b'\\' | 8..=13);
    if !value.iter().any(odd) {
        return line.extend_from_slice(value);
    }
    for b in value {
        match b {
            b'\\' => line.extend_from_slice(b"\\\\"),
            b'\t' => line.extend_from_slice(b"\\t"),
            b'\n' => line.extend_from_slice(b"\\n"),
            b'\r' => line.extend_from_slice(b"\\r"),
            8 => line.extend_from_slice(b"\\b"),
            11 => line.extend_from_slice(b"\\v"),
            12 => line.extend_from_slice(b"\\f"),
            b => line.push(*b),
        }
    }
}

/// Writes values as a line, without the end of the line.
pub fn join<'a>(values: impl IntoIterator<Item = Option<&'a [u8]>>) -> Vec<u8> {
    let mut line = vec![];
    for (i, v) in values.into_iter().enumerate() {
        if i > 0 {
            line.push(b'\t');
        }
        match v {
            None => line.extend_from_slice(b"\\N"),
            Some(v) => push(&mut line, v),
        }
    }
    line
}

/// The values of a line, as bytes.
pub fn split(line: &[u8]) -> Vec<Option<Vec<u8>>> {
    line.split(|b| *b == b'\t')
        .map(|v| {
            if v == b"\\N" {
                return None;
            }
            let (mut out, mut from) = (Vec::with_capacity(v.len()), v.iter());
            while let Some(b) = from.next() {
                out.push(match b {
                    b'\\' => match from.next() {
                        Some(b't') => b'\t',
                        Some(b'n') => b'\n',
                        Some(b'r') => b'\r',
                        Some(b'b') => 8,
                        Some(b'v') => 11,
                        Some(b'f') => 12,
                        Some(b) => *b,
                        None => b'\\',
                    },
                    b => *b,
                });
            }
            Some(out)
        })
        .collect()
}

/// The values of a line for people.
pub fn texts(line: &[u8]) -> Vec<Option<String>> {
    split(line).into_iter().map(|v| v.map(|v| String::from_utf8_lossy(&v).into_owned())).collect()
}

/// A line with only some of the values, in the given order.
pub fn pick(line: &[u8], which: &[usize]) -> Vec<u8> {
    // Most keys are the first column or two.
    if which.iter().enumerate().all(|(i, w)| i == *w) && !which.is_empty() {
        let end = line.iter().enumerate().filter(|b| *b.1 == b'\t').nth(which.len() - 1).map_or(line.len(), |b| b.0);
        return line[..end].to_vec();
    }
    let all: Vec<&[u8]> = line.split(|b| *b == b'\t').collect();
    which.iter().map(|i| all.get(*i).copied().unwrap_or(b"\\N")).collect::<Vec<_>>().join(&b'\t')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatever_a_value_holds_comes_back() {
        let odd: [Option<&[u8]>; 7] =
            [None, Some(b""), Some(b"\\N"), Some(b"a\tb\nc\r\\"), Some(b"\\"), Some(&[8, 11, 12, 0, 255]), Some("Äpfel 🍎".as_bytes())];
        let line = join(odd);
        assert!(!line.contains(&b'\n'));
        assert_eq!(split(&line).iter().map(|v| v.as_deref()).collect::<Vec<_>>(), odd);
        for which in [vec![0], vec![0, 1], vec![0, 1, 2, 3, 4, 5, 6], vec![1], vec![2, 1], vec![3, 4]] {
            assert_eq!(
                split(&pick(&line, &which)).iter().map(|v| v.as_deref()).collect::<Vec<_>>(),
                which.iter().map(|i| odd[*i]).collect::<Vec<_>>()
            );
        }
        assert_eq!(split(&pick(&line, &[6, 0])), [Some("Äpfel 🍎".as_bytes().to_vec()), None]);
    }
}
