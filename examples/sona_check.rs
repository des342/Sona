//! Offline checks for Sona's Slint view. No profile, service, sound or native input.
use slint::{ComponentHandle, LogicalSize, LogicalPosition, platform::{PointerEventButton, WindowEvent}};
use std::cell::RefCell;
slint::include_modules!();
#[path = "../src/gui/performance.rs"]
mod performance;

#[allow(dead_code)]
#[path = "../src/gui/sona.rs"]
mod sona;
#[path = "../src/gui/backgrounds.rs"]
mod backgrounds;
struct State { cfg: yamusic_core::config::Config }
struct Ctx { ui: slint::Weak<AppWindow>, st: RefCell<State> }
impl Ctx {fn ui(&self) -> AppWindow { self.ui.upgrade().unwrap() }}

fn main() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("skia-software".into()).select()?;
    let ui = AppWindow::new()?;
    let ctx=Ctx { ui:ui.as_weak(),st: RefCell::new(State {cfg:Default::default()}) };
    let app=ui.global::<App>();
    app.set_motion(false);
    app.set_logged_out(false);
    ui.global::<T>().on_tr(|s|s);
    let nav=ui.as_weak();
    app.on_navigate(move |page| nav.upgrade().unwrap().global::<App>().set_page(page));
    let win=ui.window();
    let tick=||{for _ in 0..4 {slint::platform::update_timers_and_animations();}};
    win.set_size(LogicalSize::new(1200.,760.));
    win.dispatch_event(WindowEvent::Resized {size: LogicalSize::new(1200.,760.)});
    win.dispatch_event(WindowEvent::WindowActiveChanged(true));
    tick();
    let original=win.size();
    let press=|x,y| {
        let position=LogicalPosition::new(x,y);
        let button=PointerEventButton::Left;
        win.dispatch_event(WindowEvent::PointerMoved{position});
        tick();
        win.dispatch_event(WindowEvent::PointerPressed{position,button});
        tick();
        win.dispatch_event(WindowEvent::PointerReleased{position,button});
        tick();
    };
    // Library now immediately follows Home and Discover, including icon-only mode.
    for collapsed in [false, true] {
        app.set_nav_collapsed(collapsed);
        tick();
        press(37.,147.);
        assert!(app.get_page()==Page::Trends);
        press(37.,226.);
        assert!(app.get_page()==Page::Collection);
        press(37.,320.);
        assert!(app.get_page()==Page::Artists);
        press(37.,367.);
        assert!(app.get_page()==Page::History);
        press(37.,100.);
        assert!(app.get_page()==Page::Wave);
    }
    app.set_nav_collapsed(false);
    tick();
    println!("PASS Music sidebar and collapsed navigation");
    press(460.,40.);
    assert!(app.get_page()==Page::Search, "Search clicked");
    let clicked = app.get_text_focused(); println!("Focus on click: {clicked}");
    win.dispatch_event(WindowEvent::KeyPressed{text:"z".into()});
    win.dispatch_event(WindowEvent::KeyReleased{text:"z".into()});
    let typed = app.get_search_text().as_str()=="z"; println!("Typed {typed}, focused {}", app.get_text_focused());
    app.set_page(Page::Wave);
    tick();
    assert!(!app.get_text_focused());
    app.set_page(Page::Search);
    app.set_search_focus(1);
    tick();
    let focus = app.get_text_focused(); println!("Search focus request {focus}");
    app.set_page(Page::Wave);
    tick();
    if let Some(dir) = std::env::var_os("SONA_SNAPSHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        app.set_login("Sona".into());
        app.set_plus(true);
        app.set_title("Afterglow".into());
        app.set_artists("Sona".into());
        app.set_has_track(true);
        app.set_duration(180.);
        app.set_position(36.);
        app.set_buffered(0.7);
        app.set_volume(0.64);
        app.on_format_time(|t| format!("{}:{:02}",t as i32/60,t as i32%60).into());
        // Solid color swatches stand in for album covers without using music or user files.
        let swatch = |color: [u8;4]| slint::Image::from_rgba8(
            slint::SharedPixelBuffer::clone_from_slice(&color.repeat(64 * 64), 64, 64));
        let covers = [swatch([137,52,75,255]),swatch([59,62,86,255]),swatch([57,88,83,255])];
        app.set_cover(covers[0].clone());
        app.set_cover_big(covers[0].clone());
        app.set_avatar(covers[2].clone());
        let tabs = |names:&[&str]| names.iter().map(|n| LTab { title:(*n).into(), ..Default::default() }).collect::<Vec<_>>().as_slice().into();
        let cards = |names:&[&str]| names.iter().enumerate().map(|(i,n)| LCard {
            title:(*n).into(), subtitle:["Eclipse","Sona","Midnight"][i%3].into(),
            cover:covers[i%3].clone(), cover2:covers[(i+2)%3].clone(), ..Default::default()
        }).collect::<Vec<_>>().as_slice().into();
        let names=["Afterglow","Тени","Город","Затмение","Крылья","Тишина","Свет","Ночь"];
        let tracks=names.iter().enumerate().map(|(i,n)| TrackItem {
            title:(*n).into(), artists:"Sona".into(), available:true, duration:"3:00".into(),
            cover:covers[i%3].clone(), ..Default::default()
        }).collect::<Vec<_>>();
        let stations=["Для вас","Тяжёлое звучание","Новые имена","В дороге","Расслабиться","Вечер","Знакомые","Работать"];
        app.set_wheel(stations.iter().enumerate().map(|(i,name)| WheelEntry {
            name:(*name).into(), cover:covers[i%3].clone(), ..Default::default()
        }).collect::<Vec<_>>().as_slice().into());
        app.set_can_prev(true);
        app.set_can_back(true);
        app.set_liked(true);
        app.set_has_lyrics(true);
        app.set_landing_title("Открытия".into());
        app.set_landing_tabs(tabs(&["Для вас","Тренды"]));
        app.set_landing_quick(1);
        app.set_landing_blocks([
            LBlock {kind:"TABS".into(),..Default::default()},
            LBlock {kind:"LIKES_AND_HISTORY".into(), cards:[
                LCard {title:"Мне нравится".into(),subtitle:"8 треков".into(),..Default::default()},
                LCard {title:"История".into(),subtitle:"Eclipse, Midnight, Sona".into(),..Default::default()},
            ].as_slice().into(),..Default::default()},
            LBlock {kind:"SETS_BY_WAVES".into(), title:"Миксы".into(), id:"sets".into(),
                cards:["Тренируюсь","Бег в интенсивном темпе","В дороге","Вечер"].iter().map(|n| LCard {
                    title:(*n).into(),extra:"сет под занятие".into(),..Default::default()
                }).collect::<Vec<_>>().as_slice().into(),
                tabs:tabs(&["топ","по жанру","под настроение","под занятие"]),..Default::default()},
            LBlock {kind:"NEW_RELEASES".into(), title:"Новые релизы".into(), more:true, id:"new".into(), cards:cards(&names),..Default::default()},
            LBlock {kind:"CARDS".into(), title:"Подборки".into(),id:"more".into(), cards:cards(&names),..Default::default()},
        ].as_slice().into());
        app.set_coll_loading(false);
        app.set_likes_preview(tracks.as_slice().into());
        app.set_likes_subtitle("8 треков".into());
        app.set_list_kind("likes".into());
        app.set_list_kind_label("Коллекция".into());
        app.set_list_title("Мне нравится".into());
        app.set_list_meta("8 треков".into());
        app.set_tracks(tracks.as_slice().into());
        app.set_ar_name("Sona".into());
        app.set_ar_cover(covers[2].clone());
        app.set_ar_loading(false);
        app.set_sr_tracks(tracks.as_slice().into());
        app.set_search_text("Sona".into());
        app.set_results_loading(false);
        let snap=|page:Page,name:&str|{
            app.set_page(page);
            tick();
            let frame=win.take_snapshot().unwrap();
            image::save_buffer(dir.join(format!("{name}.png")),frame.as_bytes(),frame.width(),frame.height(),image::ColorType::Rgba8).unwrap();
        };
        let taps = std::rc::Rc::new(RefCell::new(Vec::new()));
        let log = taps.clone();
        app.on_landing_select_tab(move |tab| log.borrow_mut().push(("tab",tab,0)));
        let log = taps.clone();
        app.on_landing_subtab(move |block,filter| log.borrow_mut().push(("filter",block,filter)));
        let log = taps.clone();
        app.on_landing_open(move |block,item| log.borrow_mut().push(("open",block,item)));
        let log = taps.clone();
        app.on_landing_play(move |block,item| log.borrow_mut().push(("play",block,item)));
        snap(Page::Trends,"discover");
        press(415.,190.);
        press(1000.,115.);
        press(1000.,204.);
        press(511.,281.);
        press(643.,350.);
        press(350.,530.);
        press(400.,609.);
        assert_eq!(&*taps.borrow(),&[("tab",1,0),("open",1,0),("open",1,1),("filter",2,1),("play",2,1),("open",3,0),("play",3,0)]);
        println!("PASS Discovery tabs, library shortcuts, filters, mix, release and play");
        win.dispatch_event(WindowEvent::PointerExited);
        snap(Page::Collection,"collection");
        snap(Page::List,"likes");
        snap(Page::Search,"search");
        snap(Page::Wave,"home");
        snap(Page::Artist,"artist");
        app.set_global_hotkeys_supported(true);
        app.set_hotkeys_enabled(true);
        app.set_local_actions([true; 13].as_slice().into());
        app.set_background_actions([true; 13].as_slice().into());
        app.set_local_any(true);
        app.set_background_any(true);
        app.set_global_hotkeys(true);
        snap(Page::Settings,"settings");
        app.set_version("1.0.0".into());
        app.set_update_open(true);
        snap(Page::Settings,"update-source");
        let input = std::rc::Rc::new(RefCell::new(String::new()));
        let target = input.clone();
        app.on_update_source_save(move |s| { *target.borrow_mut() = s.to_string(); });
        app.set_update_entry("https://github.com/example/Sona".into());
        press(720.,550.);
        assert_eq!(&*input.borrow(),"https://github.com/example/Sona");
        app.set_update_source("https://github.com/example/Sona".into());
        app.set_update_pinned(true);
        app.set_update_version("1.0.1".into());
        app.set_update_can_install(true);
        app.set_update_status("Доступна новая версия. Перед установкой сохрани изменения.".into());
        let installed = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter=installed.clone();
        app.on_update_install(move || counter.set(counter.get()+1));
        snap(Page::Settings,"updates");
        press(720.,550.);
        assert_eq!(installed.get(),1);
        app.set_update_busy(true);
        app.set_update_progress(62);
        snap(Page::Settings,"update-download");
        press(720.,550.);
        assert_eq!(installed.get(),1);
        app.set_update_busy(false);
        press(865.,200.);
        assert!(!app.get_update_open());
        app.set_update_alert(true);
        snap(Page::Settings,"update-banner");
        press(681.,39.);
        assert!(app.get_update_open());
        app.set_update_open(false);
        app.set_update_version(Default::default());
        println!("PASS updates setup, alert, confirmation and busy lock");
        let weak = ui.as_weak();
        let perf = std::rc::Rc::new(RefCell::new(yamusic_core::config::Performance::default()));
        performance::show(&app, &perf.borrow());
        let test = perf.clone();
        app.on_performance(move |action,step| {
            let ui=weak.unwrap();
            let mut cfg=test.borrow_mut();
            performance::change(&mut cfg, action.as_str(),step);
            performance::show(&ui.global::<App>(),&cfg);
        });
        app.set_performance_open(true);
        snap(Page::Settings,"perf-music");
        press(901.,276.);
        assert_eq!(app.get_preload(),4);
        press(732.,333.);
        assert_eq!(app.get_cache_mb(),256);
        press(605.,217.);
        assert_eq!(app.get_performance_tab(),1);
        for y in [273.,330.,444.] {press(906.,y);}
        assert!(app.get_gaming() && app.get_hud() && app.get_notices());
        press(732.,387.); press(732.,387.);
        assert_eq!(app.get_hud_corner(),4);
        perf.borrow_mut().overlay_pos=Some([576,369]);
        snap(Page::Settings,"perf-games");
        press(826.,218.);
        assert_eq!(app.get_performance_tab(),2);
        press(900.,276.);
        press(900.,390.);
        assert_eq!(app.get_fps_limit(),15);
        assert!(app.get_minimal());
        snap(Page::Settings,"perf-memory");
        press(907.,170.);
        assert!(!app.get_performance_open());
        println!("PASS Resource tabs, prefetch, cache, game, overlay, notices, custom position, memory and FPS controls");
        let shortcuts: Vec<ShortcutItem> = [
            ("Включить музыку/поставить на паузу", &["K","X",""][..]),
            ("Отключить/включить звук", &["M"][..]),
            ("Промотать вперед", &["→","L"][..]),
            ("Промотать назад", &["←","J"][..]),
            ("Увеличить громкость", &["↑"][..]),
            ("Уменьшить громкость", &["↓"][..]),
            ("Лайк", &["F"][..]),
            ("Дизлайк", &["D"][..]),
            ("Переключение режима повтора", &["R"][..]),
            ("Переключение режима («в случайном порядке»)", &["S"][..]),
            ("Переключить на следующий трек", &["N","C","Мышь 5",""][..]),
            ("Переключить на предыдущий трек", &["P","Z","Мышь 4",""][..]),
            ("Открыть / закрыть фулскрин плеер", &["W"][..]),
        ].into_iter().map(|(title, keys)| ShortcutItem {
            title: title.into(),
            blocked: Default::default(),
            keys: keys.iter().copied().map(slint::SharedString::from).collect::<Vec<_>>().as_slice().into(),
        }).collect();
        app.set_shortcuts(shortcuts.as_slice().into());
        let background = |conflict: bool| {
            use slint::Model;
            let rows = shortcuts.iter().enumerate().map(|(i,row)| {
                let mut keys: Vec<slint::SharedString> = row.keys.iter().map(|k| format!("Ctrl + Alt + {k}").into()).collect();
                keys.resize(2, "".into());
                match i {
                    0 => keys = vec!["F8".into(), "Alt + X".into()],
                    1 => keys[0] = "Ctrl + Alt + Shift + M".into(),
                    4 => keys[0] = "Num +".into(),
                    5 => keys[0] = "Num -".into(),
                    10 => keys = vec!["F9".into(), "Shift + →".into(), "Мышь 5".into(), "".into()],
                    11 => keys = vec!["F7".into(), "Shift + ←".into(), "Мышь 4".into(), "".into()],
                    _ => {}
                }
                ShortcutItem {
                    title: Default::default(),
                    blocked: [i == 0 && conflict, false, false, false].as_slice().into(),
                    keys: keys.as_slice().into(),
                }
            }).collect::<Vec<_>>();
            app.set_background_shortcuts(rows.as_slice().into());
            app.set_shortcuts_blocked(conflict);
        };
        background(false);
        app.set_shortcuts_background(true);
        let weak = ui.as_weak();
        app.on_toggle_hotkeys(move || {
            let ui = weak.unwrap();
            let app = ui.global::<App>();
            app.set_hotkeys_enabled(!app.get_hotkeys_enabled());
        });
        let weak = ui.as_weak();
        app.on_select_shortcut(move |row, selected| {
            use slint::Model;
            let ui = weak.unwrap();
            let app = ui.global::<App>();
            let background = app.get_shortcuts_background();
            let active = if background { app.get_background_actions() } else { app.get_local_actions() };
            let mut rows: Vec<bool> = active.iter().collect();
            if row < 0 {rows.fill(selected);} else {rows[row as usize] = selected;}
            if background {
                app.set_background_actions(rows.as_slice().into());
                app.set_background_any(rows.contains(&true));
            } else {
                app.set_local_actions(rows.as_slice().into());
                app.set_local_any(rows.contains(&true));
            }
        });
        let weak = ui.as_weak();
        app.on_toggle_global_hotkeys(move || {
            let ui = weak.unwrap();
            let app = ui.global::<App>();
            app.set_global_hotkeys(!app.get_global_hotkeys());
        });
        app.set_shortcuts_open(true);
        snap(Page::Settings,"shortcuts");
        {
            use slint::Model;
            press(610., 159.);
            assert!(!app.get_background_any());
            assert!(app.get_local_any());
            for row in [0, 10, 11] {
                press(260., 256. + 33. * row as f32);
            }
            assert_eq!(app.get_background_actions().iter().filter(|v| *v).count(), 3);
            win.dispatch_event(WindowEvent::PointerExited);
            snap(Page::Settings,"shortcuts-selected");
            press(725.,112.);
            assert!(!app.get_hotkeys_enabled());
            snap(Page::Settings,"shortcuts-disabled");
            press(725.,112.);
            assert!(app.get_hotkeys_enabled());
            assert_eq!(app.get_background_actions().iter().filter(|v| *v).count(), 3);
            press(610., 159.);
            assert!(!app.get_background_any());
            press(610., 159.);
            assert!(app.get_background_actions().iter().all(|v| v));
            println!("PASS Master switch, clear all, select only three commands, restore selection");
        }
        press(930., 159.);
        assert!(!app.get_global_hotkeys());
        press(930., 159.);
        assert!(app.get_global_hotkeys());
        press(932., 585.);
        assert_eq!((app.get_shortcut_row(), app.get_shortcut_slot()), (10,3));
        press(868., 618.);
        assert_eq!((app.get_shortcut_row(), app.get_shortcut_slot()), (11,2));
        println!("PASS Additional shortcut slots and mouse labels");
        press(693., 255.);
        assert_eq!((app.get_shortcut_row(), app.get_shortcut_slot()), (0,0));
        snap(Page::Settings,"shortcuts-capture");
        press(864., 288.);
        assert_eq!((app.get_shortcut_row(), app.get_shortcut_slot()), (1,1));
        press(290.,159.);
        assert!(!app.get_shortcuts_background());
        assert_eq!(app.get_shortcut_row(), -1);
        press(260.,256.);
        {
            use slint::Model;
            assert_eq!(app.get_local_actions().row_data(0),Some(false));
            assert_eq!(app.get_background_actions().row_data(0),Some(true));
        }
        snap(Page::Settings,"shortcuts-local");
        press(438.,159.);
        assert!(app.get_shortcuts_background());
        background(true);
        snap(Page::Settings,"shortcuts-conflict");
        background(false);
        app.set_shortcuts_open(false);
        win.dispatch_event(WindowEvent::PointerExited);
        println!("PASS Global hotkey toggle and conflict indicator");
        app.set_queue_header("из плейлиста".into());
        app.set_queue_title("Мне нравится".into());
        app.set_queue(tracks[1..].into());
        app.set_fs_mode(1);
        app.set_fullscreen(true);
        snap(Page::Wave,"queue");
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let log = actions.clone();
        app.on_play_pause(move || log.borrow_mut().push("pause"));
        let log = actions.clone();
        app.on_next(move || log.borrow_mut().push("next"));
        press(300.,635.);
        press(356.,635.);
        press(482.,635.);
        assert_eq!(&*actions.borrow(), &["pause","next"]);
        assert_eq!(app.get_fs_mode(),0);
        println!("PASS Fullscreen play, next and queue");
        let seeks = std::rc::Rc::new(RefCell::new(Vec::new()));
        let log = seeks.clone();
        app.on_seek_lyric(move |id, time| log.borrow_mut().push((id.to_string(), time)));
        app.set_current_song_id("test-song".into());
        app.set_lyrics_track_id("test-song".into());
        app.set_lyrics_loading(false);
        app.set_lyric_state(2);
        app.set_lyric_target(2);
        app.set_lyric_current(2);
        app.set_fs_mode(2);
        let rows: Vec<_> = (0..8).map(|i| LyricLine {
            text: format!("Строка {}", i+1).into(),
            time: [0., 12.25, 36., 48.75, 58., 71., 90., 115.][i],
        }).collect();
        app.set_lyrics(rows.as_slice().into());
        app.set_tint(slint::Color::from_rgb_u8(255, 0, 255));
        tick();
        snap(Page::Wave,"lyrics");
        // Third line starts at 40% of the viewport. Click forward/backward before scrolling.
        press(855., 394.);
        press(855., 251.);
        println!("Lyrics click results: {:?}", seeks.borrow());
        assert_eq!(&*seeks.borrow(), &[("test-song".to_string(),48.75), ("test-song".to_string(),12.25)]);
        app.set_current_song_id("different-song".into());
        press(855.,394.);
        app.set_current_song_id("test-song".into());
        app.set_lyrics_scrolled(true);
        tick();
        snap(Page::Wave,"lyrics-scroll");
        press(855.,405.);
        assert_eq!(seeks.borrow().len(),3);
        assert_eq!(seeks.borrow()[2].1,0.);
        let plain=rows.into_iter().map(|row| LyricLine {text:row.text,time:-1.}).collect::<Vec<_>>();
        app.set_lyrics(plain.as_slice().into());
        tick();
        press(855.,405.);
        assert_eq!(seeks.borrow().len(),3);
        app.set_lyrics_scrolled(false);
        app.set_tint(slint::Color::from_rgb_u8(18,18,18));
        println!("PASS Timed lyrics before/after scrolling, zero, stale track and unsynced text");
        win.dispatch_event(WindowEvent::PointerExited);
        app.set_fullscreen(false);
        app.set_fs_mode(0);
        let theme=ui.global::<Theme>();
        theme.set_palette(1);
        theme.set_corner_mode(2);
        snap(Page::Trends,"lilac");
        theme.set_palette(6);
        theme.set_corner_mode(1);
        for (width,height,name) in [(1648.,897.,"wide"),(960.,640.,"small")] {
            let size=LogicalSize::new(width,height);
            win.set_size(size);
            win.dispatch_event(WindowEvent::Resized {size});
            snap(Page::Trends,name);
            if name=="small" {
                taps.borrow_mut().clear();
                press(318.,288.);
                press(712.,288.);
                press(705.,469.);
                assert_eq!(&*taps.borrow(),&[("open",1,0),("open",1,1),("play",2,1)]);
                println!("PASS Compact discovery links and two-column mixes");
                win.dispatch_event(WindowEvent::PointerExited);
                snap(Page::List,"small-likes");
                snap(Page::Settings,"small-settings");
            }
        }
        let size=LogicalSize::new(1200.,760.);
        win.set_size(size);
        win.dispatch_event(WindowEvent::Resized {size});
        app.set_page(Page::Wave);
        tick();
    }
    // Buffering keeps pause and next active. A seek is only sent after loading.
    app.set_has_track(true);
    app.set_user_paused(false);
    app.set_duration(180.);
    app.set_position(36.);
    app.set_buffered(0.35);
    app.set_loading(true);
    let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
    let record = actions.clone();
    app.on_play_pause(move || record.borrow_mut().push("pause"));
    let record = actions.clone();
    app.on_next(move || record.borrow_mut().push("next"));
    let record = actions.clone();
    app.on_seek(move |_| record.borrow_mut().push("seek"));
    tick();
    press(600.,699.);
    press(649.,699.);
    press(600.,735.);
    assert_eq!(&*actions.borrow(), &["pause", "next"]);
    app.set_loading(false);
    tick();
    press(600.,735.);
    assert_eq!(&*actions.borrow(), &["pause", "next", "seek"]);
    println!("PASS Pause, next and seek during buffering");
    assert!(sona::set(&ctx,"size"));
    assert!(app.get_sona_small());
    let small=win.size();
    println!("Compact size {:?}, original {:?}",small,original);
    assert_eq!(small,LogicalSize::new(988.,660.).to_physical(win.scale_factor()));
    win.dispatch_event(WindowEvent::Resized {size: LogicalSize::new(988.,660.)});
    tick();
    press(665.,38.);
    assert!(app.get_sona_colors(),"Open appearance in compact mode");
    assert!(sona::set(&ctx,"size"));
    assert!(!app.get_sona_small());
    assert_eq!(win.size(),original);
    println!("PASS Compact window, settings and size restore");
    assert!(clicked && typed && focus);
    println!("PASS First click, text entry and keyboard search focus");
    if let Some(dir) = std::env::var_os("SONA_SNAPSHOTS") {
        check_pictures(&ui, std::path::PathBuf::from(dir))?;
    }
    Ok(())
}

