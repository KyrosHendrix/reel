use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Language {
    Rust,
    JavaScript,
    Css,
    Html,
    PowerShell,
    Toml,
    Python,
    Shell,
}

#[derive(Debug, PartialEq, Eq)]
struct Violation {
    line: usize,
    column: usize,
    kind: &'static str,
}

struct Cursor<'a> {
    chars: &'a [char],
    index: usize,
    line: usize,
    column: usize,
}

impl<'a> Cursor<'a> {
    fn new(chars: &'a [char], line: usize, column: usize) -> Self {
        Self {
            chars,
            index: 0,
            line,
            column,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.index).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.index + offset).copied()
    }

    fn starts_with(&self, needle: &str) -> bool {
        needle
            .chars()
            .enumerate()
            .all(|(offset, expected)| self.peek_at(offset) == Some(expected))
    }

    fn starts_with_ascii_ignore_case(&self, needle: &str) -> bool {
        needle.chars().enumerate().all(|(offset, expected)| {
            self.peek_at(offset)
                .is_some_and(|actual| actual.eq_ignore_ascii_case(&expected))
        })
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.index += 1;
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn bump_n(&mut self, count: usize) {
        for _ in 0..count {
            self.bump();
        }
    }

    fn skip_line(&mut self) {
        while let Some(ch) = self.bump() {
            if ch == '\n' {
                break;
            }
        }
    }

    fn save(&self) -> (usize, usize, usize) {
        (self.index, self.line, self.column)
    }

    fn restore(&mut self, state: (usize, usize, usize)) {
        self.index = state.0;
        self.line = state.1;
        self.column = state.2;
    }
}

fn language_for_path(path: &Path) -> Option<Language> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some(Language::Rust),
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Language::JavaScript),
        "css" => Some(Language::Css),
        "html" | "htm" | "svg" => Some(Language::Html),
        "ps1" | "psm1" | "psd1" => Some(Language::PowerShell),
        "toml" => Some(Language::Toml),
        "py" => Some(Language::Python),
        "sh" | "bash" | "zsh" => Some(Language::Shell),
        _ => None,
    }
}

fn scan_source(source: &str, language: Language) -> Vec<Violation> {
    let chars: Vec<char> = source.chars().collect();
    scan_chars(&chars, language, 1, 1)
}

fn scan_chars(chars: &[char], language: Language, line: usize, column: usize) -> Vec<Violation> {
    match language {
        Language::Rust => scan_rust(chars, line, column),
        Language::JavaScript => scan_js(chars, line, column),
        Language::Css => scan_css(chars, line, column),
        Language::Html => scan_html(chars, line, column),
        Language::PowerShell => scan_powershell(chars, line, column),
        Language::Toml => scan_toml(chars, line, column),
        Language::Python => scan_python(chars, line, column),
        Language::Shell => scan_shell(chars, line, column),
    }
}

fn is_rust_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn try_rust_raw_string(cursor: &mut Cursor<'_>, prev_is_ident: bool) -> bool {
    if prev_is_ident {
        return false;
    }
    let prefix_len = match (cursor.peek(), cursor.peek_at(1)) {
        (Some('r'), _) => 1,
        (Some('b' | 'c'), Some('r')) => 2,
        _ => return false,
    };
    let mut hashes = 0;
    while cursor.peek_at(prefix_len + hashes) == Some('#') {
        hashes += 1;
    }
    if cursor.peek_at(prefix_len + hashes) != Some('"') {
        return false;
    }
    cursor.bump_n(prefix_len + hashes + 1);
    while let Some(ch) = cursor.bump() {
        if ch == '"' {
            let mut matched = true;
            for offset in 0..hashes {
                if cursor.peek_at(offset) != Some('#') {
                    matched = false;
                    break;
                }
            }
            if matched {
                cursor.bump_n(hashes);
                break;
            }
        }
    }
    true
}

