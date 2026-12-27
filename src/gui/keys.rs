//! Горячие клавиши, как в официальном приложении (`ShortcutsProvider`).
//!
//! - Клавиша узнаётся по физическому коду (`KeyboardEvent.code`), раскладка не важна.
//! - В окне работают одиночные клавиши. В фоне на Windows действует отдельный набор сочетаний.
//! - Пока фокус в поле ввода, все клавиши достаются полю.
//! - При удержании повторяются только громкость, переходы и перемотка.
//! - Действие то же, что у кнопки: клавиши вызывают те же колбэки.
//! - Клавиши можно переназначить в окне «Горячие клавиши», они хранятся в config.json.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, VecModel};
use slint::winit_030::winit;
use winit::keyboard::{KeyCode, ModifiersState};

use super::{with_ctx, App, Classic, Ctx, Page, ShortcutItem};

#[cfg(windows)]
mod global;

#[cfg(windows)]
pub(super) fn on_global(id: i32, chord: u32) {
    let Some(binding) = crate::platform::tray::hotkey_action(id, chord) else { return };
    let Some(&(action, ..)) = LISTED.get(binding / SLOTS) else { return };
    with_ctx(|c| {
        let ui = c.ui();
        let app = ui.global::<App>();
        if app.get_hotkeys_enabled() && app.get_global_hotkeys()
            && app.get_background_actions().row_data(binding / SLOTS).unwrap_or(false)
            && !(app.get_shortcuts_open() && app.get_shortcut_row() >= 0)
        {
            c.hotkey(action);
        }
    });
}

pub(super) fn refresh_global(_app: &App) {
    #[cfg(windows)]
    {
        global::refresh(_app);
        if _app.get_logged_out() { crate::platform::hud::hide(); }
    }
}

/// Шаг громкости клавишами: `increase/decreaseExponentVolume(.05)`.
const VOLUME_STEP: f64 = 0.05;
/// Шаг перемотки, с: `slideForward(2)`.
const SEEK_STEP: f32 = 2.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    TogglePlay,
    ToggleMute,
    VolumeUp,
    VolumeDown,
    Like,
    Dislike,
    Next,
    Prev,
    Forward,
    Backward,
    Repeat,
    Shuffle,
    Fullscreen,
    Close,
}

impl Action {
    fn repeatable(self) -> bool {
        matches!(self, Action::VolumeUp | Action::VolumeDown | Action::Next | Action::Prev | Action::Forward | Action::Backward)
    }
}

/// Строки окна «Горячие клавиши» в порядке оригинала: действие, имя в config.json, подпись и
/// клавиши по умолчанию. Сколько клавиш по умолчанию, столько ячеек в строке. Esc не меняется.
const LISTED: [(Action, &str, &str, &[KeyCode]); 13] = [
    (Action::TogglePlay, "play", "Включить музыку/поставить на паузу", &[KeyCode::KeyK, KeyCode::KeyX]),
    (Action::ToggleMute, "mute", "Отключить/включить звук", &[KeyCode::KeyM]),
    (Action::Forward, "forward", "Промотать вперед", &[KeyCode::ArrowRight, KeyCode::KeyL]),
    (Action::Backward, "backward", "Промотать назад", &[KeyCode::ArrowLeft, KeyCode::KeyJ]),
    (Action::VolumeUp, "volume_up", "Увеличить громкость", &[KeyCode::ArrowUp]),
    (Action::VolumeDown, "volume_down", "Уменьшить громкость", &[KeyCode::ArrowDown]),
    (Action::Like, "like", "Лайк", &[KeyCode::KeyF]),
    (Action::Dislike, "dislike", "Дизлайк", &[KeyCode::KeyD]),
    (Action::Repeat, "repeat", "Переключение режима повтора", &[KeyCode::KeyR]),
    (Action::Shuffle, "shuffle", "Переключение режима («в случайном порядке»)", &[KeyCode::KeyS]),
    (Action::Next, "next", "Переключить на следующий трек", &[KeyCode::KeyN, KeyCode::KeyC]),
    (Action::Prev, "prev", "Переключить на предыдущий трек", &[KeyCode::KeyP, KeyCode::KeyZ]),
    (Action::Fullscreen, "fullscreen", "Открыть / закрыть фулскрин плеер", &[KeyCode::KeyW]),
];

