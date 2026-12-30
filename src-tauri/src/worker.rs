use crate::player::{
    self, markers::Analyzer, Action, LegacyPreferences, PlaybackProgress, Player, QueueEntry,
    Transport, View,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
const SETTLE: Duration = Duration::from_millis(4);
const MAX_STATE_AGE: Duration = Duration::from_millis(16);
const IDLE_WAIT: Duration = Duration::from_millis(100);
const SAVE_INTERVAL: Duration = Duration::from_millis(300);
const MAX_SAVE_DELAY: Duration = Duration::from_secs(2);

pub struct Conn {
    reader: BufReader<File>,
    writer: File,
    last_id: u64,
}

impl Conn {
    pub fn new(pipe: File) -> std::io::Result<Self> {
        Ok(Self {
            reader: BufReader::new(pipe.try_clone()?),
            writer: pipe,
            last_id: 0,
        })
    }

    fn send(&mut self, message: Value) -> std::io::Result<()> {
        self.writer.write_all(format!("{message}\n").as_bytes())
    }

    fn answer(&mut self, id: u64) -> Result<Value, String> {
        while let Some(mut message) = next_message(&mut self.reader).map_err(|e| e.to_string())? {
            if message["request_id"] == id {
                return match message["error"].as_str() {
                    Some("success") => Ok(message["data"].take()),
                    other => Err(format!(
                        "Playback command failed: {}",
                        other.unwrap_or("unknown mpv error")
                    )),
                };
            }
        }
        Err("mpv closed the connection".into())
    }
}

fn next_message(reader: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        if let Ok(message) = serde_json::from_str(&String::from_utf8_lossy(&line)) {
            return Ok(Some(message));
        }
    }
}

impl Transport for Conn {
    fn request(&mut self, command: Value) -> Result<Value, String> {
        self.request_all(vec![command]).remove(0)
    }

    fn request_all(&mut self, commands: Vec<Value>) -> Vec<Result<Value, String>> {
        let first = self.last_id + 1;
        let mut lines = String::new();
        for command in &commands {
            self.last_id += 1;
            lines += &format!(
                "{}\n",
                json!({ "command": command, "request_id": self.last_id })
            );
        }
        if let Err(error) = self.writer.write_all(lines.as_bytes()) {
            return vec![Err(error.to_string()); commands.len()];
        }
        (first..=self.last_id).map(|id| self.answer(id)).collect()
    }
}

pub fn pump_events(mut conn: Conn, sender: mpsc::SyncSender<Work>) {
    for (id, name) in player::OBSERVED.iter().enumerate() {
        let _ = conn.send(json!({ "command": ["observe_property", id + 1, name] }));
    }
    while let Ok(Some(message)) = next_message(&mut conn.reader) {
        if message.get("event").is_some() && sender.send(Work::Event(message)).is_err() {
            return;
        }
    }
    let _ = sender.send(Work::Event(json!({ "event": "engine-exit" })));
}

pub type Reply = mpsc::Sender<Result<View, String>>;

pub enum Work {
    Snapshot(LegacyPreferences, Reply),
    Action(Action, Reply),
    Event(Value),
    ExportPlaylist(Option<String>, Option<PathBuf>, Reply),
    Markers(String, player::markers::Markers),
    Shutdown(mpsc::Sender<()>),
}

pub enum Update<'a> {
    State(&'a View),
    Progress(PlaybackProgress),
    Notice(String),
}

struct Publisher<E> {
    emit: E,
    queue: Arc<[QueueEntry]>,
    queue_revision: u64,
    queue_sent: bool,
    state_revision: u64,
    state_due: Option<Instant>,
    progress_due: bool,
    last_progress: Instant,
}

impl<E: Fn(Update)> Publisher<E> {
    fn new(emit: E, state_revision: u64) -> Self {
        Self {
            emit,
            queue: Arc::default(),
            queue_revision: 0,
            queue_sent: true,
            state_revision,
            state_due: None,
            progress_due: false,
            last_progress: Instant::now(),
        }
    }

