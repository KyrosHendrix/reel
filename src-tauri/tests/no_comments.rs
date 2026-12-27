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

#[derive(Clone, Copy)]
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

fn decode_utf16(bytes: &[u8], combine: fn([u8; 2]) -> u16) -> Result<String, String> {
    if !bytes.len().is_multiple_of(2) {
        return Err("UTF-16 stream has an odd number of bytes".to_string());
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| combine(*pair))
        .collect();
    String::from_utf16(&units).map_err(|error| error.to_string())
}

fn decode_source(bytes: &[u8]) -> Result<String, String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(rest.to_vec()).map_err(|error| error.to_string());
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, u16::from_be_bytes);
    }
    String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string())
}

fn scan_source(source: &str, language: Language) -> Vec<Violation> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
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

fn skip_rust_attr_whitespace(cursor: &Cursor<'_>, mut offset: usize) -> usize {
    while cursor.peek_at(offset).is_some_and(char::is_whitespace) {
        offset += 1;
    }
    offset
}

fn rust_attr_ident_end(cursor: &Cursor<'_>, offset: usize, name: &str) -> Option<usize> {
    let mut end = if cursor.peek_at(offset) == Some('r') && cursor.peek_at(offset + 1) == Some('#')
    {
        offset + 2
    } else {
        offset
    };
    for expected in name.chars() {
        if cursor.peek_at(end) != Some(expected) {
            return None;
        }
        end += 1;
    }
    if cursor.peek_at(end).is_some_and(is_rust_ident_char) {
        return None;
    }
    Some(end)
}

fn try_rust_quoted_literal(cursor: &mut Cursor<'_>, prev_is_ident: bool) -> bool {
    if try_rust_raw_string(cursor, prev_is_ident) || try_rust_char_literal(cursor, prev_is_ident) {
        return true;
    }
    match (cursor.peek(), cursor.peek_at(1)) {
        (Some('"'), _) => {}
        (Some('b' | 'c'), Some('"')) if !prev_is_ident => {
            cursor.bump();
        }
        _ => return false,
    }
    cursor.bump();
    while let Some(ch) = cursor.bump() {
        if ch == '\\' {
            cursor.bump();
        } else if ch == '"' {
            break;
        }
    }
    true
}

fn rust_attr_item_is_doc(cursor: &Cursor<'_>, offset: usize) -> bool {
    let offset = skip_rust_attr_whitespace(cursor, offset);
    if let Some(end) = rust_attr_ident_end(cursor, offset, "doc") {
        let end = skip_rust_attr_whitespace(cursor, end);
        return !(cursor.peek_at(end) == Some(':') && cursor.peek_at(end + 1) == Some(':'));
    }
    let Some(after_name) = rust_attr_ident_end(cursor, offset, "cfg_attr") else {
        return false;
    };
    let offset = skip_rust_attr_whitespace(cursor, after_name);
    if cursor.peek_at(offset) != Some('(') {
        return false;
    }
    let mut tokens = *cursor;
    tokens.bump_n(offset + 1);
    let mut nesting = 0usize;
    let mut prev_is_ident = false;
    while let Some(ch) = tokens.peek() {
        if try_rust_quoted_literal(&mut tokens, prev_is_ident) {
            prev_is_ident = false;
            continue;
        }
        match ch {
            '(' | '[' | '{' => nesting += 1,
            ')' | ']' | '}' => {
                if nesting == 0 {
                    return false;
                }
                nesting -= 1;
            }
            ',' if nesting == 0 && rust_attr_item_is_doc(&tokens, 1) => return true,
            _ => {}
        }
        tokens.bump();
        prev_is_ident = is_rust_ident_char(ch);
    }
    false
}

fn is_rust_doc_attribute(cursor: &Cursor<'_>) -> bool {
    if cursor.peek() != Some('#') {
        return false;
    }
    let mut offset = skip_rust_attr_whitespace(cursor, 1);
    if cursor.peek_at(offset) == Some('!') {
        offset = skip_rust_attr_whitespace(cursor, offset + 1);
    }
    if cursor.peek_at(offset) != Some('[') {
        return false;
    }
    rust_attr_item_is_doc(cursor, offset + 1)
}

