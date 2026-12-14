use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

use lesslands_auth::{Jwks, JwksFileError};
use tokio::sync::watch;

pub const RELOAD_INTERVAL: Duration = Duration::from_secs(30 * 60);

pub type JwksSender = watch::Sender<Option<Arc<Jwks>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reload {
    Loaded(usize),
    Kept(JwksFileError),
    Missing(JwksFileError),
}

fn load(path: &Path) -> Result<Jwks, JwksFileError> {
    let metadata = std::fs::metadata(path).map_err(|e| JwksFileError::Io(e.kind()))?;
    if !metadata.is_file() {
        return Err(JwksFileError::NotAFile);
    }
    Jwks::from_file(path)
}

pub fn writable_by_others(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| crate::key_file::shared_with_others(&m, 0o022))
}

pub fn reload(path: &Path, current: &JwksSender) -> Reload {
    match load(path) {
        Ok(set) => {
            let keys = set.len();
            current.send_replace(Some(Arc::new(set)));
            Reload::Loaded(keys)
        }
        Err(e) if current.borrow().is_some() => Reload::Kept(e),
        Err(e) => Reload::Missing(e),
    }
}

pub fn reload_and_log(path: &Path, current: &JwksSender) -> Reload {
    let outcome = reload(path, current);
    let shown = path.display();
    match &outcome {
        Reload::Loaded(keys) => {
            crate::info!("loaded {keys} authentication keys from {shown}");
            if writable_by_others(path) {
                crate::warn!(
                    "{shown} is writable by other users, who could then log in as any player; \
                     run chmod go-w on it"
                );
            }
        }
        Reload::Kept(e) => {
            crate::warn!("cannot reload {shown}: {e}; keeping the previous authentication keys");
        }
        Reload::Missing(e) => crate::warn!(
            "cannot load {shown}: {e}; online logins are refused until a valid key set is \
             loaded (run tools/fetch-jwks)"
        ),
    }
    outcome
}

pub fn spawn(
    path: PathBuf,
    current: JwksSender,
    interval: Duration,
    stop: Receiver<()>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("jwks".into())
        .spawn(move || {
            loop {
                match stop.recv_timeout(interval) {
                    Err(RecvTimeoutError::Timeout) => {
                        reload_and_log(&path, &current);
                    }
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("lesslands-jwks-{}-{name}", std::process::id()))
    }

    #[test]
    fn failed_reloads_keep_the_last_valid_set() -> Result<(), Box<dyn std::error::Error>> {
        let (tx, rx) = watch::channel(None);
        let missing = temp("missing.json");
        assert!(matches!(reload(&missing, &tx), Reload::Missing(_)));
        assert!(rx.borrow().is_none());

        let good = temp("good.json");
        std::fs::write(&good, crate::test_keys::jwks_json()?)?;
        let loaded = reload(&good, &tx);
        std::fs::write(&good, b"{\"keys\":")?;
        let kept = reload(&good, &tx);
        std::fs::remove_file(&good)?;
        assert_eq!(loaded, Reload::Loaded(1));
        assert!(matches!(kept, Reload::Kept(JwksFileError::Invalid(_))));
        assert_eq!(
            rx.borrow()
                .as_ref()
                .map(|s| s.key_ids().collect::<Vec<_>>()),
            Some(vec!["K1"])
        );
        Ok(())
    }

    #[test]
    fn a_folder_is_refused() {
        let (tx, _rx) = watch::channel(None);
        let dir = std::env::temp_dir();
        assert_eq!(reload(&dir, &tx), Reload::Missing(JwksFileError::NotAFile));
    }

    #[cfg(unix)]
    #[test]
    fn audit_pas05_a_fifo_is_refused_without_blocking() -> Result<(), Box<dyn std::error::Error>> {
        let fifo = temp("fifo.json");
        let _ = std::fs::remove_file(&fifo);
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("mkfifo is unavailable; skipped");
            return Ok(());
        }
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let (tx, _rx) = watch::channel(None);
            let _ = done_tx.send(reload(&path, &tx));
        });
        let outcome = done_rx.recv_timeout(Duration::from_secs(5));
        std::fs::remove_file(&fifo)?;
        assert_eq!(outcome?, Reload::Missing(JwksFileError::NotAFile));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_key_set_writable_by_others_is_reported() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let path = temp("mode.json");
        std::fs::write(&path, crate::test_keys::jwks_json()?)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666))?;
        let open = writable_by_others(&path);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
        let closed = writable_by_others(&path);
        std::fs::remove_file(&path)?;
        assert!(open);
        assert!(!closed);
        Ok(())
    }

    #[test]
    fn reload_thread_stops_on_request() -> Result<(), Box<dyn std::error::Error>> {
        let (tx, rx) = watch::channel(None);
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let handle = spawn(temp("never.json"), tx, Duration::from_millis(5), stop_rx)?;
        std::thread::sleep(Duration::from_millis(30));
        stop_tx.send(())?;
        handle.join().map_err(|_| "reload thread panicked")?;
        assert!(rx.borrow().is_none());
        Ok(())
    }
}
