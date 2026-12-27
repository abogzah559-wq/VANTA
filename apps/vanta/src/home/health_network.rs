//! The Device health page's Network card (`07` P7): each connected
//! adapter's link speed, read when the page is seen; and, when asked,
//! the latency and the packets lost to the router and to a public
//! address (1.1.1.1, as 0.1.0's) over 10 s: ten echoes to each, one a
//! second, as `ping` sends them ([`vanta_health::network`]).

use std::cell::RefCell;
use std::net::Ipv4Addr;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta_health::network::{self, Adapter, Echoes, Network, EVERY, PACKETS, PUBLIC, TIMEOUT_MS};
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::health_integrity::{fact_with, group, own_direction};
use crate::i18n::{tr, trf, trn};

/// What reads (tests: a stand-in).
pub type Reader = Arc<dyn Fn() -> Network + Send + Sync>;
/// What sends one echo: its round trip, or none (tests: a stand-in).
pub type Pinger = Arc<dyn Fn(Ipv4Addr) -> Option<u32> + Send + Sync>;

/// A test of the connection: what came back from each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Run {
    /// None: no router to send to.
    pub router: Option<(Ipv4Addr, Echoes)>,
    pub public: Echoes,
    /// The senders still sending.
    left: u8,
    id: u64,
}

impl Run {
    pub fn running(&self) -> bool {
        self.left > 0
    }
}

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    seen: Option<Network>,
    test: Option<Run>,
    runs: u64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);
static PINGER: Mutex<Option<Pinger>> = Mutex::new(None);
static STEP: Mutex<Option<Duration>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: what reads the adapters, what sends an echo and the time
/// between echoes (none: the machine's, a second); the card forgets what
/// it read and tested.
pub fn use_fakes(reader: Option<Reader>, pinger: Option<Pinger>, step: Option<Duration>) {
    *lock(&READER) = reader;
    *lock(&PINGER) = pinger;
    *lock(&STEP) = step;
    STATE.with(|s| *s.borrow_mut() = State::default());
    super::health::forget(READ);
}

/// The last test, if any (tests).
pub fn last_test() -> Option<Run> {
    STATE.with(|s| s.borrow().test.clone())
}

/// The read, by its thread's name.
const READ: &str = "vanta-network-read";

/// Read on a thread of its own; the card shows it. A finished test is
/// forgotten: it said how the network was then.
pub fn read() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.test.as_ref().is_some_and(|t| !t.running()) {
            s.test = None;
        }
    });
    let reader = lock(&READER).clone();
    let work = move || reader.map_or_else(network::read, |f| f());
    super::health::read_card(&ui, READ, read, work, |seen| {
        STATE.with(|s| s.borrow_mut().seen = Some(seen));
    });
}

/// Sends the echoes, to the router and the public address at once, on
/// threads of their own; the card shows what came back when both are
/// done.
pub fn test() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    let Some(ui) = ui.upgrade() else {
        return;
    };
    let router = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.test.as_ref().is_some_and(Run::running) {
            return Err(());
        }
        let router = s.seen.as_ref().and_then(|n| n.router);
        s.runs += 1;
        s.test = Some(Run {
            router: router.map(|r| (r, Echoes::default())),
            public: Echoes::default(),
            left: 1 + u8::from(router.is_some()),
            id: s.runs,
        });
        Ok((router, s.runs))
    });
    let Ok((router, id)) = router else {
        return;
    };
    super::health::rebuild_later();
    let pinger = lock(&PINGER).clone();
    let every = lock(&STEP).unwrap_or(EVERY);
    for to in router.into_iter().chain([PUBLIC]) {
        let Ok(poster) = ui.poster() else {
            give_up(id);
            return;
        };
        let pinger = pinger.clone();
        let started = std::thread::Builder::new()
            .name("vanta-network-echo".into())
            .spawn(move || {
                let echoes = network::measure(
                    PACKETS,
                    every,
                    || match &pinger {
                        Some(f) => f(to),
                        None => network::echo(to, TIMEOUT_MS),
                    },
                    |_| {},
                );
                poster.post(move || {
                    let done = STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        let Some(run) = s.test.as_mut().filter(|r| r.id == id) else {
                            return false;
                        };
                        match &mut run.router {
                            Some((r, e)) if *r == to && to != PUBLIC => *e = echoes,
                            _ => run.public = echoes,
                        }
                        run.left = run.left.saturating_sub(1);
                        run.left == 0
                    });
                    if done {
                        super::health::rebuild_later();
                    }
                });
            });
        if let Err(e) = started {
            crate::log::error("health", &e);
            give_up(id);
            return;
        }
    }
}

