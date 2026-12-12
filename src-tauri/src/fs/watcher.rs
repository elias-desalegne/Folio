use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

pub struct WatcherState {
    watcher: Mutex<Option<RecommendedWatcher>>,
    watched_path: Mutex<Option<PathBuf>>,
}

impl WatcherState {
    pub fn new() -> Self {
        Self {
            watcher: Mutex::new(None),
            watched_path: Mutex::new(None),
        }
    }

    pub fn watch(&self, app: AppHandle, path: String) -> Result<(), String> {
        if path.trim().is_empty() {
            if let Ok(mut guard) = self.watcher.lock() {
                *guard = None;
            }
            if let Ok(mut pguard) = self.watched_path.lock() {
                *pguard = None;
            }
            return Ok(());
        }

        let target = PathBuf::from(&path);
        if !target.exists() || !target.is_dir() {
            return Ok(());
        }

        // Skip re-arming if already actively watching this exact directory
        {
            let guard = self.watcher.lock().map_err(|e| e.to_string())?;
            let pguard = self.watched_path.lock().map_err(|e| e.to_string())?;
            if guard.is_some() && pguard.as_ref() == Some(&target) {
                return Ok(());
            }
        }

        // Drop old watcher
        {
            let mut guard = self.watcher.lock().map_err(|e| e.to_string())?;
            *guard = None;
        }

        let last_emit = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(1)));
        let path_clone = path.clone();

        let mut watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if let Ok(event) = res {
                    if matches!(event.kind, EventKind::Access(_)) {
                        return;
                    }
                    if let Ok(mut last) = last_emit.lock() {
                        if last.elapsed() >= Duration::from_millis(250) {
                            *last = Instant::now();
                            let _ = app.emit("fs-changed", &path_clone);
                        }
                    }
                }
            },
            Config::default(),
        )
        .map_err(|e| e.to_string())?;

        watcher
            .watch(&target, RecursiveMode::NonRecursive)
            .map_err(|e| e.to_string())?;

        {
            let mut guard = self.watcher.lock().map_err(|e| e.to_string())?;
            *guard = Some(watcher);
        }
        {
            let mut pguard = self.watched_path.lock().map_err(|e| e.to_string())?;
            *pguard = Some(target);
        }

        Ok(())
    }

    /// Drops the active OS directory watcher while hidden in tray (zero background FS callbacks)
    pub fn pause(&self) {
        if let Ok(mut guard) = self.watcher.lock() {
            *guard = None;
        }
    }

    /// Re-arms the OS directory watcher for the last watched path when window is shown
    pub fn resume(&self, app: AppHandle) {
        let path_opt = self
            .watched_path
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|p| p.to_string_lossy().to_string()));
        if let Some(path) = path_opt {
            let _ = self.watch(app, path);
        }
    }
}
