const MEDIA_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "wmv", "flv", "f4v", "mpg", "mpeg", "mpe", "ts",
    "m2ts", "mts", "vob", "ogv", "3gp", "3g2", "asf", "rm", "rmvb", "divx", "mxf", "mpv", "mp3",
    "flac", "m4a", "ogg", "opus", "wav", "aac", "wma", "alac", "aiff", "aif", "ape", "wv", "mka",
    "ac3", "dts", "eac3", "m3u", "m3u8", "pls",
];

const TECH_TOKENS: &[&str] = &[
    "2160p",
    "1440p",
    "1080p",
    "1080i",
    "720p",
    "576p",
    "480p",
    "360p",
    "4k",
    "8k",
    "uhd",
    "webrip",
    "web-dl",
    "webdl",
    "bluray",
    "blu-ray",
    "bdrip",
    "brrip",
    "hdrip",
    "hdtv",
    "pdtv",
    "dvdrip",
    "dvdscr",
    "hdcam",
    "camrip",
    "telesync",
    "remux",
    "satrip",
    "tvrip",
    "vhsrip",
    "vodrip",
    "x264",
    "x265",
    "x.264",
    "x.265",
    "h264",
    "h265",
    "h.264",
    "h.265",
    "hevc",
    "avc",
    "av1",
    "xvid",
    "divx",
    "vp9",
    "mpeg2",
    "mpeg4",
    "vc-1",
    "10bit",
    "10-bit",
    "8bit",
    "8-bit",
    "12bit",
    "12-bit",
    "hdr",
    "hdr10",
    "hdr10+",
    "hdr10plus",
    "dovi",
    "dolbyvision",
    "sdr",
    "hlg",
    "ddp",
    "ddp5.1",
    "ddp5",
    "ddp2.0",
    "ddp2",
    "ddp7.1",
    "dd5.1",
    "dd2.0",
    "dd+",
    "eac3",
    "ac3",
    "aac",
    "aac2.0",
    "aac5.1",
    "dts",
    "dts-hd",
    "dtshd",
    "dts-x",
    "dtsx",
    "truehd",
    "atmos",
    "flac",
    "lpcm",
    "mp3",
    "vorbis",
    "5.1",
    "7.1",
    "5.1ch",
    "7.1ch",
    "2.0ch",
    "6ch",
    "2ch",
    "dual-audio",
    "multi-audio",
    "subbed",
    "dubbed",
    "eng-subs",
    "engsub",
    "multisub",
    "repack",
    "repack2",
    "rerip",
    "readnfo",
    "dirfix",
    "nfofix",
    "subfix",
    "syncfix",
    "yify",
    "yts",
    "rarbg",
    "ettv",
    "eztv",
];

const TITLE_WORD_TOKENS: &[&str] = &["opus", "proper"];

const SOURCE_TOKENS: &[&str] = &[
    "web", "dl", "amzn", "nf", "dsnp", "hmax", "atvp", "hulu", "pcok", "pmtp", "hidive",
];

const CHANNEL_COUNTS: &[&str] = &["1.0", "2.0", "2.1", "5.1", "7.1"];

const VIDEO_CODECS: &[&str] = &[
    "x264", "x265", "x.264", "x.265", "h264", "h265", "h.264", "h.265", "hevc", "avc", "av1",
    "vp9", "xvid",
];

const CONTEXT_RELEASE_TOKENS: &[&str] = &[
    "web",
    "amzn",
    "nf",
    "dsnp",
    "hmax",
    "atvp",
    "hulu",
    "max",
    "pcok",
    "pmtp",
    "stan",
    "cr",
    "hidive",
    "imax",
    "dv",
    "dual",
    "multi",
    "audio",
    "internal",
    "proper",
    "hybrid",
    "extended",
    "unrated",
    "uncut",
    "remastered",
    "theatrical",
    "complete",
    "uncensored",
    "special",
    "edition",
    "dl",
    "dd",
    "hd",
    "ma",
    "es",
    "ch",
    "bit",
    "subs",
    "sub",
    "dub",
];

