//! Настройки ресурсов, интерфейса и игровых функций.
use super::App;
use yamusic_core::config::Performance;

fn cycle(values: &[u32], old: u32, direction: i32) -> u32 {
    let n = values.len();
    let i = values.iter().position(|v| *v == old).unwrap_or(0);
    values[if direction < 0 { (i+n-1)%n } else { (i+1)%n }]
}

pub fn change(p: &mut Performance, action: &str, step: i32) {
    let d = step.signum();
    let next = |old: u8| (i32::from(old)+d).rem_euclid(4) as u8;
    match action {
        "ahead" => p.ahead = (i32::from(p.ahead)+d).clamp(0,8) as u8,
        "cache" => p.cache_mb = cycle(&[0,128,256,512,1024,2048,4096],p.cache_mb,d),
        "game" => p.game = !p.game,
        "hud" => p.overlay = !p.overlay,
        "notices" => p.notifications = !p.notifications,
        "hud-corner" => p.overlay_corner = (i32::from(p.overlay_corner)+d).rem_euclid(5) as u8,
        "notice-corner" => p.notice_corner = next(p.notice_corner),
        "opacity" => p.opacity = (i32::from(p.opacity)+5*d).clamp(25,100) as u8,
        "fps" => p.fps = cycle(&[0,15,30,45,60,90,120],p.fps.into(),d) as u16,
        "trim" => p.trim_tray = !p.trim_tray,
        "minimal" => p.minimal = !p.minimal,
        _ => {}
    }
}

pub fn usage(app: &App) {
    let used = yamusic_core::audio::cache::used_bytes();
    let text = if used == 0 { "0 МБ".to_owned() } else if used < 1048576 { "Меньше 1 МБ".to_owned() }
        else { format!("{:.1} МБ",used as f64/1048576.0) };
    if app.get_cache_usage().as_str() != text { app.set_cache_usage(text.into()); }
}

pub fn show(app: &App, p: &Performance) {
    app.set_preload(p.ahead.into());
    app.set_cache_mb(p.cache_mb as i32);
    app.set_gaming(p.game);
    app.set_hud(p.overlay);
    app.set_notices(p.notifications);
    app.set_hud_corner(p.overlay_corner.into());
    app.set_notice_corner(p.notice_corner.into());
    app.set_floating_alpha(p.opacity.into());
    app.set_trim_tray(p.trim_tray);
    app.set_minimal(p.minimal);
    app.set_fps_limit(p.fps.into());
    app.set_fps_active(p.effective_fps().into());
    usage(app);
}
