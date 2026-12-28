//! Bounded LRU `ImageCache` for local cover and image resources.
//!
//! Why this exists:
//! - GPUI's default `img(path)` without an explicit cache calls `window.use_asset`,
//!   storing decoded `RenderImage` (BGRA pixels, 4 bytes/pixel) in `App.loading_assets`,
//!   which is NEVER evicted automatically.
//! - `ImageCacheItem` runs `AssetLogger::<ImageAssetLoader>::load` inside its own private
//!   `CachedLoad` instead of `loading_assets`. Dropping the `ImageCacheItem` releases the
//!   `Arc<RenderImage>` once in-flight frame references finish, and `cx.drop_image`
//!   removes its sprite-atlas tiles on all windows (the atlas also reaps dropped images
//!   automatically on subsequent frames).

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    hash, App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage, Resource,
    Window,
};

/// Conservative per-entry footprint before decoding finishes (128 KB).
/// Kept small enough that a burst of list covers does not evict already decoded
/// entries while their loads are still in flight.
const PLACEHOLDER_BYTES: u64 = 128 * 1024;

struct Entry {
    item: ImageCacheItem,
    bytes: u64,
    seq: u64,
}

pub struct BoundedImageCache {
    entries: HashMap<u64, Entry>,
    budget_bytes: u64,
    max_entries: usize,
    current_bytes: u64,
    next_seq: u64,
}

/// Pick the least-recently-used key without allocating or mutating any queue.
/// `protect` keeps the just-requested entry alive when it is the only one left,
/// avoiding decode/re-upload thrash for an oversized cover.
fn oldest_key<T>(
    entries: &HashMap<u64, T>,
    protect: u64,
    seq_of: impl Fn(&T) -> u64,
) -> Option<u64> {
    if entries.len() <= 1 {
        return None;
    }
    entries
        .iter()
        .filter(|(&key, _)| key != protect)
        .min_by_key(|(_, entry)| seq_of(entry))
        .map(|(&key, _)| key)
}

impl BoundedImageCache {
    pub fn new_entity(cx: &mut App, budget_bytes: u64, max_entries: usize) -> Entity<Self> {
        let entity = cx.new(|_| Self {
            entries: HashMap::new(),
            budget_bytes: budget_bytes.max(1024 * 1024),
            max_entries: max_entries.max(8),
            current_bytes: 0,
            next_seq: 0,
        });
        cx.observe_release(&entity, |cache, cx| cache.release_all(cx))
            .detach();
        entity
    }

    fn release_entry(entry: Entry, cx: &mut App) {
        if let Some(Ok(image)) = entry.item.get() {
            cx.drop_image(image, None);
        }
    }

    fn release_all(&mut self, cx: &mut App) {
        for (_, entry) in self.entries.drain() {
            Self::release_entry(entry, cx);
        }
        self.current_bytes = 0;
    }

    /// Release least-recently-used entries until at most `max_entries` remain.
    /// Used when playback moves on: the Now Playing page decodes full-size
    /// covers (≈1.4 MB each), so without a trim the 64 MB budget slowly fills
    /// and never returns memory to the OS while skipping tracks.
    pub fn trim_to(&mut self, max_entries: usize, cx: &mut App) {
        let target = max_entries.max(1);
        while self.entries.len() > target {
            let Some(oldest) = oldest_key(&self.entries, u64::MAX, |entry| entry.seq) else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.current_bytes = self.current_bytes.saturating_sub(entry.bytes);
                Self::release_entry(entry, cx);
            }
        }
    }

    fn evict_overflow(&mut self, cx: &mut App, protect: u64) {
        while (self.current_bytes > self.budget_bytes || self.entries.len() > self.max_entries)
            && !self.entries.is_empty()
        {
            let Some(oldest) = oldest_key(&self.entries, protect, |entry| entry.seq) else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.current_bytes = self.current_bytes.saturating_sub(entry.bytes);
                Self::release_entry(entry, cx);
            }
        }
    }
}

impl ImageCache for BoundedImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        if !self.entries.contains_key(&key) {
            self.entries.insert(
                key,
                Entry {
                    item: ImageCacheItem::new(resource, cx),
                    bytes: PLACEHOLDER_BYTES,
                    seq,
                },
            );
            self.current_bytes = self.current_bytes.saturating_add(PLACEHOLDER_BYTES);
        }
        let result = {
            let entry = self.entries.get_mut(&key).expect("just inserted");
            entry.seq = seq;
            if let Some(Ok(image)) = entry.item.get() {
                let size = image.size(0);
                let real_bytes = (size.width.0.max(0) as u64)
                    .saturating_mul(size.height.0.max(0) as u64)
                    .saturating_mul(4)
                    .max(4096);
                if entry.bytes != real_bytes {
                    self.current_bytes = self
                        .current_bytes
                        .saturating_sub(entry.bytes)
                        .saturating_add(real_bytes);
                    entry.bytes = real_bytes;
                }
            }
            entry.item.use_image(window)
        };
        self.evict_overflow(cx, key);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn oldest_key_skips_protected_entry_and_uses_seq_order() {
        let mut map: HashMap<u64, u64> = HashMap::new();
        map.insert(1, 10);
        map.insert(2, 30);
        map.insert(3, 20);
        assert_eq!(oldest_key(&map, 2, |v| *v), Some(1));
        assert_eq!(oldest_key(&map, 1, |v| *v), Some(3));
        map.remove(&3);
        map.remove(&1);
        // Only the protected entry remains: never evict it alone.
        assert_eq!(oldest_key(&map, 2, |v| *v), None);
    }
}
