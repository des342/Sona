//! Глобальные команды Windows доставляются в скрытое окно трея на потоке Slint.
use super::{HWND, TRAY};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, MOD_SHIFT,
};

#[derive(Clone, Copy)]
pub struct Hotkey {
    /// Индекс назначения, уникальный даже для двух ячеек одного действия.
    pub binding: usize,
    pub modifiers: u32,
    pub allow_shift: bool,
    pub key: u16,
    pub repeat: bool,
}

#[derive(Default)]
pub struct Status {
    pub shifted: Vec<usize>,
    pub unavailable: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Registrations {
    last_id: i32,
    active: Vec<(i32, Hotkey, u32)>,
}

impl Registrations {
    pub(super) fn clear(&mut self, hwnd: HWND) {
        for (id, ..) in self.active.drain(..) {
            unsafe { UnregisterHotKey(hwnd, id); }
        }
    }

    fn replace(&mut self, hwnd: HWND, requested: &[Hotkey]) -> Status {
        self.clear(hwnd);
        let mut status = Status::default();
        for &hotkey in requested {
            // Новые ID защищают от отложенных WM_HOTKEY после переназначения.
            self.last_id = self.last_id % 0xbfff + 1;
            let flags = if hotkey.repeat { 0 } else { MOD_NOREPEAT };
            let register = |mods| unsafe {
                RegisterHotKey(hwnd, self.last_id, mods | flags, hotkey.key.into()) != 0
            };
            // Только исходным назначениям разрешён прежний запасной вариант.
            // Явно выбранные сочетания сохраняются как есть и имеют приоритет.
            let fallback = hotkey.modifiers | MOD_SHIFT;
            let mods = if register(hotkey.modifiers) {
                hotkey.modifiers
            } else if hotkey.allow_shift
                && !requested.iter().any(|h| h.key == hotkey.key && h.modifiers == fallback)
                && register(fallback)
            {
                status.shifted.push(hotkey.binding);
                fallback
            } else {
                status.unavailable.push(hotkey.binding);
                continue;
            };
            self.active.push((self.last_id, hotkey, mods));
        }
        status
    }

