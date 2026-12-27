//! Обновление Sona Native. Загрузка идёт в отдельный каталог на том же диске.
//! Подмена выполняется в потоке интерфейса только после проверки файла.
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use yamusic_core::update::{self, AppInfo, Release};

pub const AFTER_UPDATE: &str = "--after-update";
pub const VERSION: &str = env!("SONA_BUILD_VERSION");
pub const PIN: Option<&str> = option_env!("SONA_REPOSITORY");

pub fn source(value: &str) -> Option<String> {
    let source = update::repository(value)?;
    if source.eq_ignore_ascii_case(env!("CARGO_PKG_REPOSITORY")) { return None; }
    Some(source)
}

pub fn info(repository: &str) -> AppInfo<'_> {
    AppInfo {name:"Sona-Native", version:VERSION, repository}
}

pub struct Pending {
    exe: PathBuf,
    dir: PathBuf,
    id: u128,
}

fn folder(exe: &Path, id: u128) -> PathBuf {
    exe.with_file_name(format!(".sona-update-{id}"))
}

impl Pending {
    fn new(exe: PathBuf) -> Result<Self, String> {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir = folder(&exe, id);
        fs::create_dir(&dir).map_err(|_| "Нет доступа для записи. Перенеси Sona в папку, где можно менять файлы.")?;
        Ok(Self { exe, dir, id })
    }

    fn image(&self) -> PathBuf { self.dir.join("verified.tmp") }
    fn backup(&self) -> PathBuf { self.dir.join("previous.exe") }

    fn stage(&self, mut response: impl Read, size: u64, hash: &str, mut progress: impl FnMut(i32)) -> Result<(), String> {
        if !(1..=update::MAX_EXE).contains(&size) { return Err("Недопустимый размер обновления.".into()); }
        let mut file = OpenOptions::new().read(true).write(true).create_new(true).open(self.image())
            .map_err(|_| "Не удалось создать временный файл.")?;
        let mut digest = Sha256::new();
        let mut buffer = [0; 65536];
        let (mut downloaded, mut last) = (0u64, 0);
        loop {
            let count = response.read(&mut buffer).map_err(|_| "Загрузка прервалась. Проверь подключение.")?;
            if count == 0 { break; }
            downloaded += count as u64;
            if downloaded > size { return Err("Размер обновления не совпал.".into()); }
            file.write_all(&buffer[..count]).map_err(|_| "Не удалось записать файл. Проверь свободное место.")?;
            digest.update(&buffer[..count]);
            let pct = (downloaded * 100 / size) as i32;
            if pct != last { progress(pct); last = pct; }
        }
        if downloaded != size { return Err("Файл загружен не полностью.".into()); }
        if format!("{:x}", digest.finalize()) != hash {
            return Err("SHA-256 не совпадает. Установка отменена.".into());
        }
        if !is_win64(&mut file) { return Err("Получен неподходящий файл для Windows x64.".into()); }
        file.sync_all().map_err(|_| "Не удалось сохранить обновление на диске.".into())
    }

    fn replace(self, launch: impl FnOnce(&Path, u128) -> std::io::Result<()>) -> Result<(), String> {
        let previous = self.backup();
        fs::rename(&self.exe, &previous).map_err(|_| "Windows не разрешила заменить файл. Проверь доступ к папке.")?;
        let result = fs::rename(self.image(), &self.exe).and_then(|_| launch(&self.exe, self.id));
        if result.is_err() {
            if fs::rename(&previous, &self.exe).is_err() {
                return Err(format!("Верни предыдущий файл вручную из {}", previous.display()));
            }
            return Err("Не удалось запустить обновление. Прежняя версия восстановлена.".into());
        }
        Ok(())
    }

    pub fn install(self) -> Result<(), String> {
        self.replace(|exe,id| {
            std::process::Command::new(exe).arg(AFTER_UPDATE).arg(id.to_string()).spawn().map(|_| ())
        })
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.image());
        // Каталог с предыдущей версией останется до запуска нового экземпляра.
        let _ = fs::remove_dir(&self.dir);
    }
}

fn is_win64(file: &mut File) -> bool {
    let mut dos = [0;64];
    if file.rewind().is_err() || file.read_exact(&mut dos).is_err() || &dos[..2] != b"MZ" { return false; }
    let at = u32::from_le_bytes(dos[60..64].try_into().unwrap());
    let mut pe = [0;26];
    file.seek(SeekFrom::Start(at as u64)).is_ok() && file.read_exact(&mut pe).is_ok()
        && &pe[..6] == b"PE\0\0\x64\x86" && pe[24..26] == [0x0b,0x02]
}

