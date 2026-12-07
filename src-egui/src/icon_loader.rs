//! Shapes of the icon library made ready off the UI thread: read from this
//! PC when they are kept, else fetched several in one request per
//! collection, then drawn as small pictures. Each is handed back as soon as
//! it is ready, so a page of results fills in as it comes.
//!
//! The workers sleep until asked and end when the `Loader` is dropped: no
//! thread stays behind a closed sheet.

use crate::glyph_icon;
use crate::iconify;
use image::RgbaImage;
use std::collections::BTreeMap;
use std::sync::{mpsc, Arc, Mutex};

/// Workers per loader: a page of results is of several collections, each
/// one request, and they are waited on side by side.
const WORKERS: usize = 4;

/// A shape made ready (or not: `svg` is `None` when it could not be had).
pub struct Ready {
    pub id: String,
    pub svg: Option<Arc<String>>,
    /// The shape drawn `side` pixels square: in white when it takes a
    /// colour (the caller tints it), in its own colours otherwise.
    pub thumb: Option<RgbaImage>,
}

/// A shape to make ready: its id and whether it carries its own colours.
pub type Want = (String, bool);

pub struct Loader {
    jobs: Option<mpsc::Sender<Vec<Want>>>,
    ready: mpsc::Receiver<Ready>,
}

/// How several shapes of one collection are fetched at once.
type FetchMany<'a> = dyn Fn(&str, &[&str]) -> Vec<(String, String)> + 'a;

/// The wanted shapes by collection, names in the order asked, each once.
pub fn by_collection(ids: &[String]) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in ids {
        if let Some((prefix, name)) = iconify::parts(id) {
            let names = out.entry(prefix.to_owned()).or_default();
            if !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
    }
    out
}

/// The wanted shapes as jobs: one per collection, in the order each
/// collection was first asked for (what is at the top of the page first);
/// ids that are not the library's together at the end.
pub fn split(wants: Vec<Want>) -> Vec<Vec<Want>> {
    let mut jobs: Vec<(Option<String>, Vec<Want>)> = Vec::new();
    for want in wants {
        let prefix = iconify::parts(&want.0).map(|(p, _)| p.to_owned());
        match jobs.iter_mut().find(|(p, _)| *p == prefix) {
            Some((_, job)) => job.push(want),
            None => jobs.push((prefix, vec![want])),
        }
    }
    jobs.sort_by_key(|(p, _)| p.is_none());
    jobs.into_iter().map(|(_, job)| job).collect()
}

fn drawn(svg: &str, palette: bool, side: u32) -> Option<RgbaImage> {
    glyph_icon::draw_svg(svg, (!palette).then_some([255, 255, 255]), side)
}

/// Makes one batch ready, handing each shape to `out` as it is done: the
/// kept ones first (no waiting on the library for what is already here),
/// then the others, one request per collection (`many`: the collection's
/// prefix and the names wanted, giving the shapes that came by id); a shape
/// the batch did not bring is asked for by itself.
fn work(
    wants: &[Want],
    side: u32,
    kept: &dyn Fn(&str) -> Option<String>,
    many: &FetchMany<'_>,
    one: &dyn Fn(&str) -> Option<String>,
    out: &mut dyn FnMut(Ready) -> bool,
) {
    let palette = |id: &str| wants.iter().any(|(i, p)| i == id && *p);
    let mut give = |id: &str, svg: Option<String>| {
        let thumb = svg.as_deref().and_then(|s| drawn(s, palette(id), side));
        out(Ready {
            id: id.to_owned(),
            // A picture that cannot be drawn is no shape at all.
            svg: svg.filter(|_| thumb.is_some()).map(Arc::new),
            thumb,
        })
    };
    let mut missing = Vec::new();
    for (id, _) in wants {
        match kept(id) {
            Some(svg) => {
                if !give(id, Some(svg)) {
                    return;
                }
            }
            None => missing.push(id.clone()),
        }
    }
    for (prefix, names) in by_collection(&missing) {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let came = many(&prefix, &names);
        for name in &names {
            let id = format!("{prefix}:{name}");
            let svg = came
                .iter()
                .find(|(i, _)| *i == id)
                .map(|(_, s)| s.clone())
                .or_else(|| one(&id));
            if !give(&id, svg) {
                return;
            }
        }
    }
    // An id that is not one of the library's is answered too, so nobody
    // waits for it for ever.
    for id in missing.iter().filter(|id| iconify::parts(id).is_none()) {
        if !give(id, None) {
            return;
        }
    }
}

