//! Настройки (config.json), папка данных приложения и лог.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Длина кроссфейда, когда его включают в настройках.
pub const CROSSFADE_SECS: u32 = 6;
/// Сколько секунд можно выбрать ползунком кроссфейда.
pub const CROSSFADE_RANGE: std::ops::RangeInclusive<u32> = 1..=10;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Performance {
    pub ahead: u8,
    pub cache_mb: u32,
    pub game: bool,
    pub overlay: bool,
    pub overlay_corner: u8,
    /// Верхний левый угол панели в координатах виртуального рабочего стола Windows.
    pub overlay_pos: Option<[i32; 2]>,
    pub notifications: bool,
    pub notice_corner: u8,
    pub opacity: u8,
    /// Импорт из версии с отдельными назначениями игровых кнопок.
    #[serde(skip_serializing_if = "no_legacy_mouse")]
    pub side_buttons: [u8; 2],
    pub trim_tray: bool,
    pub fps: u16,
    pub minimal: bool,
}

fn no_legacy_mouse(buttons: &[u8; 2]) -> bool { *buttons == [0; 2] }

impl Default for Performance {
    fn default() -> Self {
        Self { ahead: 3, cache_mb: 512, game: false, overlay: false, overlay_corner: 1, overlay_pos: None,
            notifications: false, notice_corner: 3, opacity: 90, side_buttons: [0; 2],
            trim_tray: true, fps: 0, minimal: false }
    }
}

impl Performance {
    pub fn normalize(&mut self) {
        self.ahead = self.ahead.min(8);
        self.cache_mb = self.cache_mb.min(4096);
        self.overlay_corner = self.overlay_corner.min(4);
        self.notice_corner = self.notice_corner.min(3);
        self.opacity = self.opacity.clamp(25, 100);
        for button in &mut self.side_buttons {
            if *button > 3 { *button = 0; }
        }
        if !matches!(self.fps, 0 | 15 | 30 | 45 | 60 | 90 | 120) { self.fps = 0; }
    }

