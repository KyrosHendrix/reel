use super::super::queue::{lock_for_update, read_json_or_default, write_json};
use super::{episode, longest_shared, stamp, Episode, Print, Prints, Stamp, FRAME, HEAD_SECONDS};
use reel_model::IntroRange;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const PRINT_VERSION: u32 = 1;
const PRINTS_PER_SEASON: usize = 2;
const MIN_COVERAGE: f64 = 0.6;
const MIN_SECONDS: f64 = 15.0;
const MAX_SECONDS: f64 = 180.0;
const SILENT_FRAME: &str = "--------";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Origin {
    Saved,
    Detected,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct LearnedIntro {
    pub(super) season: u32,
    pub(super) source: Stamp,
    pub(super) origin: Origin,
    pub(super) range: IntroRange,
    version: u32,
    frames: String,
}

impl LearnedIntro {
    fn retired(&self) -> bool {
        self.frames.is_empty()
    }

    pub(super) fn id(&self) -> String {
        format!(
            "{}|{:.3}|{:.3}",
            self.source.path, self.range.start, self.range.end
        )
    }
}

type Library = BTreeMap<String, Vec<LearnedIntro>>;

pub(super) fn show_of(media: &Path) -> Option<Episode> {
    episode(media.file_stem()?.to_str()?).filter(|found| !found.series.is_empty())
}

fn learnable(range: IntroRange) -> bool {
    (MIN_SECONDS..=MAX_SECONDS).contains(&(range.end - range.start))
}

fn edit<T>(store: &Path, change: impl FnOnce(&mut Library) -> T) -> Result<T, String> {
    let _lock = lock_for_update(store)?;
    let mut library: Library = read_json_or_default(store)?;
    let result = change(&mut library);
    write_json(store, &library)?;
    Ok(result)
}

pub(super) fn known(store: &Path, show: &Episode) -> Vec<LearnedIntro> {
    let mut prints = entries(store, show);
    prints.retain(|print| !print.retired());
    prints
}

fn entries(store: &Path, show: &Episode) -> Vec<LearnedIntro> {
    let mut library: Library = read_json_or_default(store).unwrap_or_default();
    let mut prints = library.remove(&show.series).unwrap_or_default();
    prints.retain(|print| print.version == PRINT_VERSION);
    prints
}

fn saved_capacity(prints: &[LearnedIntro], season: u32) -> usize {
    let active = prints.iter().filter(|print| {
        print.season == season && print.origin == Origin::Saved && !print.retired()
    });
    PRINTS_PER_SEASON.saturating_sub(active.count())
}

fn encode(frames: &[Option<u32>]) -> String {
    frames
        .iter()
        .map(|frame| frame.map_or_else(|| SILENT_FRAME.into(), |bits| format!("{bits:08x}")))
        .collect()
}

fn decode(frames: &str) -> Vec<Option<u32>> {
    let (frames, _) = frames.as_bytes().as_chunks::<{ SILENT_FRAME.len() }>();
    frames
        .iter()
        .map(|frame| u32::from_str_radix(std::str::from_utf8(frame).ok()?, 16).ok())
        .collect()
}

fn match_in(head: &Print, learned: &LearnedIntro) -> Option<IntroRange> {
    let wanted = decode(&learned.frames);
    let shared = longest_shared(&head.frames, &wanted, |shared| {
        (MIN_SECONDS..=MAX_SECONDS).contains(&(shared.len as f64 * FRAME))
            && shared.len as f64 >= MIN_COVERAGE * wanted.len() as f64
    })?;
    let start = head.offset + shared.a as f64 * FRAME;
    let range = IntroRange {
        start,
        end: start + shared.len as f64 * FRAME,
    };
    range.valid_for(head.duration).then_some(range)
}

pub(super) fn search<'a>(
    head: &Print,
    prints: &'a [LearnedIntro],
    season: u32,
) -> Option<(IntroRange, &'a LearnedIntro)> {
    [true, false].into_iter().find_map(|same_season| {
        prints
            .iter()
            .filter(|print| (print.season == season) == same_season)
            .filter_map(|print| Some((match_in(head, print)?, print)))
            .max_by(|(x, _), (y, _)| (x.end - x.start).total_cmp(&(y.end - y.start)))
    })
}

