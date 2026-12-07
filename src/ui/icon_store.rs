//! Game icon textures for the window. Cached icons load straight away; icons that still have
//! to be read out of a game's exe are done in the background (with a letter placeholder until
//! they arrive).
//!
//! To keep icons sharp, every texture is made at exactly the size it's drawn at on screen
//! (e.g. 36 px × the display's scaling), shrunk from the full-size picture with a high-quality
//! filter – rather than letting the graphics card squash a big picture, which looks jagged.
use crate::icons;
use egui::{ColorImage, TextureHandle, TextureOptions};
use image::imageops::FilterType;
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

enum Source {
    Pending,
    NoIcon,
    Image(Arc<RgbaImage>),
}

pub struct IconStore {
    /// full-size pictures, by key ("exe:<path>", "grid:<id>", "steam:<id>")
    sources: HashMap<String, Source>,
    /// textures made from them, by key and size in physical pixels
    textures: HashMap<(String, u32), TextureHandle>,
    requests: Sender<String>,
    results: Receiver<(String, Option<icons::Rgba>)>,
}

fn to_image(r: icons::Rgba) -> Option<RgbaImage> {
    RgbaImage::from_raw(r.width, r.height, r.pixels)
}

/// Resize a picture to `px`×`px` for the screen: Lanczos when shrinking (sharp, no jaggies),
/// Catmull-Rom when enlarging a small icon (smooth, no blocky pixels).
pub fn resize_for_screen(img: &RgbaImage, px: u32) -> RgbaImage {
    let px = px.max(1);
    if img.width() == px && img.height() == px {
        return img.clone();
    }
    let filter = if img.width() > px { FilterType::Lanczos3 } else { FilterType::CatmullRom };
    image::imageops::resize(img, px, px, filter)
}

/// A texture of `img` at exactly `px`×`px` physical pixels.
pub fn screen_texture(ctx: &egui::Context, name: &str, img: &RgbaImage, px: u32) -> TextureHandle {
    let sized = resize_for_screen(img, px);
    let ci = ColorImage::from_rgba_unmultiplied([sized.width() as usize, sized.height() as usize], sized.as_raw());
    ctx.load_texture(format!("{name}@{px}"), ci, TextureOptions::LINEAR)
}

impl IconStore {
    pub fn new(ctx: &egui::Context) -> Self {
        let (req_tx, req_rx) = channel::<String>();
        let (res_tx, res_rx) = channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("Icons".into()).spawn(move || {
            while let Ok(path) = req_rx.recv() {
                let img = std::panic::catch_unwind(|| icons::get(&path)).ok().flatten();
                if res_tx.send((path, img)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        IconStore { sources: HashMap::new(), textures: HashMap::new(), requests: req_tx, results: res_rx }
    }

    /// Take in icons that finished loading in the background.
    pub fn poll(&mut self, _ctx: &egui::Context) {
        while let Ok((path, img)) = self.results.try_recv() {
            let src = match img.and_then(to_image) {
                Some(i) => Source::Image(Arc::new(i)),
                None => Source::NoIcon,
            };
            self.sources.insert(format!("exe:{path}"), src);
        }
    }

    /// Forget every loaded icon (they reload from the disk cache), e.g. after Steam icons arrive.
    pub fn clear(&mut self) {
        self.sources.clear();
        self.textures.clear();
    }

    /// The icon for a game, drawn `size` points wide, if it's ready. In order: an icon made
    /// from your Steam artwork (`art_id`), Steam's official icon (`steam_id`), the exe's icon.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        path: &str,
        art_id: Option<u32>,
        steam_id: Option<u32>,
        size: f32,
    ) -> Option<TextureHandle> {
        let px = (size * ctx.pixels_per_point()).round() as u32;
        if let Some(id) = art_id {
            let key = format!("grid:{id}");
            self.load_file(&key, crate::steam::grid_icon_file(id));
            if let Some(t) = self.texture(ctx, &key, px) {
                return Some(t);
            }
        }
        if let Some(id) = steam_id {
            let key = format!("steam:{id}");
            self.load_file(&key, crate::steam::icon_file(id));
            if let Some(t) = self.texture(ctx, &key, px) {
                return Some(t);
            }
        }
        if path.is_empty() {
            return None;
        }
        let key = format!("exe:{path}");
        if !self.sources.contains_key(&key) {
            let src = match icons::lookup(path) {
                icons::Lookup::Hit(img) => to_image(img).map(|i| Source::Image(Arc::new(i))).unwrap_or(Source::NoIcon),
                icons::Lookup::NoIcon => Source::NoIcon,
                icons::Lookup::Miss => {
                    let _ = self.requests.send(path.to_owned());
                    Source::Pending
                }
            };
            self.sources.insert(key.clone(), src);
        }
        self.texture(ctx, &key, px)
    }

    /// Load a cached PNG as a source (once; a missing file is checked again after clear()).
    fn load_file(&mut self, key: &str, file: std::path::PathBuf) {
        if self.sources.contains_key(key) {
            return;
        }
        let src = image::open(&file).ok().map(|i| Source::Image(Arc::new(i.to_rgba8()))).unwrap_or(Source::NoIcon);
        self.sources.insert(key.to_owned(), src);
    }

    /// The texture for a source at `px` pixels (made on first use).
    fn texture(&mut self, ctx: &egui::Context, key: &str, px: u32) -> Option<TextureHandle> {
        if let Some(t) = self.textures.get(&(key.to_owned(), px)) {
            return Some(t.clone());
        }
        let img = match self.sources.get(key) {
            Some(Source::Image(img)) => img.clone(),
            _ => return None,
        };
        let t = screen_texture(ctx, key, &img, px);
        self.textures.insert((key.to_owned(), px), t.clone());
        Some(t)
    }
}
