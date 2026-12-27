//! Настройки и выбор станций «Моей волны».

use std::rc::Rc;

use slint::{ComponentHandle, Image, ModelRc, VecModel};
use yamusic_core::api::wave::{is_activity, station_likable, station_sharable};
use yamusic_core::config::log;
use yamusic_core::player::{Cmd, Source};

use crate::platform::sys;

use crate::gui::{with_ctx, App, Ctx, Page, WaveOption, WaveSettingGroup, WheelEntry};

/// В группе настроек волны ничего не выбрано (у «Под занятие» нет варианта «Любое»).
const NOTHING: usize = usize::MAX;

/// Тост закрепа волны (`NotificationPin` оригинала): с экспериментом `WebNextVibeDescription`
/// — `notifications-info.entity-(un)pinned-in-menu` с описанием волны, без него —
/// `notifications-info.my-vibe-(un)pinned-in-menu`.
fn wave_pin_toast(pin: bool, described: bool, title: &str, about: &str) -> String {
    match (described, pin) {
        (true, true) => format!("{about} {title} теперь в боковом меню"),
        (true, false) => format!("{about} {title} больше не в боковом меню"),
        (false, true) => format!("Моя волна {title} закреплена в боковом меню"),
        (false, false) => format!("Моя волна {title} удалена из бокового меню"),
    }
}

