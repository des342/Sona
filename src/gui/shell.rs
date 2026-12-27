//! Окно и оболочка десктопа: масштаб, перерисовка, геометрия, трей, обновления и ассеты.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use slint::{ComponentHandle, Image, Timer, TimerMode};
use slint::winit_030::{winit, WinitWindowAccessor};
use yamusic_core::config::log;
use yamusic_core::player::{Cmd, Player};

use crate::platform;
use crate::platform::sys;
use crate::sprites::Sprite;

use super::{keys, resources, wheel, with_ctx, App, AppWindow, Icons};
use super::modals::SUPPORT_CHAT;
#[cfg(windows)]
use super::Theme;

/// Масштаб как у оригинала: начиная с 1920 CSS-пикселей ширины корневой шрифт
/// `0.75rem + 0.3vw`, и всё, что задано в rem, растёт вместе с ним.
fn apply_ui_scale(ui: &AppWindow) {
    rescale(ui, false);
}

/// `force` — после переноса на монитор с другим масштабом: размер и масштаб окна пересылаются
/// Slint заново, даже если масштаб совпал, и окно перерисовывается целиком. Иначе после
/// переноса могла остаться недорисованная часть окна (#16).
pub(super) fn rescale(ui: &AppWindow, force: bool) {
    let w = ui.window();
    #[cfg(windows)]
    let phys = w.with_winit_window(|ww| {
        let size = ww.inner_size();
        slint::PhysicalSize::new(size.width, size.height)
    }).unwrap_or_else(|| w.size());
    #[cfg(not(windows))]
    let phys = w.size();
    if phys.width == 0 || phys.height == 0 {
        return;
    }
    let base = std::env::var("SLINT_SCALE_FACTOR").ok().and_then(|s| s.parse::<f32>().ok()).unwrap_or_else(|| sys::scale(ui.window()));
    let css_w = phys.width as f32 / base;
    let k = if css_w >= 1920.0 && !ui.global::<App>().get_classic() { (12.0 + 0.003 * css_w) / 16.0 } else { 1.0 };
    let target = base * k;
    ui.global::<App>().set_ui_scale(k);
    ui.global::<App>().set_dpr(target);
    if !force && (w.scale_factor() - target).abs() < 0.001 {
        return;
    }
    // Windows: масштаб окна задаёт само приложение (DPI монитора). На Linux масштабом владеет
    // композитор: синтетические события заставляют Slint менять размер настоящего окна, и на
    // широком экране окно растёт с каждым тиком — `Resized` считается от `target`, а следующий
    // пересчёт берёт уже новый размер (#252).
    #[cfg(windows)]
    {
        w.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: target });
        w.dispatch_event(slint::platform::WindowEvent::Resized { size: phys.to_logical(target) });
    }
    #[cfg(not(windows))]
    let _ = (phys, target);
    if force {
        full_repaint(ui);
    }
}

/// Перерисовать окно целиком, а не только изменившиеся места. Кадр выводится в окно через GDI,
/// и часть окна за краем экрана при этом отсекается: если окно потом вернуть на экран, там
/// осталась бы пустота или старый кадр (#16).
fn full_repaint(ui: &AppWindow) {
    ui.global::<App>().set_repaint(true);
    let weak = ui.as_weak();
    Timer::single_shot(Duration::from_millis(50), move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<App>().set_repaint(false);
        }
    });
}

thread_local! {
    static LAST_CURSOR: std::cell::Cell<slint::LogicalPosition> = const { std::cell::Cell::new(slint::LogicalPosition::new(0.0, 0.0)) };
}

/// Окно двигает и тянет за край сама система, и отпускание кнопки до Slint не доходит.
/// Slint так и считает левую зажатой и отдаёт все клики полосе заголовка, а та снова начинает
/// перетаскивание (#17). То же происходит на Windows после Win32-перетаскивания и Snap.
/// Отпускаем кнопку за него. Не прямо здесь: мы внутри обработки нажатия.
fn release_after_system_drag(ui: &AppWindow) {
    let weak = ui.as_weak();
    Timer::single_shot(Duration::ZERO, move || {
        if let Some(ui) = weak.upgrade() {
            #[cfg(target_os = "linux")]
            let position = LAST_CURSOR.get();
            // За пределами заголовка: сброс захвата не должен считаться кликом по нему.
            #[cfg(not(target_os = "linux"))]
            let position = slint::LogicalPosition::new(-1.0, -1.0);
            ui.window().dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position,
                button: slint::platform::PointerEventButton::Left,
            });
        }
    });
}

