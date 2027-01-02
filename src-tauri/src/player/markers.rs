use super::queue::{lock_for_update, read_json_or_default, write_json};
use learned::{LearnedIntro, Origin};
use reel_model::{IntroRange, NoIntroReason};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, UNIX_EPOCH};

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
const VERSION: u32 = 6;
const CREDITS_END_SLACK: f64 = 45.0;
const DECODE_TIMEOUT: Duration = Duration::from_secs(90);
const RECENT_PRINTS: usize = 8;

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "webm", "mov", "ts", "wmv", "mpg", "mpeg", "flv",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Markers {
    pub version: u32,
    pub size: u64,
    pub modified: u64,
    pub partners: Vec<Stamp>,
    pub intro: Option<IntroRange>,
    pub credits: Option<f64>,
    pub intro_dismissed: bool,
    pub learned: Vec<String>,
    pub matched: Option<String>,
    pub no_intro: Option<NoIntroReason>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    pub path: String,
    pub size: u64,
    pub modified: u64,
}

impl Markers {
    fn current(&self, own: &Stamp, partners: &[Stamp], learned: &[String]) -> bool {
        let compared = self.intro.is_some() && self.matched.is_none();
        self.version == VERSION
            && (self.size, self.modified) == (own.size, own.modified)
            && self.partners == partners
            && (compared || self.learned == learned)
    }

