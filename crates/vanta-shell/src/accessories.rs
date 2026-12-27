//! The user's Bluetooth accessories and their batteries, where Windows
//! exposes them (`04` S4's Devices page): the paired headsets, mice and
//! keyboards that are connected, each with the battery level Windows keeps
//! for it, or none.
//!
//! Two device watchers are read on a thread of their own: the paired
//! Bluetooth association endpoints (what each accessory is, its name, whether
//! it is connected) and the device nodes that carry Windows' battery
//! property, joined by their container. Windows' events wake the thread; a
//! burst of them is read once, 120 ms after the first. Nothing is polled:
//! the watch lives only while someone holds its [`Watch`].
//!
//! Ported from Muelle 0.1.34 (`crates/muelle-shell/src/accessories.rs` and
//! `apps/dock/src/accessories/worker.rs`, MIT), with the model's tests.
//! Changed here: the watchers run on a thread of this process, not in a
//! worker process; Windows' battery property is the only source (Muelle's
//! USB HID readers are not taken); keyboards are listed beside mice and
//! headsets; a watcher that stops is not restarted until the watch is
//! made again (the page opened again), so no timer runs.

// `allow(unsafe_code)`: the thread enters and leaves its WinRT apartment
// through Win32 calls with no safe wrapper.
#![allow(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

/// The most accessories listed.
pub const MAX_DEVICES: usize = 32;

/// What an accessory is, in the order the page lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Headset,
    Mouse,
    Keyboard,
}

impl Kind {
    /// The kind Windows' categories of a Bluetooth endpoint
    /// (`System.Devices.Aep.Category`) name, if it is an accessory: phones
    /// and computers are not.
    pub fn from_categories(categories: &[String]) -> Option<Self> {
        categories.iter().find_map(|category| {
            if category == "Input.Mouse" {
                Some(Self::Mouse)
            } else if category == "Input.Keyboard" {
                Some(Self::Keyboard)
            } else if category == "Audio.Headphones"
                || category.starts_with("Communication.Headset")
            {
                Some(Self::Headset)
            } else {
                None
            }
        })
    }
}

/// A connected accessory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Its container: one accessory however many endpoints it has.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Its battery, 0 to 100, where Windows has one reading of it.
    pub percent: Option<u8>,
    /// Its parts read different levels: none is shown.
    pub conflicting: bool,
}

/// Where the reading is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// The watchers have not finished their first enumeration.
    #[default]
    Loading,
    Ready,
    /// Windows' device watchers could not be made or stopped.
    Unavailable,
}

/// The accessories as last read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub state: State,
    pub devices: Vec<Device>,
}

/// A Bluetooth endpoint as read.
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Whether Windows says it is connected (unknown: not listed).
    pub connected: Option<bool>,
}

/// The connected accessories from their endpoints and the battery levels
/// read for each container: one row a container, its level where every
/// part agrees.
pub fn assemble(endpoints: Vec<Endpoint>, levels: &BTreeMap<String, BTreeSet<u8>>) -> Vec<Device> {
    let mut devices = BTreeMap::new();
    for endpoint in endpoints {
        if endpoint.connected != Some(true) {
            continue;
        }
        let values: BTreeSet<u8> = levels
            .get(&endpoint.id)
            .into_iter()
            .flatten()
            .copied()
            .filter(|value| *value <= 100)
            .collect();
        let percent = if values.len() == 1 {
            values.first().copied()
        } else {
            None
        };
        let device = Device {
            id: endpoint.id.clone(),
            name: endpoint.name,
            kind: endpoint.kind,
            percent,
            conflicting: values.len() > 1,
        };
        // A2DP, hands-free and Bluetooth LE endpoints may describe the
        // same accessory.
        devices
            .entry(endpoint.id)
            .and_modify(|old: &mut Device| {
                if device.name < old.name {
                    old.name.clone_from(&device.name);
                }
            })
            .or_insert(device);
    }
    let mut devices: Vec<_> = devices.into_values().collect();
    devices.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    devices.truncate(MAX_DEVICES);
    devices
}

#[cfg(windows)]
pub use win::{watch, Watch};