    pub fn effective_fps(&self) -> u16 {
        let cap = if self.minimal { 15 } else if self.game { 30 } else { 0 };
        if cap == 0 { self.fps } else if self.fps == 0 { cap } else { self.fps.min(cap) }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub performance: Performance,
    /// Токен OAuth в памяти. На диске лежит только зашифрованным (`token_sealed`).
    #[serde(skip)]
    pub token: Option<String>,
    #[serde(skip)]
    pub refresh_token: Option<String>,
    /// Токены под DPAPI или в связке ключей Linux (src/secret.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    token_sealed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_sealed: Option<String>,
    /// Токен открытым текстом: старый формат или Linux без связки ключей. Как только спрятать есть
    /// куда, при запуске переносится туда.
    #[cfg_attr(windows, serde(skip_serializing))]
    #[serde(rename = "token", skip_serializing_if = "Option::is_none")]
    token_plain: Option<String>,
    /// Unix-время, когда токен истечёт.
    pub token_expires: Option<u64>,
    pub volume: f32,
    pub discord_enabled: bool,
    pub discord_app_id: String,
    /// Версия RS, в которой спрятали карточку доната: в следующей она снова видна.
    pub donate_hidden: String,
    /// system / light / dark
    pub theme: String,
    pub sona_style_version: u8,
    pub sona_palette:u8,
    pub sona_accent:u8,
    pub sona_corners:u8,
    /// Процент затемнения обоев окна. Независим от картинок разделов.
    pub sona_window_dim: u8,
    /// 0 превосходное, 1 оптимальное, 2 экономичное
    pub quality: u8,
    pub eq_on: bool,
    pub eq_preset: usize,
    pub eq_preamp: f32,
    pub eq_gains: [f32; 10],
    /// Язык интерфейса Яндекса: ru, en, uz, kk — уходит в Accept-Language.
    pub lang: String,
    pub navbar_collapsed: bool,
    pub hide_nav_trends: bool,
    /// smooth — все анимации, lite — без анимаций и с урезанными кэшами.
    pub mode: String,
    /// modern — как десктопное приложение, classic — как старое приложение из Microsoft Store.
    pub skin: String,
    /// Рамка оконного окружения: на Linux — как у KDE, на Windows — стандартное окно. Иначе своя.
    pub system_frame: bool,
    /// Куда скачивать треки. Пусто — Музыка\Яндекс Музыка.
    pub download_dir: String,
    /// Скачивать FLAC, если он есть у трека.
    pub download_flac: bool,
    /// Громкость в децибелах, а не квадратом положения ползунка.
    pub log_volume: bool,
    /// Блоки главной и «Книг и подкастов», которые скрыл пользователь.
    pub hidden_blocks: Vec<HiddenBlock>,
    /// Раз в полчаса спрашивать GitHub о новой версии.
    pub check_updates: bool,
    /// Локальные сборки могут получить адрес вручную. Релизные используют свой репозиторий.
    pub update_repository: String,
    /// «Треки 18+» в меню профиля.
    pub allow_explicit: bool,
    /// Добавлять треки в конец плейлиста, а не в начало.
    pub add_to_end: bool,
    #[cfg(target_os = "android")]
    pub wave_motion: bool,
    /// Сколько секунд треки перетекают друг в друга; ноль — без кроссфейда.
    pub crossfade_secs: u32,
    /// Длина кроссфейда с ползунка, запоминается и при выключенном.
    pub crossfade_len: u32,
    /// Обычное окно при выходе, в пикселях экрана. На Wayland места окна не узнать.
    pub window_pos: Option<[i32; 2]>,
    pub window_size: Option<[u32; 2]>,
    pub window_maximized: bool,
    /// Место мини-плеера при выходе.
    pub mini_pos: Option<[i32; 2]>,
    /// Размер мини-режима в классическом интерфейсе.
    pub mini_size: Option<[u32; 2]>,
    /// Общий выключатель сочетаний и отключённые команды каждой вкладки.
    pub hotkeys_enabled: bool,
    pub disabled_hotkeys: std::collections::BTreeSet<String>,
    /// Разрешить фоновые сочетания Windows.
    pub global_hotkeys: bool,
    /// Отдельные фоновые назначения. В старых профилях их нет.
    pub background_hotkeys: std::collections::BTreeMap<String, Vec<String>>,
    /// Горячие клавиши, которые поменял пользователь: действие → клавиши по ячейкам, "" — пусто.
    pub hotkeys: std::collections::BTreeMap<String, Vec<String>>,
}

/// Блок запоминается по id из скелета: он постоянный («recommended_playlists»), а заголовок
/// меняется («Летняя» → «Осенняя»). Заголовок — только чтобы показать список в настройках.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct HiddenBlock {
    pub id: String,
    pub title: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            performance: Performance::default(),
            token: None,
            refresh_token: None,
            token_sealed: None,
            refresh_sealed: None,
            token_plain: None,
            token_expires: None,
            volume: 0.6,
            discord_enabled: false,
            discord_app_id: String::new(),
            donate_hidden: String::new(),
            theme: "dark".into(),
            sona_style_version:0, sona_palette:6, sona_accent:0, sona_corners:1, sona_window_dim:55,
            quality: 0,
            eq_on: false,
            eq_preset: 1,
            eq_preamp: 1.0,
            eq_gains: [0.0; 10],
            lang: "ru".into(),
            navbar_collapsed: false,
            hide_nav_trends: false,
            mode: "lite".into(),
            skin: "modern".into(),
            system_frame: false,
            download_dir: String::new(),
            download_flac: false,
            log_volume: false,
            hidden_blocks: Vec::new(),
            check_updates: true,
            update_repository: String::new(),
            allow_explicit: true,
            add_to_end: false,
            #[cfg(target_os = "android")]
            wave_motion: false,
            crossfade_secs: 0,
            crossfade_len: CROSSFADE_SECS,
            window_pos: None,
            window_size: None,
            window_maximized: false,
            mini_pos: None,
            mini_size: None,
            hotkeys_enabled: true,
            disabled_hotkeys: Default::default(),
            global_hotkeys: true,
            background_hotkeys: Default::default(),
            hotkeys: Default::default(),
        }
    }
}

/// Платформенный адаптер хранилища секретов.
#[derive(Clone, Copy)]
pub struct Secrets {
    pub open: fn(&str) -> Option<String>,
    pub seal: fn(&str, &str) -> Option<String>,
    pub forget: fn(&str),
}

struct Env {
    dir: PathBuf,
    cache_dir: PathBuf,
    secrets: Secrets,
}

static ENV: OnceLock<Env> = OnceLock::new();

fn noop_open(_: &str) -> Option<String> {
    None
}

fn noop_seal(_: &str, _: &str) -> Option<String> {
    None
}

fn noop_forget(_: &str) {}

const NOOP_SECRETS: Secrets = Secrets { open: noop_open, seal: noop_seal, forget: noop_forget };