fn try_rust_char_literal(cursor: &mut Cursor<'_>, prev_is_ident: bool) -> bool {
    let prefix_len = match (cursor.peek(), cursor.peek_at(1)) {
        (Some('\''), _) => 0,
        (Some('b'), Some('\'')) if !prev_is_ident => 1,
        _ => return false,
    };
    match cursor.peek_at(prefix_len + 1) {
        Some('\\') => {
            cursor.bump_n(prefix_len + 2);
            cursor.bump();
            while let Some(ch) = cursor.peek() {
                if ch == '\n' || ch == '\r' {
                    break;
                }
                cursor.bump();
                if ch == '\'' {
                    break;
                }
            }
            true
        }
        Some(ch)
            if ch != '\''
                && ch != '\n'
                && ch != '\r'
                && cursor.peek_at(prefix_len + 2) == Some('\'') =>
        {
            cursor.bump_n(prefix_len + 3);
            true
        }
        _ => false,
    }
}

fn is_rust_doc_attribute(cursor: &Cursor<'_>) -> bool {
    if cursor.peek() != Some('#') {
        return false;
    }
    let mut offset = 1;
    while cursor.peek_at(offset).is_some_and(char::is_whitespace) {
        offset += 1;
    }
    if cursor.peek_at(offset) == Some('!') {
        offset += 1;
        while cursor.peek_at(offset).is_some_and(char::is_whitespace) {
            offset += 1;
        }
    }
    if cursor.peek_at(offset) != Some('[') {
        return false;
    }
    offset += 1;
    while cursor.peek_at(offset).is_some_and(char::is_whitespace) {
        offset += 1;
    }
    let matches_doc = cursor.peek_at(offset) == Some('d')
        && cursor.peek_at(offset + 1) == Some('o')
        && cursor.peek_at(offset + 2) == Some('c');
    matches_doc && !cursor.peek_at(offset + 3).is_some_and(is_rust_ident_char)
}

fn scan_rust(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();
    let mut prev_is_ident = false;

    while let Some(ch) = cursor.peek() {
        if try_rust_raw_string(&mut cursor, prev_is_ident) {
            prev_is_ident = false;
            continue;
        }
        if ch == '"'
            || (matches!(ch, 'b' | 'c') && !prev_is_ident && cursor.peek_at(1) == Some('"'))
        {
            if ch != '"' {
                cursor.bump();
            }
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\\' {
                    cursor.bump();
                } else if next == '"' {
                    break;
                }
            }
            prev_is_ident = false;
            continue;
        }
        if try_rust_char_literal(&mut cursor, prev_is_ident) {
            prev_is_ident = false;
            continue;
        }
        if cursor.starts_with("//") {
            let kind = match (cursor.peek_at(2), cursor.peek_at(3)) {
                (Some('!'), _) => "doc comment",
                (Some('/'), next) if next != Some('/') => "doc comment",
                _ => "line comment",
            };
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind,
            });
            cursor.skip_line();
            prev_is_ident = false;
            continue;
        }
        if cursor.starts_with("/*") {
            let kind = match (cursor.peek_at(2), cursor.peek_at(3)) {
                (Some('!'), _) => "doc comment",
                (Some('*'), Some(next)) if next != '*' && next != '/' => "doc comment",
                _ => "block comment",
            };
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind,
            });
            cursor.bump_n(2);
            let mut depth = 1usize;
            while depth > 0 && cursor.peek().is_some() {
                if cursor.starts_with("/*") {
                    cursor.bump_n(2);
                    depth += 1;
                } else if cursor.starts_with("*/") {
                    cursor.bump_n(2);
                    depth -= 1;
                } else {
                    cursor.bump();
                }
            }
            prev_is_ident = false;
            continue;
        }
        if is_rust_doc_attribute(&cursor) {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "doc attribute",
            });
            cursor.bump();
            prev_is_ident = false;
            continue;
        }
        cursor.bump();
        prev_is_ident = is_rust_ident_char(ch);
    }

    violations
}