/// Рамка окружения, когда её включили. Мини-плеер остаётся без неё.
pub(super) fn sync_decorations(ui: &AppWindow) {
    let app = ui.global::<App>();
    let on = app.get_system_frame() && !app.get_mini();
    ui.window().with_winit_window(|w| w.set_decorations(on));
    sync_titlebar(ui);
}

/// Тёмный или светлый заголовок окна на Windows в тон теме приложения.
pub(super) fn sync_titlebar(ui: &AppWindow) {
    #[cfg(windows)]
    if ui.global::<App>().get_system_frame() && !ui.global::<App>().get_mini() {
        sys::set_dark_titlebar(ui.window(), ui.global::<Theme>().get_dark());
    }
    #[cfg(not(windows))]
    let _ = ui;
}

#[cfg(windows)]
fn frame(ui: &AppWindow) -> sys::Frame {
    let app = ui.global::<App>();
    match (app.get_mini(), app.get_classic()) {
        (false, _) => sys::Frame::Normal,
        (true, true) => sys::Frame::SizableMini,
        (true, false) => sys::Frame::FixedMini,
    }
}

/// После переключения режима ограничения Slint и события Windows применяются не сразу.
/// Повторно согласуем стиль, геометрию и захват мыши после применения этих изменений.
fn after_window_mode_change(ui: &AppWindow) {
    #[cfg(windows)]
    for ms in [0, 150] {
        let weak = ui.as_weak();
        Timer::single_shot(Duration::from_millis(ms), move || {
            let Some(ui) = weak.upgrade() else { return };
            sys::set_frame(ui.window(), frame(&ui));
            rescale(&ui, true);
            ui.global::<App>().set_maximized(sys::is_maximized(ui.window()));
            release_after_system_drag(&ui);
        });
    }
    #[cfg(not(windows))]
    let _ = ui;
}

fn window_maximized(w: &slint::Window) -> bool {
    #[cfg(windows)]
    { sys::is_maximized(w) }
    #[cfg(not(windows))]
    { w.is_maximized() }
}

thread_local! {
    static MOVED: Timer = Timer::default();
}

/// Окно сдвинули: перерисовать целиком, когда его перестанут двигать.
fn after_move() {
    MOVED.with(|t| {
        t.start(TimerMode::SingleShot, Duration::from_millis(150), || with_ctx(|c| full_repaint(&c.ui())));
    });
}

/// Окно перенесли на монитор с другим масштабом. Пока его тащат, Windows может прислать
/// смену масштаба несколько раз, поэтому пересчёт ещё раз — когда всё уляжется.
fn after_dpi_change() {
    for ms in [0, 300] {
        Timer::single_shot(Duration::from_millis(ms), || with_ctx(|c| rescale(&c.ui(), true)));
    }
}

pub(super) fn quit() {
    platform::cleanup_tray();
    let _ = slint::quit_event_loop();
}

/// Обычное окно перед мини-плеером, место плашки и последний размер неразвёрнутого окна.
#[derive(Default)]
pub(super) struct Places {
    pub normal: Cell<Option<(Option<slint::PhysicalPosition>, slint::PhysicalSize, bool)>>,
    pub mini: Cell<Option<slint::PhysicalPosition>>,
    /// Размер мини-режима классики.
    pub classic_mini: Cell<Option<slint::PhysicalSize>>,
    pub restored: Cell<Option<slint::PhysicalSize>>,
}

/// Место окна на экране; Wayland его приложению не сообщает.
fn window_pos(w: &slint::Window) -> Option<slint::PhysicalPosition> {
    w.with_winit_window(|ww| ww.outer_position().ok()).flatten().map(|p| slint::PhysicalPosition::new(p.x, p.y))
}


pub(super) fn save_places(ui: &AppWindow, places: &Places) {
    let w = ui.window();
    if !sys::created(w) || w.is_minimized() {
        return;
    }
    let mini = ui.global::<App>().get_mini();
    if mini {
        places.mini.set(window_pos(w).or(places.mini.get()));
        if ui.global::<App>().get_classic() {
            places.classic_mini.set(Some(w.size()));
        }
    }
    let normal = if mini { places.normal.get() } else { Some((window_pos(w), w.size(), window_maximized(w))) };
    with_ctx(|c| {
        let mut st = c.st.borrow_mut();
        let cfg = &mut st.cfg;
        if let Some((pos, size, max)) = normal {
            if let Some(p) = pos {
                cfg.window_pos = Some([p.x, p.y]);
            }
            if let Some(s) = if max { places.restored.get() } else { Some(size) } {
                cfg.window_size = Some([s.width, s.height]);
            }
            cfg.window_maximized = max;
        }
        cfg.mini_pos = places.mini.get().map(|p| [p.x, p.y]);
        cfg.mini_size = places.classic_mini.get().map(|s| [s.width, s.height]);
        cfg.save();
    });
}

