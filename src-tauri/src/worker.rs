use crate::player::{self, Action, LegacyPreferences, PlaybackProgress, Player, Transport, View};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::mpsc;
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
        self.last_id += 1;
        let id = self.last_id;
        self.send(json!({ "command": command, "request_id": id }))
            .map_err(|e| e.to_string())?;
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
    state_revision: u64,
    state_due: Option<Instant>,
    progress_due: bool,
    last_progress: Instant,
}

impl<E: Fn(Update)> Publisher<E> {
    fn new(emit: E, state_revision: u64) -> Self {
        Self {
            emit,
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
        let view = player.view();
        self.state_revision = view.revision;
        self.state_due = None;
        self.progress_due = false;
        (self.emit)(Update::State(&view));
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
    analyzer: mpsc::Sender<String>,
) {
    let initialized = player.initialize(files);
    let mut publisher = Publisher::new(emit, player.revision());
    if let Err(error) = initialized {
        publisher.notice(error);
    }
    let mut deferred = VecDeque::new();
    let mut last_save = Instant::now();
    let mut last_action = None::<Instant>;
    let mut save_failed = false;
    let mut analyzed_path = None;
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
                let view = publisher.publish(&player);
                let result = dispatched.map(|_| view);
                for reply in replies {
                    let _ = reply.send(result.clone());
                }
            }
            Ok(Work::Event(message)) => {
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
                let view = publisher.publish(&player);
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
                let _ = reply.send(());
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        publisher.flush(&player, settled);
        let intro_changed = std::mem::take(&mut player.intro_changed);
        if intro_changed || player.state.path != analyzed_path {
            analyzed_path = player.state.path.clone();
            if let Some(media) = &analyzed_path {
                let _ = analyzer.send(media.clone());
            }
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
        let directory = std::env::temp_dir().join(format!(
            "reel-worker-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let (sender, receiver) = mpsc::sync_channel(256);
        let (analyzer, _media) = mpsc::channel();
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
            |update| {
                sent.borrow_mut().push(match update {
                    Update::State(view) => Sent::State(view.revision),
                    Update::Progress(progress) => Sent::Progress(progress.state_revision),
                    Update::Notice(notice) => Sent::Notice(notice),
                })
            },
            Vec::new(),
            analyzer,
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