    fn notice(&self, notice: String) {
        (self.emit)(Update::Notice(notice));
    }

    fn publish<T: Transport>(&mut self, player: &Player<T>) -> View {
        let mut view = player.view();
        let queue = &view.state.playlist;
        if !Arc::ptr_eq(&self.queue, queue) && self.queue != *queue {
            self.queue_revision += 1;
            self.queue_sent = false;
        }
        self.queue = queue.clone();
        view.queue_revision = self.queue_revision;
        self.state_revision = view.revision;
        self.state_due = None;
        self.progress_due = false;
        if std::mem::replace(&mut self.queue_sent, true) {
            (self.emit)(Update::State(&view.without_queue()));
        } else {
            (self.emit)(Update::State(&view));
        }
        view
    }

    fn changed(&mut self, progress_only: bool) {
        if progress_only {
            self.progress_due = true;
        } else {
            self.state_due.get_or_insert_with(Instant::now);
        }
    }

    fn flush<T: Transport>(&mut self, player: &Player<T>, settled: bool) {
        if let Some(due) = self.state_due {
            if settled || due.elapsed() >= MAX_STATE_AGE {
                self.publish(player);
            }
        } else if self.progress_due && self.last_progress.elapsed() >= PROGRESS_INTERVAL {
            self.progress_due = false;
            self.last_progress = Instant::now();
            (self.emit)(Update::Progress(player.progress(self.state_revision)));
        }
    }
}

