//! Трек играет, пока докачивается: декодер читает то, что уже пришло, и ждёт остальное.
//! Байты идут во временный файл: lossless весит 30–40 МБ, а кэш файла держит ядро, не процесс.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reqwest::blocking::Response;

/// Сколько ждать следующих байтов, прежде чем считать загрузку оборвавшейся. Дольше, чем
/// загрузчик тратит на все попытки переподключиться.
const STALL: Duration = Duration::from_secs(90);

/// Сколько раз подряд переподключаться, если байты после этого так и не пошли.
const RETRIES: u32 = 4;

struct Segment {
    total: Option<u64>,
    end: Option<u64>,
}

impl Segment {
    fn from_response(resp: &Response, from: u64, known_total: Option<u64>) -> Result<Self, String> {
        let length = resp.content_length();
        if from == 0 && resp.status() == reqwest::StatusCode::OK {
            return Ok(Self { total: length, end: length });
        }
        let invalid = "сервер вернул неверный диапазон байтов";
        if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT { return Err(invalid.into()); }
        let raw = resp.headers().get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()).ok_or(invalid)?;
        let (unit, raw) = raw.split_once(' ').ok_or(invalid)?;
        if !unit.eq_ignore_ascii_case("bytes") { return Err(invalid.into()); }
        let (range, total) = raw.split_once('/').ok_or(invalid)?;
        let (start, last) = range.split_once('-').ok_or(invalid)?;
        let number = |s: &str| s.parse::<u64>().map_err(|_| invalid);
        let end = number(last)?.checked_add(1).ok_or(invalid)?;
        let total = if total == "*" { known_total.ok_or(invalid)? } else { number(total)? };
        if number(start)? != from || end <= from || end > total || length.is_some_and(|n| n != end - from) {
            return Err(invalid.into());
        }
        Ok(Self { total: Some(total), end: Some(end) })
    }
}

/// Во время запроса ссылки буфер ещё не создан. Управление остаётся у движка
/// и при открытии потока, и при повторной попытке с другим форматом.
#[derive(Default)]
pub(crate) struct Transfer(Mutex<Control>);

#[derive(Default)]
struct Control {
    buf: std::sync::Weak<Buf>,
    paused: bool,
    cancelled: bool,
}

impl Transfer {
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.0.lock().unwrap().cancelled { Err("загрузка отменена".into()) } else { Ok(()) }
    }

    pub(crate) fn fraction(&self) -> f32 {
        self.0.lock().unwrap().buf.upgrade().map_or(0.0, |b| b.fraction())
    }

    pub(crate) fn pause(&self, paused: bool) {
        let mut ctl = self.0.lock().unwrap();
        ctl.paused = paused;
        if let Some(b) = ctl.buf.upgrade() {
            b.pause_download(paused);
        }
    }

    pub(crate) fn cancel(&self) {
        let mut ctl = self.0.lock().unwrap();
        ctl.cancelled = true;
        if let Some(b) = ctl.buf.upgrade() {
            b.cancel();
        }
    }

    #[cfg(test)]
    pub(crate) fn is_paused(&self) -> bool {
        self.0.lock().unwrap().paused
    }

    fn attach(&self, buf: &Arc<Buf>) -> Result<(), String> {
        let mut ctl = self.0.lock().unwrap();
        if ctl.cancelled { return Err("загрузка отменена".into()); }
        ctl.buf = Arc::downgrade(buf);
        buf.pause_download(ctl.paused);
        Ok(())
    }
}

#[derive(Default)]
struct State {
    paused: bool,
    cache: Option<super::cache::Key>,
    /// Позиция декодера в сжатом потоке, включая уже прочитанные заголовки.
    read_to: u64,
    bytes_per_sec: u64,
    /// Сколько байтов уже в файле.
    have: u64,
    len: Option<u64>,
    done: bool,
    err: Option<String>,
}

impl State {
    fn reserve(&self) -> f32 {
        if self.done { return f32::INFINITY; }
        self.have.saturating_sub(self.read_to) as f32 / self.bytes_per_sec.max(1) as f32
    }
}

pub struct Buf {
    file: File,
    state: Mutex<State>,
    cv: Condvar,
}