impl Loader {
    /// A loader whose pictures are `side` pixels square. `wake` is called
    /// after each shape is ready (to ask for a repaint).
    pub fn new(side: u32, wake: impl Fn() + Send + Sync + 'static) -> Loader {
        let (jobs, job_rx) = mpsc::channel::<Vec<Want>>();
        let (ready_tx, ready) = mpsc::channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let wake = Arc::new(wake);
        for n in 0..WORKERS {
            let (job_rx, ready_tx, wake) = (job_rx.clone(), ready_tx.clone(), wake.clone());
            let _ = std::thread::Builder::new()
                .name(format!("icon-shapes-{n}"))
                .spawn(move || loop {
                    // Asleep until a batch comes; ended when the loader goes.
                    let job = match job_rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    let Ok(wants) = job else {
                        return;
                    };
                    work(
                        &wants,
                        side,
                        &iconify::kept_svg,
                        &|prefix, names| iconify::svgs(prefix, names).unwrap_or_default(),
                        &|id| iconify::svg(id).ok(),
                        &mut |r| {
                            let sent = ready_tx.send(r).is_ok();
                            wake();
                            sent
                        },
                    );
                });
        }
        Loader {
            jobs: Some(jobs),
            ready,
        }
    }

    /// Asks for these shapes. Returns at once. Each collection's shapes
    /// are a job of their own, so one slow answer holds back only its own.
    pub fn ask(&self, wants: Vec<Want>) {
        let Some(jobs) = &self.jobs else {
            return;
        };
        for job in split(wants) {
            let _ = jobs.send(job);
        }
    }