pub fn run_player<T: Transport>(
    mut player: Player<T>,
    receiver: mpsc::Receiver<Work>,
    emit: impl Fn(Update),
    files: Vec<String>,
    analyzer: Analyzer,
) {
    let initialized = player.initialize(files);
    let shown = player.show_video();
    let mut publisher = Publisher::new(emit, player.revision());
    for error in [initialized, shown].into_iter().filter_map(Result::err) {
        publisher.notice(error);
    }
    let mut deferred = VecDeque::new();
    let mut last_save = Instant::now();
    let mut last_action = None::<Instant>;
    let mut save_failed = false;
    let mut analyzed_path = None;
    let mut playing = false;
    loop {
        let work = deferred.pop_front().map(Ok).unwrap_or_else(|| {
            receiver.recv_timeout(if publisher.state_due.is_some() {
                SETTLE
            } else {
                IDLE_WAIT
            })
        });
        let settled = matches!(work, Err(mpsc::RecvTimeoutError::Timeout));
        match work {
            Ok(Work::Snapshot(legacy, reply)) => {
                if let Err(error) = player.migrate(legacy) {
                    publisher.notice(format!("Could not import player preferences: {error}"));
                }
                save(&mut player, &publisher, &mut save_failed);
                let _ = reply.send(Ok(publisher.publish(&player)));
            }
            Ok(Work::Action(action, reply)) => {
                last_action = Some(Instant::now());
                let (action, replies) =
                    coalesce_seek_previews(action, reply, &receiver, &mut deferred);
                let dispatched = player.dispatch(action);
                if let Ok(Some(notice)) = &dispatched {
                    publisher.notice(notice.clone());
                }
                let view = publisher.publish(&player).without_queue();
                let result = dispatched.map(|_| view);
                for reply in replies {
                    let _ = reply.send(result.clone());
                }
            }
            Ok(Work::Event(message)) => {
                match message["event"].as_str() {
                    Some("start-file") => playing = false,
                    Some("playback-restart") => playing = true,
                    _ => {}
                }
                let progress_only = message["event"] == "property-change"
                    && matches!(
                        message["name"].as_str(),
                        Some("time-pos" | "demuxer-cache-time")
                    );
                let previous = player.revision();
                match player.event(message) {
                    Ok(Some(notice)) => publisher.notice(notice),
                    Ok(None) => {}
                    Err(error) => {
                        publisher.notice(format!("Could not apply subtitle appearance: {error}"));
                    }
                }
                if player.revision() != previous {
                    publisher.changed(progress_only);
                }
            }
            Ok(Work::ExportPlaylist(name, path, reply)) => {
                let exported = path.map(|path| player.export_playlist(name.as_deref(), &path));
                if matches!(exported, Some(Ok(()))) {
                    publisher.notice("Playlist exported".into());
                }
                let view = publisher.publish(&player).without_queue();
                let _ = reply.send(exported.unwrap_or(Ok(())).map(|()| view));
            }
            Ok(Work::Markers(media, markers)) => {
                let previous = player.revision();
                player.set_markers(media, markers);
                if player.revision() != previous {
                    publisher.changed(false);
                }
            }
            Ok(Work::Shutdown(reply)) => {
                save(&mut player, &publisher, &mut save_failed);
                player.shutdown();
                analyzer.stop();
                let _ = reply.send(());
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        publisher.flush(&player, settled);
        let intro_changed = std::mem::take(&mut player.intro_changed);
        if intro_changed || (playing && player.state.path != analyzed_path) {
            analyzed_path = player.state.path.clone();
            match &analyzed_path {
                Some(media) => analyzer.analyze(media.clone()),
                None => analyzer.interrupt(),
            }
        } else if player.state.path != analyzed_path && analyzed_path.take().is_some() {
            analyzer.interrupt();
        }
        let since_save = last_save.elapsed();
        let interacting = last_action.is_some_and(|last| last.elapsed() < SAVE_INTERVAL);
        if since_save >= MAX_SAVE_DELAY || (since_save >= SAVE_INTERVAL && !interacting) {
            save(&mut player, &publisher, &mut save_failed);
            last_save = Instant::now();
        }
    }
}

fn save<T: Transport, E: Fn(Update)>(
    player: &mut Player<T>,
    publisher: &Publisher<E>,
    failed: &mut bool,
) {
    let saved = player.save();
    if let Err(error) = &saved {
        if !*failed {
            publisher.notice(format!("Could not save player data: {error}"));
        }
    }
    *failed = saved.is_err();
}

fn coalesce_seek_previews(
    mut action: Action,
    reply: Reply,
    receiver: &mpsc::Receiver<Work>,
    deferred: &mut VecDeque<Work>,
) -> (Action, Vec<Reply>) {
    let mut replies = vec![reply];
    if matches!(action, Action::Seek { exact: false, .. }) {
        while let Ok(next) = receiver.try_recv() {
            match next {
                Work::Action(next_action @ Action::Seek { exact: false, .. }, reply) => {
                    action = next_action;
                    replies.push(reply);
                }
                other => {
                    deferred.push_back(other);
                    break;
                }
            }
        }
    }
    (action, replies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct SilentMpv;

    impl Transport for SilentMpv {
        fn request(&mut self, _: Value) -> Result<Value, String> {
            Ok(Value::Null)
        }
    }

    #[derive(Debug, PartialEq)]
    enum Sent {
        State(u64),
        Progress(u64),
        Notice(String),
    }

    fn changed(name: &str, data: Value) -> Work {
        Work::Event(json!({"event":"property-change","name":name,"data":data}))
    }

    fn run(work: impl FnOnce(&mpsc::SyncSender<Work>) + Send + 'static) -> Vec<Sent> {
        let (analyzer, _media) = mpsc::channel();
        run_with(analyzer, work, |update| match update {
            Update::State(view) => Sent::State(view.revision),
            Update::Progress(progress) => Sent::Progress(progress.state_revision),
            Update::Notice(notice) => Sent::Notice(notice),
        })
    }

    fn run_with<S>(
        analyzer: mpsc::Sender<Option<String>>,
        work: impl FnOnce(&mpsc::SyncSender<Work>) + Send + 'static,
        record: impl Fn(Update) -> S,
    ) -> Vec<S> {
        let directory = std::env::temp_dir().join(format!(
            "reel-worker-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let (sender, receiver) = mpsc::sync_channel(256);
        let sent = RefCell::new(Vec::new());
        let feeder = std::thread::spawn(move || {
            work(&sender);
            let (reply, stopped) = mpsc::channel();
            sender.send(Work::Shutdown(reply)).unwrap();
            stopped.recv().unwrap();
        });
        run_player(
            Player::new(SilentMpv, directory.join("preferences.json")),
            receiver,
            |update| sent.borrow_mut().push(record(update)),
            Vec::new(),
            Analyzer::new(analyzer, std::thread::spawn(|| ())),
        );
        feeder.join().unwrap();
        let _ = std::fs::remove_dir_all(directory);
        sent.into_inner()
    }

    #[test]
    fn a_burst_of_property_changes_reaches_the_interface_as_few_snapshots() {
        let sent = run(|sender| {
            for index in 0..100 {
                sender
                    .send(changed("media-title", json!(format!("Title {index}"))))
                    .unwrap();
            }
            std::thread::sleep(Duration::from_millis(60));
        });
        let states: Vec<_> = sent
            .iter()
            .filter(|sent| matches!(sent, Sent::State(_)))
            .collect();
        assert_eq!(states.last(), Some(&&Sent::State(100)), "{sent:?}");
        assert!(states.len() <= 10, "{sent:?}");
    }

    #[test]
    fn a_snapshot_carries_the_queue_only_after_it_changed() {
        let (analyzer, _media) = mpsc::channel();
        let settle = || std::thread::sleep(Duration::from_millis(60));
        let sent = run_with(
            analyzer,
            move |sender| {
                let queue = json!([{"id": 1, "filename": "a.mkv"}]);
                for (name, data) in [("playlist", queue), ("speed", json!(2.0))] {
                    sender.send(changed(name, data)).unwrap();
                    settle();
                }
                let (reply, answer) = mpsc::channel();
                sender
                    .send(Work::Snapshot(LegacyPreferences::default(), reply))
                    .unwrap();
                let view = answer.recv().unwrap().unwrap();
                assert!(!view.queue_omitted && view.state.playlist.len() == 1);
            },
            |update| match update {
                Update::State(view) => Some((view.queue_omitted, view.state.playlist.len())),
                Update::Progress(_) | Update::Notice(_) => None,
            },
        );
        let sent: Vec<_> = sent.into_iter().flatten().collect();
        assert_eq!(sent, [(false, 1), (true, 0), (true, 0)]);
    }

    #[test]
    fn closing_waits_until_the_analysis_stopped() {
        let (media, stopping) = mpsc::channel::<Option<String>>();
        let (stopped, analysis) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            assert!(stopping.recv().is_err());
            std::thread::sleep(Duration::from_millis(50));
            stopped.send(()).unwrap();
        });
        let (sender, receiver) = mpsc::sync_channel(1);
        let (reply, closed) = mpsc::channel();
        sender.send(Work::Shutdown(reply)).unwrap();
        run_player(
            Player::new(SilentMpv, std::env::temp_dir().join("reel-closing.json")),
            receiver,
            |_| (),
            Vec::new(),
            Analyzer::new(media, thread),
        );
        assert!(closed.recv().is_ok() && analysis.try_recv().is_ok());
    }

    #[test]
    fn analysis_waits_until_the_media_plays_and_stops_when_other_media_opens() {
        let (analyzer, media) = mpsc::channel();
        run_with(
            analyzer,
            move |sender| {
                let event = |name: &str| Work::Event(json!({ "event": name }));
                sender.send(event("start-file")).unwrap();
                sender.send(changed("path", json!("a.mkv"))).unwrap();
                std::thread::sleep(Duration::from_millis(60));
                assert!(media.try_recv().is_err());
                sender.send(event("playback-restart")).unwrap();
                let analyzed = media.recv_timeout(Duration::from_secs(5));
                assert_eq!(analyzed, Ok(Some("a.mkv".into())));
                sender.send(event("start-file")).unwrap();
                sender.send(changed("path", json!("b.mkv"))).unwrap();
                assert_eq!(media.recv_timeout(Duration::from_secs(5)), Ok(None));
                std::thread::sleep(Duration::from_millis(60));
                assert!(media.try_recv().is_err());
                sender.send(event("playback-restart")).unwrap();
                let analyzed = media.recv_timeout(Duration::from_secs(5));
                assert_eq!(analyzed, Ok(Some("b.mkv".into())));
            },
            |_| (),
        );
    }

    #[test]
    fn progress_matches_the_snapshot_an_export_returned() {
        let sent = run(|sender| {
            sender.send(changed("time-pos", json!(1.0))).unwrap();
            let (reply, answer) = mpsc::channel();
            sender
                .send(Work::ExportPlaylist(None, None, reply))
                .unwrap();
            let view = answer.recv().unwrap().unwrap();
            assert_eq!(view.revision, 1);
            std::thread::sleep(Duration::from_millis(210));
            sender.send(changed("time-pos", json!(2.0))).unwrap();
        });
        assert_eq!(sent, [Sent::State(1), Sent::Progress(1)]);
    }

    #[test]
    fn unreadable_bytes_and_lines_do_not_end_the_connection() {
        let mut pipe: &[u8] = b"not json\n{\"event\":\"Caf\xe9\"}\n{\"event\":\"next\"}\n";
        let mut event = || next_message(&mut pipe).unwrap().map(|m| m["event"].clone());
        assert_eq!(event(), Some(json!("Caf\u{fffd}")));
        assert_eq!(event(), Some(json!("next")));
        assert_eq!(event(), None);
    }

    #[test]
    fn pending_seek_previews_coalesce_without_crossing_the_exact_commit() {
        let (sender, receiver) = mpsc::channel();
        let (reply, _) = mpsc::channel();
        for fraction in [0.2, 0.3] {
            sender
                .send(Work::Action(
                    Action::Seek {
                        fraction,
                        exact: false,
                    },
                    reply.clone(),
                ))
                .unwrap();
        }
        sender
            .send(Work::Action(
                Action::Seek {
                    fraction: 0.4,
                    exact: true,
                },
                reply.clone(),
            ))
            .unwrap();
        sender
            .send(Work::Action(
                Action::Seek {
                    fraction: 0.5,
                    exact: false,
                },
                reply.clone(),
            ))
            .unwrap();
        let mut deferred = VecDeque::new();
        let (action, replies) = coalesce_seek_previews(
            Action::Seek {
                fraction: 0.1,
                exact: false,
            },
            reply,
            &receiver,
            &mut deferred,
        );
        assert!(matches!(
            action,
            Action::Seek {
                fraction: 0.3,
                exact: false
            }
        ));
        assert_eq!(replies.len(), 3);
        assert!(matches!(
            deferred.pop_front(),
            Some(Work::Action(
                Action::Seek {
                    fraction: 0.4,
                    exact: true
                },
                _
            ))
        ));
        assert!(matches!(
            receiver.try_recv(),
            Ok(Work::Action(
                Action::Seek {
                    fraction: 0.5,
                    exact: false
                },
                _
            ))
        ));
    }

    #[test]
    fn seek_previews_preserve_intervening_native_events() {
        let (sender, receiver) = mpsc::channel();
        let (reply, _) = mpsc::channel();
        sender
            .send(Work::Event(json!({"event":"file-loaded"})))
            .unwrap();
        sender
            .send(Work::Action(
                Action::Seek {
                    fraction: 0.3,
                    exact: false,
                },
                reply.clone(),
            ))
            .unwrap();
        let mut deferred = VecDeque::new();
        let (action, replies) = coalesce_seek_previews(
            Action::Seek {
                fraction: 0.1,
                exact: false,
            },
            reply,
            &receiver,
            &mut deferred,
        );
        assert!(matches!(
            action,
            Action::Seek {
                fraction: 0.1,
                exact: false
            }
        ));
        assert_eq!(replies.len(), 1);
        assert!(matches!(deferred.pop_front(), Some(Work::Event(_))));
        assert!(receiver.try_recv().is_ok());
    }
}