pub fn display_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let without_ext = strip_media_extension(trimmed);
    let fallback = without_ext.trim();
    if fallback.is_empty() {
        return trimmed.to_owned();
    }

    let cleaned = strip_bracket_noise(without_ext);
    let (spaced, dot_separated) = normalize_separators(&cleaned);
    let raw_tokens: Vec<&str> = spaced.split_whitespace().collect();
    if raw_tokens.is_empty() {
        return fallback.to_owned();
    }

    let cutoff = find_tech_cutoff(&raw_tokens);
    let mut tokens: Vec<&str> = trim_edge_separators(&raw_tokens[..cutoff]).to_vec();
    if tokens.is_empty() {
        return fallback.to_owned();
    }
    if cutoff == raw_tokens.len() {
        strip_trailing_release_group(&mut tokens, dot_separated);
    }

    let formatted = format_tv_episode(&tokens)
        .or_else(|| format_anime_episode(&tokens))
        .unwrap_or_else(|| format_plain_or_movie(&tokens));

    let result = collapse_spaces(&formatted);
    if result.is_empty() {
        fallback.to_owned()
    } else {
        result
    }
}

pub(crate) fn has_media_extension(name: &str) -> bool {
    strip_media_extension(name).len() < name.len()
}

fn strip_media_extension(name: &str) -> &str {
    if let Some((stem, ext)) = name.rsplit_once('.') {
        if !stem.is_empty()
            && !ext.is_empty()
            && ext.len() <= 6
            && ext.bytes().all(|b| b.is_ascii_alphanumeric())
            && MEDIA_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
        {
            return stem;
        }
    }
    name
}