/// Вернуть окно на экран, если его монитор с прошлого раза отключили.
fn keep_on_screen(w: &slint::Window) {
    let fix = w
        .with_winit_window(|ww| {
            let p = ww.outer_position().ok()?;
            let seen = ww.available_monitors().any(|m| {
                let (mp, ms) = (m.position(), m.size());
                (mp.x..mp.x + ms.width as i32).contains(&(p.x + 100)) && (mp.y..mp.y + ms.height as i32).contains(&(p.y + 20))
            });
            if seen {
                return None;
            }
            let m = ww.primary_monitor().or_else(|| ww.available_monitors().next())?;
            let (mp, ms, s) = (m.position(), m.size(), ww.outer_size());
            let x = mp.x + (ms.width as i32 - s.width as i32).max(0) / 2;
            let y = mp.y + (ms.height as i32 - s.height as i32).max(0) / 2;
            Some(slint::PhysicalPosition::new(x, y))
        })
        .flatten();
    if let Some(p) = fix {
        w.set_position(p);
    }
}

/// Показать окно: при запуске в трей оно ещё не создано, после закрытия в трей — спрятано.
pub(super) fn reveal(ui: &AppWindow) {
    let first = !sys::created(ui.window());
    if let Err(e) = ui.show() {
        log(format!("окно не показалось: {e}"));
        return;
    }
    finish_reveal(ui.as_weak(), first, 0);
    #[cfg(target_os = "linux")]
    platform::tray::refresh();
}


/// Режим работы: анимации в интерфейсе и размер кэша глифов Skia.
pub(super) fn apply_mode(ui: &AppWindow, lite: bool) {
    ui.global::<App>().set_motion(!lite);
    // Кэш глифов по умолчанию 2 МБ. В «Плавном» крупный текст песни и анимация масштаба
    // строки его вытесняют, и тогда весь текст растеризуется заново в каждом кадре.
    skia_safe::graphics::set_font_cache_limit(if lite { 2 << 20 } else { 16 << 20 });
}


/// Окно winit создаётся не сразу после `show()` (до запуска цикла событий и с OpenGL),
/// поэтому масштаб и прочее применяются, когда окно появится.
fn finish_reveal(weak: slint::Weak<AppWindow>, first: bool, tries: u32) {
    let Some(ui) = weak.upgrade() else { return };
    if !sys::created(ui.window()) {
        if tries < 100 {
            Timer::single_shot(Duration::from_millis(20), move || finish_reveal(weak, first, tries + 1));
        }
        return;
    }
    if first {
        apply_ui_scale(&ui);
        sys::prepare(ui.window());
        sync_decorations(&ui);
        keep_on_screen(ui.window());
    }
    sys::raise(ui.window());
    Timer::single_shot(Duration::from_millis(150), || with_ctx(|c| full_repaint(&c.ui())));
}


pub(super) fn notifier() -> Arc<dyn Fn() + Send + Sync> {
    let pending = Arc::new(AtomicBool::new(false));
    Arc::new(move || {
        if pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let pending = pending.clone();
        let _ = slint::invoke_from_event_loop(move || {
            pending.store(false, Ordering::Release);
            with_ctx(|c| {
                c.sync_player();
                c.refresh();
            });
        });
    })
}

pub(super) fn load_assets() -> Option<Sprite> {
    let mut src = yamusic_core::data::assets::Source::open();
    if matches!(src, yamusic_core::data::assets::Source::Web(_)) {
        log("официальное приложение не найдено — шрифты и иконки из веб-версии");
    }
    crate::sprites::install_fonts(crate::sprites::read_fonts(&mut src));
    Sprite::load(&mut src)
}

/// Сеть до music.yandex.ru бывает медленной, и при запуске шрифты с иконками не успевают
/// скачаться. Тогда пробуем ещё раз в 20 с и подставляем их без перезапуска (#48).
pub(super) fn retry_assets(ui: &AppWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        for pass in 0..30 {
            if pass!=0 {std::thread::sleep(Duration::from_secs(20));}
            let mut source=yamusic_core::data::assets::Source::open();
            let fonts=crate::sprites::read_fonts(&mut source);
            let Some(sprite) = Sprite::load(&mut source) else { continue };
            let _ = weak.upgrade_in_event_loop(move |ui| {
                crate::sprites::install_fonts(fonts);
                set_icons(&ui,&sprite);
                log("Sona Native — ресурсы загружены");
            });
            return;
        }
    });
}