fn is_js_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_js_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn js_keyword_allows_regex(word: &str) -> bool {
    matches!(
        word,
        "return"
            | "case"
            | "throw"
            | "typeof"
            | "void"
            | "delete"
            | "in"
            | "instanceof"
            | "new"
            | "of"
            | "await"
            | "yield"
            | "else"
            | "do"
            | "extends"
            | "export"
            | "default"
            | "as"
            | "satisfies"
    )
}

fn skip_js_template_body(
    cursor: &mut Cursor<'_>,
    template_brace_depths: &mut Vec<usize>,
    regex_allowed: &mut bool,
) {
    while let Some(ch) = cursor.bump() {
        if ch == '\\' {
            cursor.bump();
        } else if ch == '`' {
            *regex_allowed = false;
            return;
        } else if ch == '$' && cursor.peek() == Some('{') {
            cursor.bump();
            template_brace_depths.push(0);
            *regex_allowed = true;
            return;
        }
    }
    *regex_allowed = false;
}

fn try_js_regex(cursor: &mut Cursor<'_>) -> bool {
    let saved = cursor.save();
    cursor.bump();
    let mut in_class = false;
    while let Some(ch) = cursor.bump() {
        match ch {
            '\\' => {
                if matches!(cursor.peek(), None | Some('\n' | '\r')) {
                    cursor.restore(saved);
                    return false;
                }
                cursor.bump();
            }
            '[' => in_class = true,
            ']' => in_class = false,
            '/' if !in_class => {
                while cursor.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                    cursor.bump();
                }
                return true;
            }
            '\n' | '\r' => {
                cursor.restore(saved);
                return false;
            }
            _ => {}
        }
    }
    cursor.restore(saved);
    false
}

fn scan_js(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();
    let mut template_brace_depths = Vec::new();
    let mut regex_allowed = true;

    while let Some(ch) = cursor.peek() {
        if cursor.starts_with("//") {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "line comment",
            });
            cursor.skip_line();
            continue;
        }
        if cursor.starts_with("/*") {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "block comment",
            });
            cursor.bump_n(2);
            while cursor.peek().is_some() {
                if cursor.starts_with("*/") {
                    cursor.bump_n(2);
                    break;
                }
                cursor.bump();
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            let quote = ch;
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\\' {
                    cursor.bump();
                } else if next == quote {
                    break;
                }
            }
            regex_allowed = false;
            continue;
        }
        if ch == '`' {
            cursor.bump();
            skip_js_template_body(&mut cursor, &mut template_brace_depths, &mut regex_allowed);
            continue;
        }
        if ch == '/' && regex_allowed && try_js_regex(&mut cursor) {
            regex_allowed = false;
            continue;
        }
        if ch == '{' {
            cursor.bump();
            if let Some(depth) = template_brace_depths.last_mut() {
                *depth += 1;
            }
            regex_allowed = true;
            continue;
        }
        if ch == '}' {
            cursor.bump();
            if let Some(depth) = template_brace_depths.last_mut() {
                if *depth == 0 {
                    template_brace_depths.pop();
                    skip_js_template_body(
                        &mut cursor,
                        &mut template_brace_depths,
                        &mut regex_allowed,
                    );
                    continue;
                }
                *depth -= 1;
            }
            regex_allowed = true;
            continue;
        }
        if is_js_ident_start(ch) {
            let mut word = String::new();
            while let Some(c) = cursor.peek().filter(|&c| is_js_ident_continue(c)) {
                word.push(c);
                cursor.bump();
            }
            regex_allowed = js_keyword_allows_regex(&word);
            continue;
        }
        if ch.is_ascii_digit() {
            while cursor
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
            {
                cursor.bump();
            }
            regex_allowed = false;
            continue;
        }
        if ch.is_whitespace() {
            cursor.bump();
            continue;
        }
        if cursor.starts_with("++") || cursor.starts_with("--") {
            cursor.bump_n(2);
            regex_allowed = false;
            continue;
        }
        cursor.bump();
        regex_allowed = !matches!(ch, ')' | ']');
    }

    violations
}

