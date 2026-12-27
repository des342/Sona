//! Загрузка, подготовка очереди и запуск треков.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::api::{Api, Res, StreamUrl, Track};
use crate::audio::decode::Decoded;
use crate::audio::stream::{Buf, Transfer};
use crate::config::log;
use crate::player::{Audio, Msg, PrefetchKey};

use super::Engine;

const PRIORITY_SECS: f32 = 12.0;
const HEAD_SECS: f32 = 18.0;

pub(super) struct Pending {
    pub key: PrefetchKey,
    pub transfer: Arc<Transfer>,
    pub promoted: bool,
}

pub(super) fn load_track(api: &Api, t: &Track, quality: u8, ctl: &Transfer) -> Res<Audio> {
    ctl.check()?;
    let link = api.stream_url(&t.id, quality)?;
    if !link.expects_flac() {
        return open_track(api, t, link, ctl);
    }
    open_track(api, t, link, ctl).or_else(|e| {
        ctl.check()?;
        log(format!("трек {}: FLAC не открылся ({e}), играет mp3", t.id));
        open_track(api, t, api.mp3_url(&t.id, quality)?, ctl)
    })
}

fn open_track(api: &Api, t: &Track, link: StreamUrl, ctl: &Transfer) -> Res<Audio> {
    ctl.check()?;
    let expect_flac = link.expects_flac();
    let cached = crate::audio::cache::Key::new(&t.id, &link.format, t.duration_ms);
    if let Some(key) = cached {
        if let Some(buf) = key.open().and_then(Buf::cached) {
            if let Ok(dec) = Decoded::open_stream(buf.reader(), expect_flac) {
                ctl.check()?;
                return Ok((buf, dec, link.format));
            }
            key.discard();
        }
    }
    let (first, format) = (api.open_from(&link.url, 0)?, link.format.clone());
    let (again, id) = (api.clone(), t.id.clone());
    let buf = Buf::start(
        first, move |from| again.open_from(&again.stream_again(&id, &link)?, from),
        ctl, t.duration_ms, expect_flac,
    )?;
    let dec = Decoded::open_stream(buf.reader(), expect_flac).map_err(|e| format!("не удалось декодировать: {e}"))?;
    buf.prime()?;
    if let Some(key) = cached { buf.remember(key); }
    Ok((buf, dec, format))
}

impl Engine {
    pub(super) fn start_current(&mut self) {
        self.gen += 1;
        self.loaded = false;
        self.ynison.seek_due = None;
        self.wave.listen = None;
        self.current_buf = None;
        let Some(t) = self.q.current.clone() else { return };
        self.wave.begin_listen(&self.q.source, &self.uid, &t, false, false);
        self.feedback("trackStarted", Some(&t), None);
        {
            let mut s = self.sh();
            s.track_generation = self.gen;
            s.disliked = self.dislikes.lock().unwrap().contains(&t.id);
            s.track = Some(t.clone());
            s.position = 0.0;
            s.duration = t.duration_ms as f32 / 1000.0;
            s.loading = true;
        }
        // Пока загружается новый текущий трек, фоновое чтение ему не мешает.
        for (_, (buf, _, _)) in &self.prefetch {
            buf.pause_download(true);
        }
        if let Some(p) = &self.prefetching {
            p.transfer.pause(true);
        }
        if let Some(i) = self.prefetch.iter().position(|(key, _)| key.matches(&t.id)) {
            let (_, audio) = self.prefetch.swap_remove(i);
            if audio.0.error().is_none() {
                audio.0.pause_download(false);
                self.play_loaded(audio);
                return;
            }
        }
        if let Some(p) = &mut self.prefetching {
            if p.key.matches(&t.id) {
                p.promoted = true;
                p.transfer.pause(false);
                return;
            }
        }
        self.prefetch_next();
        self.start_download();
    }

    pub(super) fn start_download(&mut self) {
        let (Some(api), Some(t)) = (self.api.clone(), self.q.current.clone()) else { return };
        let gen = self.gen;
        let tx = self.tx.clone();
        let quality = crate::api::QUALITY.load(std::sync::atomic::Ordering::Relaxed);
        let ctl = Arc::new(Transfer::default());
        self.foreground = Some(ctl.clone());
        thread::spawn(move || {
            let res = load_track(&api, &t, quality, &ctl);
            let _ = tx.send(Msg::Audio { gen, res });
        });
    }

    pub(super) fn clear_prefetch(&mut self) {
        for (_, (buf, _, _)) in self.prefetch.drain(..) {
            buf.cancel();
        }
        self.cancel_pending();
        self.retry_prefetch = None;
    }

    pub(super) fn cancel_pending(&mut self) {
        if let Some(p) = self.prefetching.take() {
            p.transfer.cancel();
        }
    }

    pub(super) fn on_prefetch(&mut self, request: u64, key: PrefetchKey, res: Res<Audio>) {
        if self.prefetch_request != request || !self.prefetching.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        let p = self.prefetching.take().unwrap();
        let waiting = p.promoted && !self.loaded && self.q.current.as_ref().is_some_and(|t| t.id == key.id);
        if !key.matches(&key.id) {
            if waiting { self.start_download(); }
            return;
        }
        match res {
            Ok(b) if waiting => self.play_loaded(b),
            Ok(b) => {
                b.0.pause_download(true);
                self.prefetch.push((key, b));
            }
            Err(e) => {
                log(format!("prefetch {}: {e}", key.id));
                if waiting {
                    self.start_download();
                } else {
                    self.retry_prefetch = Some(Instant::now() + Duration::from_secs(10));
                }
            }
        }
    }

