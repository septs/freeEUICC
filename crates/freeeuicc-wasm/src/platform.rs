use freeeuicc::platform::{self, Level, Platform, RandomError, StorageError};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Arguments;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::Instant;

const SNAPSHOT_MAGIC: &[u8] = b"freeeuicc-wasm\0\x01";
const LOG_CAPACITY: usize = 1000;

pub struct WebAssemblyPlatform {
    lcg_state: Mutex<u32>,
    start: Instant,
    level: AtomicU8,
    logs: Mutex<VecDeque<String>>,
    storage: Mutex<BTreeMap<String, Vec<u8>>>,
}

static INSTANCE: OnceLock<WebAssemblyPlatform> = OnceLock::new();
static REGISTER: Once = Once::new();

pub(crate) fn install() -> &'static WebAssemblyPlatform {
    let platform = INSTANCE.get_or_init(|| WebAssemblyPlatform::new(Level::Debug));
    REGISTER.call_once(|| platform::set_platform(platform));
    platform
}

impl WebAssemblyPlatform {
    fn new(level: Level) -> WebAssemblyPlatform {
        WebAssemblyPlatform {
            lcg_state: Mutex::new(0),
            start: Instant::now(),
            level: AtomicU8::new(level as u8),
            logs: Mutex::new(VecDeque::with_capacity(LOG_CAPACITY)),
            storage: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn set_random_seed(&self, seed: u32) {
        *self.lcg_state.lock().unwrap_or_else(|error| error.into_inner()) = seed;
    }

    pub fn set_log_level(&self, level: Level) {
        self.level.store(level as u8, Ordering::Relaxed);
    }

    pub fn take_logs_with_capacity(&self, capacity: usize) -> Result<String, usize> {
        let mut logs = self.logs.lock().unwrap_or_else(|error| error.into_inner());
        let len = logs
            .iter()
            .fold(0usize, |len, entry| len.saturating_add(entry.len()))
            .saturating_add(logs.len().saturating_sub(1));
        if len > capacity {
            return Err(len);
        }
        Ok(logs.drain(..).collect::<Vec<_>>().join("\n"))
    }

    pub fn snapshot_backup(&self) -> Vec<u8> {
        let storage = self.storage.lock().unwrap_or_else(|error| error.into_inner());
        let mut snapshot = SNAPSHOT_MAGIC.to_vec();
        snapshot.extend_from_slice(&(storage.len() as u32).to_le_bytes());
        for (key, value) in storage.iter() {
            snapshot.push(key.len() as u8);
            snapshot.extend_from_slice(key.as_bytes());
            snapshot.extend_from_slice(&(value.len() as u32).to_le_bytes());
            snapshot.extend_from_slice(value);
        }
        snapshot
    }

    pub fn snapshot_restore(&self, snapshot: &[u8]) -> Result<(), &'static str> {
        let mut cursor = SnapshotCursor::new(snapshot);
        if cursor.take(SNAPSHOT_MAGIC.len())? != SNAPSHOT_MAGIC {
            return Err("invalid snapshot header");
        }
        let count = cursor.u32()? as usize;
        let mut storage = BTreeMap::new();
        for _ in 0..count {
            let key_len = usize::from(cursor.u8()?);
            let key = core::str::from_utf8(cursor.take(key_len)?).map_err(|_| "invalid snapshot key")?;
            if key.is_empty() || key.len() > 15 || !key.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                return Err("invalid snapshot key");
            }
            let value_len = cursor.u32()? as usize;
            let value = cursor.take(value_len)?.to_vec();
            if storage.insert(key.to_string(), value).is_some() {
                return Err("duplicate snapshot key");
            }
        }
        if !cursor.is_empty() {
            return Err("trailing data in snapshot");
        }
        *self.storage.lock().unwrap_or_else(|error| error.into_inner()) = storage;
        Ok(())
    }
}

impl Platform for WebAssemblyPlatform {
    fn random(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        let mut state = self.lcg_state.lock().unwrap_or_else(|error| error.into_inner());
        for byte in buf {
            *state = state.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fffffff;
            *byte = (*state >> 16) as u8;
        }
        Ok(())
    }