fn scan_css(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();

    while let Some(ch) = cursor.peek() {
        if ch == '\'' || ch == '"' {
            let quote = ch;
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\\' {
                    cursor.bump();
                } else if next == quote {
                    break;
                }
            }
            continue;
        }
        if cursor.starts_with("/*") {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "block comment",
            });
            cursor.bump_n(2);
            while cursor.peek().is_some() {
                if cursor.starts_with("*/") {
                    cursor.bump_n(2);
                    break;
                }
                cursor.bump();
            }
            continue;
        }
        cursor.bump();
    }

    violations
}

fn scan_html(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();

    while let Some(ch) = cursor.peek() {
        if cursor.starts_with("<!--") {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "HTML comment",
            });
            cursor.bump_n(4);
            while cursor.peek().is_some() {
                if cursor.starts_with("-->") {
                    cursor.bump_n(3);
                    break;
                }
                cursor.bump();
            }
            continue;
        }
        if ch == '<' {
            let embedded = if cursor.starts_with_ascii_ignore_case("<script")
                && cursor
                    .peek_at(7)
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '>' | '/'))
            {
                Some((Language::JavaScript, "</script"))
            } else if cursor.starts_with_ascii_ignore_case("<style")
                && cursor
                    .peek_at(6)
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '>' | '/'))
            {
                Some((Language::Css, "</style"))
            } else {
                None
            };
            let mut self_closing = false;
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\'' || next == '"' {
                    let quote = next;
                    while let Some(inner) = cursor.bump() {
                        if inner == quote {
                            break;
                        }
                    }
                } else if next == '/' && cursor.peek() == Some('>') {
                    self_closing = true;
                } else if next == '>' {
                    break;
                }
            }
            if let Some((language, closing_tag)) = embedded.filter(|_| !self_closing) {
                let start_index = cursor.index;
                let start_line = cursor.line;
                let start_column = cursor.column;
                while cursor.peek().is_some() {
                    if cursor.starts_with_ascii_ignore_case(closing_tag)
                        && cursor
                            .peek_at(closing_tag.len())
                            .is_some_and(|c| c.is_whitespace() || c == '>')
                    {
                        break;
                    }
                    cursor.bump();
                }
                let body = &chars[start_index..cursor.index];
                violations.extend(scan_chars(body, language, start_line, start_column));
            }
            continue;
        }
        cursor.bump();
    }

    violations
}

enum PsStringMode {
    Double,
    HereDouble,
}

fn skip_ps_double_string(
    cursor: &mut Cursor<'_>,
    mode: PsStringMode,
    subexpr_stack: &mut Vec<(PsStringMode, usize)>,
) -> bool {
    while let Some(ch) = cursor.peek() {
        match mode {
            PsStringMode::Double => {
                if ch == '`' || (ch == '"' && cursor.peek_at(1) == Some('"')) {
                    cursor.bump_n(2);
                } else if ch == '"' {
                    cursor.bump();
                    return false;
                } else if ch == '$' && cursor.peek_at(1) == Some('(') {
                    cursor.bump_n(2);
                    subexpr_stack.push((PsStringMode::Double, 0));
                    return true;
                } else {
                    cursor.bump();
                }
            }
            PsStringMode::HereDouble => {
                if cursor.column == 1 && cursor.starts_with("\"@") {
                    cursor.bump_n(2);
                    return false;
                }
                if ch == '`' {
                    cursor.bump_n(2);
                } else if ch == '$' && cursor.peek_at(1) == Some('(') {
                    cursor.bump_n(2);
                    subexpr_stack.push((PsStringMode::HereDouble, 0));
                    return true;
                } else {
                    cursor.bump();
                }
            }
        }
    }
    false
}