    fn without_intro(reason: NoIntroReason) -> Self {
        Self {
            no_intro: Some(reason),
            ..Self::default()
        }
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok().filter(|meta| meta.is_file())?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some(Stamp {
        path: path.to_string_lossy().into_owned(),
        size: meta.len(),
        modified,
    })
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

pub struct Analyzer {
    media: mpsc::Sender<Option<String>>,
    thread: std::thread::JoinHandle<()>,
}

impl Analyzer {
    pub fn new(media: mpsc::Sender<Option<String>>, thread: std::thread::JoinHandle<()>) -> Self {
        Self { media, thread }
    }

    pub fn analyze(&self, media: String) {
        let _ = self.media.send(Some(media));
    }

    pub fn interrupt(&self) {
        let _ = self.media.send(None);
    }

    pub fn stop(self) {
        drop(self.media);
        let _ = self.thread.join();
    }
}

pub fn spawn_analyzer(
    mpv: PathBuf,
    store: PathBuf,
    deliver: impl Fn(String, Markers) + Send + 'static,
) -> Analyzer {
    let (sender, receiver) = mpsc::channel::<Option<String>>();
    let thread = std::thread::spawn(move || {
        let mut prints = Prints::default();
        let mut queued: Option<String> = None;
        while let Some(media) = queued.take().or_else(|| receiver.iter().flatten().next()) {
            let newer = RefCell::new(None);
            let mut find = |wanted: &str, found_intro: &dyn Fn(Markers)| {
                markers_for(&mpv, &store, wanted, &mut prints, found_intro, &|| {
                    let stopped = loop {
                        match receiver.try_recv() {
                            Ok(next) => *newer.borrow_mut() = Some(next),
                            Err(mpsc::TryRecvError::Empty) => break false,
                            Err(mpsc::TryRecvError::Disconnected) => break true,
                        }
                    };
                    stopped
                        || newer
                            .borrow()
                            .as_ref()
                            .is_some_and(|next: &Option<String>| next.as_deref() != Some(wanted))
                })
            };
            if let Some(markers) = find(&media, &|markers| deliver(media.clone(), markers)) {
                deliver(media.clone(), markers);
                if let Some(next) = next_episode(&media).filter(|_| newer.borrow().is_none()) {
                    find(&next, &|_| {});
                }
            }
            queued = newer.into_inner().flatten();
        }
    });
    Analyzer::new(sender, thread)
}

fn next_episode(media: &str) -> Option<String> {
    if media.contains("://") {
        return None;
    }
    let next = later_episodes(Path::new(media)).into_iter().next()?;
    Some(next.to_string_lossy().into_owned())
}

fn markers_for(
    mpv: &Path,
    store: &Path,
    media: &str,
    prints: &mut Prints,
    found_intro: &dyn Fn(Markers),
    cancelled: &dyn Fn() -> bool,
) -> Option<Markers> {
    prints.failed.clear();
    if media.contains("://") {
        return Some(Markers::without_intro(NoIntroReason::NotLocal));
    }
    let path = Path::new(media);
    let Some(own) = stamp(path) else {
        return Some(Markers::without_intro(NoIntroReason::Unreadable));
    };
    let partners: Vec<Stamp> = partners(path)
        .iter()
        .filter_map(|partner| stamp(partner))
        .collect();
    let show = learned::show_of(path);
    let library = store.with_file_name("intro-prints.json");
    let known = show.as_ref().map_or_else(Vec::new, |show| {
        let saved = store.with_file_name("intro-ranges.json");
        learned::follow_saved_intros(&library, &saved, show, mpv, prints, cancelled);
        learned::known(&library, show)
    });
    let ids: Vec<String> = known.iter().map(LearnedIntro::id).collect();
    let cached: BTreeMap<String, Markers> = read_json_or_default(store).unwrap_or_default();
    let previous = cached.get(media);
    if let Some(markers) = previous.filter(|markers| markers.current(&own, &partners, &ids)) {
        return Some(markers.clone());
    }
    let same_file = |entry: &Markers| {
        entry.intro_dismissed && (entry.size, entry.modified) == (own.size, own.modified)
    };
    let identified = |markers: Markers| Markers {
        version: VERSION,
        size: own.size,
        modified: own.modified,
        partners: partners.clone(),
        learned: ids.clone(),
        intro_dismissed: previous.is_some_and(same_file),
        ..markers
    };
    let ignored_since = || {
        let stored: BTreeMap<String, Markers> = read_json_or_default(store).unwrap_or_default();
        stored.get(media).is_some_and(same_file)
    };
    let found = |markers: &Markers| {
        let mut markers = identified(markers.clone());
        markers.intro_dismissed |= ignored_since();
        found_intro(markers);
    };
    let (markers, complete) = analyze(mpv, path, &partners, &known, prints, &found, cancelled)?;
    if cancelled() {
        return None;
    }
    let mut markers = identified(markers);
    if complete {
        let _ = edit_store(store, |entries| {
            markers.intro_dismissed |= entries.get(media).is_some_and(same_file);
            entries.insert(media.to_string(), markers.clone());
        });
    } else {
        markers.intro_dismissed |= ignored_since();
    }
    let compared = markers.matched.is_none() && !markers.intro_dismissed;
    if let (Some(show), Some(range), true) = (show, markers.intro, compared && complete) {
        if let Ok(head) = prints.get(mpv, path, false, cancelled) {
            if learned::search(&head, &known, show.season).is_none() {
                let _ = learned::remember(&library, &show, Origin::Detected, own, range, &head);
            }
        }
    }
    Some(markers)
}

fn analyze(
    mpv: &Path,
    path: &Path,
    partners: &[Stamp],
    known: &[LearnedIntro],
    prints: &mut Prints,
    found_intro: &dyn Fn(&Markers),
    cancelled: &dyn Fn() -> bool,
) -> Option<(Markers, bool)> {
    let mut markers = Markers::default();
    let mut complete = true;
    let Some(found) = path.file_stem().and_then(|stem| episode(stem.to_str()?)) else {
        let reason = NoIntroReason::NotEpisode;
        return Some((Markers::without_intro(reason), complete));
    };
    if partners.is_empty() && known.is_empty() {
        let reason = if learned::show_of(path).is_some() {
            NoIntroReason::NothingToCompare
        } else {
            NoIntroReason::NotEpisode
        };
        return Some((Markers::without_intro(reason), complete));
    }
    let compared: Vec<&Path> = partners
        .iter()
        .map(|partner| Path::new(&partner.path))
        .collect();
    let compared_heads = &compared[..compared.len().min(2)];
    let heads: Vec<_> = std::iter::once(&path)
        .chain(compared_heads)
        .map(|media| (*media, false))
        .collect();
    prints.load(mpv, &heads, cancelled);
    let Ok(head) = prints.get(mpv, path, false, cancelled) else {
        return (!cancelled()).then(|| (Markers::without_intro(NoIntroReason::Unreadable), false));
    };
    for partner in compared_heads {
        let other = prints.get(mpv, partner, false, cancelled);
        complete &= other.is_ok();
        if let Some(range) = other.ok().and_then(|other| shared_intro(&head, &other)) {
            let longer = markers
                .intro
                .is_none_or(|known| range.end - range.start > known.end - known.start);
            if longer {
                markers.intro = Some(range);
            }
        }
    }
    if markers.intro.is_none() {
        if let Some((range, learned)) = learned::search(&head, known, found.season) {
            markers.intro = Some(range);
            markers.matched = Some(learned.source.path.clone());
        } else {
            markers.no_intro = Some(if partners.is_empty() {
                NoIntroReason::NotLearned
            } else {
                NoIntroReason::NoSharedAudio
            });
        }
    }
    if cancelled() {
        return None;
    }
    let Some(first) = compared.first() else {
        return Some((markers, complete));
    };
    if markers.intro.is_some() {
        found_intro(&markers);
    }
    prints.load(mpv, &[(path, true), (first, true)], cancelled);
    let Ok(tail) = prints.get(mpv, path, true, cancelled) else {
        return (!cancelled()).then_some((markers, false));
    };
    for partner in compared {
        let other = prints.get(mpv, partner, true, cancelled);
        complete &= other.is_ok();
        markers.credits = other.ok().and_then(|other| shared_credits(&tail, &other));
        if cancelled() {
            return None;
        }
        if markers.credits.is_some() {
            break;
        }
    }
    Some((markers, complete))
}

struct Print {
    frames: Vec<Option<u32>>,
    offset: f64,
    duration: f64,
}

#[derive(Default)]
struct Prints {
    recent: VecDeque<(Stamp, bool, Rc<Print>)>,
    failed: Vec<(Stamp, bool)>,
}

impl Prints {
    fn recall(&mut self, key: &Stamp, tail: bool) -> Option<Rc<Print>> {
        let index = self
            .recent
            .iter()
            .position(|(known, is_tail, _)| known == key && *is_tail == tail)?;
        let entry = self.recent.remove(index)?;
        let print = entry.2.clone();
        self.recent.push_back(entry);
        Some(print)
    }

    fn keep(&mut self, key: Stamp, tail: bool, print: Print) -> Rc<Print> {
        let print = Rc::new(print);
        if self.recent.len() >= RECENT_PRINTS {
            self.recent.pop_front();
        }
        self.recent.push_back((key, tail, print.clone()));
        print
    }

    fn get(
        &mut self,
        mpv: &Path,
        media: &Path,
        tail: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Rc<Print>, String> {
        let key = stamp(media).ok_or("The file is unavailable")?;
        if let Some(print) = self.recall(&key, tail) {
            return Ok(print);
        }
        if self.failed.contains(&(key.clone(), tail)) {
            return Err(format!("Could not decode again {}", media.display()));
        }
        let print = decode(mpv, media, tail, 1, cancelled)?;
        Ok(self.keep(key, tail, print))
    }

    fn load(&mut self, mpv: &Path, wanted: &[(&Path, bool)], cancelled: &dyn Fn() -> bool) {
        let missing: Vec<(Stamp, &Path, bool)> = wanted
            .iter()
            .filter_map(|&(media, tail)| Some((stamp(media)?, media, tail)))
            .filter(|(key, _, tail)| self.recall(key, *tail).is_none())
            .collect();
        let stop = AtomicBool::new(false);
        let parallel = missing.len() as u32;
        let decoded: Vec<_> = std::thread::scope(|scope| {
            let decoders: Vec<_> = missing
                .iter()
                .map(|&(_, media, tail)| {
                    let stop = &stop;
                    scope.spawn(move || {
                        let cancelled = || stop.load(Ordering::Relaxed);
                        decode(mpv, media, tail, parallel, &cancelled)
                    })
                })
                .collect();
            while decoders.iter().any(|decoder| !decoder.is_finished()) {
                if cancelled() {
                    stop.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            decoders
                .into_iter()
                .map(|decoder| decoder.join().ok()?.ok())
                .collect()
        });
        let stopped = cancelled();
        for ((key, _, tail), print) in missing.into_iter().zip(decoded) {
            match print {
                Some(print) => {
                    self.keep(key, tail, print);
                }
                None if stopped => {}
                None => self.failed.push((key, tail)),
            }
        }
    }
}

fn read_all(
    pipe: Option<impl Read + Send + 'static>,
    received: Arc<AtomicUsize>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let Some(mut pipe) = pipe else {
            return bytes;
        };
        let mut chunk = vec![0; 1 << 16];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => return bytes,
                Ok(count) => {
                    bytes.extend_from_slice(&chunk[..count]);
                    received.fetch_add(count, Ordering::Relaxed);
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return bytes,
            }
        }
    })
}

struct DecodeLimit {
    started: Instant,
    progressed: Instant,
    received: usize,
    parallel: u32,
}

impl DecodeLimit {
    fn new(started: Instant, parallel: u32) -> Self {
        Self {
            started,
            progressed: started,
            received: 0,
            parallel,
        }
    }

    fn reached(&mut self, received: usize, now: Instant) -> bool {
        if received != self.received {
            self.received = received;
            self.progressed = now;
        }
        now - self.progressed >= DECODE_TIMEOUT
            || now - self.started >= DECODE_TIMEOUT * self.parallel
    }
}

fn decode(
    mpv: &Path,
    media: &Path,
    tail: bool,
    parallel: u32,
    cancelled: &dyn Fn() -> bool,
) -> Result<Print, String> {
    let mut command = Command::new(mpv);
    command.args([
        "--no-config",
        "--quiet",
        "--vid=no",
        "--sid=no",
        "--audio-channels=mono",
        "--audio-samplerate=8000",
        "--hr-seek=yes",
        "--load-scripts=no",
        "--vo=null",
        "--ad-queue-enable=yes",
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
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    crate::job::kill_with_reel(&child);
    let received = Arc::new(AtomicUsize::new(0));
    let output = read_all(child.stdout.take(), received.clone());
    let errors = read_all(child.stderr.take(), Arc::default());
    let mut limit = DecodeLimit::new(Instant::now(), parallel);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if cancelled() || limit.reached(received.load(Ordering::Relaxed), Instant::now()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Stopped decoding {}", media.display()));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let output = output.join().unwrap_or_default();
    let errors = errors.join().unwrap_or_default();
    if !status.success() {
        return Err(format!("mpv could not decode {}", media.display()));
    }
    let duration = String::from_utf8_lossy(&errors)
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
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair) as f32 / 32768.0)
        .collect();
    drop(output);
    let offset = if tail {
        (duration - TAIL_SECONDS).max(0.0)
    } else {
        0.0
    };
    Ok(Print {
        frames: fingerprint(&samples),
        offset,
        duration,
    })
}

fn shared_intro(own: &Print, other: &Print) -> Option<IntroRange> {
    let shared = longest_shared(&own.frames, &other.frames, |shared| {
        (15.0..=180.0).contains(&(shared.len as f64 * FRAME))
    })?;
    let start = own.offset + shared.a as f64 * FRAME;
    let range = IntroRange {
        start,
        end: start + shared.len as f64 * FRAME,
    };
    range.valid_for(own.duration).then_some(range)
}

fn span(print: &Print, start: usize, len: usize) -> (f64, f64) {
    let start = print.offset + start as f64 * FRAME;
    (start, start + len as f64 * FRAME)
}

fn ends_episode(print: &Print, start: usize, len: usize) -> bool {
    let (start, end) = span(print, start, len);
    start >= print.duration * 0.5
        && start < print.duration - 2.0
        && end >= print.duration - CREDITS_END_SLACK
}

fn shared_credits(own: &Print, other: &Print) -> Option<f64> {
    let shared = longest_shared(&own.frames, &other.frames, |shared| {
        shared.len as f64 * FRAME >= 10.0
            && ends_episode(own, shared.a, shared.len)
            && ends_episode(other, shared.b, shared.len)
    })?;
    Some(span(own, shared.a, shared.len).0)
}

struct Fft {
    swaps: Vec<(usize, usize)>,
    stages: Vec<Vec<(f32, f32)>>,
}

impl Fft {
    fn new(n: usize) -> Self {
        let mut swaps = Vec::new();
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                swaps.push((i, j));
            }
        }
        let mut stages = Vec::new();
        let mut len = 2;
        while len <= n {
            let angle = -2.0 * std::f32::consts::PI / len as f32;
            let (wr, wi) = (angle.cos(), angle.sin());
            let mut twiddle = (1.0f32, 0.0f32);
            stages.push(
                (0..len / 2)
                    .map(|_| {
                        let (cr, ci) = twiddle;
                        twiddle = (cr * wr - ci * wi, cr * wi + ci * wr);
                        (cr, ci)
                    })
                    .collect(),
            );
            len <<= 1;
        }
        Self { swaps, stages }
    }

    fn run(&self, re: &mut [f32], im: &mut [f32]) {
        for &(i, j) in &self.swaps {
            re.swap(i, j);
            im.swap(i, j);
        }
        for twiddles in &self.stages {
            let half = twiddles.len();
            for (re, im) in re
                .chunks_exact_mut(half * 2)
                .zip(im.chunks_exact_mut(half * 2))
            {
                let (re_a, re_b) = re.split_at_mut(half);
                let (im_a, im_b) = im.split_at_mut(half);
                let pairs = re_a.iter_mut().zip(re_b).zip(im_a.iter_mut().zip(im_b));
                for (((ra, rb), (ia, ib)), &(cr, ci)) in pairs.zip(twiddles) {
                    let tr = *rb * cr - *ib * ci;
                    let ti = *rb * ci + *ib * cr;
                    *rb = *ra - tr;
                    *ib = *ia - ti;
                    *ra += tr;
                    *ia += ti;
                }
            }
        }
    }
}

fn share_work<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    std::thread::scope(|scope| {
        let work = &work;
        let workers: Vec<_> = (0..count)
            .map(|index| scope.spawn(move || work(index)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    })
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |count| count.get().min(8))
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
    let fft = Fft::new(WINDOW);
    let frames = (samples.len() - WINDOW) / HOP + 1;
    let part = frames.div_ceil(cores());
    let differences: Vec<Option<[f32; BANDS - 1]>> = share_work(frames.div_ceil(part), |index| {
        let mut re = vec![0.0; WINDOW];
        let mut im = vec![0.0; WINDOW];
        (index * part..frames.min((index + 1) * part))
            .map(|frame| {
                let frame = &samples[frame * HOP..frame * HOP + WINDOW];
                let rms = (frame.iter().map(|x| x * x).sum::<f32>() / WINDOW as f32).sqrt();
                if rms <= SILENCE_RMS {
                    return None;
                }
                for ((re, sample), window) in re.iter_mut().zip(frame).zip(&hann) {
                    *re = sample * window;
                }
                im.fill(0.0);
                fft.run(&mut re, &mut im);
                let mut energy = [0.0; BANDS];
                for (energy, edge) in energy.iter_mut().zip(edges.windows(2)) {
                    *energy = (edge[0]..edge[1])
                        .map(|k| re[k] * re[k] + im[k] * im[k])
                        .sum();
                }
                Some(std::array::from_fn(|band| energy[band] - energy[band + 1]))
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect();
    (0..frames)
        .map(|index| {
            let previous = differences[index.checked_sub(1)?]?;
            let current = differences[index]?;
            Some((0..BANDS - 1).fold(0u32, |bits, band| {
                bits | (((current[band] - previous[band]) > 0.0) as u32) << band
            }))
        })
        .collect()
}

#[derive(Debug, PartialEq)]
struct Shared {
    a: usize,
    b: usize,
    len: usize,
}

const SCORE_STEP: usize = 4;

struct Phases(Vec<(Vec<u32>, Vec<u32>)>);

impl Phases {
    fn of(frames: &[Option<u32>]) -> Self {
        Self(
            (0..SCORE_STEP)
                .map(|phase| {
                    frames
                        .iter()
                        .skip(phase)
                        .step_by(SCORE_STEP)
                        .map(|frame| frame.map_or((0, u32::MAX), |bits| (bits, 0)))
                        .unzip()
                })
                .collect(),
        )
    }

    fn from(&self, first: usize) -> (&[u32], &[u32]) {
        let (bits, silent) = &self.0[first % SCORE_STEP];
        let start = first / SCORE_STEP;
        (&bits[start..], &silent[start..])
    }
}

fn similar_frames(a: (&[u32], &[u32]), b: (&[u32], &[u32])) -> u32 {
    let frames = a.0.iter().zip(a.1).zip(b.0.iter().zip(b.1));
    frames
        .map(|((x, x_silent), (y, y_silent))| {
            u32::from((x ^ y | x_silent | y_silent).count_ones() <= SIMILAR_BITS)
        })
        .sum()
}

fn longest_shared(
    a: &[Option<u32>],
    b: &[Option<u32>],
    accept: impl Fn(&Shared) -> bool,
) -> Option<Shared> {
    let (a_phases, b_phases) = (Phases::of(a), Phases::of(b));
    let score = |shift: isize| {
        let a_frames = a_phases.from(shift.max(0) as usize);
        let b_frames = b_phases.from((-shift).max(0) as usize);
        (shift, similar_frames(a_frames, b_frames))
    };
    let first = 1 - b.len() as isize;
    let last = a.len() as isize;
    let mut scores: Vec<(isize, u32)> = share_work(cores(), |offset| {
        (first + offset as isize..last)
            .step_by(cores())
            .map(score)
            .filter(|(_, hits)| *hits >= 16)
            .collect::<Vec<_>>()
    })
    .concat();
    scores.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let shifts: HashSet<isize> = scores
        .iter()
        .take(24)
        .flat_map(|(shift, _)| (-2..=2).map(move |delta| shift + delta))
        .collect();
    shifts
        .into_iter()
        .filter_map(|shift| best_run(a, b, shift, &accept))
        .max_by(|x, y| x.len.cmp(&y.len).then(y.a.cmp(&x.a)))
}

fn best_run(
    a: &[Option<u32>],
    b: &[Option<u32>],
    shift: isize,
    accept: &impl Fn(&Shared) -> bool,
) -> Option<Shared> {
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
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (k, &hit) in similar.iter().enumerate() {
        if !(hit && dense(k)) {
            continue;
        }
        match runs.last_mut() {
            Some((_, end)) if k - *end <= MAX_GAP => *end = k,
            _ => runs.push((k, k)),
        }
    }
    runs.into_iter()
        .map(|(start, end)| Shared {
            a: first + start,
            b: (first as isize + start as isize - shift) as usize,
            len: end - start + 1,
        })
        .filter(|shared| accept(shared))
        .max_by(|x, y| x.len.cmp(&y.len).then(y.a.cmp(&x.a)))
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

fn is_year(number: u32, digits: usize) -> bool {
    digits == 4 && (1900..=2099).contains(&number)
}

fn episode(stem: &str) -> Option<Episode> {
    let mut rest = stem.trim_start();
    while let Some(inner) = rest.strip_prefix('[') {
        let Some(close) = inner.find(']') else {
            break;
        };
        rest = inner[close + 1..].trim_start();
    }
    let mut found = parse_episode(rest)?;
    if found.series.is_empty() {
        found.series = stem[..stem.len() - rest.len()]
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
    }
    Some(found)
}

fn parse_episode(stem: &str) -> Option<Episode> {
    let lower = stem.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let boundary = |at: usize| at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
    let series = |at: usize| {
        lower[..at]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let separated = |at: usize| {
        at + bytes[at..]
            .iter()
            .take_while(|b| matches!(b, b' ' | b'.' | b'_' | b'-'))
            .count()
    };
    let season_episode = |at: usize| {
        lower[at..].strip_prefix('s')?;
        let (season, next) = digits(bytes, at + 1, 4)?;
        if next - at == 4 {
            return None;
        }
        let marker = separated(next);
        lower[marker..].strip_prefix('e')?;
        let (number, _) = digits(bytes, marker + 1, 4)?;
        Some((season, number))
    };
    let spelled_out = |at: usize| {
        lower[at..].strip_prefix("season")?;
        let (season, next) = digits(bytes, separated(at + "season".len()), 2)?;
        let marker = separated(next);
        lower[marker..].strip_prefix("episode")?;
        let (number, _) = digits(bytes, separated(marker + "episode".len()), 4)?;
        Some((season, number))
    };
    let crossed = |at: usize| {
        let (season, next) = digits(bytes, at, 2)?;
        lower[next..].strip_prefix('x')?;
        let (number, end) = digits(bytes, next + 1, 3)?;
        let bounded = bytes.get(end).is_none_or(|b| !b.is_ascii_alphanumeric());
        (end - next > 2 && bounded).then_some((season, number))
    };
    let layouts: [&dyn Fn(usize) -> Option<(u32, u32)>; 3] =
        [&season_episode, &spelled_out, &crossed];
    for layout in layouts {
        for (at, _) in lower.char_indices().filter(|&(at, _)| boundary(at)) {
            if let Some((season, number)) = layout(at) {
                return Some(Episode {
                    series: series(at),
                    season,
                    number,
                });
            }
        }
    }
    let mut search = 0;
    while let Some(found) = lower[search..].find(" - ") {
        let at = search + found;
        search = at + 3;
        let Some((number, digits_end)) = digits(bytes, at + 3, 4) else {
            continue;
        };
        let year = is_year(number, digits_end - (at + 3));
        let end = if bytes.get(digits_end) == Some(&b'v') {
            digits(bytes, digits_end + 1, 2).map_or(digits_end, |(_, after)| after)
        } else {
            digits_end
        };
        if year || bytes.get(end).is_some_and(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        let name = series(at);
        if name.chars().any(char::is_alphabetic) {
            return Some(Episode {
                series: name,
                season: 0,
                number,
            });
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
            let start = separated(search);
            if let Some((number, end)) = digits(bytes, start, 4) {
                let joined = bytes.get(end).is_some_and(|b| b.is_ascii_alphanumeric());
                if is_year(number, end - start) || (end - start == 4 && joined) {
                    continue;
                }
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
    if !is_video(path) || !path.is_file() {
        return None;
    }
    let own = episode(path.file_stem()?.to_str()?)?;
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut list: Vec<(Episode, PathBuf)> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && entry.path().is_file()))
        })
        .map(|entry| entry.path())
        .filter(|candidate| is_video(candidate))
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
    one_per_episode(
        path,
        list.into_iter()
            .filter(|(found, _)| (found.season, found.number) > (own.season, own.number)),
    )
    .into_iter()
    .map(|(_, path)| path)
    .collect()
}

fn one_per_episode(
    path: &Path,
    list: impl Iterator<Item = (Episode, PathBuf)>,
) -> Vec<(Episode, PathBuf)> {
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let current = name(path);
    let likeness = |candidate: &Path| {
        current
            .chars()
            .rev()
            .zip(name(candidate).chars().rev())
            .take_while(|(x, y)| x == y)
            .count()
    };
    let mut picked: Vec<(Episode, PathBuf)> = Vec::new();
    for (found, candidate) in list {
        match picked.last_mut() {
            Some((last, kept)) if (last.season, last.number) == (found.season, found.number) => {
                if likeness(&candidate) > likeness(kept) {
                    *kept = candidate;
                }
            }
            _ => picked.push((found, candidate)),
        }
    }
    picked
}

fn partners(path: &Path) -> Vec<PathBuf> {
    let Some((own, list)) = episodes(path) else {
        return Vec::new();
    };
    let season = one_per_episode(
        path,
        list.into_iter()
            .filter(|(found, _)| found.season == own.season && found.number != own.number),
    );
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

pub mod learned;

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
        let shared = longest_shared(&a, &b, |_| true).expect("theme match");
        assert!((shared.a as f64 * FRAME - 25.0).abs() < 0.5, "{shared:?}");
        assert!((shared.b as f64 * FRAME - 61.3).abs() < 0.5, "{shared:?}");
        assert!((shared.len as f64 * FRAME - 40.0).abs() < 1.0, "{shared:?}");
    }

    #[test]
    fn unrelated_audio_and_silence_do_not_match() {
        let a = fingerprint(&noise(11, 60.0));
        let b = fingerprint(&noise(12, 60.0));
        assert!(
            longest_shared(&a, &b, |_| true).is_none_or(|shared| (shared.len as f64 * FRAME) < 5.0)
        );
        let silence = fingerprint(&vec![0.0; RATE * 60]);
        assert!(silence.iter().all(Option::is_none));
        assert!(longest_shared(&silence, &silence, |_| true).is_none());
    }

    fn print_of(samples: &[f32]) -> Print {
        Print {
            frames: fingerprint(samples),
            offset: 0.0,
            duration: samples.len() as f64 / RATE as f64,
        }
    }

    #[test]
    fn credits_must_run_to_the_end_of_both_episodes() {
        let scene = tone_mix(21, 25.0);
        let credits = tone_mix(22, 30.0);
        let episode = |seed: u64, scene_at: f64, closing: &[f32]| {
            let mut samples = noise(seed, scene_at);
            samples.extend(&scene);
            samples.extend(noise(seed + 1, 300.0 - scene_at - 25.0));
            samples.extend(closing);
            samples
        };
        let a = print_of(&episode(31, 200.0, &credits));
        let b = print_of(&episode(41, 230.0, &credits));
        let start = shared_credits(&a, &b).expect("credits");
        assert!((start - 300.0).abs() < 1.0, "{start}");
        let tail = noise(51, 30.0);
        let other_tail = noise(52, 30.0);
        let c = print_of(&episode(61, 200.0, &tail));
        let d = print_of(&episode(71, 230.0, &other_tail));
        assert_eq!(shared_credits(&c, &d), None);
        let long_scene = tone_mix(23, 48.0);
        let short_credits = tone_mix(24, 24.0);
        let aligned = |seed: u64, lead: f64| {
            let mut samples = noise(seed, lead);
            samples.extend(&long_scene);
            samples.extend(noise(seed + 1, 52.0));
            samples.extend(&short_credits);
            samples
        };
        let e = print_of(&aligned(81, 200.0));
        let f = print_of(&aligned(91, 230.0));
        let start = shared_credits(&e, &f).expect("credits behind a longer scene");
        assert!((start - 300.0).abs() < 1.0, "{start}");
    }

    #[test]
    fn later_episodes_keep_one_release_per_episode() {
        let dir = std::env::temp_dir().join(format!("reel-releases-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "Show.S01E02.1080p.WEB.mkv",
            "Show.S01E03.720p.HDTV.mkv",
            "Show.S01E03.1080p.WEB.mkv",
            "Show.S01E04.720p.HDTV.mkv",
        ] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let names: Vec<String> = later_episodes(&dir.join("Show.S01E02.1080p.WEB.mkv"))
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["Show.S01E03.1080p.WEB.mkv", "Show.S01E04.720p.HDTV.mkv"]
        );
        let partner_names: Vec<String> = partners(&dir.join("Show.S01E02.1080p.WEB.mkv"))
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            partner_names,
            ["Show.S01E03.1080p.WEB.mkv", "Show.S01E04.720p.HDTV.mkv"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cached_markers_expire_when_comparison_episodes_change() {
        let own = Stamp {
            path: "E01.mkv".into(),
            size: 10,
            modified: 1,
        };
        let partner = Stamp {
            path: "E02.mkv".into(),
            size: 20,
            modified: 2,
        };
        let cached = Markers {
            version: VERSION,
            size: 10,
            modified: 1,
            ..Markers::default()
        };
        assert!(cached.current(&own, &[], &[]));
        assert!(!cached.current(&own, std::slice::from_ref(&partner), &[]));
        let learned = ["E01.mkv|10.000|80.000".to_string()];
        assert!(!cached.current(&own, &[], &learned));
        let compared = Markers {
            intro: Some(IntroRange {
                start: 10.0,
                end: 80.0,
            }),
            ..cached.clone()
        };
        assert!(compared.current(&own, &[], &learned));
        let stale = Markers {
            version: VERSION - 1,
            ..cached.clone()
        };
        assert!(!stale.current(&own, &[], &[]));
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
        assert_eq!(
            parsed("[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD1234]"),
            Some(("sousounofrieren".into(), 0, 5))
        );
        assert_eq!(parsed("Show - 12v2 [720p]"), Some(("show".into(), 0, 12)));
        assert_eq!(
            parsed("[Erai-raws] Sousou no Frieren - 06 [1080p]"),
            parsed("[SubsPlease] Sousou no Frieren - 06 (1080p) [ABCD1234]")
        );
        assert_eq!(parsed("[Series A] S01E01"), Some(("seriesa".into(), 1, 1)));
        assert_eq!(parsed("[3x3 Eyes] S01E02"), Some(("3x3eyes".into(), 1, 2)));
        assert_eq!(parsed("Blade Runner - 2049"), None);
        assert_eq!(parsed("Some Movie - 2019 Remaster"), None);
        assert_eq!(parsed("Movie.2019.1080p.x264"), None);
        assert_eq!(parsed("Blade Runner 2049"), None);
        assert_eq!(parsed("1920x1080 sample"), None);
        assert_eq!(parsed("Show 4x3 S01E01"), Some(("show4x3".into(), 1, 1)));
        assert_eq!(parsed("Show 4x03 S01E02"), Some(("show4x03".into(), 1, 2)));
        assert_eq!(parsed("Movie 4x3"), None);
        assert_eq!(parsed("Movie 4x4"), None);
        for name in [
            "Show Season 2 Episode 01",
            "Show.Season.2.Episode.1",
            "Show_Season_02_Episode_001",
            "Show - Season 2 - Episode 01 - Title",
        ] {
            assert_eq!(parsed(name), Some(("show".into(), 2, 1)), "{name}");
        }
        assert_eq!(parsed("Caf\u{e9} 1x07"), Some(("caf\u{e9}".into(), 1, 7)));
        for (name, season, number) in [
            ("Show.S21E1089.1080p.WEB", 21, 1089),
            ("Show Season 21 Episode 1089", 21, 1089),
            ("Show Episode 1089", 0, 1089),
            ("Show.S2024E05.720p", 2024, 5),
            ("Show S01 E02", 1, 2),
            ("Show.S01.E02.1080p", 1, 2),
            ("Show - S01 - E02 - Title", 1, 2),
        ] {
            assert_eq!(
                parsed(name),
                Some(("show".into(), season, number)),
                "{name}"
            );
        }
        for name in [
            "Show.S123E01",
            "Show.S01E12345",
            "Show Episode 1080p",
            "Show Episode 2019",
            "Show.S01.Extras",
        ] {
            assert_eq!(parsed(name), None, "{name}");
        }
    }

    #[test]
    fn later_episodes_continue_into_the_next_spelled_out_season() {
        let shelf = Shelf::new("spelled-out-seasons");
        let names = [
            "Show Season 1 Episode 01.mkv",
            "Show Season 1 Episode 02.mkv",
            "Show Season 2 Episode 01.mkv",
        ];
        let paths = names.map(|name| shelf.root.join(name));
        for path in &paths {
            std::fs::write(path, b"").unwrap();
        }
        assert_eq!(later_episodes(&paths[0]), paths[1..]);
        assert_eq!(partners(&paths[0]), paths[1..2]);
    }

    #[test]
    fn a_folder_named_like_an_episode_has_no_later_episodes() {
        let shelf = Shelf::new("episode-folder");
        for name in ["Show S01E01", "Show S01E01.mkv"] {
            let folder = shelf.root.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("clip.mkv"), b"").unwrap();
        }
        std::fs::write(shelf.root.join("Show S01E02.mkv"), b"").unwrap();
        assert!(later_episodes(&shelf.root.join("Show S01E01")).is_empty());
        assert!(later_episodes(&shelf.root.join("Show S01E01.mkv")).is_empty());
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

    struct Shelf {
        root: PathBuf,
        prints: Prints,
    }

    impl Shelf {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("reel-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self {
                root,
                prints: Prints::default(),
            }
        }

        fn add(&mut self, name: &str, samples: &[f32]) -> String {
            let path = name
                .split('/')
                .fold(self.root.clone(), |path, part| path.join(part));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, name).unwrap();
            for tail in [false, true] {
                let key = stamp(&path).unwrap();
                self.prints
                    .recent
                    .push_back((key, tail, Rc::new(print_of(samples))));
            }
            path.to_string_lossy().into_owned()
        }

        fn analyze(&mut self, media: &str) -> Markers {
            let missing_mpv = self.root.join("no-mpv.exe");
            let store = self.root.join("markers.json");
            markers_for(
                &missing_mpv,
                &store,
                media,
                &mut self.prints,
                &|_| {},
                &|| false,
            )
            .unwrap()
        }

        fn save_intros(&self, ranges: &[(&str, f64, f64)]) {
            let ranges: BTreeMap<&str, IntroRange> = ranges
                .iter()
                .map(|&(media, start, end)| (media, IntroRange { start, end }))
                .collect();
            write_json(&self.root.join("intro-ranges.json"), &ranges).unwrap();
        }
    }

    impl Drop for Shelf {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn with_theme(seed: u64, theme_seed: u64, before: f64) -> Vec<f32> {
        let mut samples = noise(seed, before);
        samples.extend(tone_mix(theme_seed, 40.0));
        samples.extend(noise(seed + 1, 90.0 - before));
        samples
    }

    fn assert_intro(markers: &Markers, start: f64) {
        let range = markers.intro.expect("intro");
        assert!((range.start - start).abs() < 1.0, "{range:?}");
        assert!((range.end - start - 40.0).abs() < 1.0, "{range:?}");
    }

    #[test]
    fn a_shared_intro_is_reported_before_the_credits_are_compared() {
        let mut shelf = Shelf::new("early-intro");
        let first = shelf.add("Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        shelf.add("Show.S01E02.mkv", &with_theme(3, 7, 45.0));
        shelf.prints.recent.retain(|(_, tail, _)| !tail);
        let early = RefCell::new(Vec::new());
        let result = markers_for(
            &shelf.root.join("no-mpv.exe"),
            &shelf.root.join("markers.json"),
            &first,
            &mut shelf.prints,
            &|markers| early.borrow_mut().push(markers),
            &|| false,
        )
        .unwrap();
        assert_intro(&early.borrow()[0], 25.0);
        assert_intro(&result, 25.0);
        assert!(!shelf.root.join("markers.json").exists());
    }

    #[test]
    fn an_intro_ignored_during_the_analysis_is_not_reported_early() {
        let mut shelf = Shelf::new("ignored-early");
        let first = shelf.add("Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        shelf.add("Show.S01E02.mkv", &with_theme(3, 7, 45.0));
        shelf.prints.recent.retain(|(_, tail, _)| !tail);
        let store = shelf.root.join("markers.json");
        let own = stamp(Path::new(&first)).unwrap();
        let ignore = || {
            let ignored = Markers {
                size: own.size,
                modified: own.modified,
                intro_dismissed: true,
                ..Markers::default()
            };
            write_json(&store, &BTreeMap::from([(first.clone(), ignored)])).unwrap();
            false
        };
        let early = RefCell::new(Vec::new());
        let result = markers_for(
            &shelf.root.join("no-mpv.exe"),
            &store,
            &first,
            &mut shelf.prints,
            &|markers| early.borrow_mut().push(markers),
            &ignore,
        )
        .unwrap();
        assert!(early.borrow()[0].intro_dismissed);
        assert!(result.intro_dismissed);
    }

    #[test]
    fn parallel_decoders_share_more_time_but_a_stalled_one_stops() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut alone = DecodeLimit::new(start, 1);
        assert!(!alone.reached(10, after(89)));
        assert!(alone.reached(20, after(90)));
        let mut slow = DecodeLimit::new(start, 3);
        assert!(!slow.reached(10, after(80)));
        assert!(!slow.reached(20, after(160)));
        assert!(!slow.reached(30, after(240)));
        assert!(slow.reached(40, after(270)));
        let mut stalled = DecodeLimit::new(start, 3);
        assert!(!stalled.reached(0, after(89)));
        assert!(stalled.reached(0, after(90)));
    }

    #[test]
    fn an_episode_that_cannot_be_decoded_is_tried_once_in_each_analysis() {
        let mut shelf = Shelf::new("failed-decode");
        let media = shelf.add("Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        shelf.prints.recent.clear();
        let (mpv, media) = (shelf.root.join("no-mpv.exe"), Path::new(&media));
        let attempted = |prints: &mut Prints| {
            let error = prints.get(&mpv, media, false, &|| false).err().unwrap();
            !error.starts_with("Could not decode again")
        };
        assert!(attempted(&mut shelf.prints));
        shelf.prints.load(&mpv, &[(media, false)], &|| false);
        assert!(!attempted(&mut shelf.prints));
        let missing = shelf.root.join("missing.mkv");
        shelf.analyze(missing.to_str().unwrap());
        assert!(attempted(&mut shelf.prints));
        shelf.prints.load(&mpv, &[(media, false)], &|| true);
        assert!(attempted(&mut shelf.prints));
    }

    #[test]
    fn a_saved_intro_teaches_a_lone_episode_until_it_is_cleared() {
        let mut shelf = Shelf::new("learned-saved");
        let first = shelf.add("one/Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        let lone = shelf.add("two/Show.S01E02.mkv", &with_theme(3, 7, 45.0));
        let new_theme = shelf.add("three/Show.S02E01.mkv", &with_theme(5, 900, 30.0));
        let other_show = shelf.add("four/Other.S01E01.mkv", &with_theme(7, 7, 20.0));

        let empty = shelf.analyze(&lone);
        assert_eq!(
            (empty.intro, empty.no_intro),
            (None, Some(NoIntroReason::NothingToCompare))
        );

        shelf.save_intros(&[(&first, 25.0, 65.0)]);
        shelf.analyze(&first);
        let learned = shelf.analyze(&lone);
        assert_intro(&learned, 45.0);
        assert_eq!(learned.matched.as_deref(), Some(first.as_str()));
        assert_eq!(
            shelf.analyze(&new_theme).no_intro,
            Some(NoIntroReason::NotLearned)
        );
        assert_eq!(
            shelf.analyze(&other_show).no_intro,
            Some(NoIntroReason::NothingToCompare)
        );

        shelf.save_intros(&[]);
        assert_eq!(shelf.analyze(&lone).intro, None);
        let unnamed = shelf.add("five/Episode 12.mkv", &with_theme(9, 7, 20.0));
        assert_eq!(
            shelf.analyze(&unnamed).no_intro,
            Some(NoIntroReason::NotEpisode)
        );
    }

    #[test]
    fn a_detected_intro_is_learned_and_forgotten_when_rejected() {
        let mut shelf = Shelf::new("learned-detected");
        let first = shelf.add("season/Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        shelf.add("season/Show.S01E02.mkv", &with_theme(3, 7, 61.3));
        let lone = shelf.add("alone/Show.S01E03.mkv", &with_theme(5, 7, 45.0));

        let compared = shelf.analyze(&first);
        assert_intro(&compared, 25.0);
        assert_eq!(compared.matched, None);
        let learned = shelf.analyze(&lone);
        assert_intro(&learned, 45.0);

        let library = shelf.root.join("intro-prints.json");
        assert!(std::fs::metadata(&library).unwrap().len() < 100 * 1024);
        learned::forget_rejected(&library, &lone, learned.matched.as_deref()).unwrap();
        assert_eq!(shelf.analyze(&lone).intro, None);
    }

    #[test]
    fn an_intro_ignored_by_an_older_analysis_stays_ignored_and_unlearned() {
        let mut shelf = Shelf::new("learned-ignored");
        let first = shelf.add("season/Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        shelf.add("season/Show.S01E02.mkv", &with_theme(3, 7, 61.3));
        let own = stamp(Path::new(&first)).unwrap();
        edit_store(&shelf.root.join("markers.json"), |entries| {
            let older = Markers {
                version: VERSION - 1,
                size: own.size,
                modified: own.modified,
                intro_dismissed: true,
                ..Markers::default()
            };
            entries.insert(first.clone(), older);
        })
        .unwrap();

        assert!(shelf.analyze(&first).intro_dismissed);
        assert!(!shelf.root.join("intro-prints.json").exists());
    }

    #[test]
    fn learned_intros_keep_saved_sources_and_stay_small() {
        let shelf = Shelf::new("learned-cap");
        let library = shelf.root.join("intro-prints.json");
        let head = print_of(&noise(21, 200.0));
        let show = learned::show_of(Path::new("Show.S01E01.mkv")).unwrap();
        let range = IntroRange {
            start: 0.0,
            end: 180.0,
        };
        for (name, origin) in [
            ("saved", Origin::Saved),
            ("first", Origin::Detected),
            ("second", Origin::Detected),
            ("third", Origin::Detected),
        ] {
            let source = Stamp {
                path: name.into(),
                ..Stamp::default()
            };
            learned::remember(&library, &show, origin, source, range, &head).unwrap();
        }
        let kept: Vec<String> = learned::known(&library, &show)
            .into_iter()
            .map(|print| print.source.path)
            .collect();
        assert_eq!(kept, ["saved", "third"]);
        assert!(std::fs::metadata(&library).unwrap().len() < 100 * 1024);
    }

    fn retained(shelf: &Shelf) -> Vec<String> {
        let show = learned::show_of(Path::new("Show.S01E01.mkv")).unwrap();
        learned::known(&shelf.root.join("intro-prints.json"), &show)
            .into_iter()
            .map(|print| print.source.path)
            .collect()
    }

    #[test]
    fn more_saved_intros_than_the_cap_keep_one_stable_selection() {
        let mut shelf = Shelf::new("learned-stable");
        let first = shelf.add("a/Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        let second = shelf.add("b/Show.S01E02.mkv", &with_theme(3, 300, 25.0));
        let third = shelf.add("c/Show.S01E03.mkv", &with_theme(5, 900, 25.0));
        let lone = shelf.add("d/Show.S01E04.mkv", &with_theme(11, 900, 45.0));
        let all = [
            (first.as_str(), 25.0, 65.0),
            (second.as_str(), 25.0, 65.0),
            (third.as_str(), 25.0, 65.0),
        ];
        shelf.save_intros(&all);

        for _ in 0..4 {
            assert_intro(&shelf.analyze(&lone), 45.0);
            assert_eq!(retained(&shelf), [second.clone(), third.clone()]);
        }

        shelf.save_intros(&[(&first, 25.0, 66.0), all[1], all[2]]);
        for _ in 0..3 {
            shelf.analyze(&lone);
            assert_eq!(retained(&shelf), [third.clone(), first.clone()]);
        }

        shelf.save_intros(&[(&first, 25.0, 66.0), all[1]]);
        for _ in 0..3 {
            assert_eq!(shelf.analyze(&lone).intro, None);
            assert_eq!(retained(&shelf), [first.clone(), second.clone()]);
        }
    }

    #[test]
    fn a_detected_intro_never_replaces_a_retired_saved_intro() {
        let mut shelf = Shelf::new("learned-retired");
        let first = shelf.add("a/Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        shelf.add("a/Show.S01E09.mkv", &with_theme(3, 7, 61.3));
        let second = shelf.add("b/Show.S01E02.mkv", &with_theme(5, 300, 25.0));
        let third = shelf.add("c/Show.S01E03.mkv", &with_theme(9, 900, 25.0));
        shelf.save_intros(&[
            (&first, 25.0, 65.0),
            (&second, 25.0, 65.0),
            (&third, 25.0, 65.0),
        ]);

        for _ in 0..3 {
            assert_intro(&shelf.analyze(&first), 25.0);
            assert_eq!(retained(&shelf), [second.clone(), third.clone()]);
        }
    }

    #[test]
    fn editing_an_active_saved_intro_keeps_the_other_active_intro() {
        let mut shelf = Shelf::new("saved-edit-active");
        let first = shelf.add("a/Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        let second = shelf.add("b/Show.S01E02.mkv", &with_theme(3, 300, 25.0));
        let third = shelf.add("c/Show.S01E03.mkv", &with_theme(5, 900, 25.0));
        let lone = shelf.add("d/Show.S01E04.mkv", &with_theme(11, 900, 45.0));

        shelf.save_intros(&[
            (&first, 25.0, 65.0),
            (&second, 25.0, 65.0),
            (&third, 25.0, 65.0),
        ]);
        assert_intro(&shelf.analyze(&lone), 45.0);
        shelf.save_intros(&[
            (&first, 25.0, 65.0),
            (&second, 25.0, 66.0),
            (&third, 25.0, 65.0),
        ]);

        let updated = shelf.analyze(&lone);
        assert!(
            updated.intro.is_some(),
            "lost the untouched Learned Intro: {:?}",
            updated.no_intro
        );
        assert_eq!(updated.matched.as_deref(), Some(third.as_str()));
    }

    #[test]
    fn unavailable_retired_source_does_not_delay_a_learned_intro() {
        let mut shelf = Shelf::new("saved-unavailable");
        let first = shelf.add("a/Show.S01E01.mkv", &with_theme(1, 7, 25.0));
        let second = shelf.add("b/Show.S01E02.mkv", &with_theme(3, 300, 25.0));
        let third = shelf.add("c/Show.S01E03.mkv", &with_theme(5, 900, 25.0));
        let fourth = shelf.add("d/Show.S01E04.mkv", &with_theme(9, 1700, 25.0));
        let lone = shelf.add("e/Show.S01E05.mkv", &with_theme(11, 7, 45.0));
        let all = [
            first.as_str(),
            second.as_str(),
            third.as_str(),
            fourth.as_str(),
        ]
        .map(|media| (media, 25.0, 65.0));

        shelf.save_intros(&[all[0], all[1], all[2], all[3]]);
        assert_eq!(shelf.analyze(&lone).intro, None);
        std::fs::remove_file(&second).unwrap();
        shelf.save_intros(&[all[0], all[1], all[3]]);

        let updated = shelf.analyze(&lone);
        assert!(
            updated.intro.is_some(),
            "failed to use the available Saved Intro: {:?}",
            updated.no_intro
        );
        assert_eq!(updated.matched.as_deref(), Some(first.as_str()));
    }

    #[test]
    #[ignore]
    fn real_episode_markers() {
        let mpv = PathBuf::from(std::env::var("REEL_MPV").unwrap());
        let media = PathBuf::from(std::env::var("REEL_MARKER_SAMPLE").unwrap());
        let started = std::time::Instant::now();
        let stamps: Vec<Stamp> = partners(&media)
            .iter()
            .filter_map(|partner| stamp(partner))
            .collect();
        let result = analyze(
            &mpv,
            &media,
            &stamps,
            &[],
            &mut Prints::default(),
            &|_| {},
            &|| false,
        );
        println!("{:?} in {:?}", result, started.elapsed());
    }
}