pub(super) fn remember(
    store: &Path,
    show: &Episode,
    origin: Origin,
    source: Stamp,
    range: IntroRange,
    head: &Print,
) -> Result<bool, String> {
    let frame_at = |time: f64| ((time - head.offset) / FRAME).round().max(0.0) as usize;
    let Some(frames) = head.frames.get(frame_at(range.start)..frame_at(range.end)) else {
        return Ok(false);
    };
    if !learnable(range) || frames.iter().all(Option::is_none) {
        return Ok(false);
    }
    let learned = LearnedIntro {
        season: show.season,
        source,
        origin,
        range,
        version: PRINT_VERSION,
        frames: encode(frames),
    };
    edit(store, |library| {
        let prints = library.entry(show.series.clone()).or_default();
        prints.retain(|print| print.version == PRINT_VERSION);
        let saved_for_source = prints.iter().find(|print| {
            print.origin == Origin::Saved && print.source.path == learned.source.path
        });
        if saved_for_source.is_some_and(|saved| {
            learned.origin == Origin::Detected
                || (saved.range == learned.range
                    && (!saved.retired() || saved_capacity(prints, learned.season) == 0))
        }) {
            return false;
        }
        prints.retain(|print| print.source.path != learned.source.path);
        let season = learned.season;
        prints.push(learned);
        let active = |print: &LearnedIntro| print.season == season && !print.retired();
        while prints.iter().filter(|print| active(print)).count() > PRINTS_PER_SEASON {
            let oldest = |wanted: Option<Origin>| {
                prints.iter().position(|print| {
                    active(print) && wanted.is_none_or(|origin| print.origin == origin)
                })
            };
            let Some(index) = oldest(Some(Origin::Detected)).or_else(|| oldest(None)) else {
                break;
            };
            if prints[index].origin == Origin::Saved {
                prints[index].frames.clear();
            } else {
                prints.remove(index);
            }
        }
        true
    })
}

pub(in crate::player) fn forget_rejected(
    store: &Path,
    media: &str,
    matched: Option<&str>,
) -> Result<(), String> {
    if !store.exists() {
        return Ok(());
    }
    edit(store, |library| {
        for prints in library.values_mut() {
            prints.retain(|print| {
                print.origin != Origin::Detected
                    || (print.source.path != media && Some(print.source.path.as_str()) != matched)
            });
        }
        library.retain(|_, prints| !prints.is_empty());
    })
}

pub(super) fn follow_saved_intros(
    store: &Path,
    saved: &Path,
    show: &Episode,
    mpv: &Path,
    prints: &mut Prints,
    cancelled: &dyn Fn() -> bool,
) {
    let Ok(ranges) = read_json_or_default::<BTreeMap<String, IntroRange>>(saved) else {
        return;
    };
    let current = |print: &LearnedIntro| {
        print.origin != Origin::Saved || ranges.get(&print.source.path) == Some(&print.range)
    };
    let mut learned = entries(store, show);
    let before = learned.len();
    learned.retain(current);
    if learned.len() != before {
        let _ = edit(store, |library| {
            if let Some(prints) = library.get_mut(&show.series) {
                prints.retain(current);
            }
        });
    }
    let mut learn = |path: &Path, found: &Episode, range| {
        if !learnable(range) || range.end > HEAD_SECONDS || cancelled() {
            return false;
        }
        let Some(source) = stamp(path) else {
            return false;
        };
        let Ok(head) = prints.get(mpv, path, false, cancelled) else {
            return false;
        };
        remember(store, found, Origin::Saved, source, range, &head).unwrap_or(false)
    };
    for (media, range) in &ranges {
        let path = Path::new(media);
        let Some(found) = show_of(path).filter(|found| found.series == show.series) else {
            continue;
        };
        let already = learned.iter().any(|print| {
            print.origin == Origin::Saved && print.source.path == *media && print.range == *range
        });
        if !already {
            learn(path, &found, *range);
        }
    }
    let learned = entries(store, show);
    let mut room = BTreeMap::new();
    for retired in learned.iter().rev().filter(|print| print.retired()) {
        let free = room
            .entry(retired.season)
            .or_insert_with(|| saved_capacity(&learned, retired.season));
        if *free == 0 || !current(retired) {
            continue;
        }
        let path = Path::new(&retired.source.path);
        if show_of(path).is_some_and(|found| learn(path, &found, retired.range)) {
            *free -= 1;
        }
    }
}
