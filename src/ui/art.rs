//! Album art: disk cache in `~/.cache/nocturne/art/`, async download + decode
//! on the tokio runtime, uploaded as egui textures on the UI thread.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use tokio::sync::Semaphore;

/// Upper bound on decoded size; Spotify serves 64/300/640px variants.
const MAX_DIM: u32 = 320;
const MAX_TEXTURES: usize = 600;

#[derive(Clone)]
pub struct Art {
    pub tex: TextureHandle,
    /// A vivid colour pulled from the cover, for `accent_from_art`.
    pub accent: Color32,
}

enum Slot {
    Loading,
    Ready(Art, u64),
    Failed,
}

struct Decoded {
    url: String,
    result: Result<(ColorImage, Color32), String>,
}

pub struct ArtCache {
    rt: tokio::runtime::Handle,
    dir: PathBuf,
    http: reqwest::Client,
    sem: Arc<Semaphore>,
    slots: HashMap<String, Slot>,
    tx: mpsc::Sender<Decoded>,
    rx: mpsc::Receiver<Decoded>,
    ctx: egui::Context,
    frame: u64,
}

impl ArtCache {
    pub fn new(rt: tokio::runtime::Handle, dir: PathBuf, ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            rt,
            dir,
            http: reqwest::Client::builder()
                .user_agent(concat!("nocturne/", env!("CARGO_PKG_VERSION")))
                .build()
                .unwrap_or_default(),
            sem: Arc::new(Semaphore::new(8)),
            slots: HashMap::new(),
            tx,
            rx,
            ctx,
            frame: 0,
        }
    }

    /// Get art for `url`, starting a load if needed. Never blocks.
    pub fn get(&mut self, url: &str) -> Option<Art> {
        let frame = self.frame;
        match self.slots.get_mut(url) {
            Some(Slot::Ready(art, used)) => {
                *used = frame;
                return Some(art.clone());
            }
            Some(_) => return None,
            None => {}
        }
        self.slots.insert(url.to_string(), Slot::Loading);
        let url = url.to_string();
        let path = self.dir.join(file_name(&url));
        let http = self.http.clone();
        let sem = self.sem.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let _permit = sem.acquire().await;
            let result = load(&http, &url, &path).await;
            let _ = tx.send(Decoded { url, result });
            ctx.request_repaint();
        });
        None
    }

    /// Call once per frame: upload finished images and evict old ones.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        while let Ok(d) = self.rx.try_recv() {
            let slot = match d.result {
                Ok((img, accent)) => {
                    let tex = ctx.load_texture(&d.url, img, TextureOptions::LINEAR);
                    Slot::Ready(Art { tex, accent }, self.frame)
                }
                Err(e) => {
                    tracing::debug!("art {}: {e}", d.url);
                    Slot::Failed
                }
            };
            self.slots.insert(d.url, slot);
        }
        if self.slots.len() > MAX_TEXTURES {
            let mut ready: Vec<(String, u64)> = self
                .slots
                .iter()
                .filter_map(|(k, v)| match v {
                    Slot::Ready(_, used) => Some((k.clone(), *used)),
                    _ => None,
                })
                .collect();
            ready.sort_by_key(|(_, used)| *used);
            for (k, _) in ready.into_iter().take(MAX_TEXTURES / 3) {
                self.slots.remove(&k);
            }
        }
    }
}

fn file_name(url: &str) -> String {
    // i.scdn.co/image/<hex id> — the id is unique per image size.
    let last = url.rsplit('/').next().unwrap_or("");
    if !last.is_empty() && last.len() <= 64 && last.chars().all(|c| c.is_ascii_alphanumeric()) {
        last.to_string()
    } else {
        let mut h = DefaultHasher::new();
        url.hash(&mut h);
        format!("{:016x}", h.finish())
    }
}

async fn load(
    http: &reqwest::Client,
    url: &str,
    path: &PathBuf,
) -> Result<(ColorImage, Color32), String> {
    let bytes = match tokio::fs::read(path).await {
        Ok(b) => b,
        Err(_) => {
            let resp = http.get(url).send().await.map_err(|e| e.to_string())?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status()));
            }
            let b = resp.bytes().await.map_err(|e| e.to_string())?.to_vec();
            let _ = tokio::fs::write(path, &b).await;
            b
        }
    };
    tokio::task::spawn_blocking(move || decode(&bytes))
        .await
        .map_err(|e| e.to_string())?
}

fn decode(bytes: &[u8]) -> Result<(ColorImage, Color32), String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let img = if img.width() > MAX_DIM || img.height() > MAX_DIM {
        img.resize(MAX_DIM, MAX_DIM, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let accent = dominant_vivid(&img.thumbnail(24, 24).to_rgb8());
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok((
        ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
        accent,
    ))
}

/// Average of the most saturated pixels, lifted to a readable brightness.
fn dominant_vivid(img: &image::RgbImage) -> Color32 {
    let mut px: Vec<(f32, [f32; 3])> = img
        .pixels()
        .map(|p| {
            let [r, g, b] = p.0.map(|c| c as f32 / 255.0);
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
            // Favour saturated, mid-to-bright pixels.
            (sat * (0.25 + max), [r, g, b])
        })
        .collect();
    px.sort_by(|a, b| b.0.total_cmp(&a.0));
    let top = &px[..px.len().clamp(1, 40)];
    let n = top.len() as f32;
    let mut c = top.iter().fold([0.0f32; 3], |acc, (_, p)| {
        [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]]
    });
    c.iter_mut().for_each(|v| *v /= n);
    // Lift so it reads on a dark background.
    let max = c[0].max(c[1]).max(c[2]).max(1e-3);
    let lift = (0.82 / max).clamp(1.0, 4.0);
    let c = c.map(|v| ((v * lift).min(1.0) * 255.0) as u8);
    if top[0].0 < 0.12 {
        // Basically greyscale art — no meaningful accent.
        return Color32::TRANSPARENT;
    }
    Color32::from_rgb(c[0], c[1], c[2])
}
