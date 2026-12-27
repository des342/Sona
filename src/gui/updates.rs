//! Ручная проверка не зависит от переключателя автоматических проверок.
use std::cell::RefCell;
use std::time::Duration;
use slint::{ComponentHandle, Timer, Weak};
use yamusic_core::{config::Config, update::{self, Release}};
use crate::platform::{sys, update as installer};
use super::{with_ctx, App, AppWindow, shell};

thread_local! {
    static RELEASE: RefCell<Option<Release>> = const { RefCell::new(None) };
}

fn clear(app: &App) {
    RELEASE.set(None);
    app.set_update_can_install(false);
    app.set_update_version(Default::default());
    app.set_update_alert(false);
}

fn set_source(app: &App, url: &str) {
    clear(app);
    app.set_update_source(url.into());
    app.set_update_entry(url.into());
    app.set_repository(if url.is_empty() { env!("CARGO_PKG_REPOSITORY") } else { url }.into());
    app.set_update_status(Default::default());
    app.set_update_failed(false);
}

fn report(app: &App, error: &str) {
    app.set_update_status(error.into());
    app.set_update_failed(true);
}

pub(super) fn check(ui: &AppWindow, manual: bool) {
    let app = ui.global::<App>();
    if app.get_update_checking() || app.get_update_busy() || (!manual && !app.get_check_updates()) { return; }
    let repo = app.get_update_source().to_string();
    if repo.is_empty() { return; }
    app.set_update_checking(true);
    app.set_update_failed(false);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = update::check(installer::info(&repo));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let app = ui.global::<App>();
            app.set_update_checking(false);
            if app.get_update_source().as_str() != repo || (!manual && !app.get_check_updates()) { return; }
            let time = chrono::Local::now().format("%H:%M");
            let previous = app.get_update_version();
            let alert = app.get_update_alert();
            clear(&app);
            match result {
                Ok(Some(r)) => {
                    let ready = cfg!(all(windows, target_arch = "x86_64")) && r.exe.is_some();
                    app.set_update_can_install(ready);
                    app.set_update_alert(!app.get_update_open() && (alert || previous.as_str() != r.version));
                    app.set_update_version(r.version.clone().into());
                    if ready {
                        app.set_update_status("После установки Sona перезапустится. Настройки и вход в аккаунт сохранятся.".into());
                    } else {
                        report(&app,"Для этого релиза нет проверяемой сборки Windows x64. Открой «Что нового».");
                    }
                    RELEASE.set(Some(r));
                }
                Ok(None) => app.set_update_status(format!("Установлена актуальная версия. Проверено в {time}.").into()),
                Err(e) => {
                    let message = if e.contains("http") || e.len() > 200 {
                        "Нет ответа от GitHub. Проверь подключение и повтори попытку."
                    } else { e.as_str() };
                    report(&app, message);
                }
            }
        });
    });
}

fn schedule(weak: Weak<AppWindow>, delay: Duration) {
    Timer::single_shot(delay, move || {
        let Some(ui) = weak.upgrade() else { return };
        check(&ui,false);
        schedule(weak,update::next_check());
    });
}

fn install(ui: &AppWindow) {
    let app = ui.global::<App>();
    if app.get_update_busy() || app.get_update_checking() || !app.get_update_can_install() { return; }
    let Some(release) = RELEASE.with_borrow(Clone::clone) else { return };
    let repo = app.get_update_source().to_string();
    if app.get_update_entry().as_str() != repo { return; }
    app.set_update_failed(false);
    app.set_update_alert(false);
    app.set_update_busy(true);
    app.set_update_progress(0);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let pending = installer::download(&repo,&release, |pct| {
            let _ = weak.upgrade_in_event_loop(move |ui| ui.global::<App>().set_update_progress(pct));
        });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let app = ui.global::<App>();
            let result = pending.and_then(|file| file.install());
            match result {
                Ok(()) => shell::quit(),
                Err(error) => {
                    app.set_update_busy(false);
                    report(&app, &error);
                    if !app.get_update_open() { app.set_update_alert(true); }
                }
            }
        });
    });
}

pub(super) fn bind(ui: &AppWindow, cfg: &Config) {
    let app = ui.global::<App>();
    let repo = installer::source(installer::PIN.unwrap_or(&cfg.update_repository));
    app.set_update_pinned(installer::PIN.is_some());
    app.set_check_updates(cfg.check_updates);
    set_source(&app, repo.as_deref().unwrap_or_default());
    if installer::PIN.is_some() && repo.is_none() {
        report(&app, "Сборка содержит неподходящий адрес GitHub. Проверь параметры сборки.");
    }
    app.on_update_source_save(|text| with_ctx(|c| {
        let ui = c.ui();
        let app = ui.global::<App>();
        if installer::PIN.is_some() || app.get_update_busy() || app.get_update_checking() { return; }
        let url = if text.trim().is_empty() {
            String::new()
        } else if let Some(url) = installer::source(text.as_str()) {
            url
        } else {
            report(&app,"Укажи доверенный репозиторий Sona в формате https://github.com/owner/Sona.");
            return;
        };
        {
            let mut st = c.st.borrow_mut();
            st.cfg.update_repository = url.clone();
            st.cfg.save();
        }
        set_source(&app,&url);
        check(&ui,true);
    }));
    app.on_update_changes(|| with_ctx(|c| {
        let ui = c.ui();
        let app = ui.global::<App>();
        if let Some(url) = RELEASE.with_borrow(|r| r.as_ref().map(|r| r.page.clone())) {
            sys::open_url(&url);
        } else if !app.get_update_source().is_empty() {
            sys::open_url(&format!("{}/releases",app.get_update_source()));
        } else {
            app.set_update_open(true);
        }
    }));
    app.on_update_install(|| with_ctx(|c| install(&c.ui())));
    schedule(ui.as_weak(), Duration::from_secs(12));
}
