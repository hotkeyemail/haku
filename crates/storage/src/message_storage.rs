//! Message objects on the local filesystem.

use std::{
    fmt,
    io::ErrorKind,
    path::{Path, PathBuf},
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering},
};

use sha2::{Digest, Sha256};
use tokio::{fs, io::AsyncWriteExt};

use crate::InstanceId;

/// Length of a hex-encoded SHA-256 digest.
const KEY_LENGTH: usize = 64;

/// The name of a message object in its instance's message storage: the SHA-256 of its bytes.
///
/// Identical bytes received by several mail accounts of one instance share one object.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct MessageObjectKey(String);

/// The text is not a lowercase hex SHA-256 digest.
#[derive(Debug, thiserror::Error)]
#[error("invalid message object key")]
pub struct InvalidMessageObjectKey;

impl MessageObjectKey {
    /// Returns the key for storage in the instance database.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn of(bytes: &[u8]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        Self(
            Sha256::digest(bytes)
                .iter()
                .flat_map(|byte| [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 0xf)]])
                .map(char::from)
                .collect(),
        )
    }
}

impl FromStr for MessageObjectKey {
    type Err = InvalidMessageObjectKey;

    fn from_str(key: &str) -> Result<Self, Self::Err> {
        if key.len() == KEY_LENGTH
            && key
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            Ok(Self(key.to_owned()))
        } else {
            Err(InvalidMessageObjectKey)
        }
    }
}

impl fmt::Display for MessageObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Message storage on a local filesystem, one directory per instance.
#[derive(Debug)]
pub struct MessageStorage {
    directory: PathBuf,
    next_partial: AtomicU64,
}

/// A message object could not be written or read.
#[derive(Debug, thiserror::Error)]
#[error("message storage failed")]
pub struct MessageStorageError(#[from] std::io::Error);

impl MessageStorage {
    /// Uses a directory writable by Compute, created on first write.
    #[must_use]
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            next_partial: AtomicU64::new(0),
        }
    }

    /// Stores the bytes durably and returns their key.
    ///
    /// The object and its directory entry are flushed to disk before this
    /// returns, so the key can be committed to the instance database.
    ///
    /// # Errors
    ///
    /// Returns an error if the object cannot be written or flushed.
    pub async fn put(
        &self,
        instance_id: InstanceId,
        bytes: &[u8],
    ) -> Result<MessageObjectKey, MessageStorageError> {
        let key = MessageObjectKey::of(bytes);
        let directory = self.instance_directory(instance_id);
        let path = directory.join(key.as_str());
        match fs::File::open(&path).await {
            Ok(file) => file.sync_all().await?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.write_object(&directory, &path, &key, bytes).await?;
            }
            Err(error) => return Err(error.into()),
        }
        // A visible object or directory may belong to a writer that has not synced it yet.
        sync_directory(&directory).await?;
        sync_directory(&self.directory).await?;
        if let Some(parent) = self.directory.parent() {
            let path = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            sync_directory(path).await?;
        }
        Ok(key)
    }

    async fn write_object(
        &self,
        directory: &Path,
        path: &Path,
        key: &MessageObjectKey,
        bytes: &[u8],
    ) -> std::io::Result<()> {
        fs::create_dir_all(directory).await?;
        let partial = directory.join(format!(
            "{key}.{}.{}.partial",
            std::process::id(),
            self.next_partial.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = fs::File::create_new(&partial).await?;
        file.write_all(bytes).await?;
        file.sync_all().await?;
        drop(file);
        match fs::hard_link(&partial, path).await {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                fs::File::open(path).await?.sync_all().await?;
            }
            Err(error) => return Err(error),
        }
        fs::remove_file(partial).await
    }

    /// Reads a message object of the instance.
    ///
    /// # Errors
    ///
    /// Returns an error if the instance has no such object or it cannot be read.
    pub async fn get(
        &self,
        instance_id: InstanceId,
        key: &MessageObjectKey,
    ) -> Result<Vec<u8>, MessageStorageError> {
        Ok(fs::read(self.object_path(instance_id, key)).await?)
    }

    /// Locates a validated Message Object within the given Instance's storage.
    #[must_use]
    pub fn object_path(&self, instance_id: InstanceId, key: &MessageObjectKey) -> PathBuf {
        self.instance_directory(instance_id).join(key.as_str())
    }

    fn instance_directory(&self, instance_id: InstanceId) -> PathBuf {
        self.directory.join(instance_id.to_string())
    }
}

/// Flushes a directory so a rename or new entry in it survives a crash.
async fn sync_directory(directory: &Path) -> std::io::Result<()> {
    fs::File::open(directory).await?.sync_all().await
}