// The picker is the only substitute here. The normal worker, persistence and UI are used.
fn check_pictures(ui: &AppWindow, shots: std::path::PathBuf) -> Result<(), slint::PlatformError> {
    use std::{fs, rc::Rc, time::{Duration, Instant}};
    let dir = shots.join(format!("picture-check-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let data = dir.join("profile");
    let source = dir.join("мой фон.png");
    let replacement = dir.join("new.webp");
    let jpeg = dir.join("photo.jpg");
    let invalid = dir.join("broken.png");
    let fixture = |w,h| image::RgbImage::from_pixel(w,h,image::Rgb([53,119,135]));
    // A flat strip for pixel assertions, then a color ramp to detect seams and repeated tiles.
    image::RgbImage::from_fn(2500,1000,|x,y| {
        let k = (x.saturating_sub(850) as f32 / 1650.0).clamp(0.,1.);
        image::Rgb([(53.+k*195.) as u8,(119.-k*80.) as u8,(135.+k*(90.-y as f32/6.)) as u8])
    }).save(&source).unwrap();
    fixture(360,270).save(&replacement).unwrap();
    fixture(640,320).save(&jpeg).unwrap();
    fs::write(&invalid,b"invalid image").unwrap();
    let picked = Rc::new(RefCell::new(None::<String>));
    let input = picked.clone();
    backgrounds::bind(ui, data.clone(), move |_,_| input.borrow_mut().take());
    let app=ui.global::<App>();
    app.set_page(Page::Wave);
    app.set_sona_colors(true);
    let saved=Rc::new(RefCell::new(Vec::new()));
    let changes=saved.clone();
    app.on_setting(move |id| changes.borrow_mut().push(id.to_string()));
    let win=ui.window();
    let size=LogicalSize::new(1200.,760.);
    win.set_size(size);
    win.dispatch_event(WindowEvent::Resized {size});
    let weak=ui.as_weak();
    let time=Instant::now();
    let timer=slint::Timer::default();
    let mut step: i32 = -2;
    timer.start(slint::TimerMode::Repeated,Duration::from_millis(30),move || {
        assert!(time.elapsed()<Duration::from_secs(30),"background worker timeout, step {step}");
        let ui=weak.upgrade().unwrap();
        let theme=ui.global::<Theme>();
        let app=ui.global::<App>();
        if theme.get_picture_busy() {return;}
        let snap=|name:&str| {
            let frame=ui.window().take_snapshot().unwrap();
            image::save_buffer(shots.join(format!("{name}.png")),frame.as_bytes(),
                frame.width(),frame.height(),image::ColorType::Rgba8).unwrap();
        };
        let choose=|path:&std::path::Path| *picked.borrow_mut()=Some(path.to_string_lossy().to_string());
        let press=|x,y| {
            let position=LogicalPosition::new(x,y);
            let button=PointerEventButton::Left;
            for ev in [WindowEvent::PointerMoved{position},WindowEvent::PointerPressed{position,button},
                       WindowEvent::PointerReleased{position,button}] {
                ui.window().dispatch_event(ev);
            }
        };
        let pixel=|x:usize,y:usize| {
            let frame=ui.window().take_snapshot().unwrap();
            let at=(y * frame.width() as usize + x) * 4;
            frame.as_bytes()[at..at+3].to_vec()
        };
        match step {
            -2 => {
                snap("appearance");
                assert!(!theme.get_wallpaper_active());
                choose(&source);
                press(761.,454.);
            }
            -1 => {
                assert!(theme.get_wallpaper_active());
                assert_eq!(theme.get_wallpaper().size().width,1920);
                assert_eq!(theme.get_home_picture().size().width,0);
                assert_eq!(theme.get_window_dim(),55);
                snap("wallpaper-editor");
                press(650.,507.);
                snap("light");
                assert_eq!(theme.get_window_dim(),0);
                assert_eq!(pixel(245,355),[53,119,135]);
                let cover=pixel(40,705);
                let button=pixel(586,696);
                press(918.,507.);
                assert_eq!(theme.get_window_dim(),100);
                assert_eq!(pixel(245,355),[0,0,0]);
                assert_eq!(pixel(40,705),cover);
                assert_eq!(pixel(586,696),button);
                // Drag with live preview. Only commit the value on release.
                saved.borrow_mut().clear();
                let button=PointerEventButton::Left;
                let start=LogicalPosition::new(660.,507.);
                let end=LogicalPosition::new(784.,507.);
                ui.window().dispatch_event(WindowEvent::PointerPressed{position:start,button});
                ui.window().dispatch_event(WindowEvent::PointerMoved{position:end});
                assert_eq!(theme.get_window_dim(),50);
                assert!(saved.borrow().is_empty());
                ui.window().dispatch_event(WindowEvent::PointerReleased{position:end,button});
                assert_eq!(&*saved.borrow(),&["window-dim:50"]);
                let half=pixel(245,355);
                assert!((58..=61).contains(&half[1]),"half shade {half:?}");
                app.set_sona_colors(false);
                snap("wallpaper-home");
                app.set_page(Page::Trends);
                snap("wallpaper-discover");
                app.set_page(Page::Collection);
                snap("wallpaper-library");
                app.set_page(Page::Search);
                snap("wallpaper-search");
                app.set_page(Page::Wave);
                app.set_fullscreen(true);
                snap("wallpaper-player");
                app.set_fullscreen(false);
                app.set_sona_colors(true);
                println!("PASS Window wallpaper, 0/50/100%, live drag, single commit, unaffected controls");
            }
            0 => {
                snap("wallpaper-half");
                assert_eq!(theme.get_home_picture().size().width,0);
                choose(&source);
                press(628.,362.);
                press(761.,454.);
            }
            1 => {
                assert!(theme.get_picture_error().is_empty(),"{}",theme.get_picture_error());
                assert_eq!(theme.get_home_picture().size().width,1920,"General picker");
                assert_eq!(theme.get_discover_picture().size().width,1920);
                assert_eq!(theme.get_library_picture().size().width,1920);
                assert_eq!(theme.get_player_picture().size().width,1920);
                assert_eq!(theme.get_welcome_picture().size().width,1920);
                fs::remove_file(&source).unwrap();
                // Select the Home tab, then click the preview.
                press(691.,362.);
                choose(&jpeg);
                press(621.,430.);
            }
            2 => {
                assert_eq!(theme.get_home_picture().size().width,640,"Home tab and preview");
                assert_eq!(theme.get_player_picture().size().width,1920);
                snap("own-picture");
                choose(&replacement);
                theme.invoke_change_picture(1,false);
            }
            3 => {
                assert_eq!(theme.get_home_picture().size().width,360);
                choose(&invalid);
                theme.invoke_change_picture(1,false);
            }
            4 => {
                assert!(!theme.get_picture_error().is_empty());
                assert_eq!(theme.get_home_picture().size().width,360);
                theme.invoke_change_picture(1,false);
                assert!(!theme.get_picture_busy(),"Cancelled file picker");
                fs::remove_file(&replacement).unwrap();
                backgrounds::bind(&ui,data.clone(),|_,_| None);
            }
            5 => {
                assert_eq!(theme.get_home_picture().size().width,360);
                assert_eq!(theme.get_discover_picture().size().width,1920);
                press(906.,454.);
            }
            6 => {
                assert_eq!(theme.get_home_picture().size().width,1920,"Reset to common background");
                assert!(!data.join("home.png").exists());
                theme.invoke_change_picture(0,true);
            }
            7 => {
                assert_eq!(theme.get_player_picture().size().width,0);
                assert!(theme.get_wallpaper_active());
                assert_eq!(theme.get_wallpaper().size().width,1920);
                press(570.,362.);
                press(906.,454.);
            }
            _ => {
                assert!(!theme.get_wallpaper_active());
                assert!(!data.join("window.png").exists());
                assert_eq!(theme.get_player_picture().size().width,0);
                assert_eq!(theme.get_home_picture().size().width,0);
                assert!(jpeg.is_file() && invalid.is_file());
                app.set_sona_colors(false);
                app.set_logged_out(true);
                snap("welcome");
                fs::remove_file(&jpeg).unwrap();
                fs::remove_file(&invalid).unwrap();
                fs::remove_dir(&data).unwrap();
                fs::remove_dir(&dir).unwrap();
                println!("PASS JPG, PNG, WebP, preview, fallback, cancel, invalid file, restore, reset");
                slint::quit_event_loop().unwrap();
            }
        }
        step+=1;
    });
    slint::run_event_loop_until_quit()
}