/// Клавиши, которые можно назначить: имя в config.json и подпись на кнопке.
const KEYS: &[(KeyCode, &str, &str)] = &[
    (KeyCode::KeyA, "KeyA", "A"),
    (KeyCode::KeyB, "KeyB", "B"),
    (KeyCode::KeyC, "KeyC", "C"),
    (KeyCode::KeyD, "KeyD", "D"),
    (KeyCode::KeyE, "KeyE", "E"),
    (KeyCode::KeyF, "KeyF", "F"),
    (KeyCode::KeyG, "KeyG", "G"),
    (KeyCode::KeyH, "KeyH", "H"),
    (KeyCode::KeyI, "KeyI", "I"),
    (KeyCode::KeyJ, "KeyJ", "J"),
    (KeyCode::KeyK, "KeyK", "K"),
    (KeyCode::KeyL, "KeyL", "L"),
    (KeyCode::KeyM, "KeyM", "M"),
    (KeyCode::KeyN, "KeyN", "N"),
    (KeyCode::KeyO, "KeyO", "O"),
    (KeyCode::KeyP, "KeyP", "P"),
    (KeyCode::KeyQ, "KeyQ", "Q"),
    (KeyCode::KeyR, "KeyR", "R"),
    (KeyCode::KeyS, "KeyS", "S"),
    (KeyCode::KeyT, "KeyT", "T"),
    (KeyCode::KeyU, "KeyU", "U"),
    (KeyCode::KeyV, "KeyV", "V"),
    (KeyCode::KeyW, "KeyW", "W"),
    (KeyCode::KeyX, "KeyX", "X"),
    (KeyCode::KeyY, "KeyY", "Y"),
    (KeyCode::KeyZ, "KeyZ", "Z"),
    (KeyCode::Digit0, "Digit0", "0"),
    (KeyCode::Digit1, "Digit1", "1"),
    (KeyCode::Digit2, "Digit2", "2"),
    (KeyCode::Digit3, "Digit3", "3"),
    (KeyCode::Digit4, "Digit4", "4"),
    (KeyCode::Digit5, "Digit5", "5"),
    (KeyCode::Digit6, "Digit6", "6"),
    (KeyCode::Digit7, "Digit7", "7"),
    (KeyCode::Digit8, "Digit8", "8"),
    (KeyCode::Digit9, "Digit9", "9"),
    (KeyCode::ArrowUp, "ArrowUp", "↑"),
    (KeyCode::ArrowDown, "ArrowDown", "↓"),
    (KeyCode::ArrowLeft, "ArrowLeft", "←"),
    (KeyCode::ArrowRight, "ArrowRight", "→"),
    (KeyCode::Space, "Space", "Пробел"),
    (KeyCode::Comma, "Comma", ","),
    (KeyCode::Period, "Period", "."),
    (KeyCode::Slash, "Slash", "/"),
    (KeyCode::Semicolon, "Semicolon", ";"),
    (KeyCode::Quote, "Quote", "'"),
    (KeyCode::BracketLeft, "BracketLeft", "["),
    (KeyCode::BracketRight, "BracketRight", "]"),
    (KeyCode::Minus, "Minus", "-"),
    (KeyCode::Equal, "Equal", "="),
    (KeyCode::Backquote, "Backquote", "`"),
    (KeyCode::Backslash, "Backslash", "\\"),
    (KeyCode::Insert, "Insert", "Insert"),
    (KeyCode::Delete, "Delete", "Delete"),
    (KeyCode::Home, "Home", "Home"),
    (KeyCode::End, "End", "End"),
    (KeyCode::PageUp, "PageUp", "PgUp"),
    (KeyCode::PageDown, "PageDown", "PgDn"),
    (KeyCode::F1, "F1", "F1"),
    (KeyCode::F2, "F2", "F2"),
    (KeyCode::F3, "F3", "F3"),
    (KeyCode::F4, "F4", "F4"),
    (KeyCode::F5, "F5", "F5"),
    (KeyCode::F6, "F6", "F6"),
    (KeyCode::F7, "F7", "F7"),
    (KeyCode::F8, "F8", "F8"),
    (KeyCode::F9, "F9", "F9"),
    (KeyCode::F10, "F10", "F10"),
    (KeyCode::F11, "F11", "F11"),
    (KeyCode::F12, "F12", "F12"),
    (KeyCode::F13, "F13", "F13"),
    (KeyCode::F14, "F14", "F14"),
    (KeyCode::F15, "F15", "F15"),
    (KeyCode::F16, "F16", "F16"),
    (KeyCode::F17, "F17", "F17"),
    (KeyCode::F18, "F18", "F18"),
    (KeyCode::F19, "F19", "F19"),
    (KeyCode::F20, "F20", "F20"),
    (KeyCode::F21, "F21", "F21"),
    (KeyCode::F22, "F22", "F22"),
    (KeyCode::F23, "F23", "F23"),
    (KeyCode::F24, "F24", "F24"),
    (KeyCode::Numpad0, "Numpad0", "Num 0"),
    (KeyCode::Numpad1, "Numpad1", "Num 1"),
    (KeyCode::Numpad2, "Numpad2", "Num 2"),
    (KeyCode::Numpad3, "Numpad3", "Num 3"),
    (KeyCode::Numpad4, "Numpad4", "Num 4"),
    (KeyCode::Numpad5, "Numpad5", "Num 5"),
    (KeyCode::Numpad6, "Numpad6", "Num 6"),
    (KeyCode::Numpad7, "Numpad7", "Num 7"),
    (KeyCode::Numpad8, "Numpad8", "Num 8"),
    (KeyCode::Numpad9, "Numpad9", "Num 9"),
    (KeyCode::NumpadAdd, "NumpadAdd", "Num +"),
    (KeyCode::NumpadSubtract, "NumpadSubtract", "Num -"),
    (KeyCode::NumpadMultiply, "NumpadMultiply", "Num *"),
    (KeyCode::NumpadDivide, "NumpadDivide", "Num /"),
    (KeyCode::NumpadDecimal, "NumpadDecimal", "Num ."),
];

fn key_name(code: KeyCode) -> Option<&'static str> {
    KEYS.iter().find(|k| k.0 == code).map(|k| k.1)
}

