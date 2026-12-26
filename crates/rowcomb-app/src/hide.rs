//! Takes passwords out of commands before anybody keeps or shows them.
//!
//! There is no complete list of the ways to write one, so this rather hides too much. What it can't know is a password that stands
//! somewhere without a word that says so.

/// Ends a value that has no quotes.
const ENDS: [char; 8] = ['\'', '"', ';', ')', '&', '|', '`', ','];

/// A command without the passwords in it.
pub fn without_passwords(command: &str) -> String {
    let urls = in_addresses(command);
    let lower = urls.to_ascii_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| lower.contains(n));
    let (mysql, mongo, redis) = (has(&["mysql", "maria", "mycli"]), has(&["mongo"]), has(&["redis", "valkey", "keydb"]));
    let microsoft = has(&["sqlcmd", "bcp", "mssql"]);
    let web = has(&["curl", "wget", "http"]);

    let mut out = String::new();
    let mut at = 0;
    while at < urls.len() {
        let rest = &urls[at..];
        let c = rest.chars().next().unwrap();
        let before = urls[..at].chars().next_back();
        let begins = before.is_none_or(|b| !b.is_alphanumeric() && b != '_' && b != '-');
        if !begins || !(c.is_alphanumeric() || c == '_' || c == '-' || c == '>') {
            out.push(c);
            at += c.len_utf8();
            continue;
        }
        let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').unwrap_or(rest.len());
        // `ACL SETUSER ann >password`
        if c == '>' {
            out.push('>');
            at += 1;
            if lower.contains("setuser") && !rest[1..].starts_with([' ', '>', '&']) {
                at = hide(&urls, at, &mut out);
            }
            continue;
        }
        let word = &rest[..end];
        let short = word.starts_with('-') && !word.starts_with("--");
        // `-ps3cret`, all in one word.
        let quoted = rest[end..].starts_with(['\'', '"', '$', '\\']);
        if mysql && word.starts_with("-p") && (word.len() > 2 || quoted) {
            out += "-p";
            at = hide(&urls, at + 2, &mut out);
            continue;
        }
        out += word;
        at += end;
        let name = word.trim_start_matches('-').to_ascii_lowercase();
        let after = &urls[at..];
        let gap = after.len() - after.trim_start().len();
        let next = after.trim_start().chars().next();
        let alone = short && (mongo && word == "-p" || redis && word == "-a" || microsoft && word == "-P");
        if alone && gap > 0 {
            out += &after[..gap];
            at = hide(&urls, at + gap, &mut out);
        } else if web && (word == "-u" || word == "--user") && gap > 0 {
            // `-u name:password`
            out += &after[..gap];
            at += gap;
            let value = &urls[at..];
            let stop = value.find(char::is_whitespace).unwrap_or(value.len());
            if let Some(i) = value[..stop].find(':') {
                out += &value[..=i];
                at = hide(&urls, at + i + 1, &mut out);
            }
        } else if name == "authorization" {
            let stop = after.find(['\'', '"', '\n']).unwrap_or(after.len());
            out += ": …";
            at += stop;
        } else if name == "identified" {
            // `identified by '…'`, `identified with something as '…'`
            let stop = after.find([';', '\n']).unwrap_or(after.len());
            let quote = after[..stop].find(['\'', '"']);
            let by = after[..stop].to_ascii_lowercase().find(" by ").map(|i| i + 4);
            if let Some(i) = quote.or(by) {
                out += &after[..i];
                at = hide(&urls, at + i, &mut out);
            }
        } else if says_secret(&name) {
            // `"password": "…"`
            let named = after.strip_prefix(['"', '\'']).is_some_and(|a| a.trim_start().starts_with(':')).then_some(':');
            let sign = next.filter(|c| ['=', ':', '('].contains(c)).or(named);
            let quoted = next.filter(|c| ['\'', '"', '$', '\\'].contains(c));
            if let Some(sign) = sign {
                let i = after.find(sign).unwrap() + sign.len_utf8();
                // `password= x` in a shell is an empty password, and `password = x` in an address is `x`.
                let far = after[i..].trim_start_matches(['=', ' ']);
                let i = if gap > 0 || sign != '=' || far.starts_with(['\'', '"', '\\']) { after.len() - far.len() } else { i };
                out += &after[..i];
                at += i;
                // In `password = password('…')`, only the inner one holds it.
                let far = urls[at..].trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
                if !(far.len() < urls[at..].len() && far.starts_with("('")) {
                    at = hide(&urls, at, &mut out);
                }
            } else if gap > 0 && (quoted.is_some() || word.starts_with("--") && next.is_some_and(|c| c != '-')) {
                out += &after[..gap];
                at = hide(&urls, at + gap, &mut out);
            } else if redis && ["auth", "requirepass", "masterauth"].contains(&name.as_str()) && gap > 0 {
                // `AUTH password` or `AUTH name password`
                let stop = after.find(['\n', '|', ';', '&', '"', '\'']).unwrap_or(after.len());
                out += " …";
                at += stop;
            } else if after.to_ascii_lowercase().starts_with(" for ")
                && let Some(i) = after.find('=')
            {
                // `set password for ann = '…'`
                let i = i + 1 + after[i + 1..].len() - after[i + 1..].trim_start().len();
                out += &after[..i];
                at = hide(&urls, at + i, &mut out);
            }
        }
    }
    out
}

