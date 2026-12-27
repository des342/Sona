//! Два обычных неактивируемых окна Windows. Уведомление прозрачно для указателя.
use super::{sys::wide, tray::{emit, Event}};
use std::{cell::{Cell, RefCell}, mem::{size_of, zeroed}, ptr::{null, null_mut}, time::Duration};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM, POINT},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
        WindowsAndMessaging::*},
};
use yamusic_core::config::Performance;

const H: i32 = 84;
const W: i32 = 422;
const NOTE: i32 = 328;
const ART: usize = 88;
const ACCENT: u32 = 0x4a30fa;
const BRIGHT: u32 = 0xfaf8f8;
const DARK: u32 = 0x181415;

#[derive(Default)]
struct Song {
    id: String,
    title: String,
    artists: String,
    playing: bool,
    pixels: Vec<u8>,
}

struct Hud {
    foreground: HWND,
    panel: HWND,
    toast: HWND,
    cfg: Performance,
    song: Song,
    waiting: bool,
    timer: slint::Timer,
}

impl Default for Hud {
    fn default() -> Self {
        Self { foreground: null_mut(), panel: null_mut(), toast: null_mut(), cfg: Performance::default(),
            song: Song::default(), waiting: false, timer: slint::Timer::default() }
    }
}

thread_local! { static HUD: RefCell<Hud> = RefCell::new(Hud::default()); }

fn artwork(img: &slint::Image) -> Vec<u8> {
    let Some(pixels) = img.to_rgba8() else { return Vec::new() };
    let (w,h) = (pixels.width() as usize,pixels.height() as usize);
    let span = w.min(h);
    if span == 0 { return Vec::new(); }
    let mut out = Vec::with_capacity(ART*ART*4);
    for y in 0..ART {
        for x in 0..ART {
            let i = ((h-span)/2 + y*span/ART)*w + (w-span)/2 + x*span/ART;
            let p = pixels.as_slice()[i];
            out.extend_from_slice(&[p.b,p.g,p.r,255]);
        }
    }
    out
}

fn location(r: RECT, corner: u8, width: i32, height: i32, gap: i32, stacked: bool) -> (i32,i32) {
    let top = gap + if stacked {height + gap/2} else {0};
    (if corner%2 == 0 {r.left+gap} else {r.right-gap-width},
     if corner<2 {r.top+top} else {r.bottom-top-height})
}

unsafe fn create(notice: bool) -> HWND {
    let class = wide("SonaFloatingControls");
    let inst = GetModuleHandleW(null());
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(null_mut(),IDC_ARROW);
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE
        | if notice { WS_EX_TRANSPARENT } else { 0 };
    CreateWindowExW(ex,class.as_ptr(),wide("Sona").as_ptr(),WS_POPUP,0,0,0,0,null_mut(),null_mut(),inst,null())
}

// Виртуальный рабочий стол может иметь отрицательное начало координат.
// При отключении монитора панель должна остаться доступна для перемещения.
fn fit(work: RECT, [x, y]: [i32; 2], w: i32, h: i32) -> [i32; 2] {
    [x.clamp(work.left, (work.right - w).max(work.left)),
     y.clamp(work.top, (work.bottom - h).max(work.top))]
}

fn custom_position(work: RECT, saved: Option<[i32; 2]>, w: i32, h: i32) -> [i32; 2] {
    let center = [work.left + (work.right - work.left - w) / 2,
                  work.top + (work.bottom - work.top - h) / 2];
    fit(work, saved.unwrap_or(center), w, h)
}

fn avoid_panel(work: RECT, [x, y]: [i32; 2], w: i32, h: i32, panel: RECT, gap: i32) -> [i32; 2] {
    if x + w <= panel.left || x >= panel.right || y + h <= panel.top || y >= panel.bottom {
        return [x, y];
    }
    let above = panel.top - gap - h;
    let below = panel.bottom + gap;
    if below + h <= work.bottom && (above < work.top || y <= panel.top) {
        [x, below]
    } else if above >= work.top {
        [x, above]
    } else if panel.right + gap + w <= work.right {
        [panel.right + gap, y]
    } else {
        fit(work, [panel.left - gap - w, y], w, h)
    }
}