fn key_label(code: KeyCode) -> &'static str {
    KEYS.iter().find(|k| k.0 == code).map_or("?", |k| k.2)
}

fn key_by_name(name: &str) -> Option<KeyCode> {
    KEYS.iter().find(|k| k.1 == name).map(|k| k.0)
}

// Идентификаторы ячеек стабильны, даже если в строке появляется новая кнопка «+».
const SLOTS: usize = 4;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Input {
    Key(KeyCode),
    Mouse4,
    Mouse5,
}

impl Input {
    fn decode(name: &str) -> Option<Self> {
        match name {
            "Mouse4" => Some(Self::Mouse4),
            "Mouse5" => Some(Self::Mouse5),
            _ => key_by_name(name).map(Self::Key),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Key(k) => key_name(k).unwrap_or_default(),
            Self::Mouse4 => "Mouse4",
            Self::Mouse5 => "Mouse5",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Key(k) => key_label(k),
            Self::Mouse4 => "Мышь 4",
            Self::Mouse5 => "Мышь 5",
        }
    }

    fn side(index: usize) -> Option<Self> {
        [Self::Mouse4, Self::Mouse5].get(index).copied()
    }
}

type Bindings = Vec<Vec<Option<Input>>>;

fn visible_slots<T>(keys: &[Option<T>]) -> usize {
    let used = keys.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
    let add = usize::from(keys[..used].iter().all(Option::is_some));
    (used + add).clamp(2, SLOTS)
}

fn default_bindings() -> Bindings {
    LISTED.iter().map(|l| l.3.iter().map(|k| Some(Input::Key(*k))).collect()).collect()
}

fn bindings_from(saved: &BTreeMap<String, Vec<String>>) -> Bindings {
    let mut b = default_bindings();
    for key in b.iter_mut().flatten() {
        if let Some(Input::Key(k @ (KeyCode::KeyX | KeyCode::KeyZ | KeyCode::KeyC))) = *key {
            if saved.values().flatten().any(|name| key_by_name(name) == Some(k)) {
                *key = None;
            }
        }
    }
    for (row, l) in LISTED.iter().enumerate() {
        let Some(keys) = saved.get(l.1) else { continue };
        b[row].resize(keys.len().clamp(l.3.len(), SLOTS), None);
        for (slot, name) in keys.iter().enumerate().take(SLOTS) {
            b[row][slot] = Input::decode(name);
        }
    }
    b
}

fn bindings_to_config(b: &Bindings) -> BTreeMap<String, Vec<String>> {
    LISTED.iter().zip(b).map(|(l, keys)| {
        (l.1.to_string(), keys.iter().map(|k| k.map_or("", Input::name).to_string()).collect())
    }).collect()
}

// Одинаковые кнопки переносятся между действиями только на текущей вкладке.
fn assign(b: &mut Bindings, row: usize, slot: usize, input: Option<Input>) {
    if row >= b.len() || slot >= SLOTS { return; }
    if input.is_some() {
        for k in b.iter_mut().flatten() {
            if *k == input { *k = None; }
        }
    }
    if slot >= b[row].len() { b[row].resize(slot + 1, None); }
    b[row][slot] = input;
}

fn local_row(b: &Bindings, input: Input) -> Option<usize> {
    b.iter().position(|keys| keys.contains(&Some(input)))
}

/// Действие для нажатия. `None` — клавиша не наша, её получает интерфейс.
fn action(code: KeyCode, mods: ModifiersState, repeat: bool) -> Option<Action> {
    if !mods.is_empty() {
        return None;
    }
    let a = if code == KeyCode::Escape {
        Action::Close
    } else {
        let row = BINDINGS.with_borrow(|b| local_row(b, Input::Key(code)))?;
        LISTED[row].0
    };
    (a.repeatable() || !repeat).then_some(a)
}

// Пустой набор отключённых команд сохраняет привычное поведение при обновлении.
// Сохраняем имена действий, чтобы перестановка строк не сбрасывала выбор.
fn action_id(background: bool, row: usize) -> String {
    format!("{}:{}", if background { "background" } else { "local" }, LISTED[row].1)
}

fn selected_rows(disabled: &BTreeSet<String>, background: bool) -> [bool; LISTED.len()] {
    std::array::from_fn(|row| !disabled.contains(&action_id(background, row)))
}

fn select_rows(disabled: &mut BTreeSet<String>, background: bool, row: i32, selected: bool) {
    for index in 0..LISTED.len() {
        if row != -1 && row != index as i32 { continue; }
        let id = action_id(background, index);
        if selected {
            disabled.remove(&id);
        } else {
            disabled.insert(id);
        }
    }
}

fn show_selection(app: &App, disabled: &BTreeSet<String>) {
    let local = selected_rows(disabled, false);
    let background = selected_rows(disabled, true);
    app.set_local_any(local.contains(&true));
    app.set_background_any(background.contains(&true));
    app.set_local_actions(local.as_slice().into());
    app.set_background_actions(background.as_slice().into());
}

fn cancel_capture(app: &App) {
    app.set_shortcut_row(-1);
    app.set_shortcut_message(SharedString::new());
}

