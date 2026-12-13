// Avatars Twitch : téléchargés une fois, réduits, gardés en mémoire.
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use slint::{Rgba8Pixel, SharedPixelBuffer};

use super::SharedPixels;

const SIZE: u32 = 96;

#[derive(Default)]
pub struct Avatars {
    pixels: Mutex<HashMap<String, SharedPixels>>,
    failed: Mutex<HashSet<String>>,
}

impl Avatars {
    pub fn get(&self, url: &str) -> Option<SharedPixels> {
        self.pixels.lock().unwrap().get(url).cloned()
    }

    /// Télécharge ce qui manque. Une image en échec n'est pas redemandée.
    pub async fn fetch_missing(&self, urls: impl IntoIterator<Item = String>) -> bool {
        let wanted: Vec<String> = {
            let pixels = self.pixels.lock().unwrap();
            let failed = self.failed.lock().unwrap();
            urls.into_iter().filter(|url| url.starts_with("https://") && !pixels.contains_key(url) && !failed.contains(url)).collect()
        };
        let mut added = false;
        for url in wanted {
            match download(&url).await {
                Some(buffer) => {
                    self.pixels.lock().unwrap().insert(url, buffer);
                    added = true;
                }
                None => {
                    self.failed.lock().unwrap().insert(url);
                }
            }
        }
        added
    }
}

async fn download(url: &str) -> Option<SharedPixels> {
    let bytes = reqwest::get(url).await.ok()?.bytes().await.ok()?;
    decode(&bytes)
}

pub fn decode(bytes: &[u8]) -> Option<SharedPixels> {
    let image = image::load_from_memory(bytes).ok()?;
    let image = if image.width() > SIZE || image.height() > SIZE { image.thumbnail(SIZE, SIZE) } else { image };
    let rgba = image.to_rgba8();
    Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height()))
}

/// Décode une capture (base64 JPEG ou PNG) sans la réduire.
pub fn decode_full(bytes: &[u8]) -> Option<SharedPixels> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height()))
}