/// Whether what stands behind this name is nobody's business.
fn says_secret(name: &str) -> bool {
    let has = ["password", "passwd", "passphrase", "pwd", "requirepass", "masterauth", "secret", "token", "credential", "apikey"];
    let ends = ["_pass", "-pass", "_auth", "-auth", "_key", "-key"];
    has.iter().any(|h| name.contains(h)) || ends.iter().any(|e| name.ends_with(e)) || name == "pass" || name == "auth"
}

/// Writes `…` in place of the value that begins here, and says where it ends.
fn hide(text: &str, from: usize, out: &mut String) -> usize {
    let rest = &text[from..];
    // Quotes inside of quotes have a backslash in front.
    let skip = rest.len() - rest.trim_start_matches('\\').len();
    let value = &rest[skip..];
    if value.is_empty() {
        return from;
    }
    let len = match value.chars().next().unwrap() {
        q @ ('\'' | '"') => {
            let (mut end, mut all) = (value.len(), value.char_indices().skip(1).peekable());
            while let Some((i, c)) = all.next() {
                // `\'` and `''` don't end it.
                if c == '\\' && skip == 0 || c == q && all.peek().is_some_and(|n| n.1 == q) {
                    all.next();
                } else if c == q {
                    end = i + 1;
                    break;
                }
            }
            end
        }
        // `$$…$$`
        '$' if value.starts_with("$$") => value[2..].find("$$").map_or(value.len(), |i| i + 4),
        _ => value.find(|c: char| c.is_whitespace() || ENDS.contains(&c)).unwrap_or(value.len()),
    };
    out.push('…');
    from + skip + len
}

/// `scheme://name:password@host`. The last `@` counts, because a password can hold every other sign.
fn in_addresses(command: &str) -> String {
    let (mut out, mut rest) = (String::new(), command);
    while let Some((front, after)) = rest.split_once("://") {
        out += front;
        out += "://";
        let end = after.find(|c: char| c.is_whitespace() || c == '\'' || c == '"').unwrap_or(after.len());
        let (url, more) = after.split_at(end);
        match url.rsplit_once('@') {
            Some((who, host)) if who.contains(':') => out += &format!("{}:…@{host}", who.split(':').next().unwrap_or("")),
            _ => out += url,
        }
        rest = more;
    }
    out + rest
}

