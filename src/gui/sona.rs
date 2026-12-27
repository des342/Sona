//! Sona Native — local UI preferences. This module does not handle session tokens.
use super::{App, Ctx, Theme};
use slint::ComponentHandle;

thread_local! {
    static PREVIOUS_SIZE: std::cell::Cell<Option<(slint::PhysicalSize,bool)>> = const { std::cell::Cell::new(None) };
}

pub(super) fn set(ctx:&Ctx, key:&str) -> bool {
    if key == "size" {
        let ui = ctx.ui();
        let window = ui.window();
        let app = ui.global::<App>();
        app.set_sona_colors(false);
        PREVIOUS_SIZE.with(|previous| {
            if let Some((size,max)) = previous.take() {
                window.set_size(size);
                if max {window.set_maximized(true);}
                app.set_sona_small(false);
            } else {
                previous.set(Some((window.size(),app.get_maximized())));
                if app.get_maximized() {window.set_maximized(false);}
                window.set_size(slint::LogicalSize::new(988.0,660.0));
                app.set_sona_small(true);
            }
        });
        return true;
    }
    let Some((name, val))=key.split_once(':') else {return false;};
    if !matches!(name, "palette"|"accent"|"corners"|"window-dim") {return false;}
    let Ok(value)=val.parse::<u8>() else{return true;};
    let ui=ctx.ui();
    let t=ui.global::<Theme>();
    let mut st=ctx.st.borrow_mut();
    let cfg=&mut st.cfg;
    match name {
        "window-dim" if value <= 100 => {
            t.set_window_dim(value as i32);
            if cfg.sona_window_dim == value { return true; }
            cfg.sona_window_dim = value;
        }
        "palette" if value<=6=>{
            cfg.sona_palette=value;
            cfg.sona_accent=0;
            t.set_palette(value as i32);
            t.set_accent_choice(0);
        }
        "accent" if value<=9=>{
            cfg.sona_accent=value;
            t.set_accent_choice(value as i32);
        }
        "corners" if value<=2=>{
            cfg.sona_corners=value;
            t.set_corner_mode(value as i32);
        }
        _=>return true
    }
    cfg.save();
    true
}

pub(super) fn restore(t:&Theme, config:&yamusic_core::config::Config){
    t.set_window_dim(config.sona_window_dim.min(100) as i32);
    t.set_palette(config.sona_palette.min(6) as i32);
    t.set_accent_choice(config.sona_accent.min(9) as i32);
    t.set_corner_mode(config.sona_corners.min(2) as i32);
}

pub(super) fn end_demo(app:&App){
    yamusic_core::audition::stop();
    app.set_demo_playing(false);
}

pub(super) fn demo(app:&App){
    match yamusic_core::audition::toggle(){
        Ok(playing)=>{app.set_demo_playing(playing);app.set_demo_error(false);}
        Err(_)=>{app.set_demo_playing(false);app.set_demo_error(true);}
    }
}

pub(super) fn tick(app:&App){
    if app.get_demo_playing() && yamusic_core::audition::ended(){end_demo(app);}
}
