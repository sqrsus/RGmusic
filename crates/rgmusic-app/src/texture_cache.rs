//! Bounded LRU cache for decoded skin/background textures.
//!
//! GPUI caches decoded `RenderImage` per `Image` id in `App.loading_assets`;
//! keeping only a bounded set of live `Arc<Image>` handles is not enough by
//! itself: evicted handles must also be released with `image.remove_asset(cx)`.
//! [`TextureCache::take_evicted`] hands evicted handles to the UI shell for
//! that purpose once per frame.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::Image;
use parking_lot::Mutex;

const DEFAULT_BUDGET: u64 = 48 * 1024 * 1024;
/// Custom skins are downscaled to <= 1920px before display, so a single decoded
/// RGBA frame is at most ~14.7 MB. Capping the encoded-length heuristic avoids
/// treating a 600 KB JPEG as a 58 MB texture (which would self-evict on every
/// insert and force a re-read/re-decode on every render frame).
const MAX_ESTIMATED_DECODED_BYTES: u64 = 16 * 1024 * 1024;

/// Rough decoded RGBA footprint for a compressed WebP/JPEG image.
/// 1280x800 WebP (~10-40 KB) decodes to ~4 MB, so a x96 factor is a safe
/// upper-bound estimate for budgeting, capped at the largest supported skin.
pub fn estimate_decoded_bytes(encoded_len: usize) -> u64 {
    (encoded_len as u64)
        .saturating_mul(96)
        .clamp(64 * 1024, MAX_ESTIMATED_DECODED_BYTES)
}

#[derive(Debug)]
struct Entry {
    image: Arc<Image>,
    bytes: u64,
    seq: u64,
}

#[derive(Debug)]
struct State {
    entries: HashMap<String, Entry>,
    /// GPUI decoded assets waiting for `Image::remove_asset` on the UI thread.
    evicted: Vec<Arc<Image>>,
    bytes: u64,
    budget: u64,
    next_seq: u64,
}

#[derive(Debug)]
pub struct TextureCache(Mutex<State>);

impl TextureCache {
    pub fn new(budget: u64) -> Self {
        Self(Mutex::new(State {
            entries: HashMap::new(),
            evicted: Vec::new(),
            bytes: 0,
            budget: budget.max(1),
            next_seq: 0,
        }))
    }

    pub fn get(&self, key: &str) -> Option<Arc<Image>> {
        let mut state = self.0.lock();
        let image = state.entries.get(key)?.image.clone();
        let seq = state.next_seq.wrapping_add(1);
        state.next_seq = seq;
        if let Some(entry) = state.entries.get_mut(key) {
            entry.seq = seq;
        }
        Some(image)
    }

    pub fn insert(&self, key: impl Into<String>, image: Arc<Image>) {
        let key = key.into();
        let cost = estimate_decoded_bytes(image.bytes.len());
        let mut state = self.0.lock();
        let seq = state.next_seq.wrapping_add(1);
        state.next_seq = seq;
        if let Some(old) = state.entries.remove(&key) {
            state.bytes = state.bytes.saturating_sub(old.bytes);
            state.evicted.push(old.image);
        }
        state.bytes = state.bytes.saturating_add(cost);
        state.entries.insert(
            key,
            Entry {
                image,
                bytes: cost,
                seq,
            },
        );
        while state.bytes > state.budget && !state.entries.is_empty() {
            let oldest = state
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.seq)
                .map(|(k, _)| k.clone());
            let Some(oldest) = oldest else { break };
            if let Some(removed) = state.entries.remove(&oldest) {
                state.bytes = state.bytes.saturating_sub(removed.bytes);
                state.evicted.push(removed.image);
            }
        }
    }

    /// Queue an externally replaced image handle for GPUI asset release.
    pub fn queue_evicted(&self, image: Arc<Image>) {
        self.0.lock().evicted.push(image);
    }

    /// Drain handles whose GPUI decoded asset should be released.
    pub fn take_evicted(&self) -> Vec<Arc<Image>> {
        std::mem::take(&mut self.0.lock().evicted)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn clear(&self) {
        let mut state = self.0.lock();
        let drained: Vec<Arc<Image>> = state
            .entries
            .drain()
            .map(|(_, entry)| entry.image)
            .collect();
        state.evicted.extend(drained);
        state.bytes = 0;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.0.lock().entries.len()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn bytes(&self) -> u64 {
        self.0.lock().bytes
    }
}

impl Default for TextureCache {
    fn default() -> Self {
        Self::new(DEFAULT_BUDGET)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::ImageFormat;

    fn image(id: u8) -> Arc<Image> {
        Arc::new(Image::from_bytes(ImageFormat::Webp, vec![id; 100]))
    }

    #[test]
    fn lru_evicts_least_recently_used() {
        let unit = estimate_decoded_bytes(100);
        let cache = TextureCache::new(unit * 2);
        cache.insert("a", image(1));
        cache.insert("b", image(2));
        assert!(cache.get("a").is_some());
        cache.insert("c", image(3));
        assert!(cache.get("b").is_none(), "b should be evicted");
        assert!(cache.get("a").is_some());
        assert!(cache.get("c").is_some());
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.take_evicted().len(), 1);
    }

    #[test]
    fn replacing_key_does_not_double_count() {
        let unit = estimate_decoded_bytes(100);
        let cache = TextureCache::new(unit * 2);
        cache.insert("a", image(1));
        cache.insert("a", image(2));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), unit);
        assert_eq!(cache.take_evicted().len(), 1);
    }

    #[test]
    fn repeated_replacement_does_not_leak_lru_order() {
        let unit = estimate_decoded_bytes(100);
        let cache = TextureCache::new(unit * 10);
        for id in 0..200u8 {
            cache.insert("same", image(id));
        }
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), unit);
        assert_eq!(cache.take_evicted().len(), 199);
        // Replacing the same key refreshes recency; inserting another key must
        // not evict it because of a stale duplicate LRU entry.
        cache.insert("other", image(201));
        assert!(cache.get("same").is_some());
        assert!(cache.get("other").is_some());
    }

    #[test]
    fn clear_resets_budget() {
        let cache = TextureCache::new(1000);
        cache.insert("a", image(1));
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.bytes(), 0);
        assert_eq!(cache.take_evicted().len(), 1);
    }

    #[test]
    fn oversized_entry_evicts_itself() {
        let cache = TextureCache::new(100);
        cache.insert("big", image(1));
        assert!(cache.is_empty());
        assert_eq!(cache.take_evicted().len(), 1);
    }

    #[test]
    fn decoded_estimate_is_capped_for_large_custom_wallpapers() {
        assert_eq!(estimate_decoded_bytes(usize::MAX), MAX_ESTIMATED_DECODED_BYTES);
    }
}