fn strip_bracket_noise(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let close = match ch {
            '[' => Some(']'),
            '{' => Some('}'),
            '(' => Some(')'),
            _ => None,
        };
        if let Some(close) = close {
            let mut depth = 1usize;
            let mut end = None;
            for (idx, next) in chars.by_ref() {
                if next == ch {
                    depth += 1;
                } else if next == close {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(idx);
                        break;
                    }
                }
            }
            if let Some(end_idx) = end {
                let inner = &input[start + ch.len_utf8()..end_idx];
                if ch == '(' {
                    let trimmed = inner.trim();
                    if is_year(trimmed) {
                        out.push(' ');
                        out.push('(');
                        out.push_str(trimmed);
                        out.push(')');
                        out.push(' ');
                    } else if !is_paren_noise(trimmed) {
                        out.push('(');
                        out.push_str(inner);
                        out.push(')');
                    } else {
                        out.push(' ');
                    }
                } else {
                    out.push(' ');
                }
            } else {
                out.push_str(&input[start..]);
                break;
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_paren_noise(inner: &str) -> bool {
    let parts: Vec<&str> = inner
        .split(|c: char| c == '_' || c.is_whitespace())
        .filter(|part| !part.trim_matches('.').is_empty())
        .collect();
    let has_opus = parts.iter().any(|part| title_word(part) == Some("opus"));
    let is_noise = |part: &str| {
        is_unambiguous_tech_token(part)
            || is_context_release_token(part)
            || title_word(part).is_some()
            || is_crc_hex(part)
            || part.chars().all(|c| matches!(c, '-' | '+' | '/'))
    };
    !parts.is_empty()
        && parts.iter().all(|part| {
            (has_opus && CHANNEL_COUNTS.contains(&trim_punctuation(part)))
                || part.split('.').all(is_noise)
        })
}

fn normalize_separators(input: &str) -> (String, bool) {
    let underscores = input.replace('_', " ");
    let dot_count = underscores.matches('.').count();
    let space_count = underscores.matches(' ').count();
    let dots_are_spaces =
        dot_count > 0 && (space_count == 0 || (dot_count >= 2 && dot_count > space_count));
    if !dots_are_spaces {
        return (underscores, false);
    }

    let mut out = String::with_capacity(underscores.len());
    for (index, segment) in underscores.split(' ').enumerate() {
        if index > 0 {
            out.push(' ');
        }
        if is_unambiguous_tech_token(segment) {
            out.push_str(segment);
        } else {
            out.push_str(&segment.replace('.', " "));
        }
    }
    (out, true)
}

fn strip_trailing_release_group(tokens: &mut Vec<&str>, dot_separated: bool) {
    let Some(&last) = tokens.last() else {
        return;
    };
    if parse_season_episode_token(last).is_some() {
        return;
    }
    if let Some((head, tail)) = last.rsplit_once('-') {
        if !head.is_empty() && !tail.is_empty() {
            let after_year_or_ep = (tokens.len() >= 2
                && is_year(head)
                && tail.bytes().any(|b| b.is_ascii_alphabetic()))
                || (parse_season_episode_token(head).is_some() && looks_like_release_group(tail));
            let after_dot_title =
                dot_separated && tokens.len() >= 2 && looks_like_release_group(tail);
            if after_year_or_ep || after_dot_title {
                *tokens.last_mut().unwrap() = head;
                return;
            }
        }
    }
    if dot_separated
        && tokens.len() >= 3
        && is_separator(tokens[tokens.len() - 2])
        && looks_like_release_group(last)
    {
        tokens.truncate(tokens.len() - 2);
    }
}

fn looks_like_release_group(token: &str) -> bool {
    if token.len() < 2
        || !token.bytes().all(|b| b.is_ascii_alphanumeric())
        || !token.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return false;
    }
    if is_roman_numeral(token) {
        return false;
    }
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    let all_upper = token
        .bytes()
        .filter(|b| b.is_ascii_alphabetic())
        .all(|b| b.is_ascii_uppercase());
    let has_internal_upper = token.bytes().skip(1).any(|b| b.is_ascii_uppercase());
    let has_lower = token.bytes().any(|b| b.is_ascii_lowercase());

    (token.len() >= 3 && all_upper)
        || (has_internal_upper && has_lower)
        || (token.len() >= 3 && has_digit)
}

fn is_roman_numeral(token: &str) -> bool {
    matches!(
        token,
        "II" | "III" | "IV" | "VI" | "VII" | "VIII" | "IX" | "XI" | "XII" | "XIII" | "XIV" | "XV"
    )
}

fn find_tech_cutoff(tokens: &[&str]) -> usize {
    let mut cutoff = None;
    for i in 1..tokens.len() {
        let is_pair_tech = i + 1 < tokens.len() && is_tech_pair(tokens[i], tokens[i + 1]);
        if (is_unambiguous_tech_token(tokens[i]) && !is_section_number(tokens, i))
            || is_pair_tech
            || is_tag_and_not_title_word(tokens, i)
        {
            cutoff = Some(i);
            break;
        }
    }
    let Some(mut cutoff) = cutoff else {
        return tokens.len();
    };
    let first_tag = tokens[1..cutoff]
        .iter()
        .rposition(|token| !is_context_release_token(token))
        .map_or(1, |last| last + 2);
    if ends_with_year_or_episode(&tokens[..first_tag]) {
        return first_tag;
    }
    while cutoff > first_tag && !is_capitalized_title_word(tokens, cutoff - 1) {
        cutoff -= 1;
    }
    cutoff
}

fn is_section_number(tokens: &[&str], index: usize) -> bool {
    let is_tag = |token: &&str| {
        is_unambiguous_tech_token(token)
            || is_context_release_token(token)
            || title_word(token).is_some()
    };
    matches!(tokens[index], "5.1" | "7.1")
        && !is_tag(&tokens[index - 1])
        && !tokens.get(index + 1).is_some_and(is_tag)
        && !ends_with_year_or_episode(&tokens[..index])
}

fn is_capitalized_title_word(tokens: &[&str], index: usize) -> bool {
    match tokens[index] {
        "Max" | "Stan" | "Web" => true,
        "Special" => !tokens
            .get(index + 1)
            .is_some_and(|next| next.eq_ignore_ascii_case("edition")),
        _ => false,
    }
}

fn is_tag_and_not_title_word(tokens: &[&str], index: usize) -> bool {
    let Some(word) = title_word(tokens[index]) else {
        return false;
    };
    let (before, after) = (&tokens[..index], &tokens[index + 1..]);
    let named = before
        .iter()
        .rposition(|token| !is_separator(token) && !is_context_release_token(token))
        .map_or(before, |last| &before[..=last]);
    if ends_with_year_or_episode(named) {
        return true;
    }
    let follows_year_or_episode =
        || (1..index).any(|end| ends_with_year_or_episode(&before[..end]));
    if word == "proper" {
        trim_punctuation(tokens[index]).starts_with("PROPER")
            || (after.is_empty() && follows_year_or_episode())
    } else {
        let follows_tag = before
            .last()
            .is_some_and(|token| is_context_release_token(token));
        let follows_source = before.last().is_some_and(|token| {
            let token = trim_punctuation(token);
            SOURCE_TOKENS
                .iter()
                .any(|source| token.eq_ignore_ascii_case(source))
        });
        starts_with_channel_count(after)
            || (follows_source && before.len() > 1)
            || ((follows_tag || starts_with_video_codec(after)) && follows_year_or_episode())
    }
}

fn title_word(token: &str) -> Option<&'static str> {
    let trimmed = trim_punctuation(token);
    let word = trimmed.split_once('-').map_or(trimmed, |(word, _)| word);
    TITLE_WORD_TOKENS
        .iter()
        .copied()
        .find(|known| word.eq_ignore_ascii_case(known))
}