fn scan_powershell(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();
    let mut token_start = true;
    let mut subexpr_stack: Vec<(PsStringMode, usize)> = Vec::new();

    while let Some(ch) = cursor.peek() {
        if cursor.starts_with("@'\n") || cursor.starts_with("@'\r\n") {
            cursor.skip_line();
            while cursor.peek().is_some() {
                if cursor.column == 1 && cursor.starts_with("'@") {
                    cursor.bump_n(2);
                    break;
                }
                cursor.bump();
            }
            token_start = false;
            continue;
        }
        if cursor.starts_with("@\"\n") || cursor.starts_with("@\"\r\n") {
            cursor.skip_line();
            token_start =
                skip_ps_double_string(&mut cursor, PsStringMode::HereDouble, &mut subexpr_stack);
            continue;
        }
        if ch == '\'' {
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\'' {
                    if cursor.peek() == Some('\'') {
                        cursor.bump();
                    } else {
                        break;
                    }
                }
            }
            token_start = false;
            continue;
        }
        if ch == '"' {
            cursor.bump();
            token_start =
                skip_ps_double_string(&mut cursor, PsStringMode::Double, &mut subexpr_stack);
            continue;
        }
        if cursor.starts_with("<#") {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "block comment",
            });
            cursor.bump_n(2);
            while cursor.peek().is_some() {
                if cursor.starts_with("#>") {
                    cursor.bump_n(2);
                    break;
                }
                cursor.bump();
            }
            token_start = true;
            continue;
        }
        if ch == '#' && token_start {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "line comment",
            });
            cursor.skip_line();
            token_start = true;
            continue;
        }
        if ch == '(' {
            cursor.bump();
            if let Some((_, depth)) = subexpr_stack.last_mut() {
                *depth += 1;
            }
            token_start = true;
            continue;
        }
        if ch == ')' {
            cursor.bump();
            if let Some((_, depth)) = subexpr_stack.last_mut() {
                if *depth == 0 {
                    let (mode, _) = subexpr_stack.pop().unwrap();
                    token_start = skip_ps_double_string(&mut cursor, mode, &mut subexpr_stack);
                    continue;
                }
                *depth -= 1;
            }
            token_start = true;
            continue;
        }
        cursor.bump();
        token_start = ch.is_whitespace() || matches!(ch, ';' | '{' | '}' | '|' | '&' | ',');
    }

    violations
}

fn scan_toml(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();

    while let Some(ch) = cursor.peek() {
        if cursor.starts_with("\"\"\"") {
            cursor.bump_n(3);
            while cursor.peek().is_some() {
                if cursor.peek() == Some('\\') {
                    cursor.bump_n(2);
                } else if cursor.starts_with("\"\"\"") {
                    let mut quotes = 0;
                    while cursor.peek() == Some('"') && quotes < 5 {
                        cursor.bump();
                        quotes += 1;
                    }
                    break;
                } else {
                    cursor.bump();
                }
            }
            continue;
        }
        if cursor.starts_with("'''") {
            cursor.bump_n(3);
            while cursor.peek().is_some() {
                if cursor.starts_with("'''") {
                    let mut quotes = 0;
                    while cursor.peek() == Some('\'') && quotes < 5 {
                        cursor.bump();
                        quotes += 1;
                    }
                    break;
                }
                cursor.bump();
            }
            continue;
        }
        if ch == '"' {
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\\' {
                    cursor.bump();
                } else if next == '"' {
                    break;
                }
            }
            continue;
        }
        if ch == '\'' {
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\'' {
                    break;
                }
            }
            continue;
        }
        if ch == '#' {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "line comment",
            });
            cursor.skip_line();
            continue;
        }
        cursor.bump();
    }

    violations
}

fn scan_python(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();

    while let Some(ch) = cursor.peek() {
        if cursor.starts_with("\"\"\"") || cursor.starts_with("'''") {
            let delimiter = if ch == '"' { "\"\"\"" } else { "'''" };
            cursor.bump_n(3);
            while cursor.peek().is_some() {
                if cursor.peek() == Some('\\') {
                    cursor.bump_n(2);
                } else if cursor.starts_with(delimiter) {
                    cursor.bump_n(3);
                    break;
                } else {
                    cursor.bump();
                }
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\\' {
                    cursor.bump();
                } else if next == quote {
                    break;
                }
            }
            continue;
        }
        if ch == '#' {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "line comment",
            });
            cursor.skip_line();
            continue;
        }
        cursor.bump();
    }

    violations
}

