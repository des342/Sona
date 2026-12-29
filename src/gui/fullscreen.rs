//! Полноэкранный плеер и караоке-текст песни.

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use yamusic_core::data::net_store::Data;
use yamusic_core::api::{Lyrics, SyncLine};

use super::{with_ctx, App, Ctx, LyricLine};

impl Ctx {
    // ---------- полноэкранный плеер ----------

    pub(super) fn open_fullscreen(self: &Rc<Self>, mode: i32) {
        let ui = self.ui();
        let app = ui.global::<App>();
        if self.player.state().track.is_none() {
            return;
        }
        app.set_fs_mode(mode);
        app.set_fullscreen(true);
        app.set_menu_open(false);
        app.set_eq_open(false);
        self.load_cover_big();
        self.sync_lyrics();
    }

    pub(super) fn load_cover_big(self: &Rc<Self>) {
        let Some(t) = self.player.state().track else { return };
        let size = self.size_for(400.0);
        let Some(url) = t.cover_url(size) else { return };
        let w = self.ui.clone();
        let id = t.id.clone();
        self.images.get(&url, size, move |img| {
            with_ctx(|c| {
                if c.st.borrow().track_id.as_deref() == Some(id.as_str()) {
                    if let Some(ui) = w.upgrade() {
                        ui.global::<App>().set_cover_big(img.clone());
                    }
                }
            })
        });
    }

    /// Текст песни грузится, только когда его показывают.
    pub(super) fn sync_lyrics(self: &Rc<Self>) {
        let ui = self.ui();
        let app = ui.global::<App>();
        if !app.get_fullscreen() || app.get_fs_mode() != 2 {
            return;
        }
        let Some(t) = self.player.state().track else { return };
        let Some(net) = self.st.borrow().net.clone() else { return };
        let key = format!("lyrics:{}", t.id);
        match net.get(&key) {
            None => app.set_lyrics_loading(true),
            Some(res) => {
                app.set_lyrics_loading(false);
                if self.st.borrow().lyrics.for_key.as_deref() == Some(key.as_str()) {
                    return;
                }
                self.st.borrow_mut().lyrics.for_key = Some(key);
                let (lines, writers, source, synced) = match res.as_deref() {
                    Ok(Data::Lyrics(l)) if !l.synced.is_empty() => (l.synced.clone(), l.writers.clone(), l.source.clone(), true),
                    Ok(Data::Lyrics(l)) => (
                        l.text.iter().map(|s| yamusic_core::api::SyncLine { from: -1.0, to: None, text: s.clone() }).collect(),
                        l.writers.clone(),
                        l.source.clone(),
                        false,
                    ),
                    _ => (Vec::new(), String::new(), String::new(), false),
                };
                app.set_lyrics_track_id(t.id.clone().into());
                app.set_lyrics_writers(writers.into());
                app.set_lyrics_source(source.into());
                app.set_lyrics(ModelRc::from(Rc::new(VecModel::from(
                    lines.iter().map(|l| LyricLine { text: l.text.clone().into(), time: l.from }).collect::<Vec<_>>(),
                ))));
                {
                    let mut st = self.st.borrow_mut();
                    st.lyrics.lines = lines;
                    st.lyrics.is_static = !synced;
                    st.lyrics.target = -1;
                }
                app.set_lyrics_scrolled(!synced);
                app.set_lyrics_epoch(app.get_lyrics_epoch() + 1);
                self.update_lyric_current(self.player.state().position);
            }
        }
    }

