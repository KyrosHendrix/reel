use super::{Player, QueueEntry, Transport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

const LIST_APPEND_THRESHOLD: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct SavedQueue {
    paths: Vec<String>,
    active: Option<usize>,
}

impl SavedQueue {
    fn from_entries(entries: &[QueueEntry]) -> Self {
        Self {
            active: entries.iter().position(|entry| entry.current == Some(true)),
            paths: entries
                .iter()
                .map(|entry| {
                    let path = &entry.filename;
                    if path.contains("://") {
                        path.clone()
                    } else {
                        std::path::absolute(path)
                            .map(|path| path.to_string_lossy().into_owned())
                            .unwrap_or_else(|_| path.clone())
                    }
                })
                .collect(),
        }
    }

    fn available(self) -> Self {
        let selected = self.active.unwrap_or(0);
        let mut paths = Vec::new();
        let mut active = None;
        for (index, path) in self.paths.into_iter().enumerate() {
            if path.contains("://") || Path::new(&path).exists() {
                if index >= selected && active.is_none() {
                    active = Some(paths.len());
                }
                paths.push(path);
            }
        }
        Self {
            active: active.or_else(|| paths.len().checked_sub(1)),
            paths,
        }
    }
}

enum QueueSaveState {
    Clean,
    Dirty,
    PreserveOfflinePaths,
    AwaitingReplacement(HashSet<i64>),
    ConfirmedReplacement(i64),
}

pub(super) struct QueueStore {
    path: PathBuf,
    current: SavedQueue,
    save_state: QueueSaveState,
    loading_entry: Option<i64>,
    pub(super) names: Arc<[String]>,
}

impl QueueStore {
    pub(super) fn read(path: PathBuf) -> Self {
        let current = fs::read(&path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let names = read_playlists(&path.with_file_name("playlists.json"))
            .unwrap_or_default()
            .into_keys()
            .collect();
        Self {
            path,
            current,
            save_state: QueueSaveState::Clean,
            loading_entry: None,
            names,
        }
    }

    pub(super) fn observe_change(&mut self) {
        if matches!(self.save_state, QueueSaveState::Clean) {
            self.save_state = QueueSaveState::Dirty;
        }
    }

    pub(super) fn mark_edited(&mut self) {
        self.save_state = QueueSaveState::Dirty;
    }

    pub(super) fn protect_saved(&mut self) {
        if !self.current.paths.is_empty() {
            self.save_state = QueueSaveState::PreserveOfflinePaths;
        }
    }

    pub(super) fn begin_replacement(&mut self) {
        self.save_state = match self.save_state {
            QueueSaveState::PreserveOfflinePaths
            | QueueSaveState::AwaitingReplacement(_)
            | QueueSaveState::ConfirmedReplacement(_) => QueueSaveState::PreserveOfflinePaths,
            _ => QueueSaveState::Dirty,
        };
    }

    pub(super) fn start_file(&mut self, id: Option<i64>) {
        self.loading_entry = id;
    }

    pub(super) fn follow_redirect(&mut self, event: &Value) {
        let QueueSaveState::AwaitingReplacement(entries) = &mut self.save_state else {
            return;
        };
        if let (Some(id), Some(first), Some(count)) = (
            event["playlist_entry_id"].as_i64(),
            event["playlist_insert_id"].as_i64(),
            event["playlist_insert_num_entries"].as_i64(),
        ) {
            if let Some(end) = first.checked_add(count).filter(|&end| end > first) {
                if entries.remove(&id) {
                    entries.extend(first..end);
                }
            }
        }
    }

    pub(super) fn file_loaded(&mut self) {
        if let (QueueSaveState::AwaitingReplacement(entries), Some(id)) =
            (&self.save_state, self.loading_entry.take())
        {
            if entries.contains(&id) {
                self.save_state = QueueSaveState::ConfirmedReplacement(id);
            }
        }
    }

    pub(super) fn refresh_playlist_names(&mut self) -> Result<(), String> {
        self.names = read_playlists(&self.path.with_file_name("playlists.json"))?
            .into_keys()
            .collect();
        Ok(())
    }

    fn edit_playlists(
        &mut self,
        edit: impl FnOnce(&mut BTreeMap<String, SavedQueue>) -> Result<bool, String>,
    ) -> Result<(), String> {
        let path = self.path.with_file_name("playlists.json");
        let _lock = lock_for_update(&path)?;
        let mut playlists = read_playlists(&path)?;
        if edit(&mut playlists)? {
            write_json(&path, &playlists)?;
        }
        self.names = playlists.into_keys().collect();
        Ok(())
    }

    fn playlist(&self, name: &str) -> Result<SavedQueue, String> {
        read_playlists(&self.path.with_file_name("playlists.json"))?
            .remove(name)
            .ok_or_else(|| format!("Playlist \"{name}\" is missing"))
    }
}

fn read_playlists(path: &Path) -> Result<BTreeMap<String, SavedQueue>, String> {
    read_json_or_default(path)
}

pub(super) fn lock_for_update(path: &Path) -> Result<File, String> {
    if let Some(parent) = path.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|error| error.to_string())?;
    lock.lock().map_err(|error| error.to_string())?;
    Ok(lock)
}

pub(super) fn read_json_or_default<T: serde::de::DeserializeOwned + Default>(
    path: &Path,
) -> Result<T, String> {
    match fs::read(path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.to_string()),
    }
    .map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    write_atomic(path, &data)
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    let write = || -> std::io::Result<()> {
        let parent = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let (temporary, mut file) = loop {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let temporary = parent.join(format!(".reel-{}-{id}.tmp", std::process::id()));
            match File::options()
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(file) => break (temporary, file),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        };
        let written = file.write_all(data).and_then(|()| file.sync_all());
        drop(file);
        let result = written.and_then(|()| fs::rename(&temporary, path));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    };
    write().map_err(|error| format!("{}: {error}", path.display()))
}