fn ends_with_year_or_episode(tokens: &[&str]) -> bool {
    let Some((last, before)) = tokens.split_last() else {
        return false;
    };
    unwrap_year(last).is_some()
        || find_tv_episode(tokens).is_some_and(|(_, end, _)| end == tokens.len())
        || (before.len() >= 2
            && is_separator(before[before.len() - 1])
            && parse_anime_episode_number(last).is_some())
}

fn starts_with_channel_count(tokens: &[&str]) -> bool {
    starts_with_joined(tokens, ".", CHANNEL_COUNTS)
}

fn starts_with_video_codec(tokens: &[&str]) -> bool {
    starts_with_joined(tokens, "", VIDEO_CODECS)
}

fn starts_with_joined(tokens: &[&str], separator: &str, known: &[&str]) -> bool {
    let part = |index: usize| {
        let token = trim_punctuation(tokens.get(index)?);
        Some(
            token
                .split('-')
                .next()
                .unwrap_or(token)
                .to_ascii_lowercase(),
        )
    };
    let Some(first) = part(0) else {
        return false;
    };
    known.contains(&first.as_str())
        || part(1)
            .is_some_and(|second| known.contains(&format!("{first}{separator}{second}").as_str()))
}

fn trim_punctuation(token: &str) -> &str {
    token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | ';'))
}

fn is_tech_pair(first: &str, second: &str) -> bool {
    let a = first.to_ascii_lowercase();
    let b = second
        .split('-')
        .next()
        .unwrap_or(second)
        .to_ascii_lowercase();
    matches!(
        (a.as_str(), b.as_str()),
        ("h" | "x", "264" | "265")
            | ("web", "dl" | "rip")
            | ("blu", "ray")
            | ("ddp5" | "dd5" | "aac5" | "dts5", "1")
            | ("ddp2" | "dd2" | "aac2", "0")
            | ("ddp7" | "dts7", "1")
            | ("10" | "8" | "12", "bit")
            | ("dual" | "multi", "audio")
            | ("dolby", "vision" | "atmos")
            | ("dts", "hd" | "x")
    )
}

fn is_unambiguous_tech_token(token: &str) -> bool {
    let trimmed = trim_punctuation(token);
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if TECH_TOKENS.contains(&lower.as_str()) || is_dimensions(&lower) {
        return true;
    }
    if let Some((head, tail)) = lower.split_once('-') {
        if !tail.is_empty() && (TECH_TOKENS.contains(&head) || is_dimensions(head)) {
            return true;
        }
    }
    false
}

fn is_context_release_token(token: &str) -> bool {
    let trimmed = trim_punctuation(token);
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    CONTEXT_RELEASE_TOKENS.contains(&lower.as_str())
}

fn is_dimensions(lower: &str) -> bool {
    let Some((w, h)) = lower.split_once('x') else {
        return false;
    };
    (3..=4).contains(&w.len())
        && (3..=4).contains(&h.len())
        && w.bytes().all(|b| b.is_ascii_digit())
        && h.bytes().all(|b| b.is_ascii_digit())
}