/// Иконки меню профиля: из кэша сразу, иначе скачиваются в фоне и подставляются, когда готовы.
pub(super) fn load_id_icons(ui: &AppWindow) {
    fn apply(ui: &AppWindow, svgs: &crate::yandex_id::Svgs) {
        let icons = ui.global::<Icons>();
        let img = |name: &str| {
            svgs.get(name).and_then(|s| Image::load_from_svg_data(s.as_bytes()).ok()).unwrap_or_default()
        };
        icons.set_id_logo(img("logo"));
        icons.set_id_logo_dark(img("logo-dark"));
        icons.set_id_check(img("check"));
        icons.set_id_close(img("close"));
        icons.set_id_account(img("id"));
        icons.set_id_settings(img("settings"));
        icons.set_id_support(img("support"));
        icons.set_id_language(img("language"));
        icons.set_id_appearance(img("appearance"));
        icons.set_id_dark(img("dark"));
        icons.set_id_system(img("system"));
    }
    if let Some(svgs) = crate::yandex_id::cached() {
        apply(ui, &svgs);
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || match crate::yandex_id::download() {
        Ok(svgs) => {
            crate::yandex_id::save(&svgs);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    apply(&ui, &svgs);
                }
            });
        }
        Err(e) => log(format!("Яндекс ID: {e}")),
    });
}

pub(super) fn set_icons(ui: &AppWindow, sprite: &Sprite) {
    let icons = ui.global::<Icons>();
    let none = HashMap::new();
    let get = |id: &str| sprite.image(id, &none);
    let light_vars = HashMap::from([("--ym-logo-color-primary-back", "#000"), ("--ym-logo-text-color", "#000"), ("currentColor", "#fe0")]);
    let dark_vars = HashMap::from([("--ym-logo-color-primary-back", "transparent"), ("--ym-logo-text-color", "#ff0"), ("currentColor", "#ff0")]);
    icons.set_logo(sprite.image("musicLogoLeftRu", &light_vars));
    icons.set_logo_dark(sprite.image("musicLogoLeftRu", &dark_vars));
    icons.set_logo_mark(sprite.image("musicLogo", &light_vars));
    icons.set_logo_mark_dark(sprite.image("musicLogo", &dark_vars));
    icons.set_nav_collection(get("navigationCollection_xs"));
    icons.set_nav_collection_selected(get("navigationCollection_selected_xs"));
    icons.set_explicit(get("explicit_xs"));
    icons.set_plus_badge(get("plus"));
    icons.set_best(get("lightning_xxs"));
    icons.set_exclamation(get("exclamation_xxxs"));
    icons.set_bucket_small(get("bucket_xxs"));
    icons.set_crown(get("crown_xxs"));
    icons.set_chart_up(get("chartUp_xxs"));
    icons.set_chart_down(get("chartDown_xxs"));
    icons.set_chart_new(get("chartNew_xxs"));
    icons.set_chart_same(get("chartSame_xxs"));
    icons.set_rewind_back_small(get("rewindBackwards_xxs"));
    icons.set_rewind_forward_small(get("rewindForward_xxs"));
    icons.set_m_play_next(get("playNext_xxs"));
    icons.set_m_play_last(get("playLast_xxs"));
    icons.set_m_add_playlist(get("addToPlaylist_xxs"));
    icons.set_m_share(get("share_xxs"));
    icons.set_m_unpin(get("unpin_xxs"));
    icons.set_m_link(get("link_xxs"));
    icons.set_m_code(get("code_xxs"));
    icons.set_m_album(get("album_xxs"));
    icons.set_m_artist(get("artist_xxs"));
    icons.set_m_info(get("info_xxs"));
    icons.set_m_complain(get("complain_xxs"));
    icons.set_m_bucket(get("bucket_xxs"));
    icons.set_link(get("link_rounded_xxs"));
    icons.set_history_m(get("history_m"));
    icons.set_ruble(get("ruble_xxxs"));
    icons.set_like_variant(get("likeVariant_xxs"));
    icons.set_downloaded_small(get("downloaded_xxs"));
    icons.set_m_private(get("eye_crossed_xxs"));
}