    fn storage_read(&self, key: &str, buf: &mut [u8]) -> Option<usize> {
        let storage = self.storage.lock().unwrap_or_else(|error| error.into_inner());
        let value = storage.get(key)?;
        let len = value.len().min(buf.len());
        buf[..len].copy_from_slice(&value[..len]);
        Some(value.len())
    }

    fn storage_write(&self, key: &str, data: &[u8]) -> Result<(), StorageError> {
        self.storage.lock().unwrap_or_else(|error| error.into_inner()).insert(key.to_string(), data.to_vec());
        Ok(())
    }

    fn storage_erase(&self, key: &str) -> Result<(), StorageError> {
        self.storage.lock().unwrap_or_else(|error| error.into_inner()).remove(key);
        Ok(())
    }

    fn millis(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    fn log(&self, level: Level, args: Arguments<'_>) {
        if level as u8 <= self.level.load(Ordering::Relaxed) {
            let tag = match level {
                Level::Error => "E",
                Level::Warn => "W",
                Level::Info => "I",
                Level::Debug => "D",
            };
            let message = format!("{tag} ({}) euicc: {args}", self.millis());
            let mut logs = self.logs.lock().unwrap_or_else(|error| error.into_inner());
            if logs.len() == LOG_CAPACITY {
                logs.pop_front();
            }
            logs.push_back(message);
        }
    }
}

struct SnapshotCursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> SnapshotCursor<'a> {
    fn new(bytes: &'a [u8]) -> SnapshotCursor<'a> {
        SnapshotCursor { bytes, position: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], &'static str> {
        let end = self.position.checked_add(len).ok_or("invalid snapshot length")?;
        let bytes = self.bytes.get(self.position..end).ok_or("truncated snapshot")?;
        self.position = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, &'static str> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, &'static str> {
        let bytes: [u8; 4] = self.take(4)?.try_into().map_err(|_| "truncated snapshot")?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn is_empty(&self) -> bool {
        self.position == self.bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_round_trips_storage() {
        let source = WebAssemblyPlatform::new(Level::Debug);
        source.storage_write("state", &[1, 2, 3]).unwrap();

        let restored = WebAssemblyPlatform::new(Level::Debug);
        restored.snapshot_restore(&source.snapshot_backup()).unwrap();

        let mut value = [0; 2];
        assert_eq!(restored.storage_read("state", &mut value), Some(3));
        assert_eq!(value, [1, 2]);
    }

    #[test]
    fn invalid_snapshot_does_not_change_storage() {
        let platform = WebAssemblyPlatform::new(Level::Debug);
        platform.storage_write("state", &[1]).unwrap();

        assert!(platform.snapshot_restore(b"bad snapshot").is_err());

        let mut value = [0];
        assert_eq!(platform.storage_read("state", &mut value), Some(1));
        assert_eq!(value, [1]);
    }

    #[test]
    fn logs_keep_the_most_recent_thousand_entries() {
        let platform = WebAssemblyPlatform::new(Level::Debug);
        for index in 0..=LOG_CAPACITY {
            platform.log(Level::Info, format_args!("entry {index}"));
        }

        let logs = platform.take_logs_with_capacity(usize::MAX).unwrap();
        let entries: Vec<_> = logs.lines().collect();
        assert_eq!(entries.len(), LOG_CAPACITY);
        assert!(entries[0].ends_with("entry 1"));
        assert!(entries[LOG_CAPACITY - 1].ends_with("entry 1000"));
        assert!(platform.take_logs_with_capacity(usize::MAX).unwrap().is_empty());
    }

    #[test]
    fn logs_are_preserved_if_output_capacity_is_insufficient() {
        let platform = WebAssemblyPlatform::new(Level::Debug);
        platform.log(Level::Info, format_args!("preserved"));

        assert!(matches!(platform.take_logs_with_capacity(0), Err(len) if len > 0));
        assert!(platform.take_logs_with_capacity(usize::MAX).unwrap().ends_with("preserved"));
    }
}
