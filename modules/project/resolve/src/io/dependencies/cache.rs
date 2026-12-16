//! Share immutable extraction work. Manifest positions, carrier paths and provider choices
//! stay in the project that requested the declarations.
use std::{
    collections::HashMap,
    sync::{Mutex, Weak},
};

use folio_format_declarations::{decode_cache_payload, encode_cache_payload};

use super::{
    Arc, BTreeMap, DeclarationBundle, FolioHome, GenerationOptions, Inputs, LoadError,
    PapyrusDialect, Path, SourceEncoding,
};

pub(super) struct Projection {
    pub bundle: Arc<DeclarationBundle>,
    pub digest: String,
    pub pex_paths: Option<Vec<String>>,
}

type Slot = Mutex<Option<Arc<Projection>>>;

/// Workers hold a strong reference only to their active dependencies. Concurrent misses
/// for one input share a slot, while unrelated SDKs can load in parallel.
#[derive(Clone, Default)]
pub struct SharedDeclarations {
    slots: Arc<Mutex<HashMap<blake3::Hash, Weak<Slot>>>>,
}

impl SharedDeclarations {
    fn slot(&self, key: blake3::Hash) -> Arc<Slot> {
        let mut slots = self.slots.lock().expect("declaration slot map poisoned");
        if let Some(slot) = slots.get(&key).and_then(Weak::upgrade) {
            return slot;
        }
        slots.retain(|_, slot| slot.strong_count() != 0);
        let slot = Arc::new(Slot::default());
        slots.insert(key, Arc::downgrade(&slot));
        slot
    }
}

/// Ordinary command-line loads have no editor disk cache.
#[derive(Default)]
pub struct LoadCache {
    pub(super) dependencies: BTreeMap<usize, Arc<Slot>>,
    shared: SharedDeclarations,
    persist: bool,
}

impl LoadCache {
    /// Keep the same shared pool across all projects served by one editor process.
    #[must_use]
    pub fn for_editor(shared: SharedDeclarations) -> Self {
        Self {
            shared,
            persist: true,
            dependencies: BTreeMap::new(),
        }
    }

    pub(super) fn project(
        &mut self,
        index: usize,
        home: &FolioHome,
        inputs: &Inputs,
        dialect: PapyrusDialect,
        path: &Path,
        source: &str,
    ) -> Result<Arc<Projection>, LoadError> {
        let options = GenerationOptions { source, dialect };
        let key = inputs.key(options);
        let slot = self.shared.slot(key);
        self.dependencies.insert(index, Arc::clone(&slot));
        let mut projection = slot.lock().expect("declaration slot poisoned");
        if let Some(cached) = projection.as_ref() {
            tracing::debug!(path = %path.display(), "reused shared dependency declarations");
            return Ok(Arc::clone(cached));
        }
        // Experimental PEX extraction also produces binary path mappings and decode warnings.
        // Keep those results session-local until they have a complete persistent representation.
        let disk = self.persist && !matches!(inputs, Inputs::Pex(_));
        let key = key.to_hex();
        let prepared = if disk && let Some(cached) = Projection::read(home, &key) {
            tracing::debug!(path = %path.display(), "reused editor declaration cache");
            cached
        } else {
            let prepared = inputs.project(path, options)?;
            if disk {
                prepared.write(home, &key);
            }
            prepared
        };
        let prepared = Arc::new(prepared);
        *projection = Some(Arc::clone(&prepared));
        Ok(prepared)
    }
}

impl Inputs {
    /// Include the actual carrier bytes, including documentation and source locations.
    /// For directory inputs the generation label also becomes visible provenance.
    fn key(&self, options: GenerationOptions<'_>) -> blake3::Hash {
        let mut hash = blake3::Hasher::new();
        hash.update(b"folio-declarations-v1");
        hash.update(env!("CARGO_PKG_VERSION").as_bytes());
        hash.update(options.dialect.as_str().as_bytes());
        match self {
            Self::Carrier(bytes) => {
                hash.update(b"carrier");
                hash.update(bytes);
            },
            Self::Psc(_, files) | Self::Pex(files) => {
                hash.update(match self {
                    Self::Psc(SourceEncoding::Utf8, _) => b"psc-utf8",
                    Self::Psc(SourceEncoding::Windows1252, _) => b"psc-windows1252",
                    _ => b"pex",
                });
                hash.update(&(options.source.len() as u64).to_le_bytes());
                hash.update(options.source.as_bytes());
                for (path, bytes) in files {
                    hash.update(&(path.len() as u64).to_le_bytes());
                    hash.update(path.as_bytes());
                    hash.update(&(bytes.len() as u64).to_le_bytes());
                    hash.update(bytes);
                }
            },
        }
        hash.finalize()
    }
}

impl Projection {
    /// The cache preserves the normalized digest as well as the uncompressed, validated API.
    fn read(home: &FolioHome, key: &str) -> Option<Self> {
        let bytes = home.read_editor_cache(key)?;
        let Some((digest, payload)) = bytes.split_at_checked(blake3::OUT_LEN * 2) else {
            tracing::warn!(key, "truncated declaration cache entry");
            return None;
        };
        let digest = match blake3::Hash::from_hex(digest) {
            Ok(hash) => hash.to_hex().to_string(),
            Err(error) => {
                tracing::warn!(?error, key, "invalid cached semantic digest");
                return None;
            },
        };
        match decode_cache_payload(payload) {
            Ok(bundle) => Some(Self {
                bundle: Arc::new(bundle),
                digest,
                pex_paths: None,
            }),
            Err(error) => {
                tracing::warn!(?error, key, "discarded invalid cached declarations");
                None
            },
        }
    }

    fn write(&self, home: &FolioHome, key: &str) {
        match encode_cache_payload(&self.bundle) {
            Ok(payload) => {
                let mut bytes = Vec::with_capacity(self.digest.len() + payload.len());
                bytes.extend_from_slice(self.digest.as_bytes());
                bytes.extend_from_slice(&payload);
                home.write_editor_cache(key, &bytes);
            },
            Err(error) => tracing::warn!(?error, key, "could not encode editor declaration cache"),
        }
    }
}

#[cfg(test)]
mod tests;