/// The test `id` could not be run: the card offers it again.
fn give_up(id: u64) {
    STATE.with(|s| {
        s.borrow_mut().test.take_if(|t| t.id == id);
    });
    super::health::rebuild_later();
}

/// A rate in bits a second, as `Get-NetAdapter` gives it ("866.7 Mbps",
/// "1 Gbps").
pub fn rate(bits: u64) -> String {
    #[allow(clippy::cast_precision_loss)] // a link speed, shown to 0.1
    let (n, unit) = if bits >= 1_000_000_000 {
        (bits as f64 / 1e9, "{} Gbps")
    } else {
        (bits as f64 / 1e6, "{} Mbps")
    };
    let mut text = format!("{n:.1}");
    if text.ends_with(".0") {
        text.truncate(text.len() - 2);
    }
    trf(unit, &[&text])
}

/// What an adapter's row says after its name: its value and caption.
pub fn adapter_words(a: &Adapter, rtl_page: bool) -> (String, String) {
    let value = match (a.receive, a.transmit) {
        (0, 0) => tr("Unknown").to_owned(),
        (r, t) if r == t => rate(r),
        (r, t) => format!("{} / {}", rate(r), rate(t)),
    };
    let name = own_direction(&a.description, rtl_page);
    let both = a.receive != a.transmit && a.receive > 0 && a.transmit > 0;
    let caption = match (a.internet, both) {
        (true, false) => trf("{}; the internet goes through it.", &[&name]),
        (true, true) => trf(
            "{}; the internet goes through it. Receiving / sending.",
            &[&name],
        ),
        (false, true) => trf("{}. Receiving / sending.", &[&name]),
        (false, false) => name,
    };
    (value, caption)
}

/// What a test's row says: its value and caption. A router may be set
/// not to answer echoes at all.
pub fn echo_words(e: &Echoes, router: bool) -> (String, String) {
    let Some(average) = e.average() else {
        let caption = if router {
            trf(
                "None of the {} came back; some routers do not answer them.",
                &[&e.sent],
            )
        } else {
            trf("None of the {} came back.", &[&e.sent])
        };
        return (tr("No answer").to_owned(), caption);
    };
    let value = if average == 0 {
        tr("< 1 ms").to_owned()
    } else {
        trf("{} ms", &[&average])
    };
    let answered = e.answered.len();
    let caption = if e.lost() == 0 {
        trn(
            "Average of {} answers; none lost.",
            answered as u64,
            &[&answered],
        )
    } else {
        trn(
            "Average of {} answers; {} of {} lost ({}%).",
            answered as u64,
            &[&answered, &e.lost(), &e.sent, &e.lost_percent()],
        )
    };
    (value, caption)
}

