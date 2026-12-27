//! Ограниченный кэш завершённых потоков. Рабочие буферы и папка загрузок хранятся отдельно.
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::{Duration, SystemTime};

static LIMIT: AtomicU64 = AtomicU64::new(0);
static USED: AtomicU64 = AtomicU64::new(0);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static WRITER: Mutex<()> = Mutex::new(());
const TTL: Duration = Duration::from_secs(7 * 86400);

fn directory() -> PathBuf { crate::config::cache_dir().join("audio-v1") }
pub fn used_bytes() -> u64 { USED.load(SeqCst) }

#[derive(Clone, Copy)]
pub(crate) struct Key(u64, u64);

impl Key {
    pub(crate) fn new(id: &str, format: &str, duration: u64) -> Option<Self> {
        if LIMIT.load(SeqCst) == 0 || id.is_empty() { return None; }
        let mut h = DefaultHasher::new();
        (id, format, duration).hash(&mut h);
        Some(Self(h.finish(), GENERATION.load(SeqCst)))
    }

    fn path(self, dir: &Path) -> PathBuf { dir.join(format!("{:016x}.sona", self.0)) }

    // Вызывается только после получения актуальной ссылки для текущего аккаунта.
    pub(crate) fn open(self) -> Option<File> {
        if self.1 != GENERATION.load(SeqCst) || LIMIT.load(SeqCst) == 0 { return None; }
        open_entry(&self.path(&directory()))
    }

    pub(crate) fn discard(self) {
        let _ = fs::remove_file(self.path(&directory()));
    }

    pub(crate) fn store(self, source: File, len: u64) {
        if len == 0 || len > LIMIT.load(SeqCst) { return; }
        // Даже если поток успел загрузиться до запуска декодера, не задерживаем
        // выдачу готового трека. На медленном диске не накапливаем рабочие файлы.
        use std::sync::{OnceLock, mpsc::{sync_channel, SyncSender}};
        static PENDING: OnceLock<SyncSender<(Key, File, u64)>> = OnceLock::new();
        let writer = PENDING.get_or_init(|| {
            let (tx, rx) = sync_channel::<(Key, File, u64)>(2);
            let _ = std::thread::Builder::new().name("sona-audio-cache".into()).spawn(move || {
                for (key, file, bytes) in rx { key.write(file, bytes); }
            });
            tx
        });
        let _ = writer.try_send((self, source, len));
    }

    fn write(self, source: File, len: u64) {
        let _lock = WRITER.lock().unwrap();
        let limit = LIMIT.load(SeqCst);
        if self.1 != GENERATION.load(SeqCst) || len > limit { return; }
        let dir = directory();
        let _ = insert(&dir, self, len, limit, |offset, bytes| super::stream::read_at(&source, bytes, offset));
        USED.store(prune(&dir, LIMIT.load(SeqCst)), SeqCst);
    }
}

fn open_entry(path: &Path) -> Option<File> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() == 0 || expired(&info) { return None; }
    let file = OpenOptions::new().read(true).write(true).open(path).ok()?;
    let _ = file.set_modified(SystemTime::now());
    Some(file)
}

fn expired(info: &fs::Metadata) -> bool {
    info.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > TTL)
}

fn insert(dir: &Path, key: Key, len: u64, limit: u64,
    mut read: impl FnMut(u64, &mut [u8]) -> io::Result<usize>) -> io::Result<()> {
    if len == 0 || len > limit { return Ok(()); }
    fs::create_dir_all(dir)?;
    let path = key.path(dir);
    if open_entry(&path).is_some() { return Ok(()); }
    if prune(dir, limit - len) > limit - len { return Ok(()); }
    let tmp = path.with_extension("part");
    let mut dst = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        let mut offset = 0;
        let mut block = [0; 65536];
        while offset < len {
            let count = read(offset, &mut block[..(len-offset).min(65536) as usize])?;
            if count == 0 { return Err(io::Error::from(io::ErrorKind::UnexpectedEof)); }
            dst.write_all(&block[..count])?;
            offset += count as u64;
        }
        dst.flush()?;
        drop(dst);
        fs::rename(&tmp, &path)
    })();
    if result.is_err() { let _ = fs::remove_file(tmp); }
    result
}

fn prune(dir: &Path, limit: u64) -> u64 {
    let mut entries = Vec::new();
    let mut total = 0;
    let Ok(items) = fs::read_dir(dir) else { return 0 };
    for item in items.flatten() {
        let path = item.path();
        let Some(stem) = path.file_stem().and_then(|v| v.to_str()) else { continue };
        if stem.len() != 16 || !stem.bytes().all(|v| v.is_ascii_hexdigit()) { continue; }
        let Some(ext @ ("part" | "sona")) = path.extension().and_then(|v| v.to_str()) else { continue };
        let Ok(meta) = path.symlink_metadata() else { continue };
        if !meta.is_file() { continue; }
        if (ext == "part" || meta.len() == 0 || expired(&meta)) && fs::remove_file(&path).is_ok() { continue; }
        total += meta.len();
        entries.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path, meta.len()));
    }
    entries.sort_unstable();
    for (_, path, size) in entries {
        if total <= limit { break; }
        if fs::remove_file(path).is_ok() { total -= size; }
    }
    total
}

fn sweep(clear: bool) {
    std::thread::spawn(move || {
        let _lock = WRITER.lock().unwrap();
        let budget = if clear { 0 } else { LIMIT.load(SeqCst) };
        USED.store(prune(&directory(), budget), SeqCst);
    });
}

pub fn configure(mb: u32) {
    LIMIT.store(u64::from(mb.min(4096)) << 20, SeqCst);
    if mb == 0 { GENERATION.fetch_add(1, SeqCst); }
    sweep(mb == 0);
}

pub fn clear() {
    GENERATION.fetch_add(1, SeqCst);
    sweep(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_lru_atomic_cleanup_and_open_reader() {
        let dir = std::env::temp_dir().join(format!("sona-lru-{}-{:?}", std::process::id(), SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&dir).unwrap();
        let file = |i| Key(i, 0).path(&dir);
        let add = |i, size| insert(&dir, Key(i, 0), size, 12, |_, buf| {buf.fill(i as u8); Ok(buf.len())}).unwrap();
        add(1,6); add(2,6);
        for n in 1..=2 {
            File::options().write(true).open(file(n)).unwrap().set_modified(SystemTime::now()-Duration::from_secs(300-n)).unwrap();
        }
        let mut reader = open_entry(&file(1)).unwrap();
        add(3,6);
        assert!(file(1).exists() && file(3).exists() && !file(2).exists());
        File::options().write(true).open(file(3)).unwrap().set_modified(SystemTime::now()-TTL-Duration::from_secs(60)).unwrap();
        assert!(open_entry(&file(3)).is_none());
        assert_eq!(prune(&dir,12),6);
        assert!(!file(3).exists());
        add(4,13);
        assert!(!file(4).exists());
        assert!(insert(&dir, Key(5,0), 5, 12, |_,_| Ok(0)).is_err());
        assert!(!file(5).exists() && !file(5).with_extension("part").exists());
        fs::write(dir.join("unrelated.sona"), b"keep").unwrap();
        assert_eq!(prune(&dir,0), 0);
        let mut bytes=Vec::new();
        std::io::Read::read_to_end(&mut reader,&mut bytes).unwrap();
        assert_eq!(bytes, vec![1;6]);
        drop(reader);
        fs::remove_file(dir.join("unrelated.sona")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