    fn resolve(&self, id: i32, chord: u32) -> Option<usize> {
        let modifiers = (chord & 0xffff) & !MOD_NOREPEAT;
        let key = (chord >> 16) as u16;
        self.active.iter().find_map(|(registered, hotkey, mods)| {
            (id == *registered && modifiers == *mods && key == hotkey.key).then_some(hotkey.binding)
        })
    }
}

/// Отказ в одной регистрации не влияет на остальные команды.
pub fn replace_hotkeys(requested: &[Hotkey]) -> Status {
    TRAY.with_borrow(|tray| match tray {
        Some(t) => t.hotkeys.borrow_mut().replace(t.hwnd, requested),
        None => Status {
            shifted: Vec::new(),
            unavailable: requested.iter().map(|hotkey| hotkey.binding).collect(),
        },
    })
}

pub fn hotkey_action(id: i32, chord: u32) -> Option<usize> {
    TRAY.with_borrow(|tray| tray.as_ref()?.hotkeys.borrow().resolve(id, chord))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_CONTROL, MOD_ALT, VK_F22, VK_F23, VK_F24};
    const MODIFIERS: u32 = MOD_CONTROL | MOD_ALT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, IsWindowVisible};

    struct HiddenWindow(HWND);

    impl HiddenWindow {
        fn new() -> Self {
            let hwnd = unsafe {
                CreateWindowExW(0, windows_sys::w!("STATIC"), null(), 0, 0, 0, 0, 0,
                    null_mut(), null_mut(), null_mut(), null())
            };
            assert!(!hwnd.is_null());
            assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
            Self(hwnd)
        }
    }

    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0); }
        }
    }

    #[test]
    fn exact_shortcuts_share_a_key_but_never_gain_modifiers() {
        let w = HiddenWindow::new();
        let mut keys = Registrations::default();
        let plain = Hotkey { binding: 0, key: VK_F22, modifiers: 0, repeat: false, allow_shift: false };
        let alt = Hotkey { binding: 1, modifiers: MOD_ALT, ..plain };
        let key = u32::from(VK_F22) << 16;
        let status = keys.replace(w.0, &[plain, alt]);
        assert!(status.unavailable.is_empty() && status.shifted.is_empty());
        assert_eq!(keys.resolve(keys.active[0].0, key), Some(0));
        assert_eq!(keys.resolve(keys.active[0].0, key | MOD_ALT), None);
        assert_eq!(keys.resolve(keys.active[1].0, key | MOD_ALT), Some(1));
        assert_eq!(keys.resolve(keys.active[1].0, key), None);
        std::thread::spawn(move || {
            let other = HiddenWindow::new();
            let mut keys = Registrations::default();
            let status = keys.replace(other.0, &[plain, alt]);
            assert_eq!(status.unavailable, [0, 1]);
            assert!(status.shifted.is_empty());
            let auto = Hotkey { allow_shift: true, ..alt };
            let explicit = Hotkey { binding: 2, modifiers: MOD_ALT | MOD_SHIFT, ..alt };
            let status = keys.replace(other.0, &[auto, explicit]);
            assert_eq!(status.unavailable, [1]);
            assert!(status.shifted.is_empty());
            assert_eq!(keys.resolve(keys.active[0].0, key | MOD_ALT | MOD_SHIFT), Some(2));
            keys.clear(other.0);
        }).join().unwrap();
        keys.clear(w.0);
    }

    #[test]
    fn hidden_window_handles_conflict_rebind_and_release() {
        let window = HiddenWindow::new();
        let hwnd = window.0;
        let mut keys = Registrations::default();
        let first = Hotkey { binding: 2, modifiers: MODIFIERS, allow_shift: true, key: VK_F23, repeat: true };
        let other = Hotkey { binding: 3, modifiers: MODIFIERS, allow_shift: true, key: VK_F24, repeat: false };
        assert!(keys.replace(hwnd, &[first]).unavailable.is_empty());
        // В другом потоке одно сочетание занято, второе должно работать.
        std::thread::spawn(move || {
            let window = HiddenWindow::new();
            let mut keys = Registrations::default();
            let status = keys.replace(window.0, &[first, other]);
            assert_eq!(status.shifted, [first.binding]);
            assert!(status.unavailable.is_empty());
            assert_eq!(keys.active.len(), 2);
            let base = (u32::from(first.key) << 16) | MODIFIERS;
            assert_eq!(keys.resolve(keys.active[0].0, base), None);
            assert_eq!(keys.resolve(keys.active[0].0, base | MOD_SHIFT), Some(first.binding));
            // Оба варианта уже заняты. Третье окно не должно перехватить ни один.
            std::thread::spawn(move || {
                let third = HiddenWindow::new();
                let mut registrations = Registrations::default();
                let status = registrations.replace(third.0, &[first]);
                assert_eq!(status.unavailable, [first.binding]);
                assert!(registrations.active.is_empty());
            }).join().unwrap();
            let id = keys.active[1].0;
            let chord = (u32::from(other.key) << 16) | MODIFIERS;
            assert_eq!(keys.resolve(id, chord), Some(other.binding));
            assert_eq!(keys.resolve(id, chord & !MOD_ALT), None);
            assert_eq!(keys.resolve(id, chord & !MODIFIERS), None);
            assert_eq!(keys.resolve(id, chord ^ (1 << 16)), None);
            keys.clear(window.0);
            assert_eq!(keys.resolve(id, chord), None);
        }).join().unwrap();
        let old_id = keys.active[0].0;
        let chord = (u32::from(first.key) << 16) | MODIFIERS;
        assert!(keys.replace(hwnd, &[Hotkey { binding: 4, ..first }, other]).unavailable.is_empty());
        assert_eq!(keys.resolve(old_id, chord), None);
        assert_eq!(keys.resolve(keys.active[0].0, chord), Some(4));
        keys.replace(hwnd, &[]);
        let second = HiddenWindow::new();
        assert!(keys.replace(second.0, &[first, other]).unavailable.is_empty());
        keys.clear(second.0);
    }
}