/// Медиаклавиши и системный плеер (SMTC на Windows, MPRIS на Linux).
fn install_media(ui: &AppWindow, player: &Player) {
    let weak = ui.as_weak();
    let p = player.clone();
    platform::install_media(player, move |e| {
        let p = p.clone();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            use platform::MediaEvent;
            let app = ui.global::<App>();
            let s = p.state();
            match e {
                MediaEvent::PlayPause => app.invoke_play_pause(),
                MediaEvent::Play if s.paused || (!s.playing && !s.loading) => app.invoke_play_pause(),
                MediaEvent::Pause if s.playing || (s.loading && !s.paused) => app.invoke_play_pause(),
                MediaEvent::Play | MediaEvent::Pause => {}
                MediaEvent::Next => p.send(Cmd::Next),
                MediaEvent::Prev => p.send(Cmd::Prev),
                MediaEvent::Seek(sec) => p.send(Cmd::Seek(sec)),
                MediaEvent::SeekBy(sec) => p.send(Cmd::Seek((s.position + sec).max(0.0))),
                MediaEvent::Volume(v) => app.invoke_set_volume(v),
                MediaEvent::Repeat(repeat) => p.send(Cmd::Repeat(repeat)),
                MediaEvent::Shuffle(on) => p.send(Cmd::Shuffle(on)),
                MediaEvent::Raise => reveal(&ui),
                MediaEvent::Quit => quit(),
            }
        });
    });
}

#[cfg(any(windows, target_os = "linux"))]
fn install_tray(ui: &AppWindow, player: &Player) {
    let weak = ui.as_weak();
    let p = player.clone();
    platform::tray::install(
        move |e| {
            use platform::tray::Event;
            let Some(ui) = weak.upgrade() else { return };
            match e {
                Event::Toggle => {
                    if !sys::is_shown(ui.window()) {
                        reveal(&ui);
                    } else {
                        #[cfg(windows)]
                        if sys::is_minimized(ui.window()) {
                            sys::raise(ui.window());
                        } else {
                            ui.window().set_minimized(true);
                        }
                        #[cfg(target_os = "linux")]
                        {
                            sys::hide(ui.window());
                            with_ctx(|c| c.trim_hidden());
                            platform::tray::refresh();
                        }
                    }
                }
                Event::Show => reveal(&ui),
                Event::PlayPause => ui.global::<App>().invoke_play_pause(),
                #[cfg(windows)]
                Event::Hotkey(id, chord) => keys::on_global(id, chord),
                #[cfg(windows)]
                Event::Side(index) => keys::on_background_side(index),
                #[cfg(windows)]
                Event::MoveOverlay(position) => with_ctx(|c| {
                    let cfg = {
                        let mut st = c.st.borrow_mut();
                        st.cfg.performance.overlay_pos = Some(position);
                        st.cfg.performance.overlay_corner = 4;
                        st.cfg.save();
                        st.cfg.performance.clone()
                    };
                    super::performance::show(&ui.global::<App>(), &cfg);
                    crate::platform::hud::settings(&cfg);
                }),
                #[cfg(windows)]
                Event::HideOverlay => ui.global::<App>().invoke_performance("hud".into(), 0),
                Event::Prev => p.send(Cmd::Prev),
                Event::Next => p.send(Cmd::Next),
                Event::Updates => {
                    let app = ui.global::<App>();
                    if app.get_mini() { app.invoke_toggle_mini(); }
                    reveal(&ui);
                    app.set_update_open(true);
                    super::updates::check(&ui, true);
                }
                Event::Terms => sys::open_url("https://yandex.ru/legal/music_mobile_agreement/"),
                Event::Recommendations => sys::open_url("https://music.yandex.ru/legal/recommendations/ru/#music"),
                Event::Support => sys::open_url(SUPPORT_CHAT),
                Event::Quit => quit(),
            }
        },
        {
            let weak = ui.as_weak();
            let p = player.clone();
            move || {
                let minimized = weak.upgrade().is_none_or(|ui| {
                    #[cfg(windows)]
                    { !sys::is_shown(ui.window()) || sys::is_minimized(ui.window()) }
                    #[cfg(not(windows))]
                    { !sys::is_shown(ui.window()) }
                });
                let s = p.state();
                platform::tray::MenuState {
                    minimized,
                    playing: s.playing || (s.loading && !s.paused),
                    can_prev: s.track.is_some(),
                    can_next: s.track.is_some(),
                }
            }
        },
    );
}


/// Крестик и системное закрытие прячут окно независимо от состояния плеера.
/// Для полного выхода есть отдельная команда Event::Quit в меню трея.
fn bind_close(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.global::<App>().on_close(move || {
        let Some(ui) = weak.upgrade() else { return };
        let window = ui.window();
        if !sys::created(window) { return; }
        if !platform::tray_active() {
            // До регистрации значка в Windows оставляем доступ через панель задач.
            #[cfg(windows)]
            sys::minimize(window);
            #[cfg(not(windows))]
            quit();
            return;
        }
        sys::hide(window);
        with_ctx(|c| c.trim_hidden());
        #[cfg(target_os = "linux")]
        platform::tray::refresh();
    });

    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<App>().invoke_close();
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
}

