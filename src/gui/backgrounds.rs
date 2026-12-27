//! Local artwork for Sona. Only normalized copies go to the profile.
//! Loading, resizing and disk I/O run off the UI and playback threads.
use super::{AppWindow, Theme};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::{fs, thread};

// Keep the first six indices and filenames stable across upgrades.
const SLOTS: [&str; 7] = ["common", "home", "discover", "library", "player", "welcome", "window"];
const INVALID: &str = "Не удалось открыть картинку. Выбери JPG, PNG или WebP.";
const TOO_BIG: &str = "Слишком большая картинка. Лимит 48 Мп и 40 МБ.";
const WRITE_ERROR: &str = "Не удалось сохранить фон в папке Sona.";
type Pixels = SharedPixelBuffer<Rgba8Pixel>;
type Result<T> = std::result::Result<T, &'static str>;

fn decode(path: &Path, slot: usize) -> Result<image::RgbaImage> {
    let source = fs::File::open(path).map_err(|_| INVALID)?;
    let meta = source.metadata().map_err(|_| INVALID)?;
    if !meta.is_file() || meta.len() > 40 * 1024 * 1024 {
        return Err(TOO_BIG);
    }
    let mut reader = ImageReader::new(BufReader::new(source))
        .with_guessed_format().map_err(|_| INVALID)?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)) {
        return Err(INVALID);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| {
        if matches!(e, image::ImageError::Limits(_)) { TOO_BIG } else { INVALID }
    })?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > 48_000_000 || decoder.total_bytes() > 256 * 1024 * 1024 {
        return Err(TOO_BIG);
    }
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| INVALID)?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation);
    }
    // Never upscale the source. Keep a single buffer for the inherited background.
    let (w, h) = match slot {
        1..=3 => (1600, 900),
        5 => (800, 800),
        _ => (1920, 1080),
    };
    if img.width() > w || img.height() > h {
        img = img.thumbnail(w, h);
    }
    Ok(img.into_rgba8())
}

fn file(dir: &Path, slot: usize) -> PathBuf {
    dir.join(format!("{}.png", SLOTS[slot]))
}

fn pixels(img: &image::RgbaImage) -> Pixels {
    Pixels::clone_from_slice(img.as_raw(), img.width(), img.height())
}

fn save(dir: &Path, slot: usize, path: &Path) -> Result<Pixels> {
    let picture = decode(path, slot)?;
    fs::create_dir_all(dir).map_err(|_| WRITE_ERROR)?;
    let out = file(dir, slot);
    let temp = out.with_extension("png.part");
    let result = (|| {
        let f = fs::File::create(&temp).map_err(|_| WRITE_ERROR)?;
        let mut writer = BufWriter::new(f);
        picture.write_to(&mut writer, ImageFormat::Png).map_err(|_| WRITE_ERROR)?;
        writer.flush().map_err(|_| WRITE_ERROR)?;
        drop(writer);
        fs::rename(&temp, &out).map_err(|_| WRITE_ERROR)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result?;
    Ok(pixels(&picture))
}

fn clear(dir: &Path, slot: usize) -> Result<()> {
    match fs::remove_file(file(dir, slot)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Не удалось сбросить фон."),
    }
}

enum Job {
    Restore,
    Replace(usize, PathBuf),
    Reset(usize),
}

type Updates = Vec<(usize, Option<Pixels>)>;

fn process(dir: &Path, job: Job) -> Result<Updates> {
    match job {
        Job::Restore => {
            let mut list = Vec::new();
            for slot in 0..SLOTS.len() {
                let path = file(dir, slot);
                if path.is_file() {
                    // A damaged copy should never prevent the other slots from loading.
                    if let Ok(img) = decode(&path, slot) {
                        list.push((slot, Some(pixels(&img))));
                    }
                }
            }
            Ok(list)
        }
        Job::Replace(slot, path) => Ok(vec![(slot, Some(save(dir, slot, &path)?))]),
        Job::Reset(slot) => {
            clear(dir, slot)?;
            Ok(vec![(slot, None)])
        }
    }
}

fn submit(ui: &AppWindow, dir: PathBuf, job: Job) {
    let theme = ui.global::<Theme>();
    theme.set_picture_busy(true);
    theme.set_picture_error("".into());
    let weak = ui.as_weak();
    if thread::Builder::new().name("sona-picture".into()).spawn(move || {
        let result = process(&dir, job);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let theme = ui.global::<Theme>();
            match result {
                Ok(changes) => {
                    let pictures = theme.get_pictures();
                    for (slot, content) in changes {
                        pictures.set_row_data(slot, content.map(Image::from_rgba8).unwrap_or_default());
                    }
                }
                Err(message) => theme.set_picture_error(message.into()),
            }
            theme.set_picture_busy(false);
        });
    }).is_err() {
        theme.set_picture_busy(false);
        theme.set_picture_error("Не удалось запустить загрузку картинки.".into());
    }
}

pub(super) fn bind(ui: &AppWindow, dir: PathBuf, pick: impl Fn(&slint::Window, &str) -> Option<String> + 'static) {
    let theme = ui.global::<Theme>();
    theme.set_pictures(ModelRc::new(VecModel::from(vec![Image::default(); SLOTS.len()])));
    submit(ui, dir.clone(), Job::Restore);
    let weak = ui.as_weak();
    theme.on_change_picture(move |index, reset| {
        let slot = index as usize;
        let Some(ui) = weak.upgrade() else { return };
        let theme = ui.global::<Theme>();
        if slot >= SLOTS.len() || theme.get_picture_busy() {
            return;
        }
        let job = if reset {
            Job::Reset(slot)
        } else {
            let Some(path) = pick(ui.window(), "Выбрать фон Sona") else { return };
            Job::Replace(slot, PathBuf::from(path))
        };
        submit(&ui, dir.clone(), job);
    });
}