/// Загрузить назначения из настроек и показать их в окне «Горячие клавиши».
pub(super) fn init(app: &App, cfg: &yamusic_core::config::Config) {
    BINDINGS.set(bindings_from(&cfg.hotkeys));
    #[cfg(windows)]
    BINDINGS.with_borrow(|local| global::init(&cfg.background_hotkeys, local));
    show(app);
    app.set_global_hotkeys_supported(cfg!(windows));
    app.set_shortcuts_background(cfg!(windows));
    app.set_global_hotkeys(cfg.global_hotkeys);
    app.set_hotkeys_enabled(cfg.hotkeys_enabled);
    show_selection(app, &cfg.disabled_hotkeys);
    app.on_toggle_hotkeys(|| {
        with_ctx(|c| {
            let ui = c.ui();
            let app = ui.global::<App>();
            let enabled = !app.get_hotkeys_enabled();
            cancel_capture(&app);
            app.set_hotkeys_enabled(enabled);
            refresh_global(&app);
            let mut st = c.st.borrow_mut();
            st.cfg.hotkeys_enabled = enabled;
            st.cfg.save();
        });
    });
    app.on_select_shortcut(|row, selected| {
        with_ctx(|c| {
            let ui = c.ui();
            let app = ui.global::<App>();
            cancel_capture(&app);
            let background = app.get_shortcuts_background();
            {
                let mut st = c.st.borrow_mut();
                select_rows(&mut st.cfg.disabled_hotkeys, background, row, selected);
                show_selection(&app, &st.cfg.disabled_hotkeys);
                st.cfg.save();
            }
            if background { refresh_global(&app); }
        });
    });
    app.on_toggle_global_hotkeys(|| {
        with_ctx(|c| {
            let ui = c.ui();
            let app = ui.global::<App>();
            let enabled = !app.get_global_hotkeys();
            cancel_capture(&app);
            app.set_global_hotkeys(enabled);
            refresh_global(&app);
            let mut st = c.st.borrow_mut();
            st.cfg.global_hotkeys = enabled;
            st.cfg.save();
        });
    });
    app.on_shortcuts_reset(|| {
        with_ctx(|c| {
            let ui = c.ui();
            let app = ui.global::<App>();
            cancel_capture(&app);
            {
                let mut st = c.st.borrow_mut();
                select_rows(&mut st.cfg.disabled_hotkeys, app.get_shortcuts_background(), -1, true);
                show_selection(&app, &st.cfg.disabled_hotkeys);
            }
            #[cfg(windows)]
            if app.get_shortcuts_background() {
                global::init(&Default::default(), &default_bindings());
                save_background(c, &app);
                return;
            }
            BINDINGS.set(default_bindings());
            show(&app);
            let mut st = c.st.borrow_mut();
            st.cfg.hotkeys.clear();
            // До первого изменения фоновые назначения могли быть импортированы из старого профиля.
            #[cfg(windows)]
            { st.cfg.background_hotkeys = global::saved(); }
            st.cfg.save();
        });
    });
}

#[cfg(windows)]
fn save_background(c: &Ctx, app: &App) {
    refresh_global(app);
    let mut st = c.st.borrow_mut();
    st.cfg.background_hotkeys = global::saved();
    st.cfg.save();
}

/// Строки окна «Горячие клавиши» с текущими клавишами, подписи на текущем языке.
pub(super) fn show(app: &App) {
    let items: Vec<ShortcutItem> = BINDINGS.with_borrow(|b| {
        LISTED
            .iter()
            .zip(b)
            .map(|(l, keys)| ShortcutItem {
                title: crate::i18n::tr(l.2).into(),
                blocked: Default::default(),
                keys: ModelRc::from(Rc::new(VecModel::from(
                    (0..visible_slots(keys)).map(|slot| {
                        SharedString::from(keys.get(slot).copied().flatten().map_or("", Input::label))
                    }).collect::<Vec<_>>(),
                ))),
            })
            .collect()
    });
    app.set_shortcuts(ModelRc::from(Rc::new(VecModel::from(items))));
}

/// Окно «Горячие клавиши» ждёт клавишу для ячейки. `true` — нажатие забрано: назначено или
/// это Esc, который отменяет ожидание.
fn capture(code: KeyCode, repeat: bool) -> bool {
    let mut taken = false;
    with_ctx(|c| {
        let ui = c.ui();
        let app = ui.global::<App>();
        let row = app.get_shortcut_row();
        if !app.get_shortcuts_open() || row < 0 {
            return;
        }
        taken = true;
        if repeat { return; }
        app.set_shortcut_message(SharedString::new());
        if code == KeyCode::Escape {
            app.set_shortcut_row(-1);
            return;
        }
        let slot = app.get_shortcut_slot().max(0) as usize;
        #[cfg(windows)]
        if app.get_shortcuts_background() {
            if matches!(code, KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::ShiftLeft |
                KeyCode::ShiftRight | KeyCode::AltLeft | KeyCode::AltRight | KeyCode::SuperLeft | KeyCode::SuperRight) {
                return;
            }
            match global::update(row as usize, slot, code, MODS.get()) {
                Ok(()) => {
                    app.set_shortcut_row(-1);
                    save_background(c, &app);
                }
                Err(message) => app.set_shortcut_message(message.into()),
            }
            return;
        }
        if !MODS.get().is_empty() || (code != KeyCode::Backspace && key_name(code).is_none()) {
            return;
        }
        let key = (code != KeyCode::Backspace).then_some(Input::Key(code));
        save_local(c, &app, row as usize, slot, key);
    });
    taken
}

