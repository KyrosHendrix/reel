use reel_model::{repeats, PlayerState};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkipTarget {
    Seek(f64),
    NextEpisode,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkipPrompt {
    pub label: &'static str,
    pub target: SkipTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SegmentKind {
    Recap,
    Intro,
    Credits,
    Preview,
}

pub fn active_skip(state: &PlayerState, time: f64) -> Option<SkipPrompt> {
    if state.idle_active || !time.is_finite() || state.duration <= 0.0 || state.chapter_list.is_empty()
    {
        return None;
    }

    let mut chapters: Vec<(f64, Option<&str>)> = state
        .chapter_list
        .iter()
        .filter(|chapter| chapter.time.is_finite() && chapter.time >= 0.0)
        .map(|chapter| (chapter.time, chapter.title.as_deref()))
        .collect();
    if chapters.is_empty() {
        return None;
    }
    chapters.sort_by(|a, b| a.0.total_cmp(&b.0));

    let index = chapters.iter().rposition(|(start, _)| *start <= time)?;
    let (start, title) = chapters[index];
    let title = title?;
    let next_start = chapters
        .get(index + 1)
        .map(|(next, _)| *next)
        .filter(|&next| next > start && next < state.duration - 0.25);
    let end = next_start.unwrap_or(state.duration);
    let len = end - start;
    if len < 2.0 {
        return None;
    }

    let kind = classify_chapter(title, start, len, state.duration, next_start.is_some())?;
    match kind {
        SegmentKind::Recap => next_start.map(|next| SkipPrompt {
            label: "Skip recap",
            target: SkipTarget::Seek(next),
        }),
        SegmentKind::Intro => next_start.map(|next| SkipPrompt {
            label: "Skip intro",
            target: SkipTarget::Seek(next),
        }),
        SegmentKind::Credits => {
            if let Some(next) = next_start {
                Some(SkipPrompt {
                    label: "Skip credits",
                    target: SkipTarget::Seek(next),
                })
            } else if has_next_episode(state) {
                Some(SkipPrompt {
                    label: "Next episode",
                    target: SkipTarget::NextEpisode,
                })
            } else {
                None
            }
        }
        SegmentKind::Preview => {
            if let Some(next) = next_start {
                Some(SkipPrompt {
                    label: "Skip preview",
                    target: SkipTarget::Seek(next),
                })
            } else if has_next_episode(state) {
                Some(SkipPrompt {
                    label: "Next episode",
                    target: SkipTarget::NextEpisode,
                })
            } else {
                None
            }
        }
    }
}

fn has_next_episode(state: &PlayerState) -> bool {
    if state.playlist.len() < 2 {
        return false;
    }
    let last = state
        .playlist
        .last()
        .is_some_and(|entry| entry.current == Some(true));
    !last || repeats(&state.loop_playlist)
}

fn classify_chapter(
    raw_title: &str,
    start: f64,
    len: f64,
    duration: f64,
    has_next_chapter: bool,
) -> Option<SegmentKind> {
    let normalized = normalize_chapter_title(raw_title);
    if normalized.is_empty() {
        return None;
    }
    let s = normalized.as_str();

    let is_recap = matches!(
        s,
        "recap" | "previously" | "last time" | "story so far" | "the story so far"
    ) || s.starts_with("previously on ")
        || s.starts_with("last time on ");
    if is_recap {
        return (has_next_chapter && len <= 300.0 && start < duration * 0.5)
            .then_some(SegmentKind::Recap);
    }

    let is_intro = matches!(
        s,
        "intro"
            | "opening"
            | "opening credits"
            | "opening theme"
            | "opening sequence"
            | "opening song"
            | "opening title"
            | "opening titles"
            | "op"
            | "op theme"
            | "op song"
            | "main title"
            | "main titles"
            | "title sequence"
            | "title card"
            | "theme"
            | "theme song"
    );
    if is_intro {
        return (has_next_chapter && len <= 300.0 && start < duration * 0.5)
            .then_some(SegmentKind::Intro);
    }

    if s == "credits" {
        if has_next_chapter && len <= 300.0 && start < duration * 0.35 {
            return Some(SegmentKind::Intro);
        }
        if start >= duration * 0.5 {
            return Some(SegmentKind::Credits);
        }
        return None;
    }

    let is_credits = matches!(
        s,
        "outro"
            | "ending"
            | "ending credits"
            | "ending theme"
            | "ending sequence"
            | "ending song"
            | "end credits"
            | "closing"
            | "closing credits"
            | "closing theme"
            | "ed"
            | "ed theme"
            | "ed song"
            | "staff credits"
            | "cast and crew"
    );
    if is_credits {
        return (start >= duration * 0.4 || !has_next_chapter).then_some(SegmentKind::Credits);
    }

    let is_preview = matches!(
        s,
        "preview"
            | "next time"
            | "next episode"
            | "next episode preview"
            | "coming up"
            | "sneak peek"
    ) || s.starts_with("next time on ")
        || (s == "teaser" && start >= duration * 0.6);
    if is_preview {
        return Some(SegmentKind::Preview);
    }

    None
}

fn normalize_chapter_title(raw: &str) -> String {
    let mut text = strip_bracketed(raw).trim().to_ascii_lowercase();
    text = strip_leading_chapter_prefix(&text);
    let spaced: String = text
        .chars()
        .map(|c| {
            if matches!(c, '_' | '.' | '-' | '–' | '—' | ':' | '/') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut words: Vec<&str> = spaced.split_whitespace().collect();
    if words.len() == 2
        && matches!(
            words[0],
            "op" | "ed" | "intro" | "outro" | "opening" | "ending" | "recap" | "preview"
        )
        && words[1].len() <= 2
        && words[1].bytes().all(|b| b.is_ascii_digit())
    {
        words.pop();
    }
    words.join(" ")
}

fn strip_bracketed(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth_round = 0usize;
    let mut depth_square = 0usize;
    for ch in input.chars() {
        match ch {
            '(' => depth_round += 1,
            ')' => depth_round = depth_round.saturating_sub(1),
            '[' => depth_square += 1,
            ']' => depth_square = depth_square.saturating_sub(1),
            _ if depth_round == 0 && depth_square == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn strip_leading_chapter_prefix(input: &str) -> String {
    let mut s = input.trim_start();
    for prefix in ["chapter ", "ch. ", "ch "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
            break;
        }
    }
    let digit_end = s
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digit_end > 0 && digit_end <= 3 {
        let after = &s[digit_end..];
        let trimmed = after.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix('.')
            .or_else(|| trimmed.strip_prefix(':'))
            .or_else(|| trimmed.strip_prefix('-'))
            .or_else(|| trimmed.strip_prefix('–'))
            .or_else(|| trimmed.strip_prefix('—'))
            .or_else(|| trimmed.strip_prefix(')'))
        {
            let rest = rest.trim_start();
            if !rest.is_empty() {
                return rest.to_owned();
            }
        } else if after.starts_with(' ') && !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    input.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reel_model::{Chapter, QueueEntry};
    use serde_json::json;
    use std::sync::Arc;

    fn chapter(time: f64, title: &str) -> Chapter {
        Chapter {
            time,
            title: Some(title.into()),
        }
    }

    fn state_with(chapters: Vec<Chapter>, duration: f64, playlist_len: usize, current: usize) -> PlayerState {
        let playlist: Arc<[QueueEntry]> = (0..playlist_len)
            .map(|i| QueueEntry {
                id: i as i64,
                filename: format!("ep{i}.mkv"),
                title: None,
                current: Some(i == current),
            })
            .collect();
        PlayerState {
            idle_active: false,
            duration,
            chapter_list: chapters,
            playlist,
            ..PlayerState::default()
        }
    }

    #[test]
    fn detects_recap_intro_credits_and_preview_chapters() {
        let state = state_with(
            vec![
                chapter(0.0, "01. Previously on Dexter"),
                chapter(45.0, "Cold Open"),
                chapter(180.0, "02. Intro"),
                chapter(270.0, "Act 1"),
                chapter(2400.0, "End Credits"),
                chapter(2520.0, "Next Time on Dexter"),
            ],
            2580.0,
            2,
            0,
        );

        assert_eq!(
            active_skip(&state, 10.0),
            Some(SkipPrompt {
                label: "Skip recap",
                target: SkipTarget::Seek(45.0),
            })
        );
        assert_eq!(active_skip(&state, 60.0), None);
        assert_eq!(
            active_skip(&state, 200.0),
            Some(SkipPrompt {
                label: "Skip intro",
                target: SkipTarget::Seek(270.0),
            })
        );
        assert_eq!(active_skip(&state, 500.0), None);
        assert_eq!(
            active_skip(&state, 2410.0),
            Some(SkipPrompt {
                label: "Skip credits",
                target: SkipTarget::Seek(2520.0),
            })
        );
        assert_eq!(
            active_skip(&state, 2530.0),
            Some(SkipPrompt {
                label: "Next episode",
                target: SkipTarget::NextEpisode,
            })
        );
    }

    #[test]
    fn handles_anime_op_ed_and_repeat_all_next_episode() {
        let mut state = state_with(
            vec![
                chapter(0.0, "OP 1 (TV Size)"),
                chapter(90.0, "Part A"),
                chapter(1320.0, "ED 1"),
            ],
            1410.0,
            2,
            1,
        );

        assert_eq!(
            active_skip(&state, 15.0),
            Some(SkipPrompt {
                label: "Skip intro",
                target: SkipTarget::Seek(90.0),
            })
        );
        assert_eq!(active_skip(&state, 1330.0), None);

        state.loop_playlist = json!("inf");
        assert_eq!(
            active_skip(&state, 1330.0),
            Some(SkipPrompt {
                label: "Next episode",
                target: SkipTarget::NextEpisode,
            })
        );
    }

    #[test]
    fn avoids_false_positives_on_story_chapters_and_early_teasers() {
        let state = state_with(
            vec![
                chapter(0.0, "Teaser"),
                chapter(120.0, "Hope"),
                chapter(600.0, "Opening Act"),
                chapter(1200.0, "Redemption"),
                chapter(1800.0, "Epilogue"),
            ],
            2400.0,
            2,
            0,
        );

        for time in [10.0, 150.0, 650.0, 1250.0, 1850.0] {
            assert_eq!(active_skip(&state, time), None, "time {time}");
        }
    }

    #[test]
    fn disambiguates_generic_credits_by_position() {
        let state = state_with(
            vec![
                chapter(0.0, "Credits"),
                chapter(90.0, "Episode"),
                chapter(2300.0, "Credits"),
            ],
            2400.0,
            2,
            0,
        );
        assert_eq!(
            active_skip(&state, 10.0),
            Some(SkipPrompt {
                label: "Skip intro",
                target: SkipTarget::Seek(90.0),
            })
        );
        assert_eq!(
            active_skip(&state, 2310.0),
            Some(SkipPrompt {
                label: "Next episode",
                target: SkipTarget::NextEpisode,
            })
        );
    }
}
