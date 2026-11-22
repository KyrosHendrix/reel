use super::queue::{lock_for_update, read_json_or_default, write_json};
use reel_model::IntroRange;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::UNIX_EPOCH;

const RATE: usize = 8000;
const WINDOW: usize = 1024;
const HOP: usize = 256;
const FRAME: f64 = HOP as f64 / RATE as f64;
const HEAD_SECONDS: f64 = 600.0;
const TAIL_SECONDS: f64 = 420.0;
const BANDS: usize = 33;
const SILENCE_RMS: f32 = 0.002;
const SIMILAR_BITS: u32 = 10;
const SMOOTHING: usize = 15;
const MIN_DENSITY: usize = 12;
const MAX_GAP: usize = 31;

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "webm", "mov", "ts", "wmv", "mpg", "mpeg", "flv",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Markers {
    pub size: u64,
    pub modified: u64,
    pub intro: Option<IntroRange>,
    pub credits: Option<f64>,
    pub intro_dismissed: bool,
}

impl Markers {
    fn fresh(path: &Path) -> Option<Self> {
        let (size, modified) = stamp(path)?;
        Some(Self {
            size,
            modified,
            ..Self::default()
        })
    }

    fn matches(&self, path: &Path) -> bool {
        stamp(path) == Some((self.size, self.modified))
    }
}

fn stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some((meta.len(), modified))
}

pub fn edit_store(
    store: &Path,
    edit: impl FnOnce(&mut BTreeMap<String, Markers>),
) -> Result<(), String> {
    let _lock = lock_for_update(store)?;
    let mut entries: BTreeMap<String, Markers> = read_json_or_default(store)?;
    edit(&mut entries);
    write_json(store, &entries)
}

pub fn spawn_analyzer(
    mpv: PathBuf,
    store: PathBuf,
    deliver: impl Fn(String, Markers) + Send + 'static,
) -> mpsc::Sender<String> {
    let (sender, receiver) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        while let Ok(mut media) = receiver.recv() {
            while let Ok(newer) = receiver.try_recv() {
                media = newer;
            }
            if let Some(markers) = markers_for(&mpv, &store, &media) {
                deliver(media, markers);
            }
        }
    });
    sender
}

fn markers_for(mpv: &Path, store: &Path, media: &str) -> Option<Markers> {
    let path = Path::new(media);
    if media.contains("://") || !path.is_file() {
        return None;
    }
    let cached: BTreeMap<String, Markers> = read_json_or_default(store).unwrap_or_default();
    if let Some(markers) = cached.get(media).filter(|markers| markers.matches(path)) {
        return Some(markers.clone());
    }
    let markers = analyze(mpv, path)?;
    let _ = edit_store(store, |entries| {
        entries.insert(media.to_string(), markers.clone());
    });
    Some(markers)
}

fn analyze(mpv: &Path, path: &Path) -> Option<Markers> {
    let mut markers = Markers::fresh(path)?;
    let partners = partners(path);
    if partners.is_empty() {
        return Some(markers);
    }
    let head = decode(mpv, path, false).ok()?;
    let tail = decode(mpv, path, true).ok()?;
    let head_print = fingerprint(&head.samples);
    let tail_print = fingerprint(&tail.samples);
    for (tried, partner) in partners.iter().enumerate() {
        if tried < 2 {
            if let Ok(other) = decode(mpv, partner, false) {
                if let Some(range) = shared_intro(&head, &head_print, &other) {
                    let longer = markers
                        .intro
                        .is_none_or(|known| range.end - range.start > known.end - known.start);
                    if longer {
                        markers.intro = Some(range);
                    }
                }
            }
        }
        if markers.credits.is_none() {
            if let Ok(other) = decode(mpv, partner, true) {
                markers.credits = shared_credits(&tail, &tail_print, &other);
            }
        }
        if tried >= 1 && markers.credits.is_some() {
            break;
        }
    }
    Some(markers)
}

struct Clip {
    samples: Vec<f32>,
    offset: f64,
    duration: f64,
}

fn decode(mpv: &Path, media: &Path, tail: bool) -> Result<Clip, String> {
    let mut command = Command::new(mpv);
    command.args([
        "--no-config",
        "--quiet",
        "--vid=no",
        "--sid=no",
        "--audio-channels=mono",
        "--audio-samplerate=8000",
        "--of=s16le",
        "--oac=pcm_s16le",
        "--term-playing-msg=REEL_DURATION=${=duration}",
        "--o=-",
    ]);
    if tail {
        command.arg(format!("--start=-{TAIL_SECONDS}"));
    } else {
        command.arg(format!("--length={HEAD_SECONDS}"));
    }
    command
        .arg("--")
        .arg(media)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("mpv could not decode {}", media.display()));
    }
    let duration = String::from_utf8_lossy(&output.stderr)
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("REEL_DURATION=")?
                .parse::<f64>()
                .ok()
        })
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .ok_or("mpv did not report a duration")?;
    let samples: Vec<f32> = output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair) as f32 / 32768.0)
        .collect();
    let length = samples.len() as f64 / RATE as f64;
    let offset = if tail {
        (duration - length).max(0.0)
    } else {
        0.0
    };
    Ok(Clip {
        samples,
        offset,
        duration,
    })
}

