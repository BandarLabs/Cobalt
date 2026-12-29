//! One document per cache. A turn, a restored position and a different view
//! may all describe the same rectangle. Keep only the validated raster bytes.
use std::collections::VecDeque;
use std::sync::Arc;

// Room for the previous, current and prefetched 4 MiB colour replies.
// The entry limit also bounds metadata for narrow strips and small pages.
const BYTES: usize = 12 * 1024 * 1024;
const ENTRIES: usize = 6;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Region {
    pub page: u32,
    pub edges: [u16; 4],
    pub width: u16,
    pub height: u16,
    pub colour: bool,
}

#[derive(Default)]
pub(super) struct Cache(VecDeque<(Region, Arc<[u8]>)>);

impl Cache {
    pub fn get(&mut self, key: Region) -> Option<Arc<[u8]>> {
        let index = self.0.iter().position(|(region, _)| *region == key)?;
        let entry = self.0.remove(index)?;
        let data = Arc::clone(&entry.1);
        self.0.push_front(entry);
        Some(data)
    }

    pub fn insert(&mut self, key: Region, data: &[u8]) {
        if data.len() > BYTES {
            return;
        }
        self.0.retain(|(region, _)| *region != key);
        let mut size = data.len() + self.0.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
        while self.0.len() >= ENTRIES || size > BYTES {
            if let Some((_, old)) = self.0.pop_back() {
                size -= old.len();
            }
        }
        self.0.push_front((key, Arc::from(data)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Region = Region {
        page: 0,
        edges: [0, 0, 10000, 10000],
        width: 1072,
        height: 1448,
        colour: false,
    };

    #[test]
    fn hits_refresh_the_oldest_entry_and_match_the_entire_request() {
        let mut cache = Cache::default();
        for page in 0..u32::try_from(ENTRIES).unwrap() {
            cache.insert(Region { page, ..PAGE }, &[1]);
        }
        let original = cache.get(PAGE).unwrap();
        cache.insert(Region { page: 9, ..PAGE }, &[2]);
        assert!(Arc::ptr_eq(&original, &cache.get(PAGE).unwrap()));
        for miss in [
            Region { page: 1, ..PAGE },
            Region { width: 700, ..PAGE },
            Region {
                height: 800,
                ..PAGE
            },
            Region {
                colour: true,
                ..PAGE
            },
            Region {
                edges: [0, 0, 5000, 10000],
                ..PAGE
            },
        ] {
            assert!(cache.get(miss).is_none());
        }
    }

    #[test]
    fn large_replies_evict_by_bytes_before_the_entry_limit() {
        let mut cache = Cache::default();
        let reply = vec![1; BYTES / 3];
        for page in 0..4 {
            cache.insert(Region { page, ..PAGE }, &reply);
        }
        assert!(cache.get(PAGE).is_none());
        assert_eq!(cache.0.len(), 3);
    }
}