unsafe fn place(hwnd: &mut HWND, cfg: &Performance, notice: bool, panel: HWND) {
    if hwnd.is_null() { *hwnd = create(notice); }
    let hwnd = *hwnd;
    if hwnd.is_null() { return; }
    let foreground = GetForegroundWindow();
    let custom = !notice && cfg.overlay_corner == 4;
    if !notice && DRAG.get().is_some() { return; }
    let mon = match (custom, cfg.overlay_pos) {
        (true, Some([x, y])) => MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST),
        _ => MonitorFromWindow(foreground, MONITOR_DEFAULTTOPRIMARY),
    };
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon,&mut info) == 0 { return; }
    let (mut dx, mut dy) = (0, 0);
    if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
        dx = GetDpiForWindow(foreground);
    }
    let dpi = (dx as i32).clamp(96,288);
    let scale = |v:i32| v*dpi/96;
    let (w,h) = (scale(if notice {NOTE} else {W}),scale(H));
    let corner = if notice {cfg.notice_corner} else {cfg.overlay_corner};
    let [x, y] = if custom {
        custom_position(info.rcWork, cfg.overlay_pos, w, h)
    } else {
        let (x, y) = location(info.rcWork, corner, w, h, scale(18), false);
        let mut occupied: RECT = zeroed();
        if notice && cfg.overlay && !panel.is_null() && GetWindowRect(panel, &mut occupied) != 0 {
            avoid_panel(info.rcWork, [x, y], w, h, occupied, scale(9))
        } else { [x, y] }
    };
    let radius = scale(26);
    let region = CreateRoundRectRgn(0,0,w+1,h+1,radius,radius);
    if !region.is_null() && SetWindowRgn(hwnd,region,0) == 0 { DeleteObject(region); }
    SetLayeredWindowAttributes(hwnd,0,(cfg.opacity as u32*255/100) as u8,LWA_ALPHA);
    SetWindowPos(hwnd,HWND_TOPMOST,x,y,w,h,SWP_NOACTIVATE|SWP_SHOWWINDOW);
    InvalidateRect(hwnd,null(),0);
}

impl Hud {
    fn dismiss(&mut self) {
        self.timer.stop();
        if !self.toast.is_null() { unsafe { ShowWindow(self.toast, SW_HIDE); } }
    }

    fn visibility(&mut self) {
        unsafe {
            self.foreground = GetForegroundWindow();
            if self.cfg.overlay && !self.song.id.is_empty() {
                place(&mut self.panel,&self.cfg,false,null_mut());
            } else if !self.panel.is_null() {
                ShowWindow(self.panel,SW_HIDE);
            }
            if !self.cfg.notifications || self.song.id.is_empty() {
                self.dismiss();
            } else if self.timer.running() {
                place(&mut self.toast,&self.cfg,true,self.panel);
            }
        }
    }

    fn invalidate(&self) {
        for hwnd in [self.panel,self.toast] {
            if !hwnd.is_null() { unsafe { InvalidateRect(hwnd,null(),0); } }
        }
    }
}

// Переносим окно вслед за активным приложением, не перерисовывая
// неподвижную панель и не активируя её при переключении окон.
pub fn follow_foreground() {
    HUD.with_borrow_mut(|h| {
        if h.song.id.is_empty() || !(h.cfg.overlay || h.timer.running()) { return; }
        let current = unsafe { GetForegroundWindow() };
        if !current.is_null() && current != h.foreground { h.visibility(); }
    });
}

pub fn settings(cfg: &Performance) {
    HUD.with_borrow_mut(|h| {
        h.cfg = cfg.clone();
        h.waiting = false;
        if !cfg.overlay && !cfg.notifications { h.song = Song::default(); }
        h.visibility();
    });
}

pub fn hide() {
    HUD.with_borrow_mut(|h| {
        if h.song.id.is_empty() { return; }
        h.song = Song::default();
        h.waiting = false;
        h.visibility();
    });
}

pub fn shutdown() {
    HUD.with_borrow_mut(|h| {
        h.timer.stop();
        unsafe {
            if !h.panel.is_null() { DestroyWindow(h.panel); }
            if !h.toast.is_null() { DestroyWindow(h.toast); }
        }
        *h = Hud::default();
    });
}