impl Ctx {
    /// Панель настроек «Моей волны»: варианты приходят с сервера, выбранные — из последней волны
    /// в любом клиенте.
    fn open_wave_settings(self: &Rc<Self>) {
        let Some(net) = self.st.borrow().net.clone() else { return };
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<App>().set_wave_settings_open(true);
        }
        let activity = self.player.state().source.station().filter(|s| s.starts_with("activity:")).map(String::from);
        std::thread::spawn(move || {
            let groups = net.api.wave_setting_groups();
            let mut current = net.api.wave_settings();
            current.extend(activity);
            let _ = slint::invoke_from_event_loop(move || {
                with_ctx(|c| match groups {
                    Ok(groups) => c.set_wave_settings(groups, &current),
                    Err(e) => log(format!("rotor/wave/settings: {e}")),
                })
            });
        });
    }

    fn set_wave_settings(self: &Rc<Self>, groups: Vec<yamusic_core::api::WaveSettingGroup>, current: &[String]) {
        let tune: Vec<_> = groups
            .into_iter()
            .map(|g| {
                let activities = g.options.iter().any(|o| is_activity(&o.seed));
                let chosen = g
                    .options
                    .iter()
                    .position(|o| current.contains(&o.seed))
                    .or_else(|| g.options.iter().position(|o| o.any))
                    .unwrap_or(if activities { NOTHING } else { 0 });
                let images = vec![Image::default(); g.options.len()];
                (g, chosen, images)
            })
            .collect();
        let urls: Vec<(usize, usize, String)> = tune
            .iter()
            .enumerate()
            .flat_map(|(gi, (g, _, _))| g.options.iter().enumerate().filter_map(move |(oi, o)| Some((gi, oi, o.image.clone()?))))
            .collect();
        self.st.borrow_mut().wave.tune = tune;
        self.show_wave_settings();
        for (gi, oi, url) in urls {
            self.images.get(&url, 48, move |img| {
                with_ctx(|c| {
                    if let Some(slot) = c.st.borrow_mut().wave.tune.get_mut(gi).and_then(|e| e.2.get_mut(oi)) {
                        *slot = img.clone();
                    }
                    c.show_wave_settings();
                })
            });
        }
    }

    fn show_wave_settings(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let groups: Vec<WaveSettingGroup> = self
            .st
            .borrow()
            .wave
            .tune
            .iter()
            .map(|(g, chosen, images)| WaveSettingGroup {
                name: g.name.as_str().into(),
                options: ModelRc::new(VecModel::from(
                    g.options
                        .iter()
                        .zip(images)
                        .enumerate()
                        .map(|(i, (o, image))| WaveOption { name: o.name.as_str().into(), image: image.clone(), selected: i == *chosen })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect();
        ui.global::<App>().set_wave_settings(ModelRc::new(VecModel::from(groups)));
    }

    fn set_wheel(self: &Rc<Self>, items: Vec<yamusic_core::api::WheelItem>) {
        let model = Rc::new(VecModel::from(
            items
                .iter()
                .map(|w| WheelEntry {
                    name: w.name.clone().into(),
                    description: w.description.clone().into(),
                    cover: Image::default(),
                    round: w.round,
                    control_accent: w.control_accent,
                })
                .collect::<Vec<_>>(),
        ));
        self.ui().global::<App>().set_wheel(ModelRc::from(model.clone()));
        for (i, w) in items.iter().enumerate() {
            self.load_cover(&model, i, w.cover.as_deref(), 80.0, |r, img| r.cover = img);
        }
        self.st.borrow_mut().wave.wheel = items;
    }

    /// Колесо зависит от играющей волны: сменилась волна — спросить его заново.
    pub(in crate::gui) fn sync_wheel(self: &Rc<Self>, source: &Source) {
        let seeds = match source {
            Source::Wave => std::iter::once(yamusic_core::api::WAVE.to_string()).chain(self.st.borrow().wave.tune_seeds.iter().cloned()).collect(),
            Source::Seed { station, .. } => vec![station.clone()],
            Source::List { .. } => Vec::new(),
        };
        let Some(net) = self.st.borrow().net.clone() else { return };
        if self.st.borrow().wave.wheel_seeds.as_ref() == Some(&seeds) {
            return;
        }
        self.st.borrow_mut().wave.wheel_seeds = Some(seeds.clone());
        std::thread::spawn(move || {
            let wheel = net.api.wheel(&seeds);
            let _ = slint::invoke_from_event_loop(move || {
                with_ctx(|c| match wheel {
                    Ok(w) if c.st.borrow().wave.wheel_seeds.as_ref() == Some(&seeds) => c.set_wheel(w),
                    Ok(_) => {}
                    Err(e) => log(format!("wheel: {e}")),
                })
            });
        });
    }

    fn play_wheel(self: &Rc<Self>, i: usize) {
        let Some(w) = self.st.borrow().wave.wheel.get(i).cloned() else { return };
        self.st.borrow_mut().wave.tune_seeds.clear();
        let source = match w.station() {
            Some(station) => Source::Seed { station, header: "Моя волна".into(), title: w.name.clone() },
            None => Source::Wave,
        };
        self.player.send(Cmd::Wave(source));
        self.start();
    }

    /// Эксперимент `WebNextWaveLikesAndShares`: без него у оригинала челка — только сброс
    /// (`4362`: `checkExperiment(WebNextWaveLikesAndShares, "on") ? VibeContextButton : …`).
    fn wave_likes(&self) -> bool {
        self.st.borrow().experiments.contains("WebNextWaveLikesAndShares")
    }

    /// Меню челки волны (`VibeContextButton` оригинала) и кнопка настроек под плеером.
    pub(in crate::gui) fn sync_wave_menu(&self, source: &Source) {
        let ui = self.ui();
        let app = ui.global::<App>();
        let station = match source {
            Source::Seed { station, .. } => Some(station.as_str()),
            _ => None,
        };
        let menu = self.wave_likes() && station.is_some_and(station_likable);
        app.set_wave_tunable(station.is_some_and(is_activity));
        app.set_wave_menu(menu);
        if !menu || app.get_page() != Page::Wave {
            app.set_wave_menu_open(false);
        }
        let Some(station) = station.filter(|_| menu) else { return };
        app.set_wave_share(station_sharable(station));
        // Раз в 250 мс, поэтому без строк: закреп волны — `station:<станция>`.
        let pinned = self.st.borrow().collection.pins.iter().any(|p| p.target.strip_prefix("station:") == Some(station));
        app.set_wave_pinned(pinned);
        let liked = self.st.borrow().wave.liked.contains(station);
        app.set_wave_liked(liked);
    }

    /// Пункт меню волны: закрепить, «Нравится», «Поделиться». Тексты тостов — из словаря
    /// оригинала (`notifications-info.my-vibe-*`, `shared-vibe.link-successfully-copied`).
    pub(in crate::gui) fn wave_menu_action(self: &Rc<Self>, action: &str) {
        let ui = self.ui();
        let app = ui.global::<App>();
        app.set_wave_menu_open(false);
        let key: &'static str = match action {
            "pin" => "pin",
            "like" => "like",
            "share" => "share",
            _ => return,
        };
        let s = self.player.state();
        let Source::Seed { station, header, title } = &s.source else { return };
        // Закреп бывает и в меню «…» под волной, без эксперимента с лайками.
        if key != "pin" && (!self.wave_likes() || !station_likable(station)) {
            return;
        }
        let Some(net) = self.st.borrow().net.clone() else { return };
        // У волны один сид — станция, её ключ в Коллекции — она сама.
        let liked = self.st.borrow().wave.liked.contains(station);
        // Без Плюса оригинал вместо лайка и ссылки открывает окно подписки, его здесь нет.
        if !s.has_plus && (key == "share" || key == "like" && !liked) {
            self.toast("У вас пока нет мультиподписки Плюс");
            return;
        }
        if !self.st.borrow_mut().wave.busy.insert(key) {
            return;
        }
        let seeds = vec![station.clone()];
        let name = if title.is_empty() { header.clone() } else { title.clone() };
        let header = header.clone();
        match key {
            "pin" => {
                let target = format!("station:{station}");
                let pin = !self.is_pinned(&target);
                // Закреп снимается — название и подпись берутся из него, пока он ещё в списке.
                let old = self.st.borrow().collection.pins.iter().find(|p| p.target == target).cloned();
                let described = self.st.borrow().experiments.contains("WebNextVibeDescription");
                std::thread::spawn(move || {
                    let r = net.api.pin(&target, pin);
                    let pins = r.as_ref().ok().and_then(|_| net.api.pins().ok());
                    let _ = slint::invoke_from_event_loop(move || {
                        with_ctx(|c| {
                            c.st.borrow_mut().wave.busy.remove("pin");
                            if let Err(e) = r {
                                log(format!("закреп волны: {e}"));
                                c.toast("При выполнении действия произошла ошибка");
                                return;
                            }
                            let entry = if pin { pins.as_ref().and_then(|p| p.iter().find(|p| p.target == target).cloned()) } else { old };
                            if let Some(pins) = pins {
                                c.set_pins(pins);
                            }
                            let title = entry.as_ref().map_or(name, |p| p.title.clone());
                            let about = entry.map_or(header, |p| p.subtitle);
                            c.toast(wave_pin_toast(pin, described, &title, &about));
                        })
                    });
                });
            }
            "like" => {
                // Как у оригинала: отметка ставится сразу, при ошибке возвращается, после
                // успеха список волн в Коллекции перечитывается.
                let wave = yamusic_core::api::wave_key(&seeds);
                self.set_wave_liked(&wave, !liked);
                std::thread::spawn(move || {
                    let r = net.api.like_wave(&seeds, !liked);
                    let fresh = r.as_ref().ok().and_then(|_| net.api.liked_waves().ok());
                    let _ = slint::invoke_from_event_loop(move || {
                        with_ctx(|c| {
                            c.st.borrow_mut().wave.busy.remove("like");
                            match r {
                                Ok(()) => {
                                    if let Some(keys) = fresh {
                                        c.st.borrow_mut().wave.liked = keys;
                                    }
                                    c.toast(if liked { "Моя волна удалена из Коллекции" } else { "Моя волна добавлена в Коллекцию" });
                                }
                                Err(e) => {
                                    log(format!("лайк волны: {e}"));
                                    c.set_wave_liked(&wave, liked);
                                    c.toast("При выполнении действия произошла ошибка");
                                }
                            }
                        })
                    });
                });
            }
            _ => {
                std::thread::spawn(move || {
                    let r = net.api.share_wave(&seeds);
                    let _ = slint::invoke_from_event_loop(move || {
                        with_ctx(|c| {
                            c.st.borrow_mut().wave.busy.remove("share");
                            match r {
                                Ok(url) => {
                                    sys::copy_text(&url);
                                    c.toast("Ссылка на Мою волну скопирована");
                                }
                                Err(e) => {
                                    log(format!("ссылка на волну: {e}"));
                                    c.toast("При выполнении действия произошла ошибка");
                                }
                            }
                        })
                    });
                });
            }
        }
    }

    fn set_wave_liked(&self, wave: &str, liked: bool) {
        let mut st = self.st.borrow_mut();
        if liked {
            st.wave.liked.insert(wave.to_string());
        } else {
            st.wave.liked.remove(wave);
        }
    }
}

/// Привязать колбэки страницы волны.
pub(super) fn bind(app: &App) {
    app.on_play_wheel(|i| with_ctx(|c| c.play_wheel(i as usize)));
    app.on_open_wave_settings(|| with_ctx(|c| c.open_wave_settings()));
    app.on_tune_wave(|group, option| {
        with_ctx(|c| {
            let (settings, activity) = {
                let mut st = c.st.borrow_mut();
                let Some(entry) = st.wave.tune.get_mut(group.max(0) as usize) else { return };
                let option = (option.max(0) as usize).min(entry.0.options.len().saturating_sub(1));
                let picked = entry.0.options[option].clone();
                // Занятие — отдельная волна: повторное нажатие возвращает к настроенной «Моей волне».
                let activity = if is_activity(&picked.seed) {
                    entry.1 = if entry.1 == option { NOTHING } else { option };
                    (entry.1 == option).then_some(picked)
                } else {
                    entry.1 = option;
                    for (g, chosen, _) in st.wave.tune.iter_mut() {
                        if g.options.iter().any(|o| is_activity(&o.seed)) {
                            *chosen = NOTHING;
                        }
                    }
                    None
                };
                let settings: Vec<String> = st
                    .wave
                    .tune
                    .iter()
                    .filter_map(|(g, chosen, _)| g.options.get(*chosen))
                    .filter(|o| !o.any && !is_activity(&o.seed))
                    .map(|o| o.seed.clone())
                    .collect();
                (settings, activity)
            };
            c.show_wave_settings();
            c.st.borrow_mut().playback.trailer = None;
            match activity {
                Some(a) => c.player.send(Cmd::Wave(Source::Seed { station: a.seed, header: "Моя волна".into(), title: a.name })),
                None => {
                    c.st.borrow_mut().wave.tune_seeds = settings.clone();
                    c.player.send(Cmd::TuneWave(settings));
                }
            }
            c.start();
        })
    });
    app.on_wave_menu_action(|action| with_ctx(|c| c.wave_menu_action(&action)));
    app.on_reset_wave(|| {
        with_ctx(|c| {
            c.st.borrow_mut().playback.trailer = None;
            c.st.borrow_mut().wave.tune_seeds.clear();
            c.player.send(Cmd::Wave(Source::Wave));
            c.start();
        })
    });
}

#[cfg(test)]
#[test]
fn wave_pin_toast_matches_original() {
    assert_eq!(wave_pin_toast(true, false, "Рок", "Моя волна по жанру"), "Моя волна Рок закреплена в боковом меню");
    assert_eq!(wave_pin_toast(false, true, "Рок", "Моя волна по жанру"), "Моя волна по жанру Рок больше не в боковом меню");
}