/// The Network card under `parent`.
pub fn build(b: &mut Builder, parent: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    let (seen, run) = STATE.with(|s| {
        let s = s.borrow();
        (s.seen.clone(), s.test.clone())
    });
    let Some(n) = seen else {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reading the network…"),
            Some(tr("Its adapters, read now.")),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Network"), vec![row])?;
        b.tree().append(parent, group.node());
        b.live(group);
        return Ok(());
    };
    let rtl = crate::i18n::is_arabic();

    let mut rows = Vec::new();
    if n.adapters.is_empty() {
        rows.push(fact_with(
            b,
            tr("Not connected"),
            tr("No network adapter is connected."),
            "",
            None,
        )?);
    }
    for a in &n.adapters {
        let (value, caption) = adapter_words(a, rtl);
        rows.push(fact_with(
            b,
            &own_direction(&a.name, rtl),
            &caption,
            &value,
            None,
        )?);
    }
    group(b, parent, tr("Adapters"), rows)?;

    let running = run.as_ref().is_some_and(Run::running);
    let caption = if running {
        tr("Sending, one a second: about 10 s.")
    } else {
        tr("Sends 10 small packets, one a second, to the router and to 1.1.1.1 (Cloudflare).")
    };
    let button = Button::new(
        &cx,
        b.tree(),
        tr(if running { "Testing…" } else { "Run" }),
        Variant::Secondary,
    )?
    .describe(caption);
    if running {
        button.set_enabled(false)?;
    }
    button.on_invoke(test);
    let head = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Connection test"),
        Some(caption),
        Trailing::Control(button.node()),
    )?
    .wrap(b.tree());
    b.live(button);
    // The two rows stand from the start: what is tested, then what came
    // back.
    let mut rows = vec![head];
    let done = run.as_ref().filter(|r| !r.running());
    let untold = || {
        if running {
            tr("Waiting for the answers…").to_owned()
        } else {
            tr("Not tested yet.").to_owned()
        }
    };
    let router = match &run {
        Some(r) => r.router.as_ref().map(|(ip, _)| *ip),
        None => n.router,
    };
    match router {
        Some(ip) => {
            let (value, caption) = match done.and_then(|r| r.router.as_ref()) {
                Some((_, e)) => echo_words(e, true),
                None => (String::new(), untold()),
            };
            rows.push(fact_with(
                b,
                &trf("Router ({})", &[&ip]),
                &caption,
                &value,
                None,
            )?);
        }
        None => rows.push(fact_with(
            b,
            tr("Router"),
            tr("The internet's route names no router to send to."),
            tr("None"),
            None,
        )?),
    }
    let (value, caption) = match done {
        Some(r) => echo_words(&r.public, false),
        None => (String::new(), untold()),
    };
    rows.push(fact_with(
        b,
        &trf("Internet ({})", &[&PUBLIC]),
        &caption,
        &value,
        None,
    )?);
    group(b, parent, tr("Latency and loss"), rows)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_as_windows_gives_them() {
        crate::i18n::set_language("en");
        assert_eq!(rate(866_700_000), "866.7 Mbps");
        assert_eq!(rate(100_000_000), "100 Mbps");
        assert_eq!(rate(1_000_000_000), "1 Gbps");
        assert_eq!(rate(2_500_000_000), "2.5 Gbps");
        assert_eq!(rate(3_000_000), "3 Mbps");
    }

    fn adapter(receive: u64, transmit: u64, internet: bool) -> Adapter {
        Adapter {
            name: "Wi-Fi".into(),
            description: "Maker Wi-Fi 6 card".into(),
            receive,
            transmit,
            internet,
            wireless: true,
        }
    }

    #[test]
    fn an_adapter_in_words() {
        crate::i18n::set_language("en");
        assert_eq!(
            adapter_words(&adapter(866_700_000, 866_700_000, true), false),
            (
                "866.7 Mbps".to_owned(),
                "Maker Wi-Fi 6 card; the internet goes through it.".to_owned()
            )
        );
        assert_eq!(
            adapter_words(&adapter(866_700_000, 144_000_000, false), false),
            (
                "866.7 Mbps / 144 Mbps".to_owned(),
                "Maker Wi-Fi 6 card. Receiving / sending.".to_owned()
            )
        );
        assert_eq!(adapter_words(&adapter(0, 0, false), false).0, "Unknown");
    }

    #[test]
    fn echoes_in_words() {
        crate::i18n::set_language("en");
        let e = Echoes {
            sent: 10,
            answered: vec![12, 14, 13, 15, 11, 12, 13, 14],
        };
        assert_eq!(
            echo_words(&e, false),
            (
                "13 ms".to_owned(),
                "Average of 8 answers; 2 of 10 lost (20%).".to_owned()
            )
        );
        let e = Echoes {
            sent: 10,
            answered: vec![0; 10],
        };
        assert_eq!(
            echo_words(&e, false),
            (
                "< 1 ms".to_owned(),
                "Average of 10 answers; none lost.".to_owned()
            )
        );
        let e = Echoes {
            sent: 10,
            answered: vec![40],
        };
        assert_eq!(
            echo_words(&e, false).1,
            "Average of 1 answer; 9 of 10 lost (90%)."
        );
        let e = Echoes {
            sent: 10,
            answered: vec![],
        };
        assert_eq!(
            echo_words(&e, false),
            (
                "No answer".to_owned(),
                "None of the 10 came back.".to_owned()
            )
        );
        assert_eq!(
            echo_words(&e, true).1,
            "None of the 10 came back; some routers do not answer them."
        );
    }
}