/// Привязать события окна, трей, системный медиаплеер и периодические таймеры.
pub(super) fn bind_window(ui: &AppWindow, places: &Rc<Places>, player: &Player) -> Vec<Timer> {
    let app = ui.global::<App>();
    let weak = ui.as_weak();
    app.on_drag_window(move || {
        if let Some(ui) = weak.upgrade() {
            #[cfg(windows)]
            sys::start_move(ui.window());
            #[cfg(not(windows))]
            {
                ui.window().with_winit_window(|w| {
                    let _ = w.drag_window();
                });
            }
            release_after_system_drag(&ui);
        }
    });
    let weak = ui.as_weak();
    let pl = places.clone();
    app.on_toggle_mini(move || {
        use winit::dpi::LogicalSize;
        let Some(ui) = weak.upgrade() else { return };
        let app = ui.global::<App>();
        let w = ui.window();
        if !app.get_mini() {
            let was_max = window_maximized(w);
            pl.normal.set(Some((window_pos(w), w.size(), was_max)));
            app.set_mini(true);
            app.set_maximized(false);
            if app.get_classic() {
                with_ctx(|c| c.load_cover_big());
            }
            // KWin в ответ на set_maximized(false) присылает текущий размер и перебивает размер плашки.
            w.set_maximized(false);
            #[cfg(windows)]
            sys::set_frame(w, frame(&ui));
            // Slint обновит ограничения размера только на следующем кадре, а Windows без этого не даст ужать окно.
            w.with_winit_window(|ww| {
                if was_max {
                    ww.set_maximized(false);
                }
                ww.set_decorations(false);
                ww.set_min_inner_size(Some(if app.get_classic() { LogicalSize::new(150.0, 150.0) } else { LogicalSize::new(320.0, 88.0) }));
            });
            let k = w.scale_factor();
            let (mini_w, mini_h) = match pl.classic_mini.get() {
                _ if !app.get_classic() => (400.0, 88.0),
                Some(s) => ((s.width as f32 / k).clamp(150.0, 500.0), (s.height as f32 / k).clamp(150.0, 500.0)),
                None => (300.0, 300.0),
            };
            w.set_size(slint::LogicalSize::new(mini_w, mini_h));
            // Композитор на Linux возвращает размер развёрнутого окна уже после нашего запроса.
            #[cfg(target_os = "linux")]
            {
                let weak = weak.clone();
                Timer::single_shot(Duration::from_millis(150), move || {
                    let Some(ui) = weak.upgrade() else { return };
                    let w = ui.window();
                    if ui.global::<App>().get_mini() && w.size().height as f32 > (mini_h + 32.0) * w.scale_factor() {
                        w.set_size(slint::LogicalSize::new(mini_w, mini_h));
                    }
                });
            }
            let (mw, mh, gap) = ((mini_w * k) as i32, (mini_h * k) as i32, (16.0 * k) as i32);
            let (l, t, r, b) = sys::work_area(w);
            let p = pl.mini.get().unwrap_or(slint::PhysicalPosition::new(r - mw - gap, b - mh - gap));
            w.set_position(slint::PhysicalPosition::new(p.x.min(r - mw).max(l), p.y.min(b - mh).max(t)));
        } else {
            pl.mini.set(window_pos(w).or(pl.mini.get()));
            if app.get_classic() {
                pl.classic_mini.set(Some(w.size()));
            }
            app.set_mini(false);
            // Только если плашку всё же развернули: лишний set_maximized(false) на мониторе
            // со 125% возвращал обычное окно в 1,25 раза больше прежнего.
            if window_maximized(w) {
                w.set_maximized(false);
            }
            #[cfg(windows)]
            sys::set_frame(w, frame(&ui));
            w.with_winit_window(|ww| {
                ww.set_decorations(app.get_system_frame());
                ww.set_max_inner_size(None::<LogicalSize<f64>>);
                ww.set_min_inner_size(Some(LogicalSize::new(960.0, 640.0)));
            });
            sync_titlebar(&ui);
            let (target, pos, max) = match pl.normal.take() {
                Some((pos, size, max)) => (if max { pl.restored.get().unwrap_or(size) } else { size }, pos, max),
                None => (slint::LogicalSize::new(1280.0, 800.0).to_physical(w.scale_factor()), None, false),
            };
            w.set_size(target);
            if let Some(pos) = pos {
                w.set_position(pos);
                // Оконный менеджер X11 может сдвинуть окно, пока применяет новый размер.
                #[cfg(target_os = "linux")]
                {
                    let weak = weak.clone();
                    Timer::single_shot(Duration::from_millis(150), move || {
                        let Some(ui) = weak.upgrade() else { return };
                        if !ui.global::<App>().get_mini() && window_pos(ui.window()) != Some(pos) {
                            ui.window().set_position(pos);
                        }
                    });
                }
            }
            if max {
                w.set_maximized(true);
                app.set_maximized(true);
            }
            // Смена рамки и ответ композитора приходят уже после запроса и оставляют
            // обычное окно размером с плашку. Повторяем сохранённый размер, когда это уляжется.
            #[cfg(target_os = "linux")]
            if !max {
                let weak = weak.clone();
                Timer::single_shot(Duration::from_millis(150), move || {
                    let Some(ui) = weak.upgrade() else { return };
                    let w = ui.window();
                    if ui.global::<App>().get_mini() || window_maximized(w) {
                        return;
                    }
                    let cur = w.size();
                    let k = w.scale_factor();
                    if cur.width as f32 + 32.0 * k < target.width as f32 || cur.height as f32 + 32.0 * k < target.height as f32 {
                        w.set_size(target);
                    }
                });
            }
        }
        after_window_mode_change(&ui);
    });
    let weak = ui.as_weak();
    app.on_resize_window(move |dir| {
        if let Some(ui) = weak.upgrade() {
            #[cfg(windows)]
            sys::start_resize(ui.window(), dir);
            #[cfg(not(windows))]
            {
                use winit::window::ResizeDirection as D;
                let d = [D::North, D::NorthEast, D::East, D::SouthEast, D::South, D::SouthWest, D::West, D::NorthWest][dir.clamp(0, 7) as usize];
                ui.window().with_winit_window(|w| {
                    let _ = w.drag_resize_window(d);
                });
            }
            release_after_system_drag(&ui);
        }
    });
    let weak = ui.as_weak();
    app.on_toggle_maximize(move || {
        if let Some(ui) = weak.upgrade() {
            #[cfg(windows)]
            let m = !sys::is_maximized(ui.window());
            #[cfg(not(windows))]
            let m = !ui.window().is_maximized();
            ui.window().set_maximized(m);
            ui.global::<App>().set_maximized(m);
        }
    });
    let weak = ui.as_weak();
    app.on_minimize(move || {
        if let Some(ui) = weak.upgrade() {
            sys::minimize(ui.window());
        }
    });
    bind_close(ui);
    #[cfg(any(windows, target_os = "linux"))]
    install_tray(ui, player);
    keys::refresh_global(&app);
    #[cfg(not(windows))]
    {
        let weak = ui.as_weak();
        sys::on_wake(move || {
            let _ = weak.upgrade_in_event_loop(|ui| reveal(&ui));
        });
    }
    install_media(ui, player);

    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_w, ev| {
        use slint::winit_030::EventResult;
        use winit::event::{ElementState, MouseButton, WindowEvent};
        if let WindowEvent::RedrawRequested = ev {
            if resources::defer_redraw(&weak) { return EventResult::PreventDefault; }
        }
        if let WindowEvent::Focused(focused) = ev {
            resources::focus(*focused);
            #[cfg(windows)]
            keys::on_focus(*focused);
        }
        match ev {
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(_w.scale_factor() as f64);
                let p = slint::LogicalPosition::new(p.x, p.y);
                keys::set_cursor(p);
                LAST_CURSOR.set(p);
                EventResult::Propagate
            }
            WindowEvent::ModifiersChanged(m) => {
                keys::set_modifiers(m.state());
                EventResult::Propagate
            }
            // Щелчок колёсика мыши: страница едет анимацией, как в официальном приложении. Шаг —
            // по настройке Windows (sys::wheel_px), без анимации тоже: Slint даёт 60 px всегда.
            WindowEvent::MouseWheel { delta: winit::event::MouseScrollDelta::LineDelta(lx, ly), .. } => {
                if wheel::notch(*lx, *ly) {
                    return EventResult::PreventDefault;
                }
                let Some(k) = sys::wheel_px(*lx != 0.0) else {
                    return EventResult::Propagate;
                };
                _w.dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    position: LAST_CURSOR.get(),
                    delta_x: lx * k,
                    delta_y: ly * k,
                });
                EventResult::PreventDefault
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                if let winit::keyboard::PhysicalKey::Code(code) = event.physical_key {
                    if keys::on_key(code, event.state == ElementState::Pressed, event.repeat) {
                        return EventResult::PreventDefault;
                    }
                    if let Some(ch) = keys::ctrl_letter(code) {
                        let text = slint::SharedString::from(ch.to_string());
                        _w.dispatch_event(match event.state {
                            ElementState::Pressed if event.repeat => slint::platform::WindowEvent::KeyPressRepeated { text },
                            ElementState::Pressed => slint::platform::WindowEvent::KeyPressed { text },
                            ElementState::Released => slint::platform::WindowEvent::KeyReleased { text },
                        });
                        return EventResult::PreventDefault;
                    }
                }
                EventResult::Propagate
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                keys::on_mouse_down();
                EventResult::Propagate
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Back, .. } => {
                if keys::on_side(0) {
                    return EventResult::PreventDefault;
                }
                with_ctx(|c| c.go_back());
                EventResult::PreventDefault
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Forward, .. } => {
                if keys::on_side(1) {
                    return EventResult::PreventDefault;
                }
                with_ctx(|c| c.go_forward());
                EventResult::PreventDefault
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                after_dpi_change();
                EventResult::Propagate
            }
            WindowEvent::Moved(_) => {
                after_move();
                EventResult::Propagate
            }
            // Кадры, нарисованные до того, как окно показано и растянуто, теряются (i3 — #87,
            // Windows под нагрузкой при открытии из трея — #194), а Slint дорисовывает только
            // изменившееся: окно оставалось пустым кусками. Ждём, пока окно сменит размер или станет видно.
            WindowEvent::Occluded(false) | WindowEvent::Focused(true) | WindowEvent::Resized(_) => {
                Timer::single_shot(Duration::from_millis(150), || with_ctx(|c| full_repaint(&c.ui())));
                EventResult::Propagate
            }
            _ => EventResult::Propagate,
        }
    });

    let tick = Timer::default();
    let mut count = 0u32;
    tick.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        count = count.wrapping_add(1);
        with_ctx(|c| {
            let ui = c.ui();
            let app = ui.global::<App>();
            if count % 4 == 0 {
                #[cfg(windows)]
                if app.get_hud() || app.get_notices() { crate::platform::hud::follow_foreground(); }
            }
            // Переходы между треками, смена статуса и команды приходят через notifier.
            // Таймер нужен для прогресса в видимом окне, демо и смены фрагмента трейлера.
            if !resources::idle(&app, ui.window()) {
                if count % 4 == 0 && app.get_performance_open() { super::performance::usage(&app); }
                c.sync_player();
            } else if count % 4 == 0 && (app.get_demo_playing() || c.st.borrow().playback.trailer.is_some()) {
                c.sync_player();
            }
        });
        #[cfg(target_os = "linux")]
        platform::tray::refresh();
    });
    // Строки текста переключаются точнее, чем раз в 250 мс.
    let lyric_tick = Timer::default();
    lyric_tick.start(TimerMode::Repeated, Duration::from_millis(50), || {
        with_ctx(|c| {
            let ui = c.ui();
            let app = ui.global::<App>();
            if app.get_fullscreen() && app.get_fs_mode() == 2 && app.get_playing() && !resources::idle(&app, ui.window()) {
                c.update_lyric_current(c.player.state().position);
            }
        })
    });

    // «Как в системе» следит за темой Windows и на ходу. На Linux её отдаёт портал через
    // gdbus, запускать его каждые пару секунд не стоит.
    #[cfg(windows)]
    let theme_tick = Timer::default();
    #[cfg(windows)]
    theme_tick.start(TimerMode::Repeated, Duration::from_secs(2), || {
        with_ctx(|c| {
            if resources::idle(&c.ui().global::<App>(), c.ui().window()) || c.st.borrow().cfg.theme != "system" {
                return;
            }
            let dark = !sys::system_light_theme();
            if c.st.borrow().dark == dark {
                return;
            }
            c.st.borrow_mut().dark = dark;
            let ui = c.ui();
            ui.global::<Theme>().set_dark(c.page_dark(ui.global::<App>().get_page()));
            sync_titlebar(&ui);
        })
    });

    let weak = ui.as_weak();
    let pl = places.clone();
    app.on_window_resized(move || {
        let weak = weak.clone();
        let pl = pl.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade() {
                apply_ui_scale(&ui);
                let w = ui.window();
                // Snap и восстановление через Win32 обходят состояние кнопки в Slint.
                #[cfg(windows)]
                ui.global::<App>().set_maximized(sys::is_maximized(w));
                if !window_maximized(w) && !w.is_minimized() && !ui.global::<App>().get_mini() {
                    pl.restored.set(Some(w.size()));
                }
            }
        });
    });
    #[cfg(windows)]
    let timers = vec![tick, lyric_tick, theme_tick];
    #[cfg(not(windows))]
    let timers = vec![tick, lyric_tick];
    timers
}