fn save_local(c: &Ctx, app: &App, row: usize, slot: usize, input: Option<Input>) {
    let saved = BINDINGS.with_borrow_mut(|b| {
        assign(b, row, slot, input);
        bindings_to_config(b)
    });
    cancel_capture(app);
    show(app);
    let mut st = c.st.borrow_mut();
    st.cfg.hotkeys = saved;
    #[cfg(windows)]
    { st.cfg.background_hotkeys = global::saved(); }
    st.cfg.save();
}

// События окна используются и для записи, и для локального управления.
// Raw Input (фоновый набор) никогда не записывает назначения.
pub(super) fn on_side(index: usize) -> bool {
    let Some(key) = Input::side(index) else { return false };
    let mut consumed = false;
    with_ctx(|c| {
        let ui = c.ui();
        let app = ui.global::<App>();
        let row = app.get_shortcut_row();
        if app.get_shortcuts_open() && row >= 0 {
            let slot = app.get_shortcut_slot().max(0) as usize;
            consumed = true;
            #[cfg(windows)]
            if app.get_shortcuts_background() {
                global::assign_side(row as usize, slot, key);
                cancel_capture(&app);
                save_background(c, &app);
                return;
            }
            save_local(c, &app, row as usize, slot, Some(key));
            return;
        }
        if !app.get_hotkeys_enabled() || app.get_logged_out() { return; }
        let Some(row) = BINDINGS.with_borrow(|b| local_row(b, key)) else { return };
        if !app.get_local_actions().row_data(row).unwrap_or(false) { return; }
        consumed = true;
        if !app.get_performance_open() && !app.get_update_open() { c.hotkey(LISTED[row].0); }
    });
    consumed
}

#[cfg(windows)]
pub(super) fn on_background_side(index: usize) {
    let Some(key) = Input::side(index) else { return };
    with_ctx(|c| {
        let ui = c.ui();
        if let Some(action) = global::side_action(&ui.global::<App>(), key) {
            c.hotkey(action);
        }
    });
}

#[cfg(windows)]
pub(super) fn migrate_mouse(cfg: &mut yamusic_core::config::Config) -> bool {
    let old = std::mem::take(&mut cfg.performance.side_buttons);
    if old == [0; 2] { return false; }
    let mut local = bindings_from(&cfg.hotkeys);
    // Снимок прежних сочетаний до переноса, чтобы не создать Auto+Mouse4.
    let mut background = global::imported(&cfg.background_hotkeys, &local);
    for (index, value) in old.into_iter().enumerate() {
        let action = match value {
            1 => Action::Prev, 2 => Action::Next, 3 => Action::TogglePlay, _ => continue,
        };
        let row = LISTED.iter().position(|entry| entry.0 == action).unwrap();
        let key = Input::side(index).unwrap();
        let slot = local[row].iter().position(Option::is_none).unwrap_or(local[row].len());
        assign(&mut local, row, slot, Some(key));
        let slots = background.get_mut(LISTED[row].1).unwrap();
        if let Some(empty) = slots.iter_mut().find(|s| s.is_empty()) {
            *empty = key.name().into();
        } else if slots.len() < SLOTS {
            slots.push(key.name().into());
        }
    }
    cfg.hotkeys = bindings_to_config(&local);
    cfg.background_hotkeys = background;
    true
}

/// Громкость на шаг выше: `1 − s > t ? t + s : 1`.
fn volume_up(v: f32) -> f32 {
    let v = v as f64;
    (if 1.0 - VOLUME_STEP > v { v + VOLUME_STEP } else { 1.0 }) as f32
}

/// Громкость на шаг ниже: `t > s ? t − s : 0`.
fn volume_down(v: f32) -> f32 {
    let v = v as f64;
    (if v > VOLUME_STEP { v - VOLUME_STEP } else { 0.0 }) as f32
}

/// Новое место после перемотки на `step` секунд (`slideForward` / `slideBackward`).
fn slide(pos: f32, duration: f32, step: f32) -> f32 {
    if step > 0.0 {
        if duration - step > pos { pos + step } else { duration }
    } else if pos > -step {
        pos + step
    } else {
        0.0
    }
}

thread_local! {
    static MODS: Cell<ModifiersState> = const { Cell::new(ModifiersState::empty()) };
    static CURSOR: Cell<slint::LogicalPosition> = const { Cell::new(slint::LogicalPosition::new(0.0, 0.0)) };
    /// Клавиши, нажатие которых забрали себе: их повтор и отпускание интерфейсу тоже не нужны.
    static CAPTURED: Cell<Option<KeyCode>> = const { Cell::new(None) };
    static TAKEN: RefCell<Vec<KeyCode>> = const { RefCell::new(Vec::new()) };
    static BINDINGS: RefCell<Bindings> = RefCell::new(default_bindings());
}

#[cfg(windows)]
pub(super) fn on_focus(focused: bool) {
    MODS.set(ModifiersState::empty());
    CAPTURED.set(None);
    TAKEN.with_borrow_mut(Vec::clear);
    with_ctx(|c| global::focus(&c.ui().global::<App>(), focused));
}