#[cfg(windows)]
mod win {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, SyncSender};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::core::{Array, Interface, Ref, GUID, HSTRING};
    use windows::Devices::Enumeration::{
        DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
    };
    use windows::Foundation::{IPropertyValue, TypedEventHandler};
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    use windows_collections::IIterable;

    use super::{assemble, Endpoint, Kind, Snapshot, State};

    /// Windows' battery level of a device node (`DEVPKEY_Bluetooth_Battery`,
    /// a byte), where its driver gives one.
    const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";
    const CONTAINER: &str = "System.Devices.ContainerId";
    const AEP_CONTAINER: &str = "System.Devices.Aep.ContainerId";
    const CONNECTED: &str = "System.Devices.Aep.IsConnected";
    const CATEGORY: &str = "System.Devices.Aep.Category";
    /// Paired Bluetooth and Bluetooth LE endpoints.
    const AEP: &str = "(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" OR System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\") AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True";
    /// Bluetooth, HID and audio device nodes: where the battery is kept.
    const NODES: &str = "System.Devices.ClassGuid:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" OR System.Devices.ClassGuid:=\"{745a17a0-74d3-11d0-b6fe-00a0c90f57da}\" OR System.Devices.ClassGuid:=\"{4d36e96c-e325-11ce-bfc1-08002be10318}\"";
    /// A burst of Windows' events is read once, this long after its first.
    const SETTLE: Duration = Duration::from_millis(120);
    /// More events than this unread and the watch gives up (Windows never
    /// sends that many for a few accessories).
    const QUEUE: usize = 256;
    /// The most endpoints or nodes kept.
    const CACHE: usize = 512;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Source {
        Endpoint,
        Node,
    }

    pub(super) enum Event {
        Add(Source, DeviceInformation),
        Update(Source, DeviceInformationUpdate),
        Remove(Source, DeviceInformationUpdate),
        Complete,
        Stopped(Source),
        Quit,
    }

    /// A device watcher and its handlers, taken off and stopped when dropped.
    struct Watcher {
        watcher: DeviceWatcher,
        tokens: [i64; 5],
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            let w = &self.watcher;
            let _ = w.Stop();
            let [added, updated, removed, complete, stopped] = self.tokens;
            let _ = w.RemoveAdded(added);
            let _ = w.RemoveUpdated(updated);
            let _ = w.RemoveRemoved(removed);
            let _ = w.RemoveEnumerationCompleted(complete);
            let _ = w.RemoveStopped(stopped);
        }
    }

    fn send(tx: &SyncSender<Event>, full: &AtomicBool, event: Event) {
        if matches!(tx.try_send(event), Err(mpsc::TrySendError::Full(_))) {
            full.store(true, Ordering::Release);
        }
    }

    fn watcher(
        source: Source,
        tx: &SyncSender<Event>,
        full: &Arc<AtomicBool>,
    ) -> windows::core::Result<Watcher> {
        let props: IIterable<HSTRING> = match source {
            Source::Endpoint => vec![AEP_CONTAINER, CONNECTED, CATEGORY],
            Source::Node => vec![CONTAINER, BATTERY],
        }
        .into_iter()
        .map(HSTRING::from)
        .collect::<Vec<_>>()
        .into();
        let (filter, kind) = match source {
            Source::Endpoint => (AEP, DeviceInformationKind::AssociationEndpoint),
            Source::Node => (NODES, DeviceInformationKind::Device),
        };
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &HSTRING::from(filter),
            &props,
            kind,
        )?;
        let (t, f) = (tx.clone(), Arc::clone(full));
        let added = watcher.Added(&TypedEventHandler::new(
            move |_, info: Ref<DeviceInformation>| {
                if let Some(info) = info.as_ref() {
                    send(&t, &f, Event::Add(source, info.clone()));
                }
                Ok(())
            },
        ))?;
        let (t, f) = (tx.clone(), Arc::clone(full));
        let updated = watcher.Updated(&TypedEventHandler::new(
            move |_, info: Ref<DeviceInformationUpdate>| {
                if let Some(info) = info.as_ref() {
                    send(&t, &f, Event::Update(source, info.clone()));
                }
                Ok(())
            },
        ))?;
        let (t, f) = (tx.clone(), Arc::clone(full));
        let removed = watcher.Removed(&TypedEventHandler::new(
            move |_, info: Ref<DeviceInformationUpdate>| {
                if let Some(info) = info.as_ref() {
                    send(&t, &f, Event::Remove(source, info.clone()));
                }
                Ok(())
            },
        ))?;
        let (t, f) = (tx.clone(), Arc::clone(full));
        let complete = watcher.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
            send(&t, &f, Event::Complete);
            Ok(())
        }))?;
        let (t, f) = (tx.clone(), Arc::clone(full));
        let stopped = watcher.Stopped(&TypedEventHandler::new(move |_, _| {
            send(&t, &f, Event::Stopped(source));
            Ok(())
        }))?;
        let w = Watcher {
            watcher,
            tokens: [added, updated, removed, complete, stopped],
        };
        w.watcher.Start()?;
        Ok(w)
    }

    fn property(info: &DeviceInformation, name: &str) -> Option<IPropertyValue> {
        info.Properties()
            .ok()?
            .Lookup(&HSTRING::from(name))
            .ok()?
            .cast()
            .ok()
    }

    fn container(info: &DeviceInformation, name: &str) -> Option<String> {
        let id = property(info, name)?.GetGuid().ok()?;
        (id != GUID::zeroed()).then(|| format!("{id:?}"))
    }

    /// The accessories from what the two watchers hold.
    fn read(
        endpoints: &BTreeMap<String, DeviceInformation>,
        nodes: &BTreeMap<String, DeviceInformation>,
    ) -> Vec<super::Device> {
        let mut levels: BTreeMap<String, BTreeSet<u8>> = BTreeMap::new();
        for node in nodes.values() {
            if let (Some(id), Some(percent)) = (
                container(node, CONTAINER),
                property(node, BATTERY)
                    .and_then(|value| value.GetUInt8().ok())
                    .filter(|value| *value <= 100),
            ) {
                levels.entry(id).or_default().insert(percent);
            }
        }
        let mut found = Vec::new();
        for info in endpoints.values() {
            let mut categories = Array::<HSTRING>::new();
            if let Some(value) = property(info, CATEGORY) {
                let _ = value.GetStringArray(&mut categories);
            }
            let categories: Vec<String> = categories.iter().map(ToString::to_string).collect();
            let Some(kind) = Kind::from_categories(&categories) else {
                continue;
            };
            let id = container(info, AEP_CONTAINER)
                .unwrap_or_else(|| info.Id().map(|id| id.to_string()).unwrap_or_default());
            let Ok(name) = info.Name() else {
                continue;
            };
            let name: String = name
                .to_string()
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            if id.is_empty() || id.len() > 512 || name.is_empty() {
                continue;
            }
            found.push(Endpoint {
                id,
                name,
                kind,
                connected: property(info, CONNECTED).and_then(|value| value.GetBoolean().ok()),
            });
        }
        assemble(found, &levels)
    }

    /// The accessories watched while it is held; dropping it ends the
    /// thread and its watchers.
    pub struct Watch {
        tx: SyncSender<Event>,
        alive: Arc<AtomicBool>,
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            self.alive.store(false, Ordering::Release);
            let _ = self.tx.try_send(Event::Quit);
        }
    }

    /// Watches the accessories on a thread of their own: `f` hears each
    /// new [`Snapshot`] (Loading first, then Ready or Unavailable), on that
    /// thread. None: the thread could not be started.
    pub fn watch(f: impl Fn(&Snapshot) + Send + 'static) -> Option<Watch> {
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let alive = Arc::new(AtomicBool::new(true));
        let (sender, live) = (tx.clone(), Arc::clone(&alive));
        thread::Builder::new()
            .name("accessories".into())
            .spawn(move || {
                // SAFETY: this thread's own apartment, left below.
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                    f(&Snapshot {
                        state: State::Unavailable,
                        devices: Vec::new(),
                    });
                    return;
                }
                run(&sender, &rx, &live, &f);
                // Devices listed as it stopped are still in there; nothing
                // more comes, its watchers are gone.
                rx.try_iter().for_each(drop);
                // SAFETY: balances the RoInitialize above; `run` dropped
                // every WinRT object it made.
                unsafe { RoUninitialize() };
            })
            .ok()?;
        Some(Watch { tx, alive })
    }

    fn run(
        tx: &SyncSender<Event>,
        rx: &mpsc::Receiver<Event>,
        alive: &AtomicBool,
        f: &dyn Fn(&Snapshot),
    ) {
        let full = Arc::new(AtomicBool::new(false));
        let mut last = Snapshot::default();
        f(&last);
        let mut watchers: [Option<Watcher>; 2] = [
            watcher(Source::Endpoint, tx, &full).ok(),
            watcher(Source::Node, tx, &full).ok(),
        ];
        let (mut endpoints, mut nodes) = (BTreeMap::new(), BTreeMap::new());
        // Read once soon even if nothing comes: Windows' Bluetooth
        // endpoints may never say their enumeration is complete.
        let mut due = Some(Instant::now() + SETTLE);
        loop {
            if !alive.load(Ordering::Acquire) {
                break;
            }
            let unavailable = watchers.iter().all(Option::is_none) || full.load(Ordering::Acquire);
            if unavailable {
                let none = Snapshot {
                    state: State::Unavailable,
                    devices: Vec::new(),
                };
                if none != last {
                    f(&none);
                }
                watchers = [None, None];
                // Nothing more comes: wait for the end.
                while !matches!(rx.recv(), Ok(Event::Quit) | Err(_)) {}
                break;
            }
            let event = match due {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(event) => Some(event),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(event) => Some(event),
                    Err(_) => break,
                },
            };
            let Some(event) = event else {
                due = None;
                let now = Snapshot {
                    state: State::Ready,
                    devices: read(&endpoints, &nodes),
                };
                if now != last {
                    f(&now);
                    last = now;
                }
                continue;
            };
            match event {
                Event::Quit => break,
                Event::Add(source, info) => {
                    let Ok(id) = info.Id() else { continue };
                    let map = if source == Source::Endpoint {
                        &mut endpoints
                    } else {
                        &mut nodes
                    };
                    if map.len() < CACHE {
                        map.insert(id.to_string(), info);
                    }
                }
                Event::Update(source, update) => {
                    let Ok(id) = update.Id() else { continue };
                    let map = if source == Source::Endpoint {
                        &endpoints
                    } else {
                        &nodes
                    };
                    if let Some(info) = map.get(&id.to_string()) {
                        let _ = info.Update(&update);
                    }
                }
                Event::Remove(source, update) => {
                    let Ok(id) = update.Id() else { continue };
                    let map = if source == Source::Endpoint {
                        &mut endpoints
                    } else {
                        &mut nodes
                    };
                    map.remove(&id.to_string());
                }
                Event::Complete => {}
                Event::Stopped(source) => {
                    watchers[source as usize] = None;
                    if source == Source::Endpoint {
                        endpoints.clear();
                    } else {
                        nodes.clear();
                    }
                }
            }
            due.get_or_insert_with(|| Instant::now() + SETTLE);
        }
        drop(watchers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, connected: Option<bool>) -> Endpoint {
        Endpoint {
            id: id.into(),
            name: "Same name".into(),
            kind: Kind::Mouse,
            connected,
        }
    }

    #[test]
    fn only_confirmed_connections_are_shown() {
        assert!(assemble(
            vec![endpoint("off", Some(false)), endpoint("unknown", None)],
            &BTreeMap::new()
        )
        .is_empty());
    }

    #[test]
    fn zero_missing_and_conflicting_levels_remain_distinct() {
        let rows = assemble(
            vec![
                endpoint("a", Some(true)),
                endpoint("b", Some(true)),
                endpoint("c", Some(true)),
            ],
            &BTreeMap::from([
                ("a".into(), BTreeSet::from([0])),
                ("c".into(), BTreeSet::from([20, 80])),
            ]),
        );
        assert_eq!(rows[0].percent, Some(0));
        assert_eq!(rows[1].percent, None);
        assert!(!rows[1].conflicting);
        assert_eq!(rows[2].percent, None);
        assert!(rows[2].conflicting);
    }

    #[test]
    fn identities_not_names_deduplicate_endpoints() {
        let rows = assemble(
            vec![
                endpoint("a", Some(true)),
                endpoint("a", Some(true)),
                endpoint("b", Some(true)),
            ],
            &BTreeMap::new(),
        );
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn cached_computers_and_phones_are_not_accessories() {
        assert_eq!(Kind::from_categories(&["Communication.Phone".into()]), None);
        assert_eq!(Kind::from_categories(&["Computer.Laptop".into()]), None);
        assert_eq!(
            Kind::from_categories(&["Input.Mouse".into()]),
            Some(Kind::Mouse)
        );
        assert_eq!(
            Kind::from_categories(&["Input.Keyboard".into()]),
            Some(Kind::Keyboard)
        );
        assert_eq!(
            Kind::from_categories(&["Communication.Headset.Wireless".into()]),
            Some(Kind::Headset)
        );
    }

    #[test]
    fn headsets_come_first_then_mice_then_keyboards() {
        let mut rows = vec![
            Endpoint {
                id: "k".into(),
                name: "Keys".into(),
                kind: Kind::Keyboard,
                connected: Some(true),
            },
            endpoint("m", Some(true)),
        ];
        rows.push(Endpoint {
            id: "h".into(),
            name: "Buds".into(),
            kind: Kind::Headset,
            connected: Some(true),
        });
        let kinds: Vec<Kind> = assemble(rows, &BTreeMap::new())
            .iter()
            .map(|d| d.kind)
            .collect();
        assert_eq!(kinds, [Kind::Headset, Kind::Mouse, Kind::Keyboard]);
    }

    /// This computer's accessories: the watch says Loading, then lists them
    /// (or says Windows cannot) within a few seconds, and its thread ends
    /// when it is dropped. It reads Windows' device metadata only.
    #[cfg(windows)]
    #[test]
    fn the_watch_lists_this_computer_s_accessories_and_ends() {
        use std::sync::mpsc;
        use std::time::Duration;
        let (tx, rx) = mpsc::channel();
        let watch = watch(move |s| {
            let _ = tx.send(s.clone());
        })
        .expect("the thread");
        let first = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a first snapshot");
        assert_eq!(first.state, State::Loading);
        let next = rx.recv_timeout(Duration::from_secs(10)).expect("a reading");
        assert_ne!(next.state, State::Loading);
        assert!(next.devices.len() <= MAX_DEVICES);
        assert!(next
            .devices
            .iter()
            .all(|d| d.percent.is_none_or(|p| p <= 100)));
        drop(watch);
        // The thread ends: its sender goes with it.
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            match rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => panic!("the thread did not end"),
            }
        }
    }
}
