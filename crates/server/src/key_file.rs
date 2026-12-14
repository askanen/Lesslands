use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use lesslands_net::nethernet::identity::IdentityKey;

#[derive(Debug)]
pub enum KeyFileError {
    NotAFile,
    Io(io::Error),
    Key(String),
}

impl std::fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAFile => write!(f, "not a regular file"),
            Self::Io(e) => write!(f, "{e}"),
            Self::Key(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for KeyFileError {}

#[derive(Debug)]
pub struct Loaded {
    pub key: IdentityKey,
    pub created: bool,
    pub exposed: bool,
}

pub fn load_or_create(path: &Path) -> Result<Loaded, KeyFileError> {
    match fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => Err(KeyFileError::NotAFile),
        Ok(metadata) => {
            let key =
                IdentityKey::load_or_create(path).map_err(|e| KeyFileError::Key(e.to_string()))?;
            Ok(Loaded {
                key,
                created: false,
                exposed: shared_with_others(&metadata, 0o077),
            })
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let key = IdentityKey::generate().map_err(|e| KeyFileError::Key(e.to_string()))?;
            let pem = key.to_pem().map_err(|e| KeyFileError::Key(e.to_string()))?;
            write_atomically(path, pem.as_bytes()).map_err(KeyFileError::Io)?;
            Ok(Loaded {
                key,
                created: true,
                exposed: false,
            })
        }
        Err(e) => Err(KeyFileError::Io(e)),
    }
}

#[cfg(unix)]
pub fn shared_with_others(metadata: &fs::Metadata, mask: u32) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & mask != 0
}

#[cfg(not(unix))]
pub fn shared_with_others(_: &fs::Metadata, _: u32) -> bool {
    false
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.{}.tmp", std::process::id()))
}

fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = temp_path(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&temp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    let moved = written.and_then(|()| fs::rename(&temp, path));
    if moved.is_err() {
        let _ = fs::remove_file(&temp);
    }
    moved?;
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn folder(name: &str) -> Result<PathBuf, io::Error> {
        let dir = std::env::temp_dir().join(format!("lesslands-key-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn a_new_key_is_written_whole_and_private() -> TestResult {
        let dir = folder("new")?;
        let path = dir.join("identity.key");
        let first = load_or_create(&path)?;
        assert!(first.created);
        assert!(!first.exposed);
        let entries: Vec<_> = fs::read_dir(&dir)?.collect();
        assert_eq!(entries.len(), 1, "no temporary file is left behind");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        }
        let again = load_or_create(&path)?;
        assert!(!again.created);
        assert_eq!(again.key.public_jwk(), first.key.public_jwk());
        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_folder_is_not_a_key() -> TestResult {
        let dir = folder("dir")?;
        assert!(matches!(load_or_create(&dir), Err(KeyFileError::NotAFile)));
        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_key_readable_by_others_is_reported() -> TestResult {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("exposed")?;
        let path = dir.join("identity.key");
        let _ = load_or_create(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(load_or_create(&path)?.exposed);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        assert!(!load_or_create(&path)?.exposed);
        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_nothing() -> TestResult {
        let dir = folder("missing")?;
        let path = dir.join("absent").join("identity.key");
        assert!(matches!(load_or_create(&path), Err(KeyFileError::Io(_))));
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
