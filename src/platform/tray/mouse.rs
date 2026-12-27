//! Raw Input доставляет сообщения мыши скрытому окну. Нужны только две боковые кнопки.
use super::{emit, Event, TRAY};
use std::cell::Cell;
use std::ptr::null_mut;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::UI::Input::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN};

thread_local! {
    static PREVIOUS: Cell<Option<RAWINPUTDEVICE>> = const { Cell::new(None) };
}

fn previous() -> Option<RAWINPUTDEVICE> {
    unsafe {
        let size = size_of::<RAWINPUTDEVICE>() as u32;
        let mut count = 0;
        if GetRegisteredRawInputDevices(null_mut(), &mut count, size) == u32::MAX { return None; }
        let mut devices: Vec<RAWINPUTDEVICE> = vec![zeroed(); count as usize];
        if count > 0 && GetRegisteredRawInputDevices(devices.as_mut_ptr(), &mut count, size) == u32::MAX { return None; }
        devices.into_iter().find(|d| d.usUsagePage == 1 && d.usUsage == 2)
            .or(Some(RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_REMOVE, hwndTarget: null_mut() }))
    }
}

pub fn side_buttons(on: bool) -> bool {
    let hwnd = TRAY.with_borrow(|t| t.as_ref().map(|t|t.hwnd));
    register_target(on, hwnd)
}

fn register_target(on: bool, hwnd: Option<windows_sys::Win32::Foundation::HWND>) -> bool {
    if on == PREVIOUS.get().is_some() { return true; }
    let register = |d: &RAWINPUTDEVICE| unsafe { RegisterRawInputDevices(d, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 };
    if on {
        let Some(hwnd) = hwnd else { return false };
        let Some(old) = previous() else { return false };
        if !register(&RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd }) {
            return false;
        }
        PREVIOUS.set(Some(old));
    } else if let Some(old) = PREVIOUS.get() {
        if !register(&old) { return false; }
        PREVIOUS.set(None);
    }
    true
}

fn buttons(flags: u32) -> [bool;2] {
    [flags & RI_MOUSE_BUTTON_4_DOWN != 0, flags & RI_MOUSE_BUTTON_5_DOWN != 0]
}

pub(super) fn input(lp: isize) {
    if PREVIOUS.get().is_none() { return; }
    unsafe {
        let mut data: RAWINPUT = zeroed();
        let mut bytes = size_of::<RAWINPUT>() as u32;
        let n = GetRawInputData(lp as _, RID_INPUT, (&mut data as *mut RAWINPUT).cast(), &mut bytes, size_of::<RAWINPUTHEADER>() as u32);
        if n == u32::MAX || data.header.dwType != RIM_TYPEMOUSE { return; }
        let flags = data.data.mouse.Anonymous.Anonymous.usButtonFlags;
        if flags == 0 { return; }
        for (i,pressed) in buttons(flags as u32).into_iter().enumerate() {
            if pressed { emit(Event::Side(i)); }
        }
    }
}

#[test]
fn filters_only_side_down_events() {
    assert_eq!(buttons(0x0001 | 0x0080 | 0x0200 | 0x0400), [false,false]);
    assert_eq!(buttons(RI_MOUSE_BUTTON_4_DOWN), [true,false]);
    assert_eq!(buttons(RI_MOUSE_BUTTON_5_DOWN), [false,true]);
}

#[test]
fn raw_mouse_registration_restores_previous_target() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};
    let old = previous().unwrap();
    let hwnd = unsafe {
        CreateWindowExW(0, windows_sys::w!("STATIC"), std::ptr::null(), 0, 0, 0, 0, 0,
            null_mut(), null_mut(), null_mut(), std::ptr::null())
    };
    assert!(!hwnd.is_null());
    assert!(register_target(true, Some(hwnd)));
    let registered = previous().unwrap();
    assert_eq!(registered.hwndTarget, hwnd);
    assert_ne!(registered.dwFlags & RIDEV_INPUTSINK, 0);
    assert!(register_target(true, Some(hwnd)));
    assert!(register_target(false, None));
    let after = previous().unwrap();
    assert_eq!((after.hwndTarget, after.dwFlags), (old.hwndTarget, old.dwFlags));
    unsafe { DestroyWindow(hwnd); }
}