pub fn cover(id: &str, img: &slint::Image) {
    HUD.with_borrow_mut(|h| {
        if id == h.song.id && !id.is_empty() {
            h.song.pixels = artwork(img);
            h.invalidate();
        }
    });
}

pub fn update(id: &str, title: &str, artists: &str, playing: bool, cover: slint::Image) {
    HUD.with_borrow_mut(|h| {
        if h.song.id != id {
            h.dismiss();
            h.song = Song { id: id.into(),title: title.into(),artists: artists.into(),playing,pixels: artwork(&cover) };
            h.waiting = h.cfg.notifications;
            h.visibility();
        } else if h.song.playing != playing {
            h.song.playing = playing;
            h.invalidate();
        }
        if playing && h.waiting {
            h.waiting = false;
            unsafe { place(&mut h.toast,&h.cfg,true,h.panel); }
            h.timer.start(slint::TimerMode::SingleShot,Duration::from_secs(4),|| {
                HUD.with_borrow_mut(|h| {
                    if !h.toast.is_null() { unsafe {ShowWindow(h.toast,SW_HIDE);} }
                })
            });
        }
    });
}

unsafe fn fill(dc: HDC, area: RECT, color: u32) {
    let b = CreateSolidBrush(color);
    FillRect(dc,&area,b);
    DeleteObject(b);
}

unsafe fn text(dc: HDC, mut rect: RECT, size: i32, weight: i32, color: u32, label: &str, centered: bool) {
    let font = CreateFontW(-size,0,0,0,weight,0,0,0,DEFAULT_CHARSET as u32,0,0,
        ANTIALIASED_QUALITY as u32,0,windows_sys::w!("Segoe UI"));
    let old = SelectObject(dc,font);
    SetTextColor(dc,color);
    SetBkMode(dc,TRANSPARENT as i32);
    let flags = DT_NOPREFIX|DT_SINGLELINE|DT_VCENTER|DT_END_ELLIPSIS|if centered { DT_CENTER } else { DT_LEFT };
    DrawTextW(dc,wide(label).as_ptr(),-1,&mut rect,flags);
    SelectObject(dc,old);
    DeleteObject(font);
}

unsafe fn disk(dc: HDC, rect: RECT, color: u32) {
    let brush = CreateSolidBrush(color);
    let old = SelectObject(dc,brush);
    let pen = SelectObject(dc,GetStockObject(NULL_PEN));
    Ellipse(dc,rect.left,rect.top,rect.right,rect.bottom);
    SelectObject(dc,pen);
    SelectObject(dc,old);
    DeleteObject(brush);
}

unsafe fn paint(dc:HDC, height:i32, song:&Song, notice:bool) {
    let s = |v:i32| (v*height+H/2)/H;
    let rect = |x,y,w,h| RECT{left:s(x),top:s(y),right:s(x+w),bottom:s(y+h)};
    let width = if notice {NOTE} else {W};
    fill(dc,rect(0,0,width,H),DARK);
    fill(dc,rect(0,25,3,34),ACCENT);
    let area = rect(12,12,60,60);
    let clip = CreateRoundRectRgn(area.left,area.top,area.right+1,area.bottom+1,s(14),s(14));
    SelectClipRgn(dc,clip);
    if song.pixels.len() == ART*ART*4 {
        let mut data: BITMAPINFO = zeroed();
        let header = &mut data.bmiHeader;
        header.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        header.biWidth = ART as i32;
        header.biHeight = -(ART as i32);
        header.biPlanes = 1;
        header.biBitCount = 32;
        SetStretchBltMode(dc,HALFTONE);
        StretchDIBits(dc,s(12),s(12),s(60),s(60),0,0,ART as i32,ART as i32,
            song.pixels.as_ptr().cast(),&data,DIB_RGB_COLORS,SRCCOPY);
    } else {
        fill(dc,area,0x30292f);
        text(dc,area,s(25),800,ACCENT,"♪",true);
    }
    SelectClipRgn(dc,null_mut());
    DeleteObject(clip);
    let space = if notice {229} else {177};
    text(dc,rect(85,10,space,16),s(11),700,ACCENT,if notice {"СЕЙЧАС ИГРАЕТ"} else if song.playing {"SONA   /   ИГРАЕТ"} else {"SONA   /   ПАУЗА"},false);
    text(dc,rect(85,26,space,24),s(17),700,BRIGHT,&song.title,false);
    text(dc,rect(85,50,space,21),s(14),400,0xb7afb5,&song.artists,false);
    if notice {return;}
    disk(dc,rect(304,22,40,40),ACCENT);
    let triangle = |x:i32,dir:i32,color:u32| {
        let points=[POINT{x:s(x-5*dir),y:s(34)},POINT{x:s(x+7*dir),y:s(42)},POINT{x:s(x-5*dir),y:s(50)}];
        let b=CreateSolidBrush(color);
        let old=SelectObject(dc,b);
        let pen=SelectObject(dc,GetStockObject(NULL_PEN));
        Polygon(dc,points.as_ptr(),3);
        SelectObject(dc,pen);
        SelectObject(dc,old);
        DeleteObject(b);
    };
    triangle(285,-1,BRIGHT);
    fill(dc,rect(276,34,3,16),BRIGHT);
    triangle(363,1,BRIGHT);
    fill(dc,rect(369,34,3,16),BRIGHT);
    if song.playing {
        fill(dc,rect(318,34,4,16),BRIGHT);
        fill(dc,rect(326,34,4,16),BRIGHT);
    } else { triangle(325,1,BRIGHT); }
    text(dc,rect(387,0,30,30),s(19),400,0xb7afb5,"×",true);
}