impl<T: Transport> Player<T> {
    fn queue_entries(&mut self) -> Result<Vec<QueueEntry>, String> {
        let value = self
            .transport
            .request(json!(["get_property", "playlist"]))?;
        serde_json::from_value(value).map_err(|error| format!("Invalid mpv playlist: {error}"))
    }

    pub(super) fn track_replacement(&mut self) -> Result<(), String> {
        if matches!(self.queue.save_state, QueueSaveState::PreserveOfflinePaths) {
            let entries = self
                .queue_entries()?
                .into_iter()
                .map(|entry| entry.id)
                .collect();
            self.queue.save_state = QueueSaveState::AwaitingReplacement(entries);
        }
        Ok(())
    }

    pub(super) fn save_queue(&mut self) -> Result<(), String> {
        let confirmed_id = match self.queue.save_state {
            QueueSaveState::Dirty => None,
            QueueSaveState::ConfirmedReplacement(id) => Some(id),
            _ => return Ok(()),
        };
        let entries = self.queue_entries()?;
        if confirmed_id.is_some_and(|id| !entries.iter().any(|entry| entry.id == id)) {
            self.queue.save_state = QueueSaveState::PreserveOfflinePaths;
            return Ok(());
        }
        let current = SavedQueue::from_entries(&entries);
        if current != self.queue.current {
            write_json(&self.queue.path, &current)?;
            self.queue.current = current;
        }
        self.queue.save_state = QueueSaveState::Clean;
        Ok(())
    }

    pub(super) fn restore_queue(&mut self) -> Result<(), String> {
        let mut queue = self.queue.current.clone().available();
        if queue.paths.len() != self.queue.current.paths.len() {
            self.queue.save_state = QueueSaveState::PreserveOfflinePaths;
        }
        if let [only] = queue.paths.as_slice() {
            if !only.contains("://") {
                let later = super::markers::later_episodes(Path::new(only));
                queue
                    .paths
                    .extend(later.iter().map(|path| path.to_string_lossy().into_owned()));
            }
        }
        self.load_queue(&queue)
    }

    fn load_queue(&mut self, queue: &SavedQueue) -> Result<(), String> {
        let Some(active) = queue.active else {
            return Ok(());
        };
        self.queue.observe_change();
        self.append_media(&queue.paths, "append", false)?;
        self.transport
            .request(json!(["playlist-play-index", active]))?;
        self.set("pause", json!(false))
    }

    pub(super) fn append_media(
        &mut self,
        paths: &[String],
        mode: &str,
        edited: bool,
    ) -> Result<(), String> {
        let listed = paths.len() >= LIST_APPEND_THRESHOLD && self.append_list(paths, mode).is_ok();
        if listed && edited {
            self.queue.mark_edited();
        }
        for path in if listed { &[] } else { paths } {
            self.transport.request(json!(["loadfile", path, mode]))?;
            if edited {
                self.queue.mark_edited();
            }
        }
        Ok(())
    }