    /// The shapes made ready since the last call.
    pub fn take(&self) -> Vec<Ready> {
        self.ready.try_iter().collect()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // The workers' `recv` fails once the sender is gone: they end.
        self.jobs = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="currentColor" d="M2 2h20v20H2z"/></svg>"#;

    fn wants(ids: &[&str]) -> Vec<Want> {
        ids.iter().map(|i| ((*i).to_owned(), false)).collect()
    }

    #[test]
    fn shapes_are_grouped_by_collection_each_once() {
        let ids: Vec<String> = [
            "mdi:home",
            "tabler:home",
            "mdi:account",
            "mdi:home",
            "bad id",
            "a:../x",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let got = by_collection(&ids);
        assert_eq!(got.len(), 2);
        assert_eq!(got["mdi"], ["home", "account"]);
        assert_eq!(got["tabler"], ["home"]);
    }

    #[test]
    fn each_collection_is_a_job_of_its_own() {
        let jobs = split(wants(&[
            "tabler:a", "mdi:b", "odd", "tabler:c", "mdi:d", "logos:e",
        ]));
        let ids: Vec<Vec<&str>> = jobs
            .iter()
            .map(|j| j.iter().map(|(i, _)| i.as_str()).collect())
            .collect();
        assert_eq!(
            ids,
            [
                vec!["tabler:a", "tabler:c"],
                vec!["mdi:b", "mdi:d"],
                vec!["logos:e"],
                vec!["odd"]
            ]
        );
        assert!(split(Vec::new()).is_empty());
    }

    #[test]
    fn kept_shapes_come_first_and_the_rest_in_one_request_per_collection() {
        let asked = Mutex::new(Vec::new());
        let singles = Mutex::new(Vec::new());
        let mut got = Vec::new();
        work(
            &wants(&[
                "mdi:a",
                "mdi:kept",
                "tabler:b",
                "mdi:c",
                "mdi:lost",
                "not an id",
            ]),
            16,
            &|id| (id == "mdi:kept").then(|| SVG.to_owned()),
            &|prefix, names| {
                asked
                    .lock()
                    .unwrap()
                    .push((prefix.to_owned(), names.join(",")));
                // The batch brings all but "lost".
                names
                    .iter()
                    .filter(|n| **n != "lost")
                    .map(|n| (format!("{prefix}:{n}"), SVG.to_owned()))
                    .collect()
            },
            &|id| {
                singles.lock().unwrap().push(id.to_owned());
                None
            },
            &mut |r| {
                got.push(r);
                true
            },
        );
        let order: Vec<&str> = got.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            order,
            [
                "mdi:kept",
                "mdi:a",
                "mdi:c",
                "mdi:lost",
                "tabler:b",
                "not an id"
            ]
        );
        assert_eq!(
            *asked.lock().unwrap(),
            [
                ("mdi".to_owned(), "a,c,lost".to_owned()),
                ("tabler".to_owned(), "b".to_owned())
            ]
        );
        // Only what the batch did not bring is asked for alone.
        assert_eq!(*singles.lock().unwrap(), ["mdi:lost"]);
        for r in &got {
            let have = !matches!(r.id.as_str(), "mdi:lost" | "not an id");
            assert_eq!(r.svg.is_some(), have, "{}", r.id);
            assert_eq!(r.thumb.is_some(), have, "{}", r.id);
            if let Some(t) = &r.thumb {
                assert_eq!(t.dimensions(), (16, 16));
                // Drawn in white, for the caller to tint.
                assert_eq!(t.get_pixel(8, 8).0, [255, 255, 255, 255]);
            }
        }
    }

    #[test]
    fn something_that_is_not_a_picture_is_not_a_shape() {
        let mut got = Vec::new();
        work(
            &wants(&["mdi:odd"]),
            16,
            &|_| Some("<html>Bad gateway</html>".to_owned()),
            &|_, _| Vec::new(),
            &|_| None,
            &mut |r| {
                got.push(r);
                true
            },
        );
        assert_eq!(got.len(), 1);
        assert!(got[0].svg.is_none() && got[0].thumb.is_none());
    }

    #[test]
    fn work_stops_when_nobody_listens() {
        let fetched = Mutex::new(0);
        let mut given = 0;
        work(
            &wants(&["mdi:kept", "mdi:a", "tabler:b"]),
            16,
            &|id| (id == "mdi:kept").then(|| SVG.to_owned()),
            &|_, _| {
                *fetched.lock().unwrap() += 1;
                Vec::new()
            },
            &|_| None,
            &mut |_| {
                given += 1;
                false
            },
        );
        assert_eq!(given, 1);
        assert_eq!(
            *fetched.lock().unwrap(),
            0,
            "the library is not asked for a closed sheet"
        );
    }

    #[test]
    fn a_shape_with_its_own_colours_keeps_them() {
        let red = SVG.replace("currentColor", "#ff0000");
        let mut got = Vec::new();
        work(
            &[("logos:x".to_owned(), true)],
            16,
            &|_| Some(red.clone()),
            &|_, _| Vec::new(),
            &|_| None,
            &mut |r| {
                got.push(r);
                true
            },
        );
        assert_eq!(
            got[0].thumb.as_ref().unwrap().get_pixel(8, 8).0,
            [255, 0, 0, 255]
        );
    }

    #[test]
    fn the_workers_end_with_the_loader() {
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        let loader = Loader::new(16, move || {
            w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        // Nothing asked: nothing done, nobody woken.
        assert!(loader.take().is_empty());
        loader.ask(Vec::new());
        // An id that is not the library's is answered without any request.
        loader.ask(wants(&["not an id"]));
        let t = std::time::Instant::now();
        let mut got = Vec::new();
        while got.is_empty() && t.elapsed() < std::time::Duration::from_secs(5) {
            got = loader.take();
            std::thread::yield_now();
        }
        assert_eq!(got.len(), 1);
        assert!(got[0].svg.is_none());
        assert_eq!(woken.load(std::sync::atomic::Ordering::Relaxed), 1);
        drop(loader);
    }
}