    pub(super) fn reset_lyrics(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.lyrics.for_key = None;
            st.lyrics.lines.clear();
            st.lyrics.is_static = false;
            st.lyrics.target = -1;
            st.lyrics.wheel_timer = None;
        }
        let ui = self.ui();
        let app = ui.global::<App>();
        app.set_lyrics_track_id(Default::default());
        app.set_lyrics(ModelRc::default());
        app.set_lyric_current(-1);
        app.set_lyric_target(-1);
        app.set_lyrics_scrolled(false);
        app.set_lyrics_epoch(app.get_lyrics_epoch() + 1);
    }

    /// Стадия и текущая строка, как у SyncLyricsScroller: до первой строки — точки,
    /// за 3 с до неё — отсчёт, после конца последней — финал.
    pub(super) fn update_lyric_current(&self, pos: f32) {
        let ui = self.ui();
        let app = ui.global::<App>();
        let mut st = self.st.borrow_mut();
        if st.lyrics.is_static || st.lyrics.lines.is_empty() {
            app.set_lyric_state(2);
            app.set_lyric_current(-1);
            return;
        }
        let start = st.lyrics.lines[0].from;
        let end = st.lyrics.lines.last().and_then(|l| l.to);
        let state = if start >= 3.0 && start - pos > 0.0 && start - pos <= 3.0 {
            1
        } else if start > 0.0 && start > pos {
            0
        } else if end.is_some_and(|e| pos > e) {
            3
        } else {
            2
        };
        let active = if (start > 0.0 && pos < start) || end.is_some_and(|e| pos > e) {
            None
        } else {
            active_line(&st.lyrics.lines, pos)
        };
        if let Some(i) = active {
            st.lyrics.target = i as i32;
        }
        if state != 2 {
            st.lyrics.target = -1;
        }
        app.set_lyric_state(state);
        app.set_lyric_counter(if state == 1 { (start - pos).ceil() as i32 } else { 0 });
        app.set_lyric_current(active.map(|i| i as i32).unwrap_or(-1));
        app.set_lyric_target(st.lyrics.target);
    }

    /// Колесо над текстом: все строки видны и кликабельны, через 3 с без прокрутки — обратно.
    pub(super) fn lyrics_wheel(self: &Rc<Self>) {
        let ui = self.ui();
        let app = ui.global::<App>();
        app.set_lyrics_scrolled(true);
        if self.st.borrow().lyrics.is_static {
            return;
        }
        let w = self.ui.clone();
        let t = Timer::default();
        t.start(TimerMode::SingleShot, Duration::from_secs(3), move || {
            if let Some(ui) = w.upgrade() {
                ui.global::<App>().set_lyrics_scrolled(false);
            }
        });
        self.st.borrow_mut().lyrics.wheel_timer = Some(t);
    }

}

fn active_line(lines: &[SyncLine], position: f32) -> Option<usize> {
    let i = lines.partition_point(|line| line.from <= position).checked_sub(1)?;
    lines[i].to.is_none_or(|until| position < until).then_some(i)
}

pub(super) fn text_rows(lyrics: &Lyrics) -> Vec<LyricLine> {
    if lyrics.synced.is_empty() {
        lyrics.text.iter().map(|text| LyricLine { text: text.as_str().into(), time: -1.0 }).collect()
    } else {
        lyrics.synced.iter().filter(|l| !l.text.is_empty())
            .map(|l| LyricLine { text: l.text.as_str().into(), time: l.from }).collect()
    }
}

/// Привязать колбэки полноэкранного плеера и прокрутки текста.
pub(super) fn bind(app: &App) {
    app.on_open_fullscreen(|m| with_ctx(|c| c.open_fullscreen(m)));
    app.on_seek_lyric(|track, seconds| with_ctx(|c| {
        let Some(position) = c.player.seek_lyric(track.as_str(), seconds) else { return };
        let ui = c.ui();
        let app = ui.global::<App>();
        app.set_position(position);
        if app.get_lyrics_track_id() == track {
            c.st.borrow_mut().lyrics.wheel_timer = None;
            app.set_lyrics_scrolled(false);
            c.update_lyric_current(position);
        }
    }));
    app.on_lyrics_wheel(|| with_ctx(|c| c.lyrics_wheel()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_boundary_selects_new_line_and_gaps_are_inactive() {
        let lines = [(0.0, Some(1.75)), (1.75, Some(3.0)), (4.0, None)]
            .map(|(from, to)| SyncLine { from, to, text: String::new() });
        assert_eq!(active_line(&lines, 0.0), Some(0));
        assert_eq!(active_line(&lines, 1.75), Some(1));
        assert_eq!(active_line(&lines, 3.2), None);
        assert_eq!(active_line(&lines, 4.0), Some(2));
        assert_eq!(active_line(&[], 0.0), None);
    }
}