    fn append_list(&mut self, paths: &[String], mode: &str) -> Result<(), String> {
        if !paths.iter().all(|path| survives_a_list(path)) {
            return Err("A path cannot be written to a playlist".into());
        }
        let list = self
            .queue
            .path
            .with_file_name(format!(".reel-{}-append.m3u8", std::process::id()));
        let written = list
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&list, format!("#EXTM3U\n{}\n", paths.join("\n"))))
            .map_err(|error| error.to_string());
        let appended = written.and_then(|()| {
            self.transport
                .request(json!(["loadlist", list.to_string_lossy(), mode]))
        });
        let _ = fs::remove_file(&list);
        appended.map(|_| ())
    }

    pub(super) fn move_queue(&mut self, id: i64, before: Option<i64>) -> Result<(), String> {
        let entries = self.queue_entries()?;
        let Some(from) = entries.iter().position(|entry| entry.id == id) else {
            return Ok(());
        };
        let to = match before {
            Some(target) => {
                let Some(index) = entries.iter().position(|entry| entry.id == target) else {
                    return Ok(());
                };
                index
            }
            None => entries.len(),
        };
        if to != from && to != from + 1 {
            self.transport.request(json!(["playlist-move", from, to]))?;
            self.queue.mark_edited();
        }
        Ok(())
    }

    pub(super) fn save_playlist(&mut self, name: String) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("Enter a playlist name of 1 to 80 characters".into());
        }
        let queue = SavedQueue::from_entries(&self.queue_entries()?);
        if queue.paths.is_empty() {
            return Err("Add media to the queue before saving a playlist".into());
        }
        self.queue.edit_playlists(move |playlists| {
            if playlists.contains_key(name) {
                return Err(format!("A playlist named \"{name}\" already exists"));
            }
            playlists.insert(name.into(), queue);
            Ok(true)
        })
    }

    pub(super) fn open_playlist(&mut self, name: &str) -> Result<(), String> {
        let queue = self.queue.playlist(name)?.available();
        if queue.active.is_none() {
            return Err("No media from this playlist is available".into());
        }
        self.persist_resume_before_switch()?;
        self.queue.begin_replacement();
        self.transport.request(json!(["stop"]))?;
        self.load_queue(&queue)?;
        self.track_replacement()
    }

    pub(super) fn remove_playlist(&mut self, name: &str) -> Result<(), String> {
        self.queue
            .edit_playlists(|playlists| Ok(playlists.remove(name).is_some()))
    }

    pub(crate) fn export_playlist(
        &mut self,
        name: Option<&str>,
        destination: &Path,
    ) -> Result<(), String> {
        let queue = match name {
            Some(name) => self.queue.playlist(name)?,
            None => SavedQueue::from_entries(&self.queue_entries()?),
        };
        if queue.paths.is_empty() {
            return Err("Add media to the queue before exporting it".into());
        }
        let destination = std::path::absolute(destination).map_err(|error| error.to_string())?;
        let parent = destination.parent().ok_or("Choose a playlist file")?;
        let contents = m3u8(&queue.paths, parent)?;
        write_atomic(&destination, contents.as_bytes())
    }
}

fn survives_a_list(path: &str) -> bool {
    path == path.trim()
        && !path.contains(['\r', '\n'])
        && (path.contains("://") || Path::new(path).is_absolute())
}

fn m3u8(paths: &[String], parent: &Path) -> Result<String, String> {
    let mut contents = String::from("#EXTM3U\n");
    for entry in paths {
        if entry.contains(['\r', '\n']) {
            return Err("A media path contains a line break and cannot be exported".into());
        }
        if entry.contains("://") {
            contents.push_str(entry);
        } else {
            let file = Path::new(entry);
            let path = relative_path(file, parent).unwrap_or_else(|| file.to_path_buf());
            contents.push_str(&path.to_string_lossy().replace('\\', "/"));
        }
        contents.push('\n');
    }
    Ok(contents)
}

fn relative_path(file: &Path, parent: &Path) -> Option<PathBuf> {
    if file.ancestors().last() != parent.ancestors().last() {
        return None;
    }
    let common = file
        .components()
        .zip(parent.components())
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::from(".");
    for _ in parent.components().skip(common) {
        relative.push("..");
    }
    relative.extend(file.components().skip(common));
    Some(relative)
}
