use std::cell::Cell;
use std::time::{Duration, Instant};
use slint::{ComponentHandle, Timer, Weak};
use slint::winit_030::WinitWindowAccessor;
use yamusic_core::audio::cache;
use yamusic_core::player::Cmd;
use crate::platform::sys;
use super::{App, AppWindow, Ctx, performance, with_ctx};

thread_local! {
    static FOCUSED: Cell<bool> = const { Cell::new(false) };
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    static DEFERRED: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn focus(focused: bool) {
    FOCUSED.set(focused);
    if focused { LAST.set(None); }
}

pub(super) fn idle(app: &App, w: &slint::Window) -> bool {
    !sys::is_shown(w) || w.is_minimized() || ((app.get_gaming() || app.get_minimal()) && !FOCUSED.get())
}

fn wait_for_frame(fps: i32, elapsed: Duration) -> Option<Duration> {
    if fps <= 0 { return None; }
    Duration::from_secs_f64(1.0 / fps as f64).checked_sub(elapsed).filter(|d| !d.is_zero())
}

// Slint оставляет pending_redraw при пропуске события. Запрашиваем следующий кадр
// у winit напрямую, не блокируя поток обработки кликов и команд плеера.
pub(super) fn defer_redraw(weak: &Weak<AppWindow>) -> bool {
    let Some(ui) = weak.upgrade() else { return false; };
    let app = ui.global::<App>();
    let mut fps = app.get_fps_active();
    if (app.get_gaming() || app.get_minimal()) && !FOCUSED.get() { fps = 5; }
    if let Some(wait) = LAST.get().and_then(|last| wait_for_frame(fps,last.elapsed())) {
        if !DEFERRED.replace(true) {
            let weak = weak.clone();
            Timer::single_shot(wait.max(Duration::from_millis(1)), move || {
                DEFERRED.set(false);
                if let Some(ui) = weak.upgrade() {
                    ui.window().with_winit_window(|w| w.request_redraw());
                }
            });
        }
        return true;
    }
    LAST.set(Some(Instant::now()));
    false
}

impl Ctx {
    pub(super) fn apply_resources(&self) {
        let ui = self.ui();
        let app = ui.global::<App>();
        let (smooth, minimal, game) = {
            let st = self.st.borrow();
            (st.cfg.mode != "lite",st.cfg.performance.minimal,st.cfg.performance.game)
        };
        let lite = !smooth || minimal || game;
        app.set_smooth(smooth);
        self.lite.set(lite);
        self.images.set_minimal(minimal);
        self.images.set_lite(lite);
        super::shell::apply_mode(&ui, lite);
        skia_safe::graphics::set_resource_cache_total_bytes_limit(if minimal { 3 << 20 } else if lite { 8 << 20 } else { 32 << 20 });
        if minimal { skia_safe::graphics::set_font_cache_limit(1 << 20); }
        if lite {
            self.images.trim();
            skia_safe::graphics::purge_resource_cache();
            sys::release_memory();
        }
    }

    pub(super) fn trim_hidden(&self) {
        if !self.ui().global::<App>().get_trim_tray() { return; }
        self.images.clear();
        skia_safe::graphics::purge_all_caches();
        sys::release_memory();
    }
}

pub(super) fn bind(app: &App) {
    app.on_performance(|action, step| with_ctx(|c| {
        let ui = c.ui();
        let app = ui.global::<App>();
        let action = action.as_str();
        if action == "purge" {
            cache::clear();
            return;
        }
        let p = {
            let mut st = c.st.borrow_mut();
            performance::change(&mut st.cfg.performance, action, step);
            st.cfg.save();
            st.cfg.performance.clone()
        };
        performance::show(&app, &p);
        match action {
            "ahead" => c.player.send(Cmd::Preload(p.ahead)),
            "cache" => cache::configure(p.cache_mb),
            "game" | "minimal" => c.apply_resources(),
            #[cfg(windows)]
            "hud" | "hud-corner" | "notices" | "notice-corner" | "opacity" => {
                crate::platform::hud::settings(&p);
                if app.get_has_track() {
                    if let Some(t) = c.player.state().track { floating(&app,&t.id); }
                }
            }
            _ => {}
        }
    }));
}

#[cfg(windows)]
pub(super) fn floating(app: &App, id: &str) {
    if app.get_logged_out() { return; }
    if app.get_hud() || app.get_notices() {
        crate::platform::hud::update(id, &app.get_title(), &app.get_artists(), app.get_playing(), app.get_cover());
    }
}

#[test]
fn fps_deadlines() {
    assert_eq!(wait_for_frame(0,Duration::ZERO),None);
    assert_eq!(wait_for_frame(30,Duration::from_millis(34)),None);
    assert_eq!(wait_for_frame(60,Duration::from_millis(5)),Some(Duration::from_nanos(11_666_667)));
}
