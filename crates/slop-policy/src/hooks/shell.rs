use regex::Regex;
use std::str::Chars;

const MAX_DEPTH: usize = 32;
const MAX_COMMANDS: usize = 4096;

// The first line of a call that writes a quoted text to a file or mails it. Neither program runs the text.
const TEXT: &str = r#"^(?:cat >>? ?[\w./~-]+|(?:slop|ikarus) mail send(?: [\w./:-]+| '[^'\\]*'| "[^"$`\\]*")+) <<'(\w+)'$"#;

pub(super) fn commands(text: &str) -> Option<Vec<String>> {
    let source = without_text(text).unwrap_or(text).replace("\\\n", "");
    let mut found = Vec::new();
    scan_variants(&source, 0, &mut found)?;
    Some(found)
}

// The first line alone when the text is all that follows. Any other form is scanned as a whole.
fn without_text(text: &str) -> Option<&str> {
    let (first, body) = text.split_once('\n')?;
    let end = Regex::new(TEXT).ok()?.captures(first)?.get(1)?.as_str();
    let mut lines = body.split('\n');
    lines.find(|line| *line == end)?;
    (lines.all(str::is_empty) && !body.contains('\0')).then_some(first)
}

// Like memory_guard._read, also check individual lines and treat case patterns
// as separators. A closing parenthesis in a pattern can end a substitution early.
fn scan_variants(text: &str, depth: usize, found: &mut Vec<String>) -> Option<()> {
    let multiline = text.contains('\n');
    let parts = std::iter::once(text).chain(text.split('\n').filter(|_| multiline));
    for part in parts.clone() {
        scan(&mut part.chars(), None, depth, found)?;
    }
    for part in parts.filter(|s| s.contains(['(', ')'])) {
        scan(
            &mut part.replace(['(', ')'], ";").chars(),
            None,
            depth,
            found,
        )?;
    }
    Some(())
}

#[derive(Default)]
struct Line {
    words: Vec<String>,
    word: Option<String>,
    redirect: bool,
}

impl Line {
    fn end(&mut self) {
        if let Some(word) = self.word.take()
            && !std::mem::take(&mut self.redirect)
        {
            self.words.push(word);
        }
    }

    fn finish(&mut self, depth: usize, found: &mut Vec<String>) -> Option<()> {
        self.end();
        let words = std::mem::take(&mut self.words);
        self.redirect = false;
        let mut words = words.as_slice();
        while let Some((head, tail)) = words.split_first() {
            if !matches!(
                head.as_str(),
                "env"
                    | "if"
                    | "then"
                    | "else"
                    | "elif"
                    | "do"
                    | "while"
                    | "until"
                    | "time"
                    | "!"
                    | "{"
            ) && !head.split_once('=').is_some_and(|(key, _)| {
                !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            }) {
                break;
            }
            words = tail;
        }
        if words.is_empty() {
            return Some(());
        }
        if found.len() >= MAX_COMMANDS {
            return None;
        }
        found.push(words.join(" "));
        if let Some(i) = words.iter().position(|word| {
            matches!(
                word.rsplit('/').next(),
                Some("sh" | "bash" | "zsh" | "dash")
            )
        }) {
            let tail = &words[i + 1..];
            if tail.iter().any(|w| {
                w.strip_prefix('-')
                    .is_some_and(|s| s.contains('c') && s.bytes().all(|b| b.is_ascii_alphabetic()))
            }) {
                for arg in tail {
                    scan_variants(arg, depth + 1, found)?;
                }
            }
        }
        Some(())
    }
}

fn scan(
    input: &mut Chars<'_>,
    stop: Option<char>,
    depth: usize,
    found: &mut Vec<String>,
) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut line = Line::default();
    let mut quote = None;
    let mut ansi = false;
    while let Some(c) = input.next() {
        let next = input.clone().next();
        if quote.is_none() && Some(c) == stop {
            break;
        }
        if Some(c) == quote {
            quote = None;
            ansi = false;
            continue;
        }
        if c == '\\'
            && (quote != Some('\'') || ansi)
            && (quote != Some('"') || next.is_some_and(|n| "$`\"\\".contains(n)))
        {
            if let Some(ch) = input.next() {
                line.word.get_or_insert_default().push(ch);
            }
            continue;
        }
        if quote != Some('\'') {
            if c == '`'
                || (next == Some('(') && (c == '$' || (quote.is_none() && matches!(c, '<' | '>'))))
            {
                line.word.get_or_insert_default().push('_');
                let stop = if c == '`' {
                    '`'
                } else {
                    input.next();
                    ')'
                };
                scan(input, Some(stop), depth + 1, found)?;
                continue;
            }
            if quote.is_none() && c == '$' && matches!(next, Some('\'' | '"')) {
                ansi = next == Some('\'');
                continue;
            }
        }
        if quote.is_some() {
            line.word.get_or_insert_default().push(c);
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                line.word.get_or_insert_default();
            }
            ' ' | '\t' => line.end(),
            '<' | '>' | '&' if c != '&' || next == Some('>') => {
                if line
                    .word
                    .as_ref()
                    .is_some_and(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()))
                {
                    line.word = None;
                }
                line.end();
                line.redirect = true;
                if c == '&' {
                    input.next();
                }
                if matches!(input.clone().next(), Some('>' | '<' | '&' | '|')) {
                    input.next();
                }
            }
            '(' | ')' | '|' | '&' | ';' | '\n' => line.finish(depth, found)?,
            _ => line.word.get_or_insert_default().push(c),
        }
    }
    line.finish(depth, found)
}