    /// Один фоновый поток читает сеть за раз. Сначала готовим начала
    /// ближайших песен, затем по очереди заполняем временные файлы до конца.
    pub(super) fn prefetch_next(&mut self) {
        let wave = self.q.is_wave();
        let depth = self.ahead;
        let wanted = |key: &PrefetchKey| self.q.queue.iter().take(depth).any(|t| key.matches(&t.id));
        self.prefetch.retain(|(key, (b, _, _))| {
            if !wanted(key) {
                b.cancel();
                return false;
            }
            if b.error().is_some() {
                self.retry_prefetch = Some(Instant::now() + Duration::from_secs(10));
                return false;
            }
            true
        });
        if self.prefetching.as_ref().is_some_and(|p| !p.promoted && !wanted(&p.key)) {
            self.cancel_pending();
        }
        if !self.loaded { return; }
        let can_read = !self.paused && self.current_buf.as_ref().is_none_or(|b| b.reserve() >= PRIORITY_SECS);
        if let Some(p) = &self.prefetching {
            p.transfer.pause(!can_read);
        }
        let mut active = None;
        let mut start = None;
        if can_read && self.prefetching.is_none() {
            let near_end = {
                let s = self.sh();
                s.duration > 0.0 && s.duration - s.position <= 45.0
            };
            for t in self.q.queue.iter().take(depth) {
                match self.prefetch.iter().position(|(key, _)| key.matches(&t.id)) {
                    Some(i) if (self.prefetch[i].1).0.reserve() >= HEAD_SECS => continue,
                    Some(i) => active = Some(i),
                    None if (wave || near_end || self.current_buf.as_ref().is_some_and(|b| b.done())) && self.retry_prefetch.is_none_or(|at| Instant::now() >= at) => {
                        start = Some(t.clone());
                    }
                    None => {}
                }
                break;
            }
            if active.is_none() && start.is_none() && self.current_buf.as_ref().is_none_or(|b| b.done()) {
                active = self.q.queue.iter().take(depth).find_map(|t| {
                    self.prefetch.iter().position(|(k, (b, _, _))| k.matches(&t.id) && !b.done())
                });
            }
        }
        for (i, (_, (buf, _, _))) in self.prefetch.iter().enumerate() {
            buf.pause_download(active != Some(i));
        }
        let (Some(next), Some(api)) = (start, self.api.clone()) else { return };
        self.retry_prefetch = None;
        let key = PrefetchKey::current(&next.id);
        self.prefetch_request = self.prefetch_request.wrapping_add(1);
        let request = self.prefetch_request;
        let ctl = Arc::new(Transfer::default());
        self.prefetching = Some(Pending { key: key.clone(), transfer: ctl.clone(), promoted: false });
        let tx = self.tx.clone();
        thread::spawn(move || {
            let res = load_track(&api, &next, key.quality, &ctl);
            let _ = tx.send(Msg::Prefetch { request, key, res });
        });
    }

    pub(super) fn play_loaded(&mut self, (buf, src, format): Audio) {
        let Some(t) = self.q.current.clone() else { return };
        let paused = self.paused;
        if !paused || self.audio.is_some() {
            if !self.ensure_audio() {
                self.error("Не найдено аудиоустройство");
                self.sh().loading = false;
                return;
            }
            let fade_in = std::mem::take(&mut self.fade_in);
            let src = self.source(src, fade_in);
            if let Some(sink) = self.track_sink() {
                sink.append(src);
                if !paused {
                    sink.play();
                }
            }
            self.held_pos = None;
        } else {
            self.fade_in = std::time::Duration::ZERO;
            self.held_pos = Some(0.0);
        }
        self.current_buf = Some(buf);
        self.sh().format = format;
        self.loaded = true;
        self.sh().loading = false;
        if let Some(l) = self.wave.listen.as_mut().filter(|_| !paused) {
            l.go();
        }
        self.wave.remember_wave(&self.q.source, &self.uid, &t, &self.bg);
        self.progress_at = Instant::now();
        let resume = self.resume_at.take().filter(|(id, _)| *id == t.id).map(|(_, pos)| pos);
        if let Some(pos) = resume.or_else(|| self.progress_of(&t)) {
            if pos > 0.0 {
                self.seek_to(pos);
            }
        }
        let remote = self.ynison.remote_load.take() == Some(self.gen);
        if !remote || self.ynison.session.is_none() {
            self.publish_start();
        }
    }

    pub(super) fn on_load_error(&mut self, e: String) {
        self.errors_in_row += 1;
        let name = self.q.current.as_ref().map(|t| t.title.clone()).unwrap_or_default();
        self.error(format!("«{name}» не загрузился: {e}"));
        self.wave.listen = None;
        if self.errors_in_row < 5 {
            self.q.current = None;
            self.stop_audio();
            self.play_from_queue();
        } else {
            self.sh().loading = false;
            self.release_output();
        }
    }
}