pub fn download(repo: &str, release: &Release, progress: impl FnMut(i32)) -> Result<Pending, String> {
    let (url, size, hash) = release.exe.as_ref().ok_or("Нет проверяемого файла обновления.")?;
    let repo = source(PIN.unwrap_or(repo)).ok_or("Не задан репозиторий Sona.")?;
    if !url.to_ascii_lowercase().starts_with(&format!("{repo}/releases/download/").to_ascii_lowercase()) {
        return Err("Источник релиза изменился. Проверь обновления заново.".into());
    }
    let item = Pending::new(std::env::current_exe().map_err(|_| "Не удалось найти текущий exe.")?)?;
    let response = update::http_client(info(&repo))?.get(url).timeout(Duration::from_secs(600))
        .send().and_then(|r| r.error_for_status()).map_err(|_| "Не удалось скачать релиз с GitHub.")?;
    item.stage(response, *size, hash, progress)?;
    Ok(item)
}

/// После успешного запуска удаляется только резервная копия этой транзакции.
pub fn cleanup() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(AFTER_UPDATE)) { return; }
    let Some(id) = args.next().and_then(|s| s.to_str()?.parse::<u128>().ok()) else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    let dir = folder(&exe, id);
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) { return; }
    std::thread::spawn(move || {
        for _ in 0..10 {
            if fs::remove_file(dir.join("previous.exe")).is_ok() {
                let _ = fs::remove_dir(&dir);
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (PathBuf, Pending, Vec<u8>, String) {
        let root = std::env::temp_dir().join(format!("sona-test-{}-{}",std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let exe = root.join("Sona Native.exe");
        fs::write(&exe,b"old").unwrap();
        let mut data = vec![0u8;140_000];
        data[..2].copy_from_slice(b"MZ");
        data[60]=64;
        data[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        data[88..90].copy_from_slice(&[0x0b,0x02]);
        let sha = format!("{:x}", Sha256::digest(&data));
        (root, Pending::new(exe).unwrap(), data, sha)
    }

    #[test]
    fn integrity_failures_do_not_touch_current_or_unrelated_files() {
        for mode in 0..4 {
            let (root,p,mut bytes,mut sha)=fixture();
            let exe=p.exe.clone();
            let size=bytes.len() as u64;
            match mode {
                0=>{bytes.pop();},
                1=>bytes.push(1),
                2=>bytes[300]=7,
                _=>{bytes[0]=0;sha=format!("{:x}",Sha256::digest(&bytes));}
            }
            assert!(p.stage(&bytes[..],size,&sha,|_|{}).is_err());
            drop(p);
            assert_eq!(fs::read(&exe).unwrap(),b"old");
            fs::remove_file(exe).unwrap();
            fs::remove_dir(root).unwrap();
        }
    }

    #[test]
    fn verified_install_and_rollback_on_launch_error() {
        for ok in [true,false] {
            let (root,p,bytes,sha)=fixture();
            let (exe,backup,dir)=(p.exe.clone(),p.backup(),p.dir.clone());
            let mut events=Vec::new();
            p.stage(&bytes[..],bytes.len() as u64,&sha,|pct|events.push(pct)).unwrap();
            assert_eq!(events.last(),Some(&100));
            assert!(events.windows(2).all(|p|p[0]<p[1]));
            let result=p.replace(|file,_| {
                assert_eq!(fs::read(file).unwrap(),bytes);
                if ok {Ok(())} else { Err(std::io::ErrorKind::PermissionDenied.into()) }
            });
            assert_eq!(result.is_ok(),ok);
            if ok {
                assert_eq!(fs::read(&backup).unwrap(),b"old");
                fs::remove_file(backup).unwrap();
                fs::remove_dir(dir).unwrap();
            } else {assert_eq!(fs::read(&exe).unwrap(),b"old");}
            fs::remove_file(exe).unwrap();
            fs::remove_dir(root).unwrap();
        }
    }

    #[test]
    fn never_use_original_player_as_source() {
        assert!(source("SpolzerMod/yamusic-rs").is_none());
        assert_eq!(source("example/Sona").unwrap(),"https://github.com/example/Sona");
    }
}
