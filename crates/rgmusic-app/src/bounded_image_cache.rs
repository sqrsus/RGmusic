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

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui::{
    hash, App, AppContext, Entity, ImageCache, ImageCacheError, ImageCacheItem, ImgResourceLoader,
    RenderImage, Resource, Window,
};

/// Conservative per-entry footprint before decoding finishes (256 KB).
const PLACEHOLDER_BYTES: u64 = 256 * 1024;

struct Entry {
    resource: Resource,
    item: ImageCacheItem,
    bytes: u64,
}

/// Tracks most-recently-used order of resource hashes without retaining dead keys.
#[derive(Default)]
struct LruOrder(VecDeque<u64>);

impl LruOrder {
    fn touch(&mut self, key: u64) {
        if let Some(pos) = self.0.iter().position(|k| *k == key) {
            self.0.remove(pos);
        }
        self.0.push_back(key);
    }

    fn pop_oldest(&mut self) -> Option<u64> {
        self.0.pop_front()
    }
}

pub struct BoundedImageCache {
    entries: HashMap<u64, Entry>,
    lru: LruOrder,
    budget_bytes: u64,
    max_entries: usize,
    current_bytes: u64,
}

impl BoundedImageCache {
    pub fn new_entity(cx: &mut App, budget_bytes: u64, max_entries: usize) -> Entity<Self> {
        let entity = cx.new(|_| Self {
            entries: HashMap::new(),
            lru: LruOrder::default(),
            budget_bytes: budget_bytes.max(1024 * 1024),
            max_entries: max_entries.max(8),
            current_bytes: 0,
        });
        cx.observe_release(&entity, |cache, cx| cache.release_all(cx))
            .detach();
        entity
    }

    fn release_entry(entry: Entry, cx: &mut App) {
        if let Some(Ok(image)) = entry.item.get() {
            cx.drop_image(image, None);
        }
        // Defensive cleanup in case the same resource was also touched via default use_asset.
        cx.remove_asset::<ImgResourceLoader>(&entry.resource);
    }

    fn release_all(&mut self, cx: &mut App) {
        for (_, entry) in self.entries.drain() {
            Self::release_entry(entry, cx);
        }
        self.lru = LruOrder::default();
        self.current_bytes = 0;
    }

    fn evict_overflow(&mut self, cx: &mut App) {
        while (self.current_bytes > self.budget_bytes || self.entries.len() > self.max_entries)
            && !self.entries.is_empty()
        {
            let Some(oldest) = self.lru.pop_oldest() else {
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
        if !self.entries.contains_key(&key) {
            let item = ImageCacheItem::new(resource, cx);
            self.entries.insert(
                key,
                Entry {
                    resource: resource.clone(),
                    item,
                    bytes: PLACEHOLDER_BYTES,
                },
            );
            self.current_bytes = self.current_bytes.saturating_add(PLACEHOLDER_BYTES);
        }
        self.lru.touch(key);
        let result = {
            let entry = self.entries.get_mut(&key).expect("just inserted");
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
        self.evict_overflow(cx);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_touch_moves_key_to_back_without_duplicates() {
        let mut lru = LruOrder::default();
        lru.touch(1);
        lru.touch(2);
        lru.touch(3);
        lru.touch(2);
        assert_eq!(lru.pop_oldest(), Some(1));
        assert_eq!(lru.pop_oldest(), Some(3));
        assert_eq!(lru.pop_oldest(), Some(2));
        assert_eq!(lru.pop_oldest(), None);
    }

    #[test]
    fn lru_eviction_order_is_oldest_first() {
        let mut lru = LruOrder::default();
        for k in 0..10 {
            lru.touch(k);
        }
        lru.touch(0);
        assert_eq!(lru.pop_oldest(), Some(1));
        assert_eq!(lru.pop_oldest(), Some(2));
    }
}
