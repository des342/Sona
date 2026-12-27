//! Независимые фоновые назначения. Для старого профиля сохраняем сочетания предыдущей версии.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use slint::Model;

use super::{key_by_name, key_name, visible_slots, Input, SLOTS, Action, App, Bindings, KeyCode, ModifiersState, ShortcutItem, LISTED};
use crate::platform::tray::{replace_hotkeys, Hotkey};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

type Saved = BTreeMap<String, Vec<String>>;
type Background = Vec<Vec<Option<Chord>>>;

thread_local! {
    static TABLE: RefCell<Background> = const { RefCell::new(Vec::new()) };
    static FOCUSED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Chord {
    code: Input,
    mods: u32,
    automatic: bool,
}

const DEFAULT_MODS: u32 = MOD_CONTROL | MOD_ALT;
const MODIFIERS: [(u32, &str); 3] = [(MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")];

impl Chord {
    fn automatic(code: KeyCode) -> Self {
        Self { code: Input::Key(code), mods: DEFAULT_MODS, automatic: true }
    }

    fn from_input(code: KeyCode, state: ModifiersState) -> Result<Self, &'static str> {
        if state.super_key() {
            return Err("Для сочетаний можно использовать Ctrl, Alt и Shift.");
        }
        let mut mods = 0;
        if state.control_key() { mods |= MOD_CONTROL; }
        if state.alt_key() { mods |= MOD_ALT; }
        if state.shift_key() { mods |= MOD_SHIFT; }
        if code == KeyCode::F12 || (code == KeyCode::Delete && mods & DEFAULT_MODS == DEFAULT_MODS) {
            return Err("Это сочетание зарезервировано Windows. Выбери другое.");
        }
        if virtual_key(code).is_none() {
            return Err("Эта клавиша недоступна. Попробуй другую.");
        }
        Ok(Self { code: Input::Key(code), mods, automatic: false })
    }

    fn decode(value: &str) -> Option<Self> {
        if let Some(name) = value.strip_prefix("Auto+") {
            return Some(Self::automatic(key_by_name(name)?));
        }
        let mut parts = value.split('+');
        let code = Input::decode(parts.next_back()?)?;
        let mut mods = 0;
        for part in parts {
            mods |= MODIFIERS.iter().find(|(_, label)| *label == part)?.0;
        }
        if !matches!(code, Input::Key(_)) && mods != 0 { return None; }
        Some(Self { code, mods, automatic: false })
    }

    fn encode(self) -> String {
        let name = self.code.name();
        if self.automatic {
            return format!("Auto+{name}");
        }
        self.format(name, self.mods, "+")
    }

    fn format(self, key: &str, mods: u32, separator: &str) -> String {
        MODIFIERS.iter().filter(|(flag, _)| mods & flag != 0).map(|(_, label)| *label)
            .chain(std::iter::once(key)).collect::<Vec<_>>().join(separator)
    }

    fn label(self, shifted: bool) -> String {
        let mods = self.mods | if shifted { MOD_SHIFT } else { 0 };
        let key = self.code.label();
        self.format(key, mods, if mods.count_ones() == 3 && key.len() > 2 { "+" } else { " + " })
    }

    fn vk(self) -> Option<u16> {
        let Input::Key(code) = self.code else { return None };
        if code == KeyCode::Delete && self.mods & DEFAULT_MODS == DEFAULT_MODS {
            return None;
        }
        virtual_key(code)
    }
}

fn virtual_key(code: KeyCode) -> Option<u16> {
    use KeyCode::*;
    Some(match code {
        F12 => return None,
        Delete => VK_DELETE,
        ArrowUp => VK_UP,
        ArrowDown => VK_DOWN,
        ArrowLeft => VK_LEFT,
        ArrowRight => VK_RIGHT,
        Space => VK_SPACE,
        Comma => VK_OEM_COMMA,
        Period => VK_OEM_PERIOD,
        Slash => VK_OEM_2,
        Semicolon => VK_OEM_1,
        Quote => VK_OEM_7,
        BracketLeft => VK_OEM_4,
        BracketRight => VK_OEM_6,
        Minus => VK_OEM_MINUS,
        Equal => VK_OEM_PLUS,
        Backquote => VK_OEM_3,
        Backslash => VK_OEM_5,
        Insert => VK_INSERT,
        Home => VK_HOME,
        End => VK_END,
        PageUp => VK_PRIOR,
        PageDown => VK_NEXT,
        NumpadAdd => VK_ADD,
        NumpadSubtract => VK_SUBTRACT,
        NumpadMultiply => VK_MULTIPLY,
        NumpadDivide => VK_DIVIDE,
        NumpadDecimal => VK_DECIMAL,
        _ => {
            let name = key_name(code)?;
            if let Some(letter) = name.strip_prefix("Key").or_else(|| name.strip_prefix("Digit")) {
                u16::from(*letter.as_bytes().first()?)
            } else if let Some(n) = name.strip_prefix("Numpad") {
                VK_NUMPAD0 + n.parse::<u16>().ok()?
            } else {
                VK_F1 + name.strip_prefix('F')?.parse::<u16>().ok()? - 1
            }
        }
    })
}

fn from_config(saved: &Saved, local: &Bindings) -> Background {
    LISTED.iter().enumerate().map(|(row, entry)| {
        let values = saved.get(entry.1);
        let count = values.map_or(local[row].len(), Vec::len).clamp(2, SLOTS);
        (0..count).map(|slot| {
            if let Some(keys) = values {
                Chord::decode(keys.get(slot)?)
            } else {
                let Input::Key(code) = local[row].get(slot).copied().flatten()? else { return None };
                Some(Chord::automatic(code))
            }
        }).collect()
    }).collect()
}

fn to_config(table: &Background) -> Saved {
    LISTED.iter().zip(table).map(|(entry, row)| {
        let values = row.iter().map(|key| key.map(Chord::encode).unwrap_or_default()).collect();
        (entry.1.to_owned(), values)
    }).collect()
}

pub(super) fn imported(saved: &Saved, local: &Bindings) -> Saved {
    to_config(&from_config(saved, local))
}

fn assign(table: &mut Background, row: usize, slot: usize, chord: Option<Chord>) {
    if row >= table.len() || slot >= SLOTS { return; }
    if let Some(new) = chord {
        for old in table.iter_mut().flatten() {
            if old.is_some_and(|c| c.code == new.code && c.mods == new.mods) {
                *old = None;
            }
        }
    }
    if slot >= table[row].len() { table[row].resize(slot + 1, None); }
    table[row][slot] = chord;
}

pub(super) fn init(saved: &Saved, local: &Bindings) {
    TABLE.set(from_config(saved, local));
}

pub(super) fn saved() -> Saved {
    TABLE.with_borrow(to_config)
}

pub(super) fn update(row: usize, slot: usize, code: KeyCode, state: ModifiersState) -> Result<(), &'static str> {
    let chord = if code == KeyCode::Backspace { None } else { Some(Chord::from_input(code, state)?) };
    TABLE.with_borrow_mut(|table| assign(table, row, slot, chord));
    Ok(())
}

pub(super) fn assign_side(row: usize, slot: usize, key: Input) {
    let chord = Chord { code: key, mods: 0, automatic: false };
    TABLE.with_borrow_mut(|table| assign(table, row, slot, Some(chord)));
}

fn side_row(table: &Background, key: Input, selected: impl Fn(usize) -> bool) -> Option<usize> {
    table.iter().enumerate().find_map(|(i, row)| {
        (selected(i) && row.iter().flatten().any(|ch| ch.code == key)).then_some(i)
    })
}

pub(super) fn side_action(app: &App, key: Input) -> Option<Action> {
    if FOCUSED.get() || app.get_logged_out() || !app.get_hotkeys_enabled() ||
        !app.get_global_hotkeys() || (app.get_shortcuts_open() && app.get_shortcut_row() >= 0) {
        return None;
    }
    let rows = app.get_background_actions();
    let row = TABLE.with_borrow(|table| side_row(table, key, |i| rows.row_data(i).unwrap_or(false)))?;
    Some(LISTED[row].0)
}

fn registrations(table: &Background) -> Vec<Hotkey> {
    let mut result = Vec::new();
    for (row, keys) in table.iter().enumerate() {
        let repeat = matches!(LISTED[row].0, Action::VolumeUp | Action::VolumeDown | Action::Forward | Action::Backward);
        for (slot, &cell) in keys.iter().enumerate() {
            let Some(chord) = cell else { continue };
            if let Some(key) = chord.vk() {
                result.push(Hotkey {
                    binding: row * SLOTS + slot,
                    key, modifiers: chord.mods, allow_shift: chord.automatic, repeat,
                });
            }
        }
    }
    result
}

pub(super) fn focus(app: &App, focused: bool) {
    FOCUSED.set(focused);
    if focused {
        // Поиск, обычные клавиши Sona и захват новых сочетаний должны получать свой ввод.
        replace_hotkeys(&[]);
        crate::platform::tray::side_buttons(false);
    } else {
        app.set_shortcut_row(-1);
        app.set_shortcut_message(Default::default());
        refresh(app);
    }
}

fn active_registrations(table: &Background, enabled: bool, selected: impl Fn(usize) -> bool) -> Vec<Hotkey> {
    if !enabled { return Vec::new(); }
    registrations(table).into_iter().filter(|h| selected(h.binding / SLOTS)).collect()
}

pub(super) fn refresh(app: &App) {
    let enabled = app.get_hotkeys_enabled() && app.get_global_hotkeys() && !app.get_logged_out();
    let rows = app.get_background_actions();
    let selected = |row| rows.row_data(row).unwrap_or(false);
    let mut blocked = false;
    let items = TABLE.with_borrow(|table| {
        // В активном окне используются события Winit, в фоне — только Raw Input.
        let mouse = enabled && !FOCUSED.get() && [Input::Mouse4, Input::Mouse5]
            .iter().any(|&key| side_row(table, key, selected).is_some());
        let mouse_ok = crate::platform::tray::side_buttons(mouse);
        let requests = active_registrations(table, enabled, selected);
        let status = replace_hotkeys(&requests);
        // Когда окно активно, проверяем доступность и сразу возвращаем клавиши интерфейсу.
        if FOCUSED.get() && !requests.is_empty() {
            replace_hotkeys(&[]);
        }
        table.iter().enumerate().map(|(row, keys)| {
            let count = visible_slots(keys);
            let mut labels = vec![slint::SharedString::default(); count];
            let mut unavailable = vec![false; count];
            for (slot, &cell) in keys.iter().enumerate() {
                let Some(chord) = cell else { continue };
                let binding = row * SLOTS + slot;
                let label = chord.label(status.shifted.contains(&binding));
                labels[slot] = if count > 2 { label.replace(" + ", "+").into() } else { label.into() };
                unavailable[slot] = enabled && selected(row) && match chord.code {
                    Input::Key(_) => chord.vk().is_none() || status.unavailable.contains(&binding),
                    Input::Mouse4 | Input::Mouse5 => !mouse_ok,
                };
                blocked |= unavailable[slot];
            }
            ShortcutItem {
                title: Default::default(),
                keys: labels.as_slice().into(),
                blocked: unavailable.as_slice().into(),
            }
        }).collect::<Vec<_>>()
    });
    app.set_shortcuts_blocked(blocked);
    app.set_background_shortcuts(items.as_slice().into());
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{bindings_from, default_bindings, KEYS};

    #[test]
    fn migrate_preserves_keyboard_and_mouse_on_both_tabs() {
        use yamusic_core::config::Config;
        let mut cfg: Config = serde_json::from_str(r#"{"performance":{"side_buttons":[1,1]},"background_hotkeys":{"prev":["Alt+F8","F9"]}}"#).unwrap();
        assert!(super::super::migrate_mouse(&mut cfg));
        assert_eq!(cfg.hotkeys["prev"], ["KeyP", "KeyZ", "Mouse4", "Mouse5"]);
        assert_eq!(cfg.background_hotkeys["prev"], ["Alt+F8", "F9", "Mouse4", "Mouse5"]);
        let saved = serde_json::to_value(&cfg).unwrap();
        assert!(saved["performance"].get("side_buttons").is_none());
        let mut restored: Config = serde_json::from_value(saved).unwrap();
        assert!(!super::super::migrate_mouse(&mut restored));
        let local = bindings_from(&restored.hotkeys);
        let background = from_config(&restored.background_hotkeys, &local);
        assert_eq!(super::super::local_row(&local, Input::Mouse4), Some(11));
        assert_eq!(side_row(&background,Input::Mouse5, |_| true), Some(11));
        assert_eq!(side_row(&background,Input::Mouse5, |i| i != 11), None);
        assert_eq!(visible_slots(&local[11]), 4);
        assert_eq!(to_config(&background), restored.background_hotkeys);
    }

    #[test]
    fn side_buttons_move_clear_and_respect_tab_selection() {
        let mut local = default_bindings();
        let mut table = from_config(&Saved::new(), &local);
        let keyboard = registrations(&table).len();
        let mouse = Chord::decode("Mouse4").unwrap();
        assert_eq!(mouse.label(false),"Мышь 4");
        assert_eq!(mouse.vk(),None);
        assert!(Chord::decode("Alt+Mouse4").is_none());
        assert_eq!(visible_slots(&local[10]),3);
        super::super::assign(&mut local,10,2,Some(Input::Mouse4));
        super::super::assign(&mut local,1,1,Some(Input::Mouse4));
        assert_eq!(super::super::local_row(&local,Input::Mouse4),Some(1));
        assert_eq!(local[10][2],None);
        assert_eq!(bindings_from(&super::super::bindings_to_config(&local)),local);
        assign(&mut table,0,2,Some(mouse));
        assign(&mut table,6,1,Some(mouse));
        assert_eq!(registrations(&table).len(),keyboard);
        assert_eq!(side_row(&table,Input::Mouse4, |_| true),Some(6));
        assert_eq!(side_row(&table,Input::Mouse4, |i| i != 6),None);
        assert_eq!(from_config(&to_config(&table), &local),table);
        assign(&mut table,6,1,None);
        assert_eq!(side_row(&table,Input::Mouse4, |_| true),None);
        assert_eq!(super::super::local_row(&local,Input::Mouse4),Some(1));
        super::super::assign(&mut local,1,1,None);
        assert_eq!(super::super::local_row(&local,Input::Mouse4),None);
    }

    #[test]
    fn supported_keys_have_distinct_windows_codes() {
        let mut seen = std::collections::BTreeSet::new();
        for &(code, _, label) in KEYS {
            if code == KeyCode::F12 {
                assert_eq!(virtual_key(code), None);
            } else {
                assert!(seen.insert(virtual_key(code).expect(label)), "{label}");
            }
        }
        assert_eq!(virtual_key(KeyCode::Escape), None);
    }

    #[test]
    fn legacy_shortcuts_use_the_old_bindings_and_keep_repeat_rules() {
        let b = from_config(&Saved::new(), &default_bindings());
        let initial = registrations(&b);
        assert_eq!(initial.len(), 18);
        for (vk, action, repeat) in [
            (VK_Z, Action::Prev, false), (VK_X, Action::TogglePlay, false),
            (VK_C, Action::Next, false), (VK_UP, Action::VolumeUp, true),
            (VK_DOWN, Action::VolumeDown, true), (VK_LEFT, Action::Backward, true),
            (VK_RIGHT, Action::Forward, true), (VK_M, Action::ToggleMute, false),
        ] {
            let item = initial.iter().find(|h| h.key == vk).unwrap();
            assert_eq!(LISTED[item.binding / SLOTS].0, action);
            assert_eq!(item.repeat, repeat);
            assert!(item.allow_shift);
            assert_eq!(item.modifiers, DEFAULT_MODS);
        }
    }

    #[test]
    fn disabled_rows_release_both_slots_without_losing_their_keys() {
        let table = from_config(&Saved::new(), &default_bindings());
        let original = to_config(&table);
        let mut disabled = std::collections::BTreeSet::new();
        super::super::select_rows(&mut disabled, true, -1, false);
        let rows = super::super::selected_rows(&disabled, true);
        assert!(active_registrations(&table, true, |i| rows[i]).is_empty());
        super::super::select_rows(&mut disabled, true, 0, true);
        let rows = super::super::selected_rows(&disabled, true);
        assert!(active_registrations(&table, false, |i| rows[i]).is_empty());
        let only_play = active_registrations(&table, true, |i| rows[i]);
        assert_eq!(only_play.iter().map(|h| h.key).collect::<Vec<_>>(), [VK_K, VK_X]);
        super::super::select_rows(&mut disabled, true, -1, true);
        let rows = super::super::selected_rows(&disabled, true);
        assert_eq!(active_registrations(&table, true, |i| rows[i]).len(), 18);
        assert_eq!(to_config(&table), original);
    }

    #[test]
    fn previous_config_and_opt_out_roundtrip() {
        use yamusic_core::config::Config;
        let mut cfg: Config = serde_json::from_str(r#"{"hotkeys":{"play":["F8"]}}"#).unwrap();
        assert!(cfg.global_hotkeys);
        let b = from_config(&cfg.background_hotkeys, &bindings_from(&cfg.hotkeys));
        assert_eq!(b[0][0], Some(Chord::automatic(KeyCode::F8)));
        cfg.global_hotkeys = false;
        cfg.background_hotkeys = to_config(&b);
        cfg.hotkeys.clear();
        let cfg: Config = serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
        assert!(!cfg.global_hotkeys);
        assert_eq!(from_config(&cfg.background_hotkeys, &bindings_from(&cfg.hotkeys)), b);
    }

    #[test]
    fn independent_slots_roundtrip_clear_and_move_without_changing_local_keys() {
        let local = default_bindings();
        let mut table = from_config(&Saved::new(), &local);
        let single = Chord::from_input(KeyCode::F8, ModifiersState::empty()).unwrap();
        let alt = Chord::from_input(KeyCode::F8, ModifiersState::ALT).unwrap();
        assign(&mut table, 0, 0, Some(single));
        assign(&mut table, 0, 1, Some(alt));
        let requests = registrations(&table);
        assert_eq!((requests[0].key, requests[0].modifiers), (VK_F8, 0));
        assert_eq!((requests[1].key, requests[1].modifiers), (VK_F8, MOD_ALT));
        assert!(!requests[0].allow_shift && !requests[1].allow_shift);
        assert_eq!(to_config(&table)["play"], ["F8", "Alt+F8"]);
        assign(&mut table, 5, 1, Some(single));
        assert_eq!(table[0], [None, Some(alt)]);
        assert_eq!(table[5][1], Some(single));
        assign(&mut table, 0, 1, None);
        let saved = to_config(&table);
        assert_eq!(saved["play"], ["", ""]);
        assert_eq!(from_config(&saved, &local), table);
        assert_eq!(local[0], [Some(Input::Key(KeyCode::KeyK)), Some(Input::Key(KeyCode::KeyX))]);
    }

    #[test]
    fn exact_modifier_combinations_and_reserved_keys() {
        let none = ModifiersState::empty();
        for mask in 0..8 {
            let mut state = none;
            if mask & 1 != 0 { state |= ModifiersState::ALT; }
            if mask & 2 != 0 { state |= ModifiersState::CONTROL; }
            if mask & 4 != 0 { state |= ModifiersState::SHIFT; }
            let chord = Chord::from_input(KeyCode::KeyN, state).unwrap();
            assert_eq!(chord.mods, mask);
            assert!(!chord.automatic);
            assert_eq!(Chord::decode(&chord.encode()), Some(chord));
        }
        assert!(Chord::from_input(KeyCode::Delete, none).is_ok());
        assert!(Chord::from_input(KeyCode::Delete, ModifiersState::CONTROL | ModifiersState::ALT).is_err());
        assert!(Chord::from_input(KeyCode::F12, none).is_err());
        assert!(Chord::from_input(KeyCode::KeyQ, ModifiersState::SUPER).is_err());
        assert!(Chord::decode("Wrong+KeyQ").is_none());
        assert_eq!(Chord::decode("Shift+ArrowUp").unwrap().label(false), "Shift + ↑");
        assert_eq!(Chord::decode("Ctrl+NumpadAdd").unwrap().label(false), "Ctrl + Num +");
    }
}