fn scan_rust(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();
    let mut prev_is_ident = false;

    while let Some(ch) = cursor.peek() {
        if try_rust_quoted_literal(&mut cursor, prev_is_ident) {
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

fn js_keyword_opens_control_paren(word: &str) -> bool {
    matches!(word, "if" | "while" | "for" | "with")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsBrace {
    Object,
    Statement,
    ExpressionBody,
}

enum JsParen {
    Control,
    Expression,
    Function(JsBrace),
}

fn scan_js(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();
    let mut template_brace_depths = Vec::new();
    let mut parens = Vec::new();
    let mut braces = Vec::new();
    let mut brackets = 0usize;
    let mut classes = Vec::new();
    let mut cases = Vec::new();
    let mut regex_allowed = true;
    let mut statement_start = true;
    let mut next_brace = JsBrace::Statement;
    let mut pending_function = None;
    let mut pending_control = false;
    let mut pending_label = false;
    let mut member_name = false;
    let mut token_line = line;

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
        if ch.is_whitespace() {
            cursor.bump();
            continue;
        }
        let after_control = std::mem::take(&mut pending_control);
        let after_label = std::mem::take(&mut pending_label);
        let after_member_access = std::mem::take(&mut member_name);
        let at_statement_start = std::mem::take(&mut statement_start);
        let brace = std::mem::replace(&mut next_brace, JsBrace::Object);
        let follows_line_break = cursor.line > std::mem::replace(&mut token_line, cursor.line);
        let depth = parens.len() + braces.len() + brackets + template_brace_depths.len();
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
        if ch == '(' {
            cursor.bump();
            let paren = if let Some(body) = pending_function.take() {
                JsParen::Function(body)
            } else if after_control {
                JsParen::Control
            } else {
                JsParen::Expression
            };
            parens.push(paren);
            regex_allowed = true;
            continue;
        }
        if ch == ')' {
            cursor.bump();
            let paren = parens.pop();
            statement_start = matches!(paren, Some(JsParen::Control));
            regex_allowed = statement_start;
            next_brace = match paren {
                Some(JsParen::Control) => JsBrace::Statement,
                Some(JsParen::Function(body)) => body,
                _ => JsBrace::Statement,
            };
            continue;
        }
        if ch == '{' {
            cursor.bump();
            if let Some(depth) = template_brace_depths.last_mut() {
                *depth += 1;
            }
            let brace = if classes.last().is_some_and(|&(level, _)| level == depth) {
                classes.pop().unwrap().1
            } else {
                brace
            };
            braces.push(brace);
            statement_start = brace != JsBrace::Object;
            next_brace = if statement_start {
                JsBrace::Statement
            } else {
                JsBrace::Object
            };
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
            statement_start = braces.pop() == Some(JsBrace::Statement);
            regex_allowed = statement_start;
            if statement_start {
                next_brace = JsBrace::Statement;
            }
            continue;
        }
        if is_js_ident_start(ch) {
            let can_start_statement = at_statement_start || (follows_line_break && !regex_allowed);
            let mut word = String::new();
            while let Some(c) = cursor.peek().filter(|&c| is_js_ident_continue(c)) {
                word.push(c);
                cursor.bump();
            }
            if after_member_access {
                regex_allowed = false;
                continue;
            }
            regex_allowed = js_keyword_allows_regex(&word);
            if !regex_allowed {
                next_brace = JsBrace::Statement;
            }
            pending_control =
                js_keyword_opens_control_paren(&word) || (after_control && word == "await");
            pending_label = at_statement_start;
            let body = if can_start_statement {
                JsBrace::Statement
            } else {
                JsBrace::ExpressionBody
            };
            match word.as_str() {
                "function" => pending_function = Some(body),
                "class" => classes.push((depth, body)),
                "case" | "default"
                    if can_start_statement
                        && braces.last().is_some_and(|brace| *brace != JsBrace::Object) =>
                {
                    cases.push((depth, 0usize));
                }
                "else" | "do" | "try" | "finally" | "catch" => {
                    statement_start = true;
                    next_brace = JsBrace::Statement;
                }
                "async" | "export" => statement_start = can_start_statement,
                _ => {}
            }
            if word == "default" {
                statement_start = at_statement_start;
            }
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
        if cursor.starts_with("++") || cursor.starts_with("--") {
            cursor.bump_n(2);
            regex_allowed = false;
            continue;
        }
        if cursor.starts_with("=>") {
            cursor.bump_n(2);
            regex_allowed = true;
            next_brace = JsBrace::ExpressionBody;
            continue;
        }
        if cursor.starts_with("?.") || (ch == '.' && !cursor.starts_with("...")) {
            cursor.bump_n(if ch == '.' { 1 } else { 2 });
            regex_allowed = false;
            member_name = true;
            continue;
        }
        if cursor.starts_with("??") || cursor.starts_with("...") {
            cursor.bump_n(if ch == '?' { 2 } else { 3 });
            regex_allowed = true;
            continue;
        }
        cursor.bump();
        if ch != '*' {
            pending_function = None;
        }
        match ch {
            '[' => brackets += 1,
            ']' => brackets = brackets.saturating_sub(1),
            '?' => {
                if let Some((_, ternaries)) = cases.last_mut().filter(|(level, _)| *level == depth)
                {
                    *ternaries += 1;
                }
            }
            ':' => {
                if classes.last().is_some_and(|&(level, _)| level == depth) {
                    classes.pop();
                }
                let case = cases.last_mut().filter(|(level, _)| *level == depth);
                statement_start = match case {
                    Some((_, 0)) => {
                        cases.pop();
                        true
                    }
                    Some((_, ternaries)) => {
                        *ternaries -= 1;
                        false
                    }
                    None => after_label,
                };
            }
            ';' => statement_start = true,
            _ => {}
        }
        regex_allowed = ch != ']';
        if statement_start {
            next_brace = JsBrace::Statement;
        }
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

#[derive(Clone, Copy)]
enum PsStringMode {
    Double { in_word: bool },
    HereDouble,
}

fn ps_quote(ch: char) -> Option<char> {
    match ch {
        '\'' | '\u{2018}'..='\u{201b}' => Some('\''),
        '"' | '\u{201c}'..='\u{201e}' => Some('"'),
        _ => None,
    }
}

fn ps_here_string_ends(cursor: &Cursor<'_>, quote: char) -> bool {
    cursor.column == 1
        && cursor.peek().and_then(ps_quote) == Some(quote)
        && cursor.peek_at(1) == Some('@')
}

fn skip_ps_double_string(
    cursor: &mut Cursor<'_>,
    mode: PsStringMode,
    subexpr_stack: &mut Vec<(PsStringMode, usize)>,
) -> bool {
    while let Some(ch) = cursor.peek() {
        match mode {
            PsStringMode::Double { in_word } => {
                let is_quote = ps_quote(ch) == Some('"');
                if ch == '`' || (is_quote && cursor.peek_at(1).and_then(ps_quote) == Some('"')) {
                    cursor.bump_n(2);
                } else if is_quote {
                    cursor.bump();
                    return !in_word;
                } else if ch == '$' && cursor.peek_at(1) == Some('(') {
                    cursor.bump_n(2);
                    subexpr_stack.push((mode, 0));
                    return true;
                } else {
                    cursor.bump();
                }
            }
            PsStringMode::HereDouble => {
                if ps_here_string_ends(cursor, '"') {
                    cursor.bump_n(2);
                    return true;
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

fn ps_here_string_quote(cursor: &Cursor<'_>) -> Option<char> {
    if cursor.peek() != Some('@') {
        return None;
    }
    let quote = cursor.peek_at(1).and_then(ps_quote)?;
    let mut offset = 2;
    while cursor
        .peek_at(offset)
        .is_some_and(|c| c != '\n' && c != '\r' && c.is_whitespace())
    {
        offset += 1;
    }
    match cursor.peek_at(offset) {
        Some('\n') => Some(quote),
        Some('\r') if cursor.peek_at(offset + 1) == Some('\n') => Some(quote),
        _ => None,
    }
}

fn scan_powershell(chars: &[char], line: usize, column: usize) -> Vec<Violation> {
    let normalized: Vec<_> = chars
        .iter()
        .copied()
        .enumerate()
        .map(|(index, ch)| match (ch, chars.get(index + 1)) {
            ('\r', Some('\n')) => '\r',
            ('\r', _) => '\n',
            _ => ch,
        })
        .collect();
    let chars = &normalized;
    let mut cursor = Cursor::new(chars, line, column);
    let mut violations = Vec::new();
    let mut token_start = true;
    let mut variable_word = false;
    let mut index_depth = 0usize;
    let mut subexpr_stack: Vec<(PsStringMode, usize)> = Vec::new();

    while let Some(ch) = cursor.peek() {
        if token_start {
            variable_word = ch == '$';
        }
        let here_quote = token_start.then(|| ps_here_string_quote(&cursor)).flatten();
        match here_quote {
            Some('\'') => {
                cursor.skip_line();
                while cursor.peek().is_some() {
                    if ps_here_string_ends(&cursor, '\'') {
                        cursor.bump_n(2);
                        break;
                    }
                    cursor.bump();
                }
                continue;
            }
            Some(_) => {
                cursor.skip_line();
                token_start = skip_ps_double_string(
                    &mut cursor,
                    PsStringMode::HereDouble,
                    &mut subexpr_stack,
                );
                continue;
            }
            None => {}
        }
        if ch == '`' {
            token_start &= cursor.peek_at(1).is_some_and(char::is_whitespace);
            cursor.bump_n(2);
            continue;
        }
        if ps_quote(ch) == Some('\'') {
            cursor.bump();
            while let Some(next) = cursor.bump() {
                if ps_quote(next) == Some('\'') {
                    if cursor.peek().and_then(ps_quote) == Some('\'') {
                        cursor.bump();
                    } else {
                        break;
                    }
                }
            }
            continue;
        }
        if ps_quote(ch) == Some('"') {
            cursor.bump();
            let mode = PsStringMode::Double {
                in_word: !token_start,
            };
            token_start = skip_ps_double_string(&mut cursor, mode, &mut subexpr_stack);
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
        let index_delimiter = match ch {
            '[' if variable_word || index_depth > 0 => {
                index_depth += 1;
                true
            }
            ']' if index_depth > 0 => {
                index_depth -= 1;
                true
            }
            _ => false,
        };
        cursor.bump();
        token_start = index_delimiter
            || ch.is_whitespace()
            || matches!(ch, ';' | '{' | '}' | '|' | '&' | ',');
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
        let bytes = fs::read(&path)
            .unwrap_or_else(|error| panic!("Could not read {}: {error}", path.display()));
        let content = decode_source(&bytes)
            .unwrap_or_else(|error| panic!("Could not decode {}: {error}", path.display()));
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

fn line_comment(line: usize, column: usize) -> Violation {
    Violation {
        line,
        column,
        kind: "line comment",
    }
}

fn utf16_bytes(bom: [u8; 2], text: &str, split: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let mut bytes = bom.to_vec();
    bytes.extend(text.encode_utf16().flat_map(split));
    bytes
}

#[test]
fn sources_decode_byte_order_marks_and_utf16() {
    assert_eq!(decode_source(b"plain").as_deref(), Ok("plain"));
    assert_eq!(
        decode_source(b"\xEF\xBB\xBF# bom\n").as_deref(),
        Ok("# bom\n")
    );
    assert!(decode_source(&[0xC3, 0x28]).is_err());

    let script = "Write-Output 'h\u{e9}llo \u{1f600}'\r\n";
    let utf16le = utf16_bytes([0xFF, 0xFE], script, u16::to_le_bytes);
    let utf16be = utf16_bytes([0xFE, 0xFF], script, u16::to_be_bytes);
    assert_eq!(decode_source(&utf16le).as_deref(), Ok(script));
    assert_eq!(decode_source(&utf16be).as_deref(), Ok(script));
    assert!(decode_source(&[0xFF, 0xFE, 0x41]).is_err());
    assert!(decode_source(&[0xFF, 0xFE, 0x00, 0xD8]).is_err());
    assert_eq!(
        scan_source(&decode_source(&utf16le).unwrap(), Language::PowerShell),
        vec![]
    );

    let dirty_utf16le = utf16_bytes(
        [0xFF, 0xFE],
        "# hidden\r\nWrite-Output 1\r\n",
        u16::to_le_bytes,
    );
    assert_eq!(
        scan_source(
            &decode_source(&dirty_utf16le).unwrap(),
            Language::PowerShell
        ),
        vec![line_comment(1, 1)]
    );
    assert_eq!(
        scan_source(
            &decode_source(b"\xEF\xBB\xBF# hidden\necho 1\n").unwrap(),
            Language::Shell
        ),
        vec![line_comment(1, 1)]
    );
}

#[test]
fn scan_source_ignores_a_leading_byte_order_mark() {
    assert_eq!(
        scan_source("\u{feff}# bom\nWrite-Output 1\n", Language::PowerShell),
        vec![line_comment(1, 1)]
    );
    assert_eq!(
        scan_source("\u{feff}# bom\necho 1\n", Language::Shell),
        vec![line_comment(1, 1)]
    );
    assert_eq!(
        scan_source("\u{feff}x = 1 # bom\n", Language::Python),
        vec![line_comment(1, 7)]
    );
    assert_eq!(
        scan_source("\u{feff}Write-Output 1\n", Language::PowerShell),
        vec![]
    );
    assert_eq!(scan_source("\u{feff}echo 1\n", Language::Shell), vec![]);
}

#[test]
fn powershell_here_strings_allow_trailing_header_whitespace() {
    let clean = concat!(
        "$message = @'  \n",
        "It's text\n",
        "# literal\n",
        "'@\n",
        "$expanded = @\"\t\r\n",
        "It's $(1 + 1)\r\n",
        "# literal\r\n",
        "\"@\r\n",
        "$mixed = @' \t\r\n",
        "<# literal #>\r\n",
        "'@\r\n",
    );
    assert_eq!(scan_source(clean, Language::PowerShell), vec![]);

    let dirty = concat!("$message = @'  \n", "It's text\n", "'@\n", "# after\n");
    assert_eq!(
        scan_source(dirty, Language::PowerShell),
        vec![line_comment(4, 1)]
    );
}

#[test]
fn powershell_backtick_escapes_follow_the_parser() {
    let clean = concat!(
        "Write-Output ok` #literal\n",
        "Write-Output `'#literal\n",
        "Write-Output `\"#literal\n",
        "Write-Output a`#b\n",
        "Write-Output `#b\n",
        "$x = 1` #literal\n",
        "Write-Output $x` #literal\n",
    );
    assert_eq!(scan_source(clean, Language::PowerShell), vec![]);

    let dirty = concat!(
        "Write-Output ` #a\n",
        "$x = 1 ` #b\n",
        "Write-Output ok `\n",
        "# c\n",
        "Write-Output ok `\r\n",
        "# d\r\n",
        "Write-Output \"a\"` #e\n",
        "Write-Output (1)` #f\n",
    );
    assert_eq!(
        scan_source(dirty, Language::PowerShell),
        vec![
            line_comment(1, 16),
            line_comment(2, 10),
            line_comment(4, 1),
            line_comment(6, 1),
            line_comment(7, 19),
            line_comment(8, 19),
        ]
    );
}

#[test]
fn js_regex_follows_control_parens_and_division_follows_expression_braces() {
    let clean = r##"
        if (true) /[/*]/.test("*");
        while (false) /[/*]/.exec("*");
        for (;;) /[/*]/g.lastIndex;
        for await (const x of y) /[/*]/.test(x);
        with (o) /[/*]/;
        if (a) {} /[/*]/.test(s);
        function f() {}
        /[/*]/.test(s);
        const o = { a() { return /[/*]/; } };
        const t = `${ {a: 1}.a / 2 }`;
        const g = (x) => { { } /[/*]/.test(x); };
        const ratio = total / count / 2;
    "##;
    assert_eq!(scan_source(clean, Language::JavaScript), vec![]);

    let dirty = concat!(
        "const ratio = { valueOf() { return 12; } } / /* explain ratio */ 2;\n",
        "const half = compute(a) / /* c */ 2;\n",
        "const t = `${ {a: 4}.a / /* d */ 2 }`;\n",
    );
    assert_eq!(
        scan_source(dirty, Language::JavaScript),
        vec![
            Violation {
                line: 1,
                column: 46,
                kind: "block comment",
            },
            Violation {
                line: 2,
                column: 27,
                kind: "block comment",
            },
            Violation {
                line: 3,
                column: 26,
                kind: "block comment",
            },
        ]
    );
}

#[test]
fn rust_doc_attributes_include_raw_identifiers_and_cfg_attr() {
    let dirty = concat!(
        "#[r#doc = \"raw\"]\n",
        "#![r#doc = \"raw inner\"]\n",
        "#[cfg_attr(all(), doc = \"conditional\")]\n",
        "#![cfg_attr(test, r#doc = \"inner conditional\")]\n",
        "#[cfg_attr(all(), cfg_attr(test, doc = \"nested\"))]\n",
        "#[cfg_attr(feature = \"a,b\", allow(dead_code), doc = \"later\")]\n",
        "fn f() {} # [ doc = \"spaced\" ]\n",
        "#[cfg_attr(feature = r#\"x, y\"#, r#cfg_attr(all(), r#doc = \"raw\"))]\n",
    );
    let expected: Vec<Violation> = [1, 1, 1, 1, 1, 1, 11, 1]
        .into_iter()
        .enumerate()
        .map(|(index, column)| Violation {
            line: index + 1,
            column,
            kind: "doc attribute",
        })
        .collect();
    assert_eq!(scan_source(dirty, Language::Rust), expected);

    let clean = concat!(
        "#[doctor]\n",
        "#[r#doctor = \"x\"]\n",
        "#[cfg_attr(doc, allow(dead_code))]\n",
        "#[cfg_attr(any(doc, test), allow(unused))]\n",
        "#[cfg_attr(feature = \"doc\", allow(dead_code))]\n",
        "#[cfg_attr(feature = \", doc = x\", allow(unused))]\n",
        "#[cfg_attr(feature = r#\"a, doc\"#, allow(unused))]\n",
        "#[cfg_attr(all(), doctor)]\n",
        "#[cfg_attr(all(), allow(doc))]\n",
        "#[cfg_attrs(all(), doc = \"x\")]\n",
        "fn g() { let _ = \"#[doc = \\\"x\\\"]\"; }\n",
    );
    assert_eq!(scan_source(clean, Language::Rust), vec![]);
}

#[test]
fn rust_cfg_attr_respects_literals_and_qualified_paths() {
    let clean = concat!(
        r##"#[cfg_attr(any(), ignored(br#"a" ), doc = foo, ( b"#))]"##,
        "\n",
        r##"#[cfg_attr(any(), ignored(cr#"a" ), doc = foo, ( b"#))]"##,
        "\n",
        "#[cfg_attr(any(), doc :: something)]\n",
    );
    assert_eq!(scan_source(clean, Language::Rust), vec![]);
    assert_eq!(
        scan_source(
            "#[cfg_attr(any(), ignored(')'), doc = \"text\")]",
            Language::Rust
        ),
        vec![Violation {
            line: 1,
            column: 1,
            kind: "doc attribute",
        }]
    );
}

#[test]
fn js_regex_follows_labeled_blocks_and_division_follows_expression_bodies() {
    let clean = concat!(
        "label: {} /[/*]/.test('*');\n",
        "switch (x) { case x ? 1 : 2: {} /[/*]/.test('*'); }\n",
        "switch (x) { case 1: f()\ncase 2: {} /[/*]/.test('*'); }\n",
        "const f = function() { {} /[/*]/.test('*'); };\n",
        "const g = () => { {} /[/*]/.test('*'); };\n",
        "const obj = { x: {} / 2 };\n",
        "const n = 1\nfunction declare() {} /[/*]/.test('*');\n",
        "const k = 1\nclass Declared {} /[/*]/.test('*');\n",
        "function typed<T>(): string { return 'x'; } /[/*]/.test('*');\n",
    );
    assert_eq!(scan_source(clean, Language::JavaScript), vec![]);

    for expression in [
        "obj.if()",
        "obj?.for(1)",
        "function named(x) {}",
        "class extends mixin({}) {}",
    ] {
        let source = format!("const n = {expression} / /* note */ 2;");
        assert_eq!(
            scan_source(&source, Language::JavaScript),
            vec![Violation {
                line: 1,
                column: source.find("/*").unwrap() + 1,
                kind: "block comment",
            }],
            "{source}"
        );
    }
}

#[test]
fn powershell_escaped_whitespace_respects_word_boundaries() {
    let clean = concat!(
        "Write-Output a'bc'` #literal\n",
        "Write-Output a\"$(1)\"` #literal\n",
        "Write-Output ok`\n#literal\n",
        "Write-Output [int]#literal a[#literal] a]` #literal\n",
    );
    assert_eq!(scan_source(clean, Language::PowerShell), vec![]);
    assert_eq!(
        scan_source(
            concat!("Write-Output ok`\r\n#comment\n", "$a[1]` #comment\n"),
            Language::PowerShell
        ),
        vec![line_comment(2, 1), line_comment(3, 8)]
    );
}

#[test]
fn powershell_here_strings_allow_bare_cr_and_smart_quotes() {
    for here_string in [
        "$a = @'\rIt's text\r# literal\r'@\r# comment",
        "$a = @\u{2019}\nIt's text\n# literal\n\u{2019}@\n# comment",
        "$a = @\u{201c}\nIt's $(1 + 1)\n# literal\n\u{201d}@\n# comment",
    ] {
        assert_eq!(
            scan_source(here_string, Language::PowerShell),
            vec![line_comment(5, 1)],
            "{here_string:?}"
        );
    }
}