fn scan_shell(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();
    let mut token_start = true;

    while let Some(ch) = cursor.peek() {
        if ch == '\\' {
            cursor.bump_n(2);
            token_start = false;
            continue;
        }
        if ch == '\'' {
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\'' {
                    break;
                }
            }
            token_start = false;
            continue;
        }
        if ch == '"' {
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if next == '\\' {
                    cursor.bump();
                } else if next == '"' {
                    break;
                }
            }
            token_start = false;
            continue;
        }
        if ch == '#' && token_start {
            violations.push(Violation {
                line: cursor.line,
                column: cursor.column,
                kind: "line comment",
            });
            cursor.skip_line();
            token_start = true;
            continue;
        }
        cursor.bump();
        token_start = ch.is_whitespace() || matches!(ch, ';' | '(' | '{' | '}' | ')' | '|' | '&');
    }

    violations
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must live under repository root")
        .to_path_buf()
}

fn repository_files(root: &Path) -> Vec<PathBuf> {
    let output = Command::new("git")
        .args([
            "-c",
            "core.quotepath=false",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root)
        .output()
        .expect("git must list repository files");
    assert!(
        output.status.success(),
        "git ls-files failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("git ls-files output must be UTF-8")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|relative| root.join(relative))
        .filter(|path| path.is_file())
        .collect()
}

#[test]
fn repository_has_no_comments() {
    let root = repository_root();
    let files = repository_files(&root);
    let mut scanned = 0usize;
    let mut findings = Vec::new();

    for path in files {
        let Some(language) = language_for_path(&path) else {
            continue;
        };
        scanned += 1;
        let content = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("Could not read {}: {error}", path.display()));
        let relative = path.strip_prefix(&root).unwrap_or(&path);
        for violation in scan_source(&content, language) {
            findings.push(format!(
                "{}:{}:{}: {}",
                relative.display(),
                violation.line,
                violation.column,
                violation.kind
            ));
        }
    }

    assert!(scanned > 0, "Expected to scan at least one source file");
    assert!(
        findings.is_empty(),
        "Comments are banned in this repository ({} found across {} scanned files):\n{}",
        findings.len(),
        scanned,
        findings.join("\n")
    );
}

#[test]
fn rust_scanner_catches_all_comment_forms_and_ignores_literals() {
    let clean = r####"
        fn demo<'a, 'b>(x: &'a str) -> &'b str {
            let url = "https://example.com/a/*b*/";
            let raw = r#"// not a comment /* still not */ #[doc = "nope"]"#;
            let bytes = br#"// not"#;
            let cstr = cr#"/* not */"#;
            let slash = '/';
            let escaped = '\'';
            let byte_slash = b'/';
            let r#type = 1;
            let _ = (url, raw, bytes, cstr, slash, escaped, byte_slash, r#type, x);
            ""
        }
    "####;
    assert_eq!(scan_source(clean, Language::Rust), vec![]);

    let dirty = concat!(
        "fn a() {}\n",
        "// inline\n",
        "/// outer doc\n",
        "//! inner doc\n",
        "/* block /* nested */ */\n",
        "/** doc block */\n",
        "#[doc = \"hidden\"]\n",
        "#![doc = \"crate doc\"]\n",
    );
    assert_eq!(
        scan_source(dirty, Language::Rust),
        vec![
            Violation {
                line: 2,
                column: 1,
                kind: "line comment",
            },
            Violation {
                line: 3,
                column: 1,
                kind: "doc comment",
            },
            Violation {
                line: 4,
                column: 1,
                kind: "doc comment",
            },
            Violation {
                line: 5,
                column: 1,
                kind: "block comment",
            },
            Violation {
                line: 6,
                column: 1,
                kind: "doc comment",
            },
            Violation {
                line: 7,
                column: 1,
                kind: "doc attribute",
            },
            Violation {
                line: 8,
                column: 1,
                kind: "doc attribute",
            },
        ]
    );
}

#[test]
fn js_scanner_catches_comments_including_template_expressions_and_ignores_regex() {
    let clean = r#"
        const a = "https://example.com/*ok*/";
        const b = '// ok';
        const c = `// ok ${1 / 2} /* ok */`;
        const re = /https:\/\//g;
        const cls = /[/*]/;
        const ratio = a.length / 2 / 3;
    "#;
    assert_eq!(scan_source(clean, Language::JavaScript), vec![]);

    let dirty = "const x = 1; // trailing\nconst y = `a ${/* inner */ 2}`;\nconst r = /a\\/b/; /* after regex */\n";
    assert_eq!(
        scan_source(dirty, Language::JavaScript),
        vec![
            Violation {
                line: 1,
                column: 14,
                kind: "line comment",
            },
            Violation {
                line: 2,
                column: 16,
                kind: "block comment",
            },
            Violation {
                line: 3,
                column: 19,
                kind: "block comment",
            },
        ]
    );
}

#[test]
fn css_html_powershell_toml_and_scripts_are_checked() {
    assert_eq!(
        scan_source(
            "a { color: #fafafa; content: \"/* ok */\"; background: url(https://a/b); }",
            Language::Css
        ),
        vec![]
    );
    assert_eq!(
        scan_source("a { /* bad */ color: red; }", Language::Css),
        vec![Violation {
            line: 1,
            column: 5,
            kind: "block comment",
        }]
    );

    assert_eq!(
        scan_source(
            "<div title=\"<!-- ok -->\"><svg xmlns=\"http://www.w3.org/2000/svg\"/></div>",
            Language::Html
        ),
        vec![]
    );
    assert_eq!(
        scan_source(
            "<!-- bad -->\n<style>/* css */</style>\n<script>// js\n</script>",
            Language::Html
        ),
        vec![
            Violation {
                line: 1,
                column: 1,
                kind: "HTML comment",
            },
            Violation {
                line: 2,
                column: 8,
                kind: "block comment",
            },
            Violation {
                line: 3,
                column: 9,
                kind: "line comment",
            },
        ]
    );

    let clean_ps =
        "$a = '# ok'\n$b = \"# ok $(1 + 2)\"\n$c = @'\n# here\n'@\n$d = @\"\n<# here #>\n\"@\n";
    assert_eq!(scan_source(clean_ps, Language::PowerShell), vec![]);
    let dirty_ps = "# line\n$x = 1 <# block #>\n$y = \"$(1) $(# inner\n2)\"\n";
    assert_eq!(
        scan_source(dirty_ps, Language::PowerShell),
        vec![
            Violation {
                line: 1,
                column: 1,
                kind: "line comment",
            },
            Violation {
                line: 2,
                column: 8,
                kind: "block comment",
            },
            Violation {
                line: 3,
                column: 14,
                kind: "line comment",
            },
        ]
    );

    let clean_toml = "a = \"# ok\"\nb = '# ok'\nc = \"\"\"\n# ok\n\"\"\"\nd = '''\n# ok\n'''\n";
    assert_eq!(scan_source(clean_toml, Language::Toml), vec![]);
    assert_eq!(
        scan_source("a = 1 # bad\n", Language::Toml),
        vec![Violation {
            line: 1,
            column: 7,
            kind: "line comment",
        }]
    );

    assert_eq!(
        scan_source("x = '# ok'\ny = \"# ok\"\n", Language::Python),
        vec![]
    );
    assert_eq!(
        scan_source("x = 1 # bad\n", Language::Python),
        vec![Violation {
            line: 1,
            column: 7,
            kind: "line comment",
        }]
    );

    assert_eq!(
        scan_source("echo \"${#var}\" '# ok'\n", Language::Shell),
        vec![]
    );
    assert_eq!(
        scan_source("echo ok # bad\n", Language::Shell),
        vec![Violation {
            line: 1,
            column: 9,
            kind: "line comment",
        }]
    );
}