fn is_crc_hex(token: &str) -> bool {
    token.len() == 8 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_year(token: &str) -> bool {
    token.len() == 4
        && token.bytes().all(|b| b.is_ascii_digit())
        && token
            .parse::<u16>()
            .is_ok_and(|year| (1900..=2099).contains(&year))
}

fn unwrap_year(token: &str) -> Option<&str> {
    let inner = token
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(token);
    is_year(inner).then_some(inner)
}

fn is_separator(token: &str) -> bool {
    !token.is_empty()
        && token
            .chars()
            .all(|c| matches!(c, '-' | '–' | '—' | '·' | '|' | ':' | '/'))
}

fn trim_edge_separators<'a>(mut tokens: &'a [&'a str]) -> &'a [&'a str] {
    while let Some(&first) = tokens.first() {
        if is_separator(first) {
            tokens = &tokens[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = tokens.last() {
        if is_separator(last) {
            tokens = &tokens[..tokens.len() - 1];
        } else {
            break;
        }
    }
    tokens
}

fn split_episode_number(text: &str) -> Option<(u32, &str)> {
    let (digits, rest) = split_leading_digits(text);
    if !(1..=3).contains(&digits.len()) {
        return None;
    }
    let after_revision = rest.strip_prefix(['v', 'V']).and_then(|revision| {
        let (digits, rest) = split_leading_digits(revision);
        (1..=2).contains(&digits.len()).then_some(rest)
    });
    Some((digits.parse().ok()?, after_revision.unwrap_or(rest)))
}

fn split_leading_digits(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text.split_at(end)
}

fn parse_season_episode_token(token: &str) -> Option<String> {
    let bytes = token.as_bytes();
    if bytes.len() >= 4 && bytes[0].eq_ignore_ascii_case(&b's') {
        let mut i = 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let season_digits = &token[1..i];
        if (1..=2).contains(&season_digits.len())
            && i < bytes.len()
            && bytes[i].eq_ignore_ascii_case(&b'e')
        {
            let season: u32 = season_digits.parse().ok()?;
            let (ep, rest) = split_episode_number(&token[i + 1..])?;
            if rest.is_empty() {
                return Some(format!("S{season:02}E{ep:02}"));
            }
            let after_dash = rest.strip_prefix('-');
            let second = after_dash
                .unwrap_or(rest)
                .strip_prefix(['e', 'E'])
                .or(after_dash);
            if let Some((ep2, "")) = second.and_then(split_episode_number) {
                return Some(format!("S{season:02}E{ep:02}-E{ep2:02}"));
            }
        }
    }

    if let Some((season_str, ep_str)) = token.split_once(['x', 'X']) {
        if (1..=2).contains(&season_str.len())
            && (2..=3).contains(&ep_str.len())
            && season_str.bytes().all(|b| b.is_ascii_digit())
            && ep_str.bytes().all(|b| b.is_ascii_digit())
        {
            let season: u32 = season_str.parse().ok()?;
            let ep: u32 = ep_str.parse().ok()?;
            return Some(format!("S{season:02}E{ep:02}"));
        }
    }

    None
}

fn find_tv_episode(tokens: &[&str]) -> Option<(usize, usize, String)> {
    for (i, token) in tokens.iter().enumerate() {
        if let Some(code) = parse_season_episode_token(token) {
            return Some((i, i + 1, code));
        }
        if i + 3 < tokens.len()
            && tokens[i].eq_ignore_ascii_case("season")
            && tokens[i + 2].eq_ignore_ascii_case("episode")
            && (1..=2).contains(&tokens[i + 1].len())
            && (1..=3).contains(&tokens[i + 3].len())
            && tokens[i + 1].bytes().all(|b| b.is_ascii_digit())
            && tokens[i + 3].bytes().all(|b| b.is_ascii_digit())
        {
            let season: u32 = tokens[i + 1].parse().ok()?;
            let ep: u32 = tokens[i + 3].parse().ok()?;
            return Some((i, i + 4, format!("S{season:02}E{ep:02}")));
        }
    }
    None
}

fn format_tv_episode(tokens: &[&str]) -> Option<String> {
    let (start, end, code) = find_tv_episode(tokens)?;
    let show_tokens = trim_edge_separators(&tokens[..start]);
    let ep_tokens = trim_edge_separators(&tokens[end..]);
    let show = format_plain_or_movie(show_tokens);
    let ep_title = ep_tokens.join(" ");

    let mut parts = Vec::with_capacity(3);
    if !show.is_empty() {
        parts.push(show);
    }
    parts.push(code);
    if !ep_title.is_empty() {
        parts.push(ep_title);
    }
    Some(parts.join(" · "))
}

fn parse_anime_episode_number(token: &str) -> Option<&str> {
    let base = token
        .split_once(['v', 'V'])
        .filter(|(_, ver)| !ver.is_empty() && ver.bytes().all(|b| b.is_ascii_digit()))
        .map_or(token, |(num, _)| num);
    if (1..=4).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_digit()) && !is_year(base) {
        Some(base)
    } else {
        None
    }
}

fn format_anime_episode(tokens: &[&str]) -> Option<String> {
    for i in 1..tokens.len().saturating_sub(1) {
        if !is_separator(tokens[i]) {
            continue;
        }
        let Some(ep) = parse_anime_episode_number(tokens[i + 1]) else {
            continue;
        };
        let show_tokens = trim_edge_separators(&tokens[..i]);
        let has_word = show_tokens
            .iter()
            .any(|t| t.chars().any(char::is_alphabetic));
        if !has_word {
            continue;
        }
        let rest = trim_edge_separators(&tokens[i + 2..]);
        let show = show_tokens.join(" ");
        if rest.is_empty() {
            return Some(format!("{show} · {ep}"));
        }
        if is_separator(tokens[i + 2]) {
            let ep_title = rest.join(" ");
            return Some(format!("{show} · {ep} · {ep_title}"));
        }
    }
    None
}

fn format_plain_or_movie(tokens: &[&str]) -> String {
    let tokens = trim_edge_separators(tokens);
    if tokens.is_empty() {
        return String::new();
    }
    if tokens.len() >= 2 {
        if let Some(year) = unwrap_year(tokens[tokens.len() - 1]) {
            let title_tokens = trim_edge_separators(&tokens[..tokens.len() - 1]);
            if !title_tokens.is_empty() {
                return format!("{} ({year})", title_tokens.join(" "));
            }
        }
    }
    tokens.join(" ")
}

fn collapse_spaces(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::display_title;

    #[test]
    fn standardizes_tv_episodes_and_removes_release_noise_and_extensions() {
        assert_eq!(
            display_title(
                "Dexter.Resurrection.S02E02.Fallen.1080p.WEBRip.10Bit.DDP5.1.x265-NeoNoir.mkv"
            ),
            "Dexter Resurrection · S02E02 · Fallen"
        );
        assert_eq!(
            display_title("Breaking.Bad.S05E14.Ozymandias.2160p.WEB-DL.DDP5.1.H.265-FLUX.mkv"),
            "Breaking Bad · S05E14 · Ozymandias"
        );
        assert_eq!(
            display_title("Severance.S02E01.1080p.ATVP.WEB-DL.DDP5.1.Atmos.H.264-FLUX.mkv"),
            "Severance · S02E01"
        );
        assert_eq!(
            display_title("The.Last.of.Us.S01E03.Long.Long.Time.HMAX.WEB-DL.1080p.mkv"),
            "The Last of Us · S01E03 · Long Long Time"
        );
        assert_eq!(
            display_title("Shogun.S01E01.Anjin.REPACK.1080p.WEB-DL.mp4"),
            "Shogun · S01E01 · Anjin"
        );
        assert_eq!(
            display_title("The.Office.US.S02E01E02.The.Dundies.720p.BluRay.x264.mkv"),
            "The Office US · S02E01-E02 · The Dundies"
        );
        assert_eq!(
            display_title("Game of Thrones - 1x09 - Baelor [1080p].mp4"),
            "Game of Thrones · S01E09 · Baelor"
        );
        assert_eq!(
            display_title("Doctor.Who.2005.S01E01.Rose.1080p.BluRay.mkv"),
            "Doctor Who (2005) · S01E01 · Rose"
        );
    }

    #[test]
    fn standardizes_movies_and_preserves_year_titles() {
        assert_eq!(
            display_title("Inception.2010.2160p.UHD.BluRay.REMUX.HDR.HEVC.DTS-HD.MA.5.1-FGT.mkv"),
            "Inception (2010)"
        );
        assert_eq!(
            display_title("Dune.Part.Two.2024.IMAX.1080p.WEB-DL.DDP5.1.Atmos.H.264-FLUX.mkv"),
            "Dune Part Two (2024)"
        );
        assert_eq!(
            display_title("Blade.Runner.2049.2017.2160p.UHD.BluRay.mkv"),
            "Blade Runner 2049 (2017)"
        );
        assert_eq!(
            display_title("1917.2019.1080p.BluRay.x264-SPARKS.mkv"),
            "1917 (2019)"
        );
        assert_eq!(display_title("1917.mkv"), "1917");
        assert_eq!(
            display_title("Spider-Man.No.Way.Home.2021.1080p.BluRay.x264.YIFY.mp4"),
            "Spider-Man No Way Home (2021)"
        );
        assert_eq!(
            display_title("The Matrix (1999) [1080p BluRay x265].mkv"),
            "The Matrix (1999)"
        );
    }

    #[test]
    fn keeps_title_words_that_are_also_release_tags() {
        for (name, title) in [
            ("Mr. Holland's Opus (1995).mkv", "Mr. Holland's Opus (1995)"),
            (
                "Mr.Hollands.Opus.1995.1080p.BluRay.x264.mkv",
                "Mr Hollands Opus (1995)",
            ),
            (
                "A Proper Violence (2011) [1080p].mkv",
                "A Proper Violence (2011)",
            ),
            (
                "Show.S01E02.Magnum.Opus.720p.HDTV.mkv",
                "Show · S01E02 · Magnum Opus",
            ),
            ("Inception.2010.PROPER.1080p.BluRay.mkv", "Inception (2010)"),
            ("Inception.2010.Opus.mkv", "Inception (2010)"),
            ("Show.S01E02.Pilot.PROPER.720p.mkv", "Show · S01E02 · Pilot"),
            ("show.s01e02.pilot.proper.720p.mkv", "show · S01E02 · pilot"),
            ("Show - 05 (Opus 1080p).mkv", "Show · 05"),
            ("Show.S01E02.PROPER.mkv", "Show · S01E02"),
            ("Show.S01E02.Pilot.PROPER.mkv", "Show · S01E02 · Pilot"),
            ("Inception.2010.PROPER-SPARKS.mkv", "Inception (2010)"),
            ("Show.S01E02.PROPER-LOL.mkv", "Show · S01E02"),
            ("Inception.2010.Opus-GRP.mkv", "Inception (2010)"),
            ("Inception.2010.WEB.Opus.x264-GRP.mkv", "Inception (2010)"),
            ("Inception.2010.EXTENDED.Opus.1080p.mkv", "Inception (2010)"),
            ("Show.S01E02.AMZN.Opus.1080p.mkv", "Show · S01E02"),
            ("[Group] Show - 05 Opus 1080p.mkv", "Show · 05"),
            ("Show - 05 Proper.mkv", "Show · 05"),
            ("Show Season 1 Episode 2 Opus 1080p.mkv", "Show · S01E02"),
            ("show.s01e02.pilot.proper.mkv", "show · S01E02 · pilot"),
            ("Inception.2010.Extended.Proper.mkv", "Inception (2010)"),
            ("Show.S01E02.Pilot.Opus.2.0.mkv", "Show · S01E02 · Pilot"),
            ("Show.S01E02.Pilot.Opus.H.264.mkv", "Show · S01E02 · Pilot"),
            (
                "Show.S01E02.Pilot.WEB.Opus-GRP.mkv",
                "Show · S01E02 · Pilot",
            ),
            ("Show S01E02 Pilot Opus 5.1.mkv", "Show · S01E02 · Pilot"),
            ("Mr.Hollands.Opus.x264.mkv", "Mr Hollands Opus"),
            ("Concert Opus 2.0.mkv", "Concert"),
            ("Movie.Name.WEB.Opus.1080p.mkv", "Movie Name"),
            ("Movie.Name.WEB.Opus.x264-GRP.mkv", "Movie Name"),
            ("Inception (2010) - Opus 1080p.mkv", "Inception (2010)"),
            ("Show - S01E02 - Opus.mkv", "Show · S01E02"),
            ("Movie (2010) (Opus, 1080p).mkv", "Movie (2010)"),
            ("Movie (2010) (Opus-1080p).mkv", "Movie (2010)"),
            ("Movie (2010) (Opus 2.0).mkv", "Movie (2010)"),
            ("Movie (2010) (1080p.x264).mkv", "Movie (2010)"),
        ] {
            assert_eq!(display_title(name), title, "{name}");
        }
    }

    #[test]
    fn keeps_title_words_next_to_release_tags() {
        for (name, title) in [
            ("Mad.Max.1080p.BluRay.x264.mkv", "Mad Max"),
            ("Mad.Max.1979.1080p.mkv", "Mad Max (1979)"),
            ("Charlottes.Web.1080p.BluRay.mkv", "Charlottes Web"),
            (
                "Show.S01E02.The.Special.1080p.WEB-DL.mkv",
                "Show · S01E02 · The Special",
            ),
            ("Movie.Special.Edition.1080p.mkv", "Movie"),
            ("Movie.2023.Max.WEB-DL.1080p.mkv", "Movie (2023)"),
            ("Show.S01E01.Web.x264.mkv", "Show · S01E01"),
            ("Movie.Name.MAX.WEB-DL.1080p.mkv", "Movie Name"),
            ("Lecture 5.1 Introduction.mp4", "Lecture 5.1 Introduction"),
            ("Lecture 7.1.mp4", "Lecture 7.1"),
            ("Concert AAC 5.1.mkv", "Concert"),
            ("Concert 5.1 FLAC.mkv", "Concert"),
            ("Movie (2010) 5.1.mkv", "Movie (2010)"),
            ("Show S01E02 5.1.mkv", "Show · S01E02"),
        ] {
            assert_eq!(display_title(name), title, "{name}");
        }
    }

    #[test]
    fn standardizes_anime_fansubs() {
        assert_eq!(
            display_title("[SubsPlease] Sousou no Frieren - 05 (1080p) [A1B2C3D4].mkv"),
            "Sousou no Frieren · 05"
        );
        assert_eq!(
            display_title("[SubsPlease] Frieren - 05v2 (1080p) [1234ABCD].mkv"),
            "Frieren · 05"
        );
        assert_eq!(
            display_title("[Judas] Vinland Saga - S02E04 [1080p][HEVC x265 10bit][Eng-Subs].mkv"),
            "Vinland Saga · S02E04"
        );
        assert_eq!(
            display_title("[Judas] Vinland Saga - S02E04v2 [1080p].mkv"),
            "Vinland Saga · S02E04"
        );
        assert_eq!(
            display_title("Vinland.Saga.S02E04V3.Father.1080p.mkv"),
            "Vinland Saga · S02E04 · Father"
        );
        assert_eq!(display_title("Show S02E04vs.mkv"), "Show S02E04vs");
        for name in [
            "Show - S01E01v2-E02v2 [1080p].mkv",
            "Show - S01E01v2-E02 [1080p].mkv",
            "Show - S01E01-E02v2.mkv",
            "Show - S01E01v2-02v2.mkv",
            "Show - S01E01v2E02.mkv",
            "Show - S01E01-E02.mkv",
        ] {
            assert_eq!(display_title(name), "Show · S01E01-E02", "{name}");
        }
        assert_eq!(display_title("Show.S01E01v2-GRP.mkv"), "Show · S01E01");
    }

    #[test]
    fn strips_media_extensions_and_preserves_normal_and_non_ascii_titles() {
        assert_eq!(display_title("clip.mpv"), "clip");
        assert_eq!(display_title("VIDEO.MP4"), "VIDEO");
        assert_eq!(display_title("embedded-srt.mkv"), "embedded-srt");
        assert_eq!(display_title("queue-second.mkv"), "queue-second");
        assert_eq!(display_title("second 媒体.mkv"), "second 媒体");
        assert_eq!(display_title("01 - Track Name.flac"), "01 - Track Name");
        assert_eq!(display_title("Charlotte's Web.mkv"), "Charlotte's Web");
        assert_eq!(display_title("Mr. Robot"), "Mr. Robot");
        assert_eq!(display_title("1080p.mkv"), "1080p");
        assert_eq!(display_title(""), "");
    }

    #[test]
    fn strips_trailing_release_groups_without_breaking_hyphenated_titles() {
        assert_eq!(
            display_title("Dexter.Resurrection.S02E02.Fallen-NeoNoir.mkv"),
            "Dexter Resurrection · S02E02 · Fallen"
        );
        assert_eq!(
            display_title("Show.S01E01.Pilot-NTb.mkv"),
            "Show · S01E01 · Pilot"
        );
        assert_eq!(
            display_title("Severance.S02E01-FLUX.mkv"),
            "Severance · S02E01"
        );
        assert_eq!(
            display_title("Inception.2010-SPARKS.mkv"),
            "Inception (2010)"
        );
        assert_eq!(display_title("Movie.Title-SPARKS.mkv"), "Movie Title");
        assert_eq!(
            display_title("Spider-Man.Across.the.Spider-Verse.mkv"),
            "Spider-Man Across the Spider-Verse"
        );
        assert_eq!(display_title("The.X-Files.mkv"), "The X-Files");
        assert_eq!(display_title("Pixar.WALL-E.mkv"), "Pixar WALL-E");
        assert_eq!(display_title("Dune.Part-II.mkv"), "Dune Part-II");
        assert_eq!(display_title("The.Office-US.mkv"), "The Office-US");
        assert_eq!(
            display_title("2025-04-12_family_trip.mp4"),
            "2025-04-12 family trip"
        );
    }
}