fn action(x:i32, y:i32) -> Option<Event> {
    if x>=387 && y<32 {return Some(Event::HideOverlay);}
    if !(19..=65).contains(&y) {return None;}
    match x {
        264..=302 => Some(Event::Prev),
        303..=345 => Some(Event::PlayPause),
        346..=384 => Some(Event::Next),
        _ => None,
    }
}

// Панель не забирает фокус у игры. У фонового окна захват указателя за его
// границами ограничен, поэтому только на время перетаскивания работает таймер.
const DRAG_TIMER: usize = 1;

#[derive(Clone, Copy)]
struct Drag {
    window: HWND,
    cursor: POINT,
    origin: [i32; 2],
    moved: bool,
}

impl Drag {
    fn target(&mut self, cursor: POINT) -> Option<[i32; 2]> {
        let dx = cursor.x - self.cursor.x;
        let dy = cursor.y - self.cursor.y;
        self.moved |= dx.abs() >= 3 || dy.abs() >= 3;
        self.moved.then_some([self.origin[0] + dx, self.origin[1] + dy])
    }
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
    static PRESSED: Cell<Option<Event>> = const { Cell::new(None) };
}

unsafe fn begin_drag(hwnd: HWND, cursor: POINT) {
    let mut area: RECT = zeroed();
    if GetWindowRect(hwnd, &mut area) == 0 || SetTimer(hwnd, DRAG_TIMER, 16, None) == 0 { return; }
    DRAG.set(Some(Drag { window: hwnd, cursor, origin: [area.left, area.top], moved: false }));
}

unsafe fn cancel_drag(hwnd: HWND) {
    if DRAG.get().is_some_and(|d| d.window == hwnd) {
        KillTimer(hwnd, DRAG_TIMER);
        DRAG.set(None);
    }
}

unsafe fn drag_to(hwnd: HWND, cursor: POINT, finish: bool) -> Option<[i32; 2]> {
    let mut drag = DRAG.get().filter(|d| d.window == hwnd)?;
    let target = drag.target(cursor);
    if finish { cancel_drag(hwnd); } else { DRAG.set(Some(drag)); }
    let [x, y] = target?;
    if SetWindowPos(hwnd, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) == 0 {
        return None;
    }
    finish.then_some([x, y])
}

unsafe fn pointer_step(hwnd: HWND, released: bool) {
    let mut point: POINT = zeroed();
    if GetCursorPos(&mut point) == 0 { cancel_drag(hwnd); return; }
    let primary = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
    let finish = released || GetAsyncKeyState(primary as i32) >= 0;
    if let Some(position) = drag_to(hwnd, point, finish) {
        emit(Event::MoveOverlay(position));
    }
}