pub(super) fn set_modifiers(m: ModifiersState) {
    MODS.set(m);
}

/// Латинская буква под клавишей при зажатом Ctrl: Slint узнаёт Ctrl+C, Ctrl+V и другие по тексту,
/// а в русской раскладке текст кириллический.
pub(super) fn ctrl_letter(code: KeyCode) -> Option<char> {
    let mods = MODS.get();
    if !mods.control_key() || mods.alt_key() || mods.super_key() {
        return None;
    }
    let letters = [
        KeyCode::KeyA, KeyCode::KeyB, KeyCode::KeyC, KeyCode::KeyD, KeyCode::KeyE, KeyCode::KeyF, KeyCode::KeyG,
        KeyCode::KeyH, KeyCode::KeyI, KeyCode::KeyJ, KeyCode::KeyK, KeyCode::KeyL, KeyCode::KeyM, KeyCode::KeyN,
        KeyCode::KeyO, KeyCode::KeyP, KeyCode::KeyQ, KeyCode::KeyR, KeyCode::KeyS, KeyCode::KeyT, KeyCode::KeyU,
        KeyCode::KeyV, KeyCode::KeyW, KeyCode::KeyX, KeyCode::KeyY, KeyCode::KeyZ,
    ];
    let i = letters.iter().position(|k| *k == code)?;
    Some(char::from(b'a' + i as u8))
}

pub(super) fn set_cursor(at: slint::LogicalPosition) {
    CURSOR.set(at);
}

/// Где курсор, в логических пикселях окна.
pub(super) fn cursor() -> slint::LogicalPosition {
    CURSOR.get()
}

/// Нажата левая кнопка мыши. Если у поля ввода фокус, а клик пришёлся мимо него, фокус
/// снимается, чтобы клавиши снова работали. Проверка идёт после того, как Slint обработал
/// нажатие: если кликнули по другому полю, фокус уже там.
pub(super) fn on_mouse_down() {
    let at = CURSOR.get();
    Timer::single_shot(Duration::ZERO, move || {
        with_ctx(|c| {
            let ui = c.ui();
            let app = ui.global::<App>();
            if !app.get_text_focused() {
                return;
            }
            let (x, y, w, h) = (app.get_text_x(), app.get_text_y(), app.get_text_w(), app.get_text_h());
            if !(at.x >= x && at.x <= x + w && at.y >= y && at.y <= y + h) {
                // Поле снимет фокус само. Если его уже нет на экране, флаг сбрасывается здесь.
                app.set_blur_tick(app.get_blur_tick() + 1);
                app.set_text_focused(false);
            }
        })
    });
}

fn local_allowed(action: Action, enabled: bool, selected: impl FnOnce(usize) -> bool) -> bool {
    action == Action::Close || (enabled && LISTED.iter().position(|row| row.0 == action).is_some_and(selected))
}

/// Событие клавиатуры окна. `true` — клавиша обработана, интерфейсу её не передавать.
pub(super) fn on_key(code: KeyCode, pressed: bool, repeat: bool) -> bool {
    if !pressed {
        if CAPTURED.get() == Some(code) { CAPTURED.set(None); }
        return TAKEN.with(|t| {
            let mut t = t.borrow_mut();
            let had = t.iter().position(|c| *c == code).map(|i| t.swap_remove(i));
            had.is_some()
        });
    }
    // Удерживают клавишу без повтора (K, W, Esc…), нажатие которой уже забрали. Иначе
    // удержанный Esc, закрыв меню, дошёл бы до полноэкранного плеера и закрыл бы и его.
    if repeat && action(code, MODS.get(), true).is_none() && TAKEN.with(|t| t.borrow().contains(&code)) {
        return true;
    }
    if repeat && CAPTURED.get() == Some(code) { return true; }
    let mut done = capture(code, repeat);
    if done { CAPTURED.set(Some(code)); }
    with_ctx(|c| {
        let ui = c.ui();
        let app = ui.global::<App>();
        if app.get_update_open() {
            if code == KeyCode::Escape { app.set_update_open(false); done = true; }
            return;
        }
        if !done && app.get_hotkeys_enabled() && app.get_local_any() && !repeat && code == KeyCode::KeyF && MODS.get() == ModifiersState::CONTROL
            && !app.get_classic() && !app.get_logged_out() && !app.get_mini() && !app.get_fullscreen()
            && !app.get_shortcuts_open() && !app.get_account_open() && !app.get_about_open()
            && !app.get_menu_open() && !app.get_vibe_invite_open()
        {
            if app.get_page() != Page::Search { c.navigate(Page::Search, None, true); }
            app.set_search_focus(app.get_search_focus().wrapping_add(1));
            done = true;
        }
        if done || app.get_text_focused() || (app.get_performance_open() && code != KeyCode::Escape) {
            return;
        }
        if let Some(a) = action(code, MODS.get(), repeat) {
            // Esc закрывает диалоги и отменяет ввод даже при выключенных командах плеера.
            if local_allowed(a, app.get_hotkeys_enabled(), |index| app.get_local_actions().row_data(index).unwrap_or(false)) {
                done = c.hotkey(a);
            }
        }
    });
    if done {
        TAKEN.with(|t| {
            let mut t = t.borrow_mut();
            if !t.contains(&code) {
                t.push(code);
            }
        });
    }
    done
}