/// Only the program and its first words, such as `npx prisma migrate reset`. For places that agents can read.
pub fn in_short(command: &str) -> String {
    let plain = |w: &&str| w.chars().all(|c| c.is_alphabetic() || ":./-_".contains(c)) && !w.starts_with('-');
    let words = command.split_whitespace().skip_while(|w| w.contains('=')).take_while(plain).take(4);
    let words: Vec<&str> = words.collect();
    if words.is_empty() { "a command".into() } else { words.join(" ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_password_stays() {
        for c in [
            "psql postgres://ann:s3cret@db.orchard.example/orchard -c 'drop table trees'",
            "psql 'postgres://ann:s3/cr@s3cret@db.orchard.example/orchard'",
            "PGPASSWORD=s3cret psql -h db.orchard.example",
            "PGPASSWORD='s3cret two s3cret' psql",
            "export REDISCLI_AUTH=s3cret; redis-cli flushall",
            "MYSQL_PWD=s3cret mysql orchard",
            "mysql -u ann -ps3cret orchard -e 'drop table trees'",
            "mysql -u ann -p's3cret' orchard",
            "docker compose exec db mysql -uroot -ps3cret orchard",
            "mysql --password=s3cret orchard",
            "mysqladmin --password s3cret drop orchard",
            "redis-cli -a s3cret flushall",
            "redis-cli --pass s3cret flushall",
            "redis-cli --user ann --pass \"s3cret\" flushall",
            "redis-cli AUTH s3cret",
            "redis-cli AUTH ann s3cret",
            "redis-cli config set requirepass s3cret",
            "redis-cli ACL SETUSER ann on >s3cret ~* +@all",
            "sqlcmd -S db.orchard.example -U sa -P s3cret -Q 'drop table trees'",
            "mongosh db.orchard.example/orchard -u ann -p s3cret --eval 'db.dropDatabase()'",
            "mongosh --username ann --password s3cret",
            "psql -c \"alter user ann password 's3cret'\"",
            "psql -c \"alter role ann with encrypted password 's3''s3cret'\"",
            "psql -c 'alter role ann password $$s3cret$$'",
            "psql -c \"create user ann with password \\\"s3cret\\\"\"",
            "mysql -e \"create user ann identified by 's3cret'\"",
            "mysql -e \"alter user ann identified with caching_sha2_password by 's3cret'\"",
            "mysql -e \"set password for 'ann'@'%' = 's3cret'\"",
            "mysql -e \"set password = password('s3cret')\"",
            "psql 'host=db.orchard.example user=ann password=s3cret dbname=orchard'",
            "psql \"host=db.orchard.example password = 's3cret' dbname=orchard\"",
            "curl -u ann:s3cret https://orchard.example/reset",
            "curl -H 'Authorization: Bearer s3cret' https://orchard.example",
            "ORCHARD_API_KEY=s3cret npx prisma migrate reset",
            "TURSO_AUTH_TOKEN=s3cret turso db shell",
            "{\"password\": \"s3cret\"}",
        ] {
            let said = without_passwords(c);
            assert!(!said.contains("s3"), "{c}\n{said}");
            assert!(said.contains('…'), "{c}\n{said}");
            assert!(!in_short(c).contains("s3"), "{c}\n{}", in_short(c));
        }
    }

    /// It sees every command, whatever is in it.
    #[test]
    fn nothing_makes_it_fall_over() {
        let parts = [
            "password",
            "=",
            " ",
            "'",
            "\"",
            "\\",
            "İ",
            "é🍎",
            "identified",
            " by ",
            "$$",
            "-p",
            "mysql",
            "://",
            "@",
            ":",
            "(",
            ">",
            "setuser",
            "auth",
            "redis",
            " for ",
            "authorization",
            "-u",
            "curl",
            "\n",
            "--",
            ";",
            "x",
        ];
        let mut dice = 7u64;
        for _ in 0..200_000 {
            let mut text = String::new();
            for _ in 0..8 {
                dice = dice.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text += parts[(dice >> 33) as usize % parts.len()];
            }
            without_passwords(&text);
            in_short(&text);
        }
    }

    #[test]
    fn everything_else_stays() {
        for c in [
            "psql -h db.orchard.example -p 5433 orchard -c 'drop table trees'",
            "npx prisma migrate reset --force",
            "psql -c \"select * from passes where id = 5 and kind = 'Apple'\" > out.txt",
            "mkdir -p data && sqlite3 dev.db 'delete from trees'",
            "redis-cli -n 3 flushdb",
            "echo ünïcödé | psql",
            "mysql -u ann -p orchard",
        ] {
            assert_eq!(without_passwords(c), c);
        }
        assert_eq!(in_short("RAILS_ENV=test bin/rails db:reset --trace"), "bin/rails db:reset");
        assert_eq!(in_short("psql $DATABASE_URL -c 'drop table trees'"), "psql");
        assert_eq!(in_short("NAME=1"), "a command");
    }
}