unsafe fn control_at(hwnd: HWND, lp: LPARAM) -> Option<Event> {
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    let scale = |v: i32| v * H / r.bottom.max(1);
    action(scale(lp as i16 as i32), scale((lp >> 16) as i16 as i32))
}

unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
        WM_ERASEBKGND => 1,
        WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
            let mut cursor: POINT = zeroed();
            GetCursorPos(&mut cursor);
            ScreenToClient(hwnd, &mut cursor);
            let xy = (cursor.x as u16 as isize) | ((cursor.y as u16 as isize) << 16);
            let icon = if control_at(hwnd, xy).is_some() { IDC_HAND } else { IDC_SIZEALL };
            SetCursor(LoadCursorW(null_mut(), icon));
            1
        }
        WM_LBUTTONDOWN => {
            let button = control_at(hwnd,lp);
            PRESSED.set(button);
            let mut cursor: POINT = zeroed();
            if button.is_none() && GetCursorPos(&mut cursor) != 0 { begin_drag(hwnd, cursor); }
            0
        }
        WM_TIMER if wp == DRAG_TIMER => {
            pointer_step(hwnd, false);
            0
        }
        WM_LBUTTONUP => {
            if DRAG.get().is_some() {
                pointer_step(hwnd, true);
            } else if let Some(e) = PRESSED.take() {
                if control_at(hwnd, lp) == Some(e) { emit(e); }
            }
            0
        }
        WM_CANCELMODE | WM_DESTROY | WM_SHOWWINDOW if msg != WM_SHOWWINDOW || wp == 0 => {
            cancel_drag(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT=zeroed();
            let dc=BeginPaint(hwnd,&mut ps);
            let mut r: RECT=zeroed();
            GetClientRect(hwnd,&mut r);
            let _=HUD.try_with(|cell| {
                if let Ok(h)=cell.try_borrow() {
                    let back=CreateCompatibleDC(dc);
                    let bitmap=CreateCompatibleBitmap(dc,r.right,r.bottom);
                    let old=SelectObject(back,bitmap);
                    paint(back,r.bottom,&h.song,h.toast==hwnd);
                    BitBlt(dc,0,0,r.right,r.bottom,back,0,0,SRCCOPY);
                    SelectObject(back,old);
                    DeleteObject(bitmap);
                    DeleteDC(back);
                }
            });
            EndPaint(hwnd,&ps);
            0
        }
        _ => DefWindowProcW(hwnd,msg,wp,lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_position_survives_reload_and_missing_monitor() {
        let left = RECT { left: -1920, top: -90, right: 0, bottom: 950 };
        let main = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let cfg = Performance { overlay_corner: 4, overlay_pos: Some([-900, 520]), ..Default::default() };
        let mut cfg: Performance = serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        cfg.normalize();
        assert_eq!(cfg.overlay_corner, 4);
        assert_eq!(custom_position(left, cfg.overlay_pos, W, H), [-900, 520]);
        assert_eq!(custom_position(main, cfg.overlay_pos, W, H), [0, 520]);
        assert_eq!(custom_position(main, Some([5000,2000]), W, H), [1498, 956]);
        assert_eq!(custom_position(main, None, W, H), [749, 478]);
        let panel = RECT { left: 1400, top: 45, right: 1822, bottom: 129 };
        assert_eq!(avoid_panel(main, [1574, 18], NOTE, H, panel, 9), [1574, 138]);
        assert_eq!(avoid_panel(main, [1574, 938], NOTE, H, panel, 9), [1574, 938]);
    }

    #[test]
    fn dragging_a_hidden_native_window_commits_once_without_activating() {
        unsafe {
            let hwnd = create(false);
            assert!(!hwnd.is_null());
            assert_ne!(SetWindowPos(hwnd, null_mut(), 100, 100, W, H, SWP_NOZORDER|SWP_NOACTIVATE), 0);
            let mut start: RECT = zeroed();
            assert_ne!(GetWindowRect(hwnd, &mut start), 0);
            // Проверяем раздельные области перетаскивания и управления.
            assert!(control_at(hwnd, 44 | (40 << 16)).is_none());
            assert!(control_at(hwnd, 324 | (42 << 16)) == Some(Event::PlayPause));
            begin_drag(hwnd, POINT { x: 144, y: 140 });
            assert!(DRAG.get().is_some());
            assert!(drag_to(hwnd, POINT { x: 145, y: 141 }, true).is_none());
            assert!(DRAG.get().is_none());
            begin_drag(hwnd, POINT { x: 144, y: 140 });
            assert!(drag_to(hwnd, POINT { x: 200, y: 180 }, false).is_none());
            let mut live: RECT = zeroed();
            assert_ne!(GetWindowRect(hwnd, &mut live), 0);
            assert_eq!((live.left, live.top), (start.left + 56, start.top + 40));
            let end = POINT { x: 400, y: 352 };
            assert_eq!(drag_to(hwnd, end, true), Some([start.left + 256, start.top + 212]));
            assert!(drag_to(hwnd, end, true).is_none());
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert_ne!(GetForegroundWindow(), hwnd);
            assert_ne!(DestroyWindow(hwnd), 0);
        }
    }

    #[test]
    fn positions_and_button_targets() {
        let r=RECT {left:-1920,top:0,right:0,bottom:1040};
        assert_eq!(location(r,0,W,H,18,false),(-1902,18));
        assert_eq!(location(r,3,W,H,18,false),(-440,938));
        assert_eq!(location(r,3,NOTE,H,18,true),(-346,845));
        for (x,y,want) in [(284,42,Event::Prev),(324,42,Event::PlayPause),(364,42,Event::Next),(400,15,Event::HideOverlay)] {
            assert!(action(x,y)==Some(want));
        }
        assert!(action(66,12).is_none());
    }

    #[test]
    fn windows_are_nonactivating_and_notification_is_transparent_to_clicks() {
        unsafe {
            let foreground=GetForegroundWindow();
            for notice in [false,true] {
                let hwnd=create(notice);
                assert!(!hwnd.is_null());
                let flags=GetWindowLongPtrW(hwnd,GWL_EXSTYLE) as u32;
                assert_eq!(flags & WS_EX_TRANSPARENT != 0,notice);
                assert_ne!(flags & WS_EX_TOPMOST,0);
                assert_ne!(flags & WS_EX_NOACTIVATE,0);
                assert_eq!(SendMessageW(hwnd,WM_MOUSEACTIVATE,0,0),MA_NOACTIVATE as isize);
                assert_eq!(IsWindowVisible(hwnd),0);
                assert_ne!(DestroyWindow(hwnd),0);
            }
            assert_eq!(foreground,GetForegroundWindow());
        }
    }

    #[test]
    fn renders_cover_text_and_transport_without_an_account() {
        let song = Song { id:"test".into(), title:"Тестовый трек".into(), artists:"Sona".into(),
            playing:true, pixels:(0..ART*ART).flat_map(|i| [90, (i/ART) as u8, 105+(i%ART) as u8,255]).collect() };
        for notice in [false,true] {
            let w=if notice {NOTE} else {W};
            unsafe {
                let dc=CreateCompatibleDC(null_mut());
                let mut info:BITMAPINFO=zeroed();
                info.bmiHeader.biSize=size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth=w;
                info.bmiHeader.biHeight=-H;
                info.bmiHeader.biPlanes=1;
                info.bmiHeader.biBitCount=32;
                let mut bits=null_mut();
                let bmp=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);
                assert!(!bmp.is_null() && !bits.is_null());
                let previous=SelectObject(dc,bmp);
                paint(dc,H,&song,notice);
                GdiFlush();
                let rgb: Vec<u8>=std::slice::from_raw_parts(bits.cast::<u8>(),(w*H*4) as usize)
                    .chunks_exact(4).flat_map(|p| [p[2],p[1],p[0]]).collect();
                SelectObject(dc,previous);
                DeleteObject(bmp);
                DeleteDC(dc);
                assert!(rgb.chunks_exact(3).any(|p|p==[250,48,74]));
                assert!(rgb.chunks_exact(3).any(|p|p[0]>95 && p[0]<198 && p[2]==90));
                if let Some(dir) = std::env::var_os("SONA_SNAPSHOTS") {
                    let path=std::path::PathBuf::from(dir).join(if notice {"notice.png"}else{"overlay.png"});
                    image::save_buffer(path,&rgb,w as u32,H as u32,image::ColorType::Rgb8).unwrap();
                }
            }
        }
    }
}