impl Ctx {
    /// Выполнить действие клавиши. `false` — сейчас нечего делать (нет трека и т. п.), и
    /// клавиша уходит интерфейсу.
    fn hotkey(self: &Rc<Self>, a: Action) -> bool {
        let ui = self.ui();
        let app = ui.global::<App>();
        // На экране входа плеера нет, а в мини-плеере не видно ни полноэкранного плеера, ни меню.
        if app.get_logged_out() || (app.get_mini() && matches!(a, Action::Fullscreen | Action::Close)) {
            return false;
        }
        let s = self.player.state();
        if s.track.is_none() && !matches!(a, Action::TogglePlay | Action::ToggleMute | Action::VolumeUp | Action::VolumeDown | Action::Close) {
            return false;
        }
        match a {
            Action::TogglePlay => app.invoke_play_pause(),
            Action::ToggleMute => app.invoke_toggle_mute(),
            Action::VolumeUp | Action::VolumeDown => {
                let v = if a == Action::VolumeUp { volume_up(app.get_volume()) } else { volume_down(app.get_volume()) };
                app.set_volume(v);
                app.invoke_set_volume(v);
            }
            Action::Like => app.invoke_like(),
            Action::Dislike => app.invoke_dislike(),
            Action::Next => app.invoke_next(),
            Action::Prev => app.invoke_prev(),
            Action::Forward | Action::Backward => {
                if s.duration <= 0.0 {
                    return false;
                }
                let step = if a == Action::Forward { SEEK_STEP } else { -SEEK_STEP };
                app.invoke_seek(slide(s.position, s.duration, step));
            }
            // Перемешивания в волне нет, как у оригинала (`canShuffle`).
            Action::Shuffle if app.get_is_wave() => return false,
            Action::Repeat => app.invoke_cycle_repeat(),
            Action::Shuffle => app.invoke_toggle_shuffle(),
            Action::Fullscreen => {
                if app.get_fullscreen() {
                    app.set_fullscreen(false);
                } else {
                    // Как кнопка полноэкранного режима в плеере.
                    app.invoke_open_fullscreen(0);
                }
            }
            Action::Close => return self.close_top(),
        }
        true
    }

