//! Artwork: download, decode, derive a blurred backdrop, and cache on disk and
//! in memory.

use crate::backend::Backend;
use gpui::{Context, Hsla, RenderImage, Rgba, SharedString};
use image::{Frame, RgbaImage, imageops::FilterType};
use sha2::{Digest as _, Sha256};
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::Arc, time::Duration};

const MAX_ENTRIES: usize = 200;
/// Largest decoded side. Covers shown big ask for `large` art.
const SIDE: u32 = 360;
const LARGE_SIDE: u32 = 640;
const MAX_INFLIGHT: usize = 8;

#[derive(Clone)]
pub struct Art {
    pub image: Arc<RenderImage>,
    /// Small, heavily blurred and saturated; stretched behind headers.
    pub blur: Arc<RenderImage>,
    pub tint: Hsla,
}

enum Slot {
    Loading,
    Ready(Art),
    Failed,
}

pub struct ArtCache {
    backend: Option<Arc<dyn Backend>>,
    slots: HashMap<SharedString, (Slot, u64)>,
    waiting: Vec<SharedString>,
    inflight: usize,
    clock: u64,
    disk: Option<PathBuf>,
}

impl ArtCache {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let disk = dirs::cache_dir().map(|d| d.join("gpui-spot/art"));
        if let Some(dir) = disk.clone() {
            cx.background_executor().spawn(async move { prune(dir) }).detach();
        }
        ArtCache { backend: None, slots: HashMap::new(), waiting: vec![], inflight: 0, clock: 0, disk }
    }

    pub fn set_backend(&mut self, backend: Arc<dyn Backend>) {
        self.backend = Some(backend);
    }

    /// Called while rendering; starts a load the first time a URL is seen.
    pub fn get(&mut self, url: &SharedString, cx: &mut Context<Self>) -> Option<Art> {
        self.clock += 1;
        if let Some((slot, used)) = self.slots.get_mut(url) {
            *used = self.clock;
            return match slot {
                Slot::Ready(a) => Some(a.clone()),
                _ => None,
            };
        }
        self.slots.insert(url.clone(), (Slot::Loading, self.clock));
        self.waiting.push(url.clone());
        self.pump(cx);
        None
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while self.inflight < MAX_INFLIGHT {
            let Some(backend) = self.backend.clone() else { return };
            // Newest first: what's on screen now beats what was scrolled past.
            let Some(url) = self.waiting.pop() else { return };
            self.inflight += 1;
            let disk = self.disk.clone();
            let key = url.clone();
            let work = cx.background_executor().spawn(async move { load(&*backend, &key, disk) });
            cx.spawn(async move |this, cx| {
                let loaded = work.await;
                this.update(cx, |this, cx| {
                    this.inflight -= 1;
                    let failed = loaded.is_err();
                    let slot = loaded.map_or(Slot::Failed, Slot::Ready);
                    this.slots.insert(url.clone(), (slot, this.clock));
                    this.evict(cx);
                    this.pump(cx);
                    cx.notify();
                    if failed {
                        this.forget_later(url, cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Lets a failed download be retried once it has had time to recover.
    fn forget_later(&mut self, url: SharedString, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(30)).await;
            this.update(cx, |this, cx| {
                this.slots.remove(&url);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn evict(&mut self, cx: &mut Context<Self>) {
        if self.slots.len() <= MAX_ENTRIES {
            return;
        }
        let mut ages: Vec<_> = self.slots.iter().map(|(k, (_, used))| (*used, k.clone())).collect();
        ages.sort();
        let drop: HashSet<_> = ages.into_iter().take(MAX_ENTRIES / 4).map(|a| a.1).collect();
        self.waiting.retain(|u| !drop.contains(u));
        for url in drop {
            if let Some((Slot::Ready(a), _)) = self.slots.remove(&url) {
                cx.drop_image(a.image, None);
                cx.drop_image(a.blur, None);
            }
        }
    }
}

fn prune(dir: PathBuf) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok());
        if age.is_some_and(|a| a > Duration::from_secs(30 * 86_400)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn load(backend: &dyn Backend, url: &str, disk: Option<PathBuf>) -> anyhow::Result<Art> {
    let side = if url.contains(LARGE_ID) { LARGE_SIDE } else { SIDE };
    let path = disk.filter(|_| url.starts_with("http")).map(|d| {
        let name: String = Sha256::digest(url).iter().take(16).map(|b| format!("{b:02x}")).collect();
        d.join(name)
    });
    if let Some(art) = path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| decode(&b, side).ok()) {
        return Ok(art);
    }
    let bytes = backend.art_bytes(url)?;
    let art = decode(&bytes, side)?;
    if let Some(p) = path {
        // The cache is optional, so a failed write is fine.
        let _ = std::fs::create_dir_all(p.parent().unwrap()).and_then(|_| std::fs::write(p, &bytes));
    }
    Ok(art)
}

fn decode(bytes: &[u8], side: u32) -> anyhow::Result<Art> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let img = reader.decode()?;
    let small = img.resize_exact(24, 24, FilterType::Triangle).to_rgba8();
    let tint = tint(&small);
    let mut blur = image::imageops::blur(&small, 3.0);
    for p in blur.pixels_mut() {
        let luma = (p[0] as f32 * 0.3 + p[1] as f32 * 0.59 + p[2] as f32 * 0.11).max(1.0);
        for c in 0..3 {
            p[c] = (luma + (p[c] as f32 - luma) * 1.5).clamp(0.0, 255.0) as u8;
        }
    }
    let blur = image::imageops::resize(&blur, 96, 96, FilterType::CatmullRom);
    let img = if img.width().max(img.height()) > side { img.resize(side, side, FilterType::Triangle) } else { img };
    Ok(Art { image: render(img.to_rgba8()), blur: render(blur), tint })
}

/// GPUI wants BGRA.
fn render(mut img: RgbaImage) -> Arc<RenderImage> {
    for p in img.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(img)]))
}

/// Average colour weighted towards the vivid pixels.
fn tint(img: &RgbaImage) -> Hsla {
    let (mut sum, mut total) = ([0f32; 3], 0f32);
    for p in img.pixels() {
        let (hi, lo) = (p.0[..3].iter().max().unwrap(), p.0[..3].iter().min().unwrap());
        let w = 0.05 + (hi - lo) as f32 / 255.0;
        for c in 0..3 {
            sum[c] += p[c] as f32 / 255.0 * w;
        }
        total += w;
    }
    Rgba { r: sum[0] / total, g: sum[1] / total, b: sum[2] / total, a: 1.0 }.into()
}

const LARGE_ID: &str = "ab67616d0000b273";

/// Spotify encodes the size in the image id; ask for the 640px cover.
pub fn large(url: &SharedString) -> SharedString {
    if url.contains("ab67616d00001e02") {
        url.replace("ab67616d00001e02", "ab67616d0000b273").into()
    } else {
        url.clone()
    }
}