impl Buf {
    fn new() -> io::Result<Buf> {
        Ok(Buf { file: temp_file()?, state: Mutex::default(), cv: Condvar::new() })
    }

    /// Качает ответ в фоне. Если соединение оборвалось, `reopen` открывает файл заново с нужного
    /// байта. Если буфер больше никому не нужен (трек пропустили), загрузка останавливается.
    pub fn download<F>(resp: Response, reopen: F) -> Result<Arc<Buf>, String>
    where
        F: FnMut(u64) -> Result<Response, String> + Send + 'static,
    {
        Self::start(resp, reopen, &Transfer::default(), 0, false)
    }

    pub(crate) fn start<F>(
        mut resp: Response, mut reopen: F, control: &Transfer, duration_ms: u64, lossless: bool,
    ) -> Result<Arc<Buf>, String>
    where
        F: FnMut(u64) -> Result<Response, String> + Send + 'static,
    {
        let buf = Arc::new(Buf::new().map_err(|e| format!("временный файл: {e}"))?);
        let mut segment = Segment::from_response(&resp, 0, None)?;
        let mut etag = resp.headers().get(reqwest::header::ETAG)
            .filter(|v| v.as_bytes().starts_with(b"\"")).cloned();
        {
            let mut st = buf.state.lock().unwrap();
            st.len = segment.total;
            st.bytes_per_sec = segment.total
                .and_then(|len| len.saturating_mul(1000).checked_div(duration_ms))
                .filter(|&n| n > 0)
                .unwrap_or(if lossless { 160_000 } else { 40_000 });
        }
        control.attach(&buf)?;
        let b = buf.clone();
        std::thread::spawn(move || {
            let mut chunk = vec![0u8; 64 * 1024];
            let mut failures = 0;
            loop {
                let Some(have) = b.next_offset() else { return };
                let mut next_segment = false;
                let read = resp.read(&mut chunk).and_then(|n| {
                    if n == 0 && segment.total.is_some_and(|len| have < len) {
                        next_segment = segment.end == Some(have);
                        Err(io::Error::new(io::ErrorKind::UnexpectedEof, "трек получен не полностью"))
                    } else if segment.end.is_some_and(|end| n as u64 > end.saturating_sub(have)) {
                        Err(io::Error::new(io::ErrorKind::InvalidData, "ответ выходит за пределы диапазона"))
                    } else {
                        Ok(n)
                    }
                });
                let res = match read {
                    Ok(n) => write_at(&b.file, &chunk[..n], have).map(|()| n).map_err(|e| format!("временный файл: {e}")),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        crate::config::log(format!("загрузка оборвалась на {have} байте: {}", crate::config::chain(&e)));
                        let mut resume = |from| {
                            let next = reopen(from)?;
                            let mut part = Segment::from_response(&next, from, segment.total)?;
                            if segment.total.zip(part.total).is_some_and(|(a, b)| a != b)
                                || etag.as_ref().is_some_and(|tag| next.headers().get(reqwest::header::ETAG) != Some(tag)) {
                                return Err("версия файла изменилась".into());
                            }
                            if etag.is_none() {
                                etag = next.headers().get(reqwest::header::ETAG)
                                    .filter(|v| v.as_bytes().starts_with(b"\"")).cloned();
                            }
                            part.total = part.total.or(segment.total);
                            Ok((next, part))
                        };
                        match reconnect(&b, &mut resume, have, &mut failures, next_segment) {
                            Ok((next, part)) => {
                                b.state.lock().unwrap().len = part.total;
                                segment = part;
                                resp = next;
                                continue;
                            }
                            Err(()) => Err(format!("сеть: {e}")),
                        }
                    }
                };
                let mut st = b.state.lock().unwrap();
                if st.done { return; }
                match res {
                    Ok(0) => st.done = true,
                    Ok(n) => {
                        st.have += n as u64;
                        st.done = st.len == Some(st.have);
                        failures = 0;
                    }
                    Err(e) => {
                        st.err = Some(e);
                        st.done = true;
                    }
                }
                let done = st.done;
                let cache = if done && st.err.is_none() { st.cache.take().map(|key| (key, st.have)) } else { None };
                drop(st);
                b.cv.notify_all();
                if let Some((key, len)) = cache {
                    if let Ok(file) = b.file.try_clone() { key.store(file, len); }
                }
                if done {
                    return;
                }
            }
        });
        Ok(buf)
    }

    // Пауза ограничивает только сетевое чтение фонового потока. Никаких
    // ожиданий в потоке команд или на пути чтения готовых байтов.
    fn next_offset(self: &Arc<Self>) -> Option<u64> {
        let mut st = self.state.lock().unwrap();
        while st.paused && !st.done && Arc::strong_count(self) > 1 {
            st = self.cv.wait_timeout(st, Duration::from_secs(1)).unwrap().0;
        }
        (!st.done && Arc::strong_count(self) > 1).then_some(st.have)
    }

    pub(crate) fn pause_download(&self, paused: bool) {
        let mut st = self.state.lock().unwrap();
        if st.paused != paused {
            st.paused = paused;
            self.cv.notify_all();
        }
    }

    pub(crate) fn cancel(&self) {
        let mut st = self.state.lock().unwrap();
        if !st.done {
            st.err = Some("загрузка отменена".into());
            st.done = true;
            self.cv.notify_all();
        }
    }

    pub(crate) fn reserve(&self) -> f32 {
        self.state.lock().unwrap().reserve()
    }

    pub(crate) fn fraction(&self) -> f32 {
        let st = self.state.lock().unwrap();
        if st.done && st.err.is_none() { return 1.0; }
        st.len.filter(|&len| len > 0).map_or(0.0, |len| (st.have as f32 / len as f32).min(1.0))
    }

    /// Только в загрузчике. Быстрое соединение даёт несколько секунд запаса
    /// сразу. На медленном разрешаем старт с меньшим запасом после 1,5 с.
    pub(crate) fn prime(&self) -> Result<(), String> {
        let start = Instant::now();
        let mut st = self.state.lock().unwrap();
        while !st.done && st.reserve() < 5.0 {
            let soft = Duration::from_millis(1500).saturating_sub(start.elapsed());
            if soft.is_zero() && st.reserve() >= 1.5 { break; }
            let wait = if soft.is_zero() { STALL } else { soft };
            let (next, timeout) = self.cv.wait_timeout(st, wait).unwrap();
            st = next;
            if timeout.timed_out() && wait == STALL && !st.paused && !st.done {
                return Err("трек перестал загружаться".into());
            }
        }
        if let Some(e) = &st.err { return Err(e.clone()); }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn failed_for_test() -> Arc<Self> {
        let buf = Arc::new(Self::new().unwrap());
        {
            let mut state = buf.state.lock().unwrap();
            state.done = true;
            state.err = Some("загрузка прервалась".into());
        }
        buf
    }

    #[cfg(test)]
    pub(crate) fn from_bytes(bytes: &[u8]) -> Arc<Self> {
        let buf = Arc::new(Buf::new().unwrap());
        write_at(&buf.file, bytes, 0).unwrap();
        {
            let mut state = buf.state.lock().unwrap();
            state.have = bytes.len() as u64;
            state.len = Some(state.have);
            state.done = true;
        }
        buf
    }

    pub(crate) fn cached(file: File) -> Option<Arc<Self>> {
        let have = file.metadata().ok()?.len();
        let state = State { have, len: Some(have), done: true, ..Default::default() };
        Some(Arc::new(Self { file, state: Mutex::new(state), cv: Condvar::new() }))
    }

    pub(crate) fn remember(&self, key: super::cache::Key) {
        let mut state = self.state.lock().unwrap();
        if state.err.is_some() { return; }
        if !state.done {
            state.cache = Some(key);
        } else if let Ok(file) = self.file.try_clone() {
            let len = state.have;
            drop(state);
            key.store(file, len);
        }
    }

    pub fn reader(self: &Arc<Self>) -> Reader {
        Reader { buf: self.clone(), pos: 0 }
    }

    pub(crate) fn error(&self) -> Option<String> {
        self.state.lock().unwrap().err.clone()
    }

    /// Загрузка закончилась, успешно или нет.
    pub fn done(&self) -> bool {
        self.state.lock().unwrap().done
    }

    /// Ждёт, пока придёт больше `pos` байтов или загрузка закончится.
    fn wait_past(&self, pos: u64) -> io::Result<MutexGuard<'_, State>> {
        let mut st = self.state.lock().unwrap();
        while st.have <= pos && !st.done {
            let (next, t) = self.cv.wait_timeout(st, STALL).unwrap();
            st = next;
            if t.timed_out() && st.have <= pos && !st.done && !st.paused {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "трек перестал загружаться"));
            }
        }
        Ok(st)
    }
}

