//! The pictures of the people the island shows, from Discord's picture
//! host. They are kept in memory while the island is on, never on the
//! drive. A thread fetches those that are missing and ends once none is.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use vanta_shell::icons::IconImage;

use super::call::Picture;
use super::web::Web;
use crate::desktop_icons::Com;

/// As many are kept as people show in a long evening.
pub const KEPT: usize = 64;

/// The largest side kept, and the most pixels one may have.
const SIDE: u32 = 128;
const PIXELS: u64 = 16_000_000;

/// One that did not come is asked for again after this long.
const AGAIN: Duration = Duration::from_secs(60);

enum Entry {
    Here(Arc<IconImage>),
    Asked,
    Missing(Instant),
}

#[derive(Default)]
struct Held {
    all: HashMap<Picture, Entry>,
    /// In the order they were first asked for.
    order: VecDeque<Picture>,
    wanted: VecDeque<Picture>,
    fetching: bool,
}

impl Held {
    fn put(&mut self, of: &Picture, entry: Entry) {
        if self.all.insert(of.clone(), entry).is_none() {
            self.order.push_back(of.clone());
        }
        while self.order.len() > KEPT {
            if let Some(old) = self.order.pop_front() {
                self.all.remove(&old);
            }
        }
    }
}

struct Inner {
    web: Arc<dyn Web>,
    held: Mutex<Held>,
    wake: Mutex<Box<dyn Fn() + Send>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Pictures(Arc<Inner>);

impl Pictures {
    /// `wake` runs on the fetching thread each time one came.
    pub fn new(web: Arc<dyn Web>, wake: impl Fn() + Send + 'static) -> Self {
        Self(Arc::new(Inner {
            web,
            held: Mutex::default(),
            wake: Mutex::new(Box::new(wake)),
        }))
    }

    /// The picture, when it is here; otherwise it is fetched.
    pub fn get(&self, of: &Picture) -> Option<Arc<IconImage>> {
        let mut held = lock(&self.0.held);
        match held.all.get(of) {
            Some(Entry::Here(image)) => return Some(Arc::clone(image)),
            Some(Entry::Asked) => return None,
            Some(Entry::Missing(since)) if since.elapsed() < AGAIN => return None,
            Some(Entry::Missing(_)) | None => {}
        }
        held.put(of, Entry::Asked);
        held.wanted.push_back(of.clone());
        if !held.fetching {
            // The thread holds the pictures weakly: with the island gone it
            // ends after the one it is at.
            let inner = Arc::downgrade(&self.0);
            held.fetching = std::thread::Builder::new()
                .name("discord-pictures".into())
                .spawn(move || {
                    let _com = Com::new();
                    while inner.upgrade().is_some_and(|i| i.fetch()) {}
                })
                .is_ok();
        }
        None
    }
}

impl Inner {
    /// Fetches the next one; whether there was one.
    fn fetch(&self) -> bool {
        let next = {
            let mut held = lock(&self.held);
            let next = held.wanted.pop_front();
            held.fetching = next.is_some();
            next
        };
        let Some(of) = next else {
            return false;
        };
        let image = self
            .web
            .picture(of.path())
            .and_then(|bytes| vanta_shell::imagery::decode(&bytes, SIDE, PIXELS));
        let came = image.is_some();
        let entry = match image {
            Some(i) => Entry::Here(Arc::new(i)),
            None => Entry::Missing(Instant::now()),
        };
        lock(&self.held).put(&of, entry);
        if came {
            lock(&self.wake)();
        }
        true
    }
}