    /// Esc: закрывается самое верхнее — подменю, меню, подсказка, панель аккаунта, окно,
    /// настройки звука, «О треке»; под полноэкранным плеером — обложка, настройки и меню волны. Сам
    /// полноэкранный плеер закрывает его FocusScope (`ui/fullscreen.slint`): если закрывать
    /// поверх нечего, Esc уходит интерфейсу.
    fn close_top(&self) -> bool {
        let ui = self.ui();
        let app = ui.global::<App>();
        if app.get_performance_open() {
            app.set_performance_open(false);
        } else if app.get_sona_colors() {
            app.set_sona_colors(false);
        } else if app.get_submenu_open() >= 0 {
            app.set_submenu_open(-1);
        } else if app.get_menu_open() {
            app.set_menu_open(false);
        } else if self.close_dialog() {
            return true;
        } else if app.get_hint_open() {
            app.set_hint_open(false);
        } else if app.get_account_sub() >= 0 {
            app.set_account_sub(-1);
        } else if app.get_account_open() {
            app.set_account_open(false);
        } else if app.get_shortcuts_open() {
            app.set_shortcuts_open(false);
        } else if app.get_about_open() {
            app.set_about_open(false);
        } else if app.get_overview_open() {
            app.set_overview_open(false);
        } else if app.get_classic() && ui.global::<Classic>().get_combo_open() {
            ui.global::<Classic>().set_combo_open(false);
        } else if app.get_eq_open() {
            app.set_eq_open(false);
        } else if app.get_track_about_open() {
            // «О треке» бывает и поверх полноэкранного плеера: закрывается первым.
            app.set_track_about_open(false);
        } else if app.get_fullscreen() {
            return false;
        } else if app.get_track_card_open() {
            app.set_track_card_open(false);
        } else if app.get_cover_open() {
            app.set_cover_open(false);
        } else if app.get_wave_settings_open() && (app.get_classic() || app.get_page() == Page::Wave) {
            app.set_wave_settings_open(false);
        } else if app.get_wave_menu_open() && app.get_page() == Page::Wave {
            app.set_wave_menu_open(false);
        } else {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_and_per_tab_selection_round_trip_without_clearing_assignments() {
        use yamusic_core::config::Config;
        let mut cfg: Config = serde_json::from_str(r#"{"global_hotkeys":false,"hotkeys":{"play":["F8","KeyX"]}}"#).unwrap();
        assert!(cfg.hotkeys_enabled && !cfg.global_hotkeys);
        assert!(selected_rows(&cfg.disabled_hotkeys, false).iter().all(|v| *v));
        select_rows(&mut cfg.disabled_hotkeys, false, -1, false);
        assert!(!selected_rows(&cfg.disabled_hotkeys, false).contains(&true));
        assert!(selected_rows(&cfg.disabled_hotkeys, true).iter().all(|v| *v));
        select_rows(&mut cfg.disabled_hotkeys, false, 0, true);
        select_rows(&mut cfg.disabled_hotkeys, true, 0, false);
        cfg.hotkeys_enabled = false;
        let cfg: Config = serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
        assert!(!cfg.hotkeys_enabled && !cfg.global_hotkeys);
        let selected = selected_rows(&cfg.disabled_hotkeys, false);
        assert!(!selected_rows(&cfg.disabled_hotkeys, true)[0]);
        assert_eq!(cfg.hotkeys["play"], ["F8", "KeyX"]);
        assert!(local_allowed(Action::Close, false, |_| false));
        for (a, ..) in LISTED {
            assert!(!local_allowed(a, false, |i| selected[i]));
            assert_eq!(local_allowed(a, true, |i| selected[i]), a == Action::TogglePlay);
        }
    }

    #[test]
    fn keymap_includes_extra_and_classic_shortcuts() {
        let none = ModifiersState::empty();
        let table = [
            (KeyCode::KeyK, Action::TogglePlay),
            (KeyCode::KeyZ, Action::Prev),
            (KeyCode::KeyX, Action::TogglePlay),
            (KeyCode::KeyC, Action::Next),
            (KeyCode::KeyM, Action::ToggleMute),
            (KeyCode::ArrowUp, Action::VolumeUp),
            (KeyCode::ArrowDown, Action::VolumeDown),
            (KeyCode::KeyF, Action::Like),
            (KeyCode::KeyD, Action::Dislike),
            (KeyCode::KeyN, Action::Next),
            (KeyCode::KeyP, Action::Prev),
            (KeyCode::ArrowRight, Action::Forward),
            (KeyCode::KeyL, Action::Forward),
            (KeyCode::ArrowLeft, Action::Backward),
            (KeyCode::KeyJ, Action::Backward),
            (KeyCode::KeyR, Action::Repeat),
            (KeyCode::KeyS, Action::Shuffle),
            (KeyCode::KeyW, Action::Fullscreen),
            (KeyCode::Escape, Action::Close),
        ];
        for (code, a) in table {
            assert_eq!(action(code, none, false), Some(a), "{code:?}");
        }
        // Пробел у оригинала не занят, с модификаторами ничего не срабатывает.
        assert_eq!(action(KeyCode::Space, none, false), None);
        for m in [ModifiersState::CONTROL, ModifiersState::SHIFT, ModifiersState::ALT, ModifiersState::SUPER] {
            assert_eq!(action(KeyCode::KeyK, m, false), None);
            assert_eq!(action(KeyCode::ArrowRight, m, false), None);
        }
    }

    #[test]
    fn only_some_keys_repeat() {
        let none = ModifiersState::empty();
        for code in [KeyCode::KeyN, KeyCode::KeyP, KeyCode::ArrowUp, KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::KeyJ, KeyCode::ArrowRight, KeyCode::KeyL] {
            assert!(action(code, none, true).is_some(), "{code:?}");
        }
        for code in [KeyCode::KeyK, KeyCode::KeyM, KeyCode::KeyF, KeyCode::KeyD, KeyCode::KeyR, KeyCode::KeyS, KeyCode::KeyW, KeyCode::Escape] {
            assert_eq!(action(code, none, true), None, "{code:?}");
        }
    }

    #[test]
    fn twenty_steps_cover_the_scale() {
        let mut v = 1.0;
        for _ in 0..20 {
            v = volume_down(v);
        }
        assert_eq!(v, 0.0);
        for _ in 0..20 {
            v = volume_up(v);
        }
        assert_eq!(v, 1.0);
        assert_eq!(volume_up(0.97), 1.0);
        assert_eq!(volume_down(0.03), 0.0);
    }

    #[test]
    fn rebinding_moves_key_and_survives_config() {
        let mut b = default_bindings();
        // K у «Лайка» (строка 6) снимается с паузы (строка 0).
        assign(&mut b, 6, 0, Some(Input::Key(KeyCode::KeyK)));
        assert_eq!(b[0], vec![None, Some(Input::Key(KeyCode::KeyX))]);
        assert_eq!(b[6], vec![Some(Input::Key(KeyCode::KeyK))]);
        let saved = bindings_to_config(&b);
        assert_eq!(saved["play"], vec![String::new(), "KeyX".to_string()]);
        assert_eq!(bindings_from(&saved), b);
        // Чего нет в настройках, остаётся по умолчанию.
        assert_eq!(bindings_from(&BTreeMap::new()), default_bindings());
    }

    #[test]
    fn saved_keys_take_priority_over_extra_shortcuts() {
        let saved = BTreeMap::from([("like".to_string(), vec!["KeyX".to_string()])]);
        let b = bindings_from(&saved);
        assert_eq!(b[0], vec![Some(Input::Key(KeyCode::KeyK)), None]);
        assert_eq!(b[6], vec![Some(Input::Key(KeyCode::KeyX))]);
        assert_eq!(bindings_from(&bindings_to_config(&b)), b);
    }

    #[test]
    fn slide_clamps_to_track() {
        assert_eq!(slide(10.0, 100.0, 2.0), 12.0);
        assert_eq!(slide(99.0, 100.0, 2.0), 100.0);
        assert_eq!(slide(10.0, 100.0, -2.0), 8.0);
        assert_eq!(slide(1.5, 100.0, -2.0), 0.0);
    }
}
