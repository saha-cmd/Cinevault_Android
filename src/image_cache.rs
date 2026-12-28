use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use reqwest::Client;
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, mpsc};

use crate::models::AppEvent;

/// Compute the deterministic SHA-256 disk filename for a remote image URL.
pub fn disk_cache_path(cache_dir: &Path, url: &str) -> PathBuf {
    let digest = Sha256::digest(url.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    cache_dir.join(format!("{hex}.img"))
}

/// Two-tier image cache:
/// - L1: In-memory `egui::TextureHandle` map
/// - L2: SHA-256 keyed image files in `<internal_data_path>/cache/images/`
pub struct ImageCache {
    cache_dir: PathBuf,
    textures: HashMap<String, egui::TextureHandle>,
    in_flight: HashSet<String>,
    failed: HashSet<String>,
    semaphore: Arc<Semaphore>,
}

impl ImageCache {
    pub fn new(cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        Self {
            cache_dir,
            textures: HashMap::new(),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            semaphore: Arc::new(Semaphore::new(4)),
        }
    }

    /// Retrieve a loaded texture or schedule a bounded background load/decode if absent.
    pub fn get_or_request(
        &mut self,
        url: &str,
        rt: &tokio::runtime::Handle,
        client: &Client,
        tx: &mpsc::UnboundedSender<AppEvent>,
        egui_ctx: &egui::Context,
    ) -> Option<egui::TextureId> {
        self.get_or_request_sized(url, rt, client, tx, egui_ctx)
            .map(|(id, _)| id)
    }

    /// Retrieve a loaded texture ID and pixel dimensions (`[width, height]`) or schedule load.
    pub fn get_or_request_sized(
        &mut self,
        url: &str,
        rt: &tokio::runtime::Handle,
        client: &Client,
        tx: &mpsc::UnboundedSender<AppEvent>,
        egui_ctx: &egui::Context,
    ) -> Option<(egui::TextureId, egui::Vec2)> {
        let trimmed = url.trim();
        if trimmed.is_empty() || self.failed.contains(trimmed) {
            return None;
        }
        if let Some(tex) = self.textures.get(trimmed) {
            return Some((tex.id(), tex.resolution_vec2()));
        }
        if !self.in_flight.insert(trimmed.to_string()) {
            return None;
        }

        let url_owned = trimmed.to_string();
        let path = disk_cache_path(&self.cache_dir, &url_owned);
        let sem = Arc::clone(&self.semaphore);
        let client = client.clone();
        let tx = tx.clone();
        let ctx = egui_ctx.clone();

        rt.spawn(async move {
            let _permit = match sem.acquire_owned().await {
                Ok(p) => p,
                Err(_) => return,
            };

            let path_read = path.clone();
            let disk_bytes = tokio::task::spawn_blocking(move || std::fs::read(&path_read).ok())
                .await
                .ok()
                .flatten();

            let bytes = if let Some(b) = disk_bytes
                && !b.is_empty()
            {
                b
            } else {
                let fetched = match client.get(&url_owned).send().await {
                    Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                        Ok(b) => b.to_vec(),
                        Err(err) => {
                            log::warn!("[ImageCache] Failed reading bytes from {url_owned}: {err}");
                            let _ = tx.send(AppEvent::ImageFailed { url: url_owned });
                            ctx.request_repaint();
                            return;
                        }
                    },
                    Ok(resp) => {
                        log::warn!(
                            "[ImageCache] HTTP {} fetching {url_owned}",
                            resp.status()
                        );
                        let _ = tx.send(AppEvent::ImageFailed { url: url_owned });
                        ctx.request_repaint();
                        return;
                    }
                    Err(err) => {
                        log::warn!("[ImageCache] Request failed for {url_owned}: {err}");
                        let _ = tx.send(AppEvent::ImageFailed { url: url_owned });
                        ctx.request_repaint();
                        return;
                    }
                };
                let path_write = path.clone();
                let bytes_write = fetched.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Some(parent) = path_write.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&path_write, &bytes_write);
                })
                .await;
                fetched
            };

            let decoded = tokio::task::spawn_blocking(move || -> Option<(u32, u32, Vec<u8>)> {
                let img = image::load_from_memory(&bytes).ok()?;
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                Some((w, h, rgba.into_raw()))
            })
            .await
            .ok()
            .flatten();

            match decoded {
                Some((width, height, rgba)) => {
                    let _ = tx.send(AppEvent::ImageDecoded {
                        url: url_owned,
                        width,
                        height,
                        rgba,
                    });
                }
                None => {
                    let path_del = path;
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = std::fs::remove_file(&path_del);
                    })
                    .await;
                    let _ = tx.send(AppEvent::ImageFailed { url: url_owned });
                }
            }
            ctx.request_repaint();
        });

        None
    }

    /// Retrieve or asynchronously generate a low-res Gaussian-blurred ambient backdrop
    /// from the original `url` (reusing disk cache when already downloaded).
    pub fn get_or_request_blurred(
        &mut self,
        url: &str,
        rt: &tokio::runtime::Handle,
        client: &Client,
        tx: &mpsc::UnboundedSender<AppEvent>,
        egui_ctx: &egui::Context,
    ) -> Option<(egui::TextureId, egui::Vec2)> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let blur_key = format!("__blur__::{trimmed}");
        if self.failed.contains(&blur_key) {
            return None;
        }
        if let Some(tex) = self.textures.get(&blur_key) {
            return Some((tex.id(), tex.resolution_vec2()));
        }
        if !self.in_flight.insert(blur_key.clone()) {
            return None;
        }

        let url_owned = trimmed.to_string();
        let path = disk_cache_path(&self.cache_dir, &url_owned);
        let sem = Arc::clone(&self.semaphore);
        let client = client.clone();
        let tx = tx.clone();
        let ctx = egui_ctx.clone();

        rt.spawn(async move {
            let _permit = match sem.acquire_owned().await {
                Ok(p) => p,
                Err(_) => return,
            };

            let path_read = path.clone();
            let disk_bytes = tokio::task::spawn_blocking(move || std::fs::read(&path_read).ok())
                .await
                .ok()
                .flatten();

            let bytes = if let Some(b) = disk_bytes
                && !b.is_empty()
            {
                b
            } else {
                let fetched = match client.get(&url_owned).send().await {
                    Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                        Ok(b) => b.to_vec(),
                        Err(_) => {
                            let _ = tx.send(AppEvent::ImageFailed { url: blur_key });
                            ctx.request_repaint();
                            return;
                        }
                    },
                    _ => {
                        let _ = tx.send(AppEvent::ImageFailed { url: blur_key });
                        ctx.request_repaint();
                        return;
                    }
                };
                let path_write = path.clone();
                let bytes_write = fetched.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Some(parent) = path_write.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&path_write, &bytes_write);
                })
                .await;
                fetched
            };

            let decoded = tokio::task::spawn_blocking(move || -> Option<(u32, u32, Vec<u8>)> {
                let img = image::load_from_memory(&bytes).ok()?;
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                if w == 0 || h == 0 {
                    return None;
                }
                let max_dim = 140.0f32;
                let scale = (max_dim / (w.max(h) as f32)).min(1.0);
                let nw = ((w as f32 * scale).round() as u32).max(1);
                let nh = ((h as f32 * scale).round() as u32).max(1);
                let small = if nw < w || nh < h {
                    image::imageops::resize(&rgba, nw, nh, image::imageops::FilterType::Triangle)
                } else {
                    rgba
                };
                let blurred = image::imageops::fast_blur(&small, 8.0);
                let (bw, bh) = blurred.dimensions();
                Some((bw, bh, blurred.into_raw()))
            })
            .await
            .ok()
            .flatten();

            match decoded {
                Some((width, height, rgba)) => {
                    let _ = tx.send(AppEvent::ImageDecoded {
                        url: blur_key,
                        width,
                        height,
                        rgba,
                    });
                }
                None => {
                    let _ = tx.send(AppEvent::ImageFailed { url: blur_key });
                }
            }
            ctx.request_repaint();
        });

        None
    }

    /// Store a decoded RGBA buffer into egui's GPU texture atlas.
    pub fn insert_decoded(
        &mut self,
        ctx: &egui::Context,
        url: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) {
        self.in_flight.remove(&url);
        let color_img = egui::ColorImage::from_rgba_unmultiplied(
            [width as usize, height as usize],
            &rgba,
        );
        let handle = ctx.load_texture(
            format!("img:{url}"),
            color_img,
            egui::TextureOptions::LINEAR,
        );
        self.textures.insert(url, handle);
    }

    pub fn mark_failed(&mut self, url: &str) {
        self.in_flight.remove(url);
        self.failed.insert(url.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_cache_path_uses_sha256_hex() {
        let dir = PathBuf::from("/tmp/cache");
        let p1 = disk_cache_path(&dir, "https://example.com/a.jpg");
        let p2 = disk_cache_path(&dir, "https://example.com/b.jpg");
        assert_ne!(p1, p2);
        let name = p1.file_name().unwrap().to_string_lossy();
        assert!(name.ends_with(".img"));
        assert_eq!(name.len(), 64 + 4);
    }

    #[test]
    fn decodes_minimal_png_into_rgba() {
        // Create a 2x2 PNG in memory and verify `image` crate decodes it cleanly
        let mut buf = Vec::new();
        {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([232, 176, 75, 255]));
            let mut cursor = std::io::Cursor::new(&mut buf);
            img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        }
        let loaded = image::load_from_memory(&buf).unwrap().to_rgba8();
        assert_eq!(loaded.dimensions(), (2, 2));
        assert_eq!(loaded.get_pixel(0, 0).0, [232, 176, 75, 255]);
    }
}