impl Secrets {
    /// Заглушка хранилища секретов для платформ с изолированной папкой данных.
    pub const fn noop() -> Self {
        NOOP_SECRETS
    }
}

/// Задать папки настроек, кэша и хранилище секретов до первого обращения к конфигу.
pub fn init(dir: PathBuf, cache_dir: PathBuf, secrets: Secrets) {
    let _ = ENV.set(Env { dir, cache_dir, secrets });
}

fn secrets() -> Secrets {
    ENV.get().map_or(NOOP_SECRETS, |e| e.secrets)
}

/// Папка настроек внутри `base` с тихим переносом старых имён (`yamusic-lite`, `yawave`).
pub fn resolve_app_dir(base: &Path) -> PathBuf {
    let dir = base.join("yamusic-rs");
    if !dir.exists() {
        if let Some(old) = ["yamusic-lite", "yawave"].iter().map(|n| base.join(n)).find(|p| p.exists()) {
            if std::fs::rename(&old, &dir).is_err() {
                return old;
            }
        }
    }
    dir
}

/// Папка данных приложения (%APPDATA%\yamusic-rs или ~/.config/yamusic-rs).
pub fn dir() -> PathBuf {
    ENV.get().map(|e| e.dir.clone()).unwrap_or_else(|| std::env::temp_dir().join("yamusic-rs"))
}

/// Папка кэша скачанных шрифтов и значков.
pub fn cache_dir() -> PathBuf {
    ENV.get().map(|e| e.cache_dir.clone()).unwrap_or_else(|| std::env::temp_dir().join("yamusic-rs"))
}

impl Config {
    /// Длина кроссфейда.
    pub fn crossfade(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.crossfade_secs.into())
    }

    /// Длина кроссфейда с ползунка в допустимых пределах.
    pub fn crossfade_len(&self) -> u32 {
        self.crossfade_len.clamp(*CROSSFADE_RANGE.start(), *CROSSFADE_RANGE.end())
    }

    pub fn load() -> Self {
        let path = dir().join("config.json");
        let mut c = match std::fs::read_to_string(&path) {
            Ok(s) => Self::parse(&s).unwrap_or_else(|| {
                // Испорченный файл не затираем молча: копия остаётся рядом.
                let _ = std::fs::copy(&path, dir().join("config.json.bad"));
                let (c, bad) = Self::parse_by_field(&s);
                log(format!("config.json не читается целиком, сброшены: {}; копия в config.json.bad", bad.join(", ")));
                c
            }),
            Err(_) => Config::default(),
        };
        let sec = secrets();
        c.token = c.token_sealed.as_deref().and_then(sec.open);
        c.refresh_token = c.refresh_sealed.as_deref().and_then(sec.open);
        if c.token.is_none() && c.token_sealed.is_some() {
            log("сохранённый токен не прочитался (другая учётная запись, связка ключей заперта или в ней нет записи?) — нужно войти заново");
        }
        if let Some(plain) = c.token_plain.take().filter(|t| !t.trim().is_empty()) {
            if c.token.is_none() {
                c.token = Some(plain.trim().to_string());
            }
            // Открытый токен с диска убираем сразу.
            c.save();
        }
        c
    }

    fn parse(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }

    /// Настройки по одной: одно нечитаемое значение (например, `null` вместо числа после NaN)
    /// сбрасывает только себя, а не весь файл вместе со входом. Второе — имена сброшенных.
    fn parse_by_field(s: &str) -> (Self, Vec<String>) {
        let Ok(serde_json::Value::Object(file)) = serde_json::from_str(s) else { return (Config::default(), vec!["всё".into()]) };
        let Ok(mut merged) = serde_json::to_value(Config::default()) else { return (Config::default(), vec!["всё".into()]) };
        let mut c = Config::default();
        let mut bad = Vec::new();
        for (key, value) in file {
            let mut probe = merged.clone();
            probe[key.as_str()] = value;
            if let Ok(parsed) = serde_json::from_value::<Config>(probe.clone()) {
                merged = probe;
                c = parsed;
            } else {
                bad.push(key);
            }
        }
        (c, bad)
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(dir());
        let mut disk = self.clone();
        // Токен не прочитался (связка ключей заперта) — запись о нём не трогаем, иначе после
        // разблокировки входить придётся заново. Стирают её только forget_token и forget_refresh.
        let sec = secrets();
        if let Some(t) = &self.token {
            disk.token_sealed = (sec.seal)("token", t);
        }
        if let Some(t) = &self.refresh_token {
            disk.refresh_sealed = (sec.seal)("refresh", t);
        }
        // Спрятать некуда (Linux без связки ключей) — открытым текстом, в файле только для владельца.
        // В Windows при сбое DPAPI оставляем токен только в памяти до выхода.
        disk.token_plain = if cfg!(target_os = "linux") && disk.token_sealed.is_none() {
            self.token.clone()
        } else {
            None
        };
        if let Ok(s) = serde_json::to_string_pretty(&disk) {
            let path = dir().join("config.json");
            let tmp = dir().join("config.json.tmp");
            if write_private(&tmp, s.as_bytes()).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    /// Выход или токен отозван: убрать и из памяти, и с диска.
    pub fn forget_token(&mut self) {
        self.token = None;
        self.token_sealed = None;
        (secrets().forget)("token");
    }

    pub fn forget_refresh(&mut self) {
        self.refresh_token = None;
        self.refresh_sealed = None;
        (secrets().forget)("refresh");
    }
}

/// На Linux без связки ключей токен лежит открытым текстом, поэтому файл сразу создаётся
/// только для владельца, а не получает права после записи.
fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
        // Права задаются только новому файлу, у оставшегося старого .tmp они бы не поменялись.
        let _ = std::fs::remove_file(path);
    }
    o.open(path)?.write_all(data)
}