/// Ждёт и переоткрывает загрузку с байта `from`. `Err`, если попытки кончились или трек уже не нужен.
fn reconnect<F>(buf: &Arc<Buf>, reopen: &mut F, from: u64, failures: &mut u32, next_segment: bool) -> Result<(Response, Segment), ()>
where
    F: FnMut(u64) -> Result<(Response, Segment), String>,
{
    while *failures < RETRIES {
        *failures += 1;
        if !next_segment || *failures > 1 {
            std::thread::sleep(Duration::from_secs(1 << (*failures - 1)));
        }
        if buf.next_offset().is_none() {
            return Err(());
        }
        match reopen(from) {
            Ok(resp) => return Ok(resp),
            Err(e) => crate::config::log(format!("докачка с {from} байта: {e}")),
        }
    }
    Err(())
}

/// Файл исчезает сам, когда его закроют, даже если приложение упадёт.
fn temp_file() -> io::Result<File> {
    let dir = crate::config::cache_dir().join("stream");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{:x}-{:x}", std::process::id(), rand_suffix()));
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        const FILE_SHARE_ALL: u32 = 0x7;
        opts.custom_flags(FILE_FLAG_DELETE_ON_CLOSE).share_mode(FILE_SHARE_ALL);
    }
    let file = opts.open(&path)?;
    #[cfg(unix)]
    std::fs::remove_file(&path)?;
    Ok(file)
}