fn shared_intro(own: &Clip, own_print: &[Option<u32>], other: &Clip) -> Option<IntroRange> {
    let other_print = fingerprint(&other.samples);
    let shared = longest_shared(own_print, &other_print)?;
    let length = shared.len as f64 * FRAME;
    if !(15.0..=180.0).contains(&length) {
        return None;
    }
    let start = own.offset + shared.a as f64 * FRAME;
    let range = IntroRange {
        start,
        end: start + length,
    };
    range.valid_for(own.duration).then_some(range)
}

fn shared_credits(own: &Clip, own_print: &[Option<u32>], other: &Clip) -> Option<f64> {
    let other_print = fingerprint(&other.samples);
    let shared = longest_shared(own_print, &other_print)?;
    if (shared.len as f64 * FRAME) < 10.0 {
        return None;
    }
    let own_start = own.offset + shared.a as f64 * FRAME;
    let other_start = other.offset + shared.b as f64 * FRAME;
    let plausible = |start: f64, duration: f64| start >= duration * 0.5 && start < duration - 2.0;
    (plausible(own_start, own.duration) && plausible(other_start, other.duration))
        .then_some(own_start)
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (angle.cos(), angle.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = next;
            }
        }
        len <<= 1;
    }
}

fn fingerprint(samples: &[f32]) -> Vec<Option<u32>> {
    if samples.len() < WINDOW {
        return Vec::new();
    }
    let hann: Vec<f32> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / WINDOW as f32).cos())
        .collect();
    let edges: Vec<usize> = (0..=BANDS)
        .map(|k| {
            let frequency = 300.0 * 10f64.powf(k as f64 / BANDS as f64);
            (frequency * WINDOW as f64 / RATE as f64).round() as usize
        })
        .collect();
    let mut re = vec![0.0; WINDOW];
    let mut im = vec![0.0; WINDOW];
    let mut previous: Option<[f32; BANDS - 1]> = None;
    let mut prints = Vec::with_capacity((samples.len() - WINDOW) / HOP + 1);
    for start in (0..=samples.len() - WINDOW).step_by(HOP) {
        let frame = &samples[start..start + WINDOW];
        let rms = (frame.iter().map(|x| x * x).sum::<f32>() / WINDOW as f32).sqrt();
        for i in 0..WINDOW {
            re[i] = frame[i] * hann[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let energy: Vec<f32> = edges
            .windows(2)
            .map(|edge| {
                (edge[0]..edge[1])
                    .map(|k| re[k] * re[k] + im[k] * im[k])
                    .sum()
            })
            .collect();
        let mut difference = [0.0; BANDS - 1];
        for band in 0..BANDS - 1 {
            difference[band] = energy[band] - energy[band + 1];
        }
        let print = previous.filter(|_| rms > SILENCE_RMS).map(|previous| {
            (0..BANDS - 1).fold(0u32, |bits, band| {
                bits | (((difference[band] - previous[band]) > 0.0) as u32) << band
            })
        });
        prints.push(print);
        previous = (rms > SILENCE_RMS).then_some(difference);
    }
    prints
}

#[derive(Debug, PartialEq)]
struct Shared {
    a: usize,
    b: usize,
    len: usize,
}

fn longest_shared(a: &[Option<u32>], b: &[Option<u32>]) -> Option<Shared> {
    const STEP: usize = 4;
    let mut scores: Vec<(isize, u32)> = (-(b.len() as isize) + 1..a.len() as isize)
        .map(|shift| {
            let first = shift.max(0) as usize;
            let last = (b.len() as isize + shift).min(a.len() as isize) as usize;
            let hits = (first..last)
                .step_by(STEP)
                .filter(|&i| match (a[i], b[(i as isize - shift) as usize]) {
                    (Some(x), Some(y)) => (x ^ y).count_ones() <= SIMILAR_BITS,
                    _ => false,
                })
                .count() as u32;
            (shift, hits)
        })
        .filter(|(_, hits)| *hits >= 16)
        .collect();
    scores.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let shifts: HashSet<isize> = scores
        .iter()
        .take(24)
        .flat_map(|(shift, _)| (-2..=2).map(move |delta| shift + delta))
        .collect();
    shifts
        .into_iter()
        .filter_map(|shift| best_run(a, b, shift))
        .max_by(|x, y| x.len.cmp(&y.len).then(y.a.cmp(&x.a)))
}

fn best_run(a: &[Option<u32>], b: &[Option<u32>], shift: isize) -> Option<Shared> {
    let first = shift.max(0) as usize;
    let last = (b.len() as isize + shift).min(a.len() as isize);
    if last <= first as isize {
        return None;
    }
    let last = last as usize;
    let similar: Vec<bool> = (first..last)
        .map(|i| match (a[i], b[(i as isize - shift) as usize]) {
            (Some(x), Some(y)) => (x ^ y).count_ones() <= SIMILAR_BITS,
            _ => false,
        })
        .collect();
    let mut prefix = vec![0usize; similar.len() + 1];
    for (k, hit) in similar.iter().enumerate() {
        prefix[k + 1] = prefix[k] + *hit as usize;
    }
    let dense = |k: usize| {
        let low = k.saturating_sub(SMOOTHING);
        let high = (k + SMOOTHING + 1).min(similar.len());
        prefix[high] - prefix[low] >= MIN_DENSITY
    };
    let mut best: Option<(usize, usize)> = None;
    let mut current: Option<(usize, usize)> = None;
    for (k, &hit) in similar.iter().enumerate() {
        if !(hit && dense(k)) {
            continue;
        }
        current = match current {
            Some((start, end)) if k - end <= MAX_GAP => Some((start, k)),
            _ => Some((k, k)),
        };
        if let Some((start, end)) = current {
            if best.is_none_or(|(s, e)| end - start > e - s) {
                best = Some((start, end));
            }
        }
    }
    let (start, end) = best?;
    Some(Shared {
        a: first + start,
        b: (first as isize + start as isize - shift) as usize,
        len: end - start + 1,
    })
}

#[derive(Debug, PartialEq)]
struct Episode {
    series: String,
    season: u32,
    number: u32,
}

fn digits(bytes: &[u8], at: usize, max: usize) -> Option<(u32, usize)> {
    let count = bytes[at..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if count == 0 || count > max {
        return None;
    }
    let value = std::str::from_utf8(&bytes[at..at + count])
        .ok()?
        .parse()
        .ok()?;
    Some((value, at + count))
}

fn episode(stem: &str) -> Option<Episode> {
    let lower = stem.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let boundary = |at: usize| at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
    let series = |at: usize| {
        lower[..at]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    for at in 0..bytes.len() {
        if !boundary(at) {
            continue;
        }
        if bytes[at] == b's' {
            if let Some((season, next)) = digits(bytes, at + 1, 2) {
                if bytes.get(next) == Some(&b'e') {
                    if let Some((number, _)) = digits(bytes, next + 1, 3) {
                        return Some(Episode {
                            series: series(at),
                            season,
                            number,
                        });
                    }
                }
            }
        }
        if let Some((season, next)) = digits(bytes, at, 2) {
            if bytes.get(next) == Some(&b'x') {
                if let Some((number, end)) = digits(bytes, next + 1, 3) {
                    if bytes.get(end).is_none_or(|b| !b.is_ascii_alphanumeric()) {
                        return Some(Episode {
                            series: series(at),
                            season,
                            number,
                        });
                    }
                }
            }
        }
    }
    for marker in ["episode", "ep"] {
        let mut search = 0;
        while let Some(found) = lower[search..].find(marker) {
            let at = search + found;
            search = at + marker.len();
            if !boundary(at) {
                continue;
            }
            let rest = at + marker.len();
            let start = rest
                + bytes[rest..]
                    .iter()
                    .take_while(|b| matches!(b, b' ' | b'.' | b'_' | b'-'))
                    .count();
            if let Some((number, _)) = digits(bytes, start, 3) {
                return Some(Episode {
                    series: series(at),
                    season: 0,
                    number,
                });
            }
        }
    }
    None
}

fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| VIDEO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn episodes(path: &Path) -> Option<(Episode, Vec<(Episode, PathBuf)>)> {
    let own = episode(path.file_stem()?.to_str()?)?;
    let mut list: Vec<(Episode, PathBuf)> = std::fs::read_dir(path.parent()?)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|candidate| candidate.is_file() && is_video(candidate))
        .filter_map(|candidate| {
            let found = episode(candidate.file_stem()?.to_str()?)?;
            (found.series == own.series).then_some((found, candidate))
        })
        .collect();
    list.sort_by(|x, y| (x.0.season, x.0.number, &x.1).cmp(&(y.0.season, y.0.number, &y.1)));
    Some((own, list))
}

pub fn later_episodes(path: &Path) -> Vec<PathBuf> {
    let Some((own, list)) = episodes(path) else {
        return Vec::new();
    };
    list.into_iter()
        .filter(|(found, _)| (found.season, found.number) > (own.season, own.number))
        .map(|(_, path)| path)
        .collect()
}

fn partners(path: &Path) -> Vec<PathBuf> {
    let Some((own, list)) = episodes(path) else {
        return Vec::new();
    };
    let season: Vec<_> = list
        .into_iter()
        .filter(|(found, _)| found.season == own.season && found.number != own.number)
        .collect();
    let next = season.iter().find(|(found, _)| found.number > own.number);
    let previous = season
        .iter()
        .rev()
        .find(|(found, _)| found.number < own.number);
    let mut partners: Vec<PathBuf> = next
        .into_iter()
        .chain(previous)
        .map(|(_, path)| path.clone())
        .collect();
    for (_, path) in &season {
        if partners.len() >= 3 {
            break;
        }
        if !partners.contains(path) {
            partners.push(path.clone());
        }
    }
    partners
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: u64, seconds: f64) -> Vec<f32> {
        let mut state = seed;
        (0..(seconds * RATE as f64) as usize)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.4
            })
            .collect()
    }

    fn tone_mix(seed: u64, seconds: f64) -> Vec<f32> {
        let base = noise(seed, seconds);
        base.iter()
            .enumerate()
            .map(|(i, x)| {
                let t = i as f32 / RATE as f32;
                let pitch = 400.0 + 300.0 * ((t * 0.7).sin() + 1.0);
                x * 0.5 + 0.3 * (2.0 * std::f32::consts::PI * pitch * t).sin()
            })
            .collect()
    }

    #[test]
    fn shared_theme_is_found_at_each_offset() {
        let theme = tone_mix(7, 40.0);
        let episode = |seed: u64, before: f64, after: f64| {
            let mut samples = noise(seed, before);
            samples.extend(&theme);
            samples.extend(noise(seed + 1, after));
            samples
        };
        let a = fingerprint(&episode(1, 25.0, 30.0));
        let b = fingerprint(&episode(3, 61.3, 20.0));
        let shared = longest_shared(&a, &b).expect("theme match");
        assert!((shared.a as f64 * FRAME - 25.0).abs() < 0.5, "{shared:?}");
        assert!((shared.b as f64 * FRAME - 61.3).abs() < 0.5, "{shared:?}");
        assert!((shared.len as f64 * FRAME - 40.0).abs() < 1.0, "{shared:?}");
    }

    #[test]
    fn unrelated_audio_and_silence_do_not_match() {
        let a = fingerprint(&noise(11, 60.0));
        let b = fingerprint(&noise(12, 60.0));
        assert!(longest_shared(&a, &b).is_none_or(|shared| (shared.len as f64 * FRAME) < 5.0));
        let silence = fingerprint(&vec![0.0; RATE * 60]);
        assert!(silence.iter().all(Option::is_none));
        assert!(longest_shared(&silence, &silence).is_none());
    }

    #[test]
    fn episode_names_parse_across_common_layouts() {
        let parsed = |name: &str| episode(name).map(|e| (e.series, e.season, e.number));
        assert_eq!(
            parsed("Dexter.Resurrection.S02E03.Live.Free.and.Die.1080p"),
            Some(("dexterresurrection".into(), 2, 3))
        );
        assert_eq!(parsed("show 1x07 title"), Some(("show".into(), 1, 7)));
        assert_eq!(parsed("Episode 12"), Some(("".into(), 0, 12)));
        assert_eq!(
            parsed("Anime - Ep.05 [1080p]"),
            Some(("anime".into(), 0, 5))
        );
        assert_eq!(parsed("Movie.2019.1080p.x264"), None);
        assert_eq!(parsed("Blade Runner 2049"), None);
        assert_eq!(parsed("1920x1080 sample"), None);
    }

    #[test]
    fn later_episodes_and_partners_follow_season_order() {
        let dir = std::env::temp_dir().join(format!("reel-episodes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "Show.S01E10.mkv",
            "Show.S01E02.mkv",
            "Show.S01E01.mkv",
            "Show.S02E01.mkv",
            "Other.S01E03.mkv",
            "Show.S01E03.srt",
        ] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let names = |paths: Vec<PathBuf>| {
            paths
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let current = dir.join("Show.S01E02.mkv");
        assert_eq!(
            names(later_episodes(&current)),
            ["Show.S01E10.mkv", "Show.S02E01.mkv"]
        );
        assert_eq!(
            names(partners(&current)),
            ["Show.S01E10.mkv", "Show.S01E01.mkv"]
        );
        assert!(later_episodes(&dir.join("Show.S02E01.mkv")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore]
    fn real_episode_markers() {
        let mpv = PathBuf::from(std::env::var("REEL_MPV").unwrap());
        let media = PathBuf::from(std::env::var("REEL_MARKER_SAMPLE").unwrap());
        let started = std::time::Instant::now();
        let result = analyze(&mpv, &media);
        println!("{:?} in {:?}", result, started.elapsed());
    }
}