/// Ошибка вместе с причинами. reqwest сам пишет только «error sending request», а что
/// случилось на самом деле (DNS, TLS, прокси, таймаут), лежит в source().
pub fn chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(x) = src {
        s.push_str(": ");
        s.push_str(&x.to_string());
        src = x.source();
    }
    s
}

/// Лог в log.txt папки настроек.
pub fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    #[cfg(debug_assertions)]
    eprintln!("{msg}");
    // Тесты нарочно вызывают ошибки («Лайк не сохранился: offline»): настоящему журналу они не нужны.
    if cfg!(test) {
        return;
    }
    let _ = std::fs::create_dir_all(dir());
    let path = dir().join("log.txt");
    if std::fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{t}] {msg}");
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}


#[cfg(test)]
#[test]
fn bad_value_resets_only_itself() {
    let s = r#"{"volume": null, "theme": "dark", "crossfade_secs": 6, "eq_gains": [1.0]}"#;
    assert!(Config::parse(s).is_none());
    let (c, mut bad) = Config::parse_by_field(s);
    bad.sort();
    assert_eq!(bad, ["eq_gains", "volume"]);
    assert_eq!(c.theme, "dark");
    assert_eq!(c.crossfade_secs, 6);
    assert_eq!(c.volume, Config::default().volume);
    assert_eq!(c.eq_gains, Config::default().eq_gains);
}

#[cfg(test)]
#[test]
fn window_dim_migrates_and_round_trips() {
    let mut cfg = Config::parse(r#"{"sona_palette":2,"sona_accent":6}"#).unwrap();
    assert_eq!((cfg.sona_palette, cfg.sona_accent, cfg.sona_window_dim), (2, 6, 55));
    for percent in [0, 37, 100] {
        cfg.sona_window_dim = percent;
        let json = serde_json::to_string(&cfg).unwrap();
        assert_eq!(Config::parse(&json).unwrap().sona_window_dim, percent);
    }
}

#[test]
fn performance_roundtrip_and_caps() {
    let mut cfg: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(cfg.performance.ahead, 3);
    cfg.performance.game = true;
    cfg.performance.ahead = 20;
    cfg.performance.fps = 60;
    cfg.performance.normalize();
    assert_eq!(cfg.performance.ahead, 8);
    assert_eq!(cfg.performance.effective_fps(), 30);
    cfg.performance.minimal = true;
    let saved: Config = serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
    assert_eq!(saved.performance.effective_fps(), 15);
    assert_eq!(saved.performance.fps,60);
}

#[cfg(all(test, windows))]
#[test]
fn windows_never_writes_plain_credentials() {
    // Старый профиль можно прочитать, но его открытый токен нельзя записать обратно.
    let mut profile = Config::parse(r#"{"token":"test-legacy-value"}"#).unwrap();
    assert_eq!(profile.token_plain.as_deref(), Some("test-legacy-value"));
    profile.token = Some("test-access-value".into());
    profile.refresh_token = Some("test-refresh-value".into());
    let json = serde_json::to_string(&profile).unwrap();
    assert!(!json.contains("test-legacy-value"));
    assert!(!json.contains("test-access-value"));
    assert!(!json.contains("test-refresh-value"));
}