fn rand_suffix() -> u128 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.finish() as u128
}

#[cfg(unix)]
fn write_at(f: &File, data: &[u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, data, at)
}

#[cfg(windows)]
fn write_at(f: &File, mut data: &[u8], mut at: u64) -> io::Result<()> {
    while !data.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_write(f, data, at)?;
        data = &data[n..];
        at += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn read_at(f: &File, out: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, out, at)
}

#[cfg(windows)]
pub(super) fn read_at(f: &File, out: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, out, at)
}

pub struct Reader {
    buf: Arc<Buf>,
    pos: u64,
}

impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let st = self.buf.wait_past(self.pos).inspect_err(|e| {
            self.buf.state.lock().unwrap().err.get_or_insert_with(|| e.to_string());
        })?;
        let have = st.have;
        if self.pos >= have {
            return match &st.err {
                Some(e) => Err(io::Error::other(e.clone())),
                None => Ok(0),
            };
        }
        drop(st);
        let n = out.len().min((have - self.pos) as usize);
        let n = read_at(&self.buf.file, &mut out[..n], self.pos)?;
        self.pos += n as u64;
        self.buf.state.lock().unwrap().read_to = self.pos;
        Ok(n)
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => {
                let len = {
                    let st = self.buf.state.lock().unwrap();
                    st.len
                };
                let len = match len {
                    Some(n) => n,
                    None => self.buf.wait_past(u64::MAX)?.have,
                };
                len.checked_add_signed(d)
            }
        };
        self.pos = pos.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "позиция до начала файла"))?;
        self.buf.state.lock().unwrap().read_to = self.pos;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(b: &Buf, data: &[u8], done: bool) {
        let mut st = b.state.lock().unwrap();
        write_at(&b.file, data, st.have).unwrap();
        st.have += data.len() as u64;
        st.done = done;
        drop(st);
        b.cv.notify_all();
    }

    #[test]
    fn resume_appends_only_the_matching_range_and_representation() {
        use std::io::Write;
        use std::net::TcpListener;
        fn segment(range: &str, etag: &str, bytes: &'static str) -> Response {
            let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let addr = server.local_addr().unwrap();
            let tag_header = if etag.is_empty() { String::new() } else { format!("ETag: \"{etag}\"\r\n") };
            let reply = format!("HTTP/1.1 206 Partial Content\r\nContent-Range: Bytes {range}\r\n{tag_header}Content-Length: {}\r\nConnection: close\r\n\r\n{bytes}", bytes.len());
            std::thread::spawn(move || {
                let (mut client, _) = server.accept().unwrap();
                let mut headers = std::io::BufReader::new(&client);
                let mut line = String::new();
                while std::io::BufRead::read_line(&mut headers, &mut line).unwrap() > 0 {
                    if line == "\r\n" { break; }
                    line.clear();
                }
                client.write_all(reply.as_bytes()).unwrap();
            });
            reqwest::blocking::Client::builder().no_proxy().build().unwrap().get(format!("http://{addr}")).send().unwrap()
        }
        let mut late_tag = [("2-3/6", "v1", "cd"), ("4-5/6", "v2", "NO"), ("4-5/*", "v1", "ef")].into_iter();
        let buf = Buf::download(segment("0-1/6", "", "ab"), move |_| {
            let (range, etag, bytes) = late_tag.next().unwrap();
            Ok(segment(range, etag, bytes))
        }).unwrap();
        let mut all = Vec::new();
        buf.reader().read_to_end(&mut all).unwrap();
        assert_eq!(all, b"abcdef");

        let mut replies = [("2-4/6", "v1", "BAD"), ("3-5/7", "v1", "BAD"), ("3-5/6", "v2", "BAD"), ("3-5/6", "v1", "def")].into_iter();
        let buf = Buf::download(segment("0-2/6", "v1", "abc"), move |from| {
            assert_eq!(from, 3);
            let (range, etag, bytes) = replies.next().unwrap();
            Ok(segment(range, etag, bytes))
        }).unwrap();
        let mut all = Vec::new();
        buf.reader().read_to_end(&mut all).unwrap();
        assert_eq!(all, b"abcdef");
    }

    #[test]
    fn startup_reserve_uses_unread_bytes_and_accepts_short_tracks() {
        let buf = Arc::new(Buf::new().unwrap());
        buf.state.lock().unwrap().bytes_per_sec = 100;
        push(&buf, &[0; 500], false);
        buf.reader().read_exact(&mut [0; 100]).unwrap();
        assert_eq!(buf.reserve(), 4.0);
        let (tx, rx) = std::sync::mpsc::channel();
        let b = buf.clone();
        let worker = std::thread::spawn(move || tx.send(b.prime()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(70)).is_err());
        push(&buf, &[0; 100], false);
        rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
        worker.join().unwrap();
        let short = Buf::from_bytes(b"short");
        short.prime().unwrap();
        assert_eq!(short.fraction(), 1.0);
    }

    #[test]
    fn cancelled_transfer_wakes_reader_and_parked_writer() {
        let ctl = Transfer::default();
        ctl.pause(true);
        let b = Arc::new(Buf::new().unwrap());
        ctl.attach(&b).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let w = b.clone();
        let result = tx.clone();
        let writer = std::thread::spawn(move || result.send(w.next_offset().is_none()).unwrap());
        let mut reader = b.reader();
        let consumer = std::thread::spawn(move || tx.send(reader.read(&mut [0u8; 1]).is_err()).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(60)).is_err());
        ctl.cancel();
        for _ in 0..2 {
            assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
        }
        writer.join().unwrap();
        consumer.join().unwrap();
        assert!(ctl.attach(&b).is_err());
    }

    #[test]
    fn reader_waits_for_data() {
        let buf = Arc::new(Buf::new().unwrap());
        let mut r = buf.reader();
        let b = buf.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            push(&b, b"abc", false);
            std::thread::sleep(Duration::from_millis(50));
            push(&b, b"de", true);
        });
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        t.join().unwrap();
        assert_eq!(all, b"abcde");
        assert_eq!(r.seek(SeekFrom::End(-2)).unwrap(), 3);
        let mut tail = String::new();
        r.read_to_string(&mut tail).unwrap();
        assert_eq!(tail, "de");
    }
}
