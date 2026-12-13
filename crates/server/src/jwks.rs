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

pub fn reload(path: &Path, current: &JwksSender) -> Reload {
    match Jwks::from_file(path) {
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
        Reload::Loaded(keys) => crate::info!("loaded {keys} authentication keys from {shown}"),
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
