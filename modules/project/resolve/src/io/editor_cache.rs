//! Disposable, content-addressed editor data shared by projects under one Folio home.
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use super::FolioHome;

const MAX_PAYLOAD: usize = 128 * 1024 * 1024;

impl FolioHome {
    /// Read an optional editor result. Callers hash the data type, schema, and exact inputs
    /// into a BLAKE3 key and validate their own payload after this integrity check.
    #[must_use]
    pub fn read_editor_cache(&self, key: &str) -> Option<Vec<u8>> {
        match self
            .cache_path(key, false)
            .and_then(|path| read_entry(&path, key))
        {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                tracing::warn!(?error, key, home = %self.path.display(), "ignoring unreadable editor cache entry");
                None
            },
        }
    }

    /// A failed cache publication never changes the result of an editor query.
    pub fn write_editor_cache(&self, key: &str, bytes: &[u8]) {
        if bytes.len() > MAX_PAYLOAD {
            tracing::debug!(
                key,
                bytes = bytes.len(),
                "skipped oversized editor cache entry"
            );
            return;
        }
        if let Err(error) = self
            .cache_path(key, true)
            .and_then(|path| write_entry(&path, key, bytes))
        {
            tracing::warn!(?error, key, home = %self.path.display(), "could not publish editor cache entry");
        }
    }

    fn cache_path(&self, key: &str, create: bool) -> io::Result<PathBuf> {
        if !self.path.is_absolute() || blake3::Hash::from_hex(key).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid editor cache location",
            ));
        }
        let cache = self.path.join("cache");
        let root = cache.join("lsp");
        for path in [&self.path, &cache, &root] {
            if create
                && !path.try_exists()?
                && let Err(error) = fs::create_dir(path)
                && error.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(error);
            }
            let metadata = fs::symlink_metadata(path)?;
            if !metadata.is_dir() || super::is_link(&metadata) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "editor cache requires plain directories",
                ));
            }
        }
        let path = root.join(format!("{key}.bin"));
        match fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.is_file() || super::is_link(&metadata) => {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "editor cache entry is not a plain file",
                ))
            },
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(path),
        }
    }
}

/// Bind the bytes to their full input identity so copying an entry to a new name is a miss.
fn checksum(key: &str, bytes: &[u8]) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(b"folio-editor-v1");
    hash.update(env!("CARGO_PKG_VERSION").as_bytes());
    hash.update(key.as_bytes());
    hash.update(bytes);
    hash.finalize()
}

fn read_entry(path: &Path, key: &str) -> io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let mut expected = [0; blake3::OUT_LEN];
    file.read_exact(&mut expected)?;
    let mut bytes = Vec::new();
    file.take((MAX_PAYLOAD + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PAYLOAD || checksum(key, &bytes).as_bytes() != &expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid editor cache length or checksum",
        ));
    }
    Ok(bytes)
}

fn write_entry(path: &Path, key: &str, bytes: &[u8]) -> io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let temporary = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::File::create_new(&temporary)?;
    let published = (|| {
        file.write_all(checksum(key, bytes).as_bytes())?;
        file.write_all(bytes)?;
        drop(file);
        // Rename replaces a broken result atomically, without writing through a hard link.
        fs::rename(&temporary, path)
    })();
    if published.is_err()
        && let Err(error) = fs::remove_file(&temporary)
    {
        tracing::warn!(?error, path = %temporary.display(), "could not clean editor cache staging file");
    }
    published
}

#[cfg(test)]
mod tests;
