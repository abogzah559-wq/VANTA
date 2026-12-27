//! The network (`07` P7, Network): each connected adapter's link speed,
//! and, when asked, the latency and the packets lost to the router and
//! to a public address over 10 s. Read without rights: the adapters and
//! the route as `Get-NetAdapter` and `Find-NetRoute` give them, the
//! echoes as `ping` sends them (32 bytes each).
//!
//! Shown: the adapters that are up and are the computer's own, and the
//! one the internet goes through whatever it is (a VPN's); not the ones
//! a program makes and leaves up (a virtual machine's).

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

/// The public address: Cloudflare's anycast, as 0.1.0 used it.
pub const PUBLIC: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
/// Echoes sent to each, one a second: 10 s.
pub const PACKETS: u32 = 10;
pub const EVERY: Duration = Duration::from_secs(1);
/// An echo with no answer within a second is lost: the next is due.
pub const TIMEOUT_MS: u32 = 1000;

/// A connected adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// Its name in Windows ("Wi-Fi", "Ethernet").
    pub name: String,
    /// The hardware's own name.
    pub description: String,
    /// Bits a second, each way; 0 when Windows does not know.
    pub receive: u64,
    pub transmit: u64,
    /// The internet goes through it.
    pub internet: bool,
    pub wireless: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Network {
    /// The internet's adapter first.
    pub adapters: Vec<Adapter>,
    /// The router the internet goes through (none: no route, or a
    /// network with no router).
    pub router: Option<Ipv4Addr>,
}

/// Whether an adapter shows: up, and the computer's own or the
/// internet's; never the loopback.
pub fn shown(up: bool, hardware: bool, internet: bool, if_type: u32) -> bool {
    const LOOPBACK: u32 = 24;
    up && if_type != LOOPBACK && (hardware || internet)
}

/// A link speed Windows gives as "unknown" is none.
pub fn speed(bits: u64) -> u64 {
    if bits == u64::MAX {
        0
    } else {
        bits
    }
}

/// What came back of the echoes sent to one address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Echoes {
    pub sent: u32,
    /// Each answer's round trip, ms (as `ping` gives it).
    pub answered: Vec<u32>,
}

impl Echoes {
    pub fn lost(&self) -> u32 {
        self.sent
            .saturating_sub(u32::try_from(self.answered.len()).unwrap_or(u32::MAX))
    }

    /// The share lost, whole per cent, as `ping` says it.
    pub fn lost_percent(&self) -> u32 {
        (self.lost() * 100).checked_div(self.sent).unwrap_or(0)
    }

    /// The answers' average round trip, ms, rounded.
    pub fn average(&self) -> Option<u32> {
        let n = u64::try_from(self.answered.len()).ok().filter(|n| *n > 0)?;
        let sum: u64 = self.answered.iter().map(|t| u64::from(*t)).sum();
        u32::try_from((sum + n / 2) / n).ok()
    }
}

/// Sends `count` echoes `every` apart from the first, each by `echo`
/// (its round trip, or none when lost), telling `each` after each.
pub fn measure(
    count: u32,
    every: Duration,
    mut echo: impl FnMut() -> Option<u32>,
    mut each: impl FnMut(&Echoes),
) -> Echoes {
    let start = Instant::now();
    let mut echoes = Echoes::default();
    for i in 0..count {
        let due = start + every * i;
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        echoes.sent += 1;
        if let Some(ms) = echo() {
            echoes.answered.push(ms);
        }
        each(&echoes);
    }
    echoes
}

#[cfg(windows)]
pub use machine::{echo, read};

#[cfg(windows)]
#[allow(unsafe_code)]
mod machine {
    use std::net::Ipv4Addr;

    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GetBestRoute2, GetIfEntry2, IcmpCloseHandle, IcmpCreateFile,
        IcmpSendEcho, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GAA_FLAG_SKIP_UNICAST, ICMP_ECHO_REPLY, IF_TYPE_IEEE80211, IP_ADAPTER_ADDRESSES_LH,
        IP_SUCCESS, MIB_IF_ROW2, MIB_IPFORWARD_ROW2,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{
        AF_INET, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_INET,
    };

    use super::{shown, speed, Adapter, Network, PUBLIC};

    fn address(ip: Ipv4Addr) -> SOCKADDR_INET {
        SOCKADDR_INET {
            Ipv4: SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(ip.octets()),
                    },
                },
                ..SOCKADDR_IN::default()
            },
        }
    }

    /// The adapter (its LUID) and the router the public address is
    /// reached through.
    fn route() -> (Option<u64>, Option<Ipv4Addr>) {
        let to = address(PUBLIC);
        let mut row = MIB_IPFORWARD_ROW2::default();
        let mut from = SOCKADDR_INET::default();
        // SAFETY: plain structures that outlive the call; the unions are
        // read as the IPv4 route Windows filled.
        unsafe {
            if GetBestRoute2(None, 0, None, &to, 0, &mut row, &mut from) != NO_ERROR {
                return (None, None);
            }
            let next = row.NextHop.Ipv4.sin_addr.S_un.S_addr;
            let router = (next != 0).then(|| Ipv4Addr::from(next.to_ne_bytes()));
            (Some(row.InterfaceLuid.Value), router)
        }
    }

    /// Whether the adapter is the computer's own (`Get-NetAdapter`'s
    /// HardwareInterface).
    fn hardware(luid: u64) -> bool {
        let mut row = MIB_IF_ROW2::default();
        row.InterfaceLuid.Value = luid;
        // SAFETY: a row that outlives the call, its LUID set.
        unsafe {
            GetIfEntry2(&mut row) == NO_ERROR && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
        }
    }

    fn wide(p: windows::core::PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: Windows' NUL-terminated string, alive with the list.
        unsafe { p.to_string() }.unwrap_or_default()
    }

    /// The adapters shown and the internet's router.
    pub fn read() -> Network {
        let (internet, router) = route();
        let mut adapters = Vec::new();
        let flags = GAA_FLAG_SKIP_UNICAST
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size = 16 * 1024u32;
        // 8-byte aligned, as the list's pointers want.
        let mut buffer: Vec<u64> = Vec::new();
        for _ in 0..3 {
            buffer = vec![0u64; (size as usize).div_ceil(8)];
            // SAFETY: a buffer of `size` bytes that outlives the call.
            let got = unsafe {
                GetAdaptersAddresses(
                    0,
                    flags,
                    None,
                    Some(buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()),
                    &mut size,
                )
            };
            if got == ERROR_BUFFER_OVERFLOW.0 {
                continue;
            }
            if got != NO_ERROR.0 {
                return Network { adapters, router };
            }
            let mut at = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            // SAFETY: Windows' list in `buffer`, each entry's `Next` the
            // following one or null.
            while let Some(a) = unsafe { at.as_ref() } {
                // SAFETY: the LUID's two views are the same 8 bytes.
                let luid = unsafe { a.Luid.Value };
                let on_internet = internet == Some(luid);
                if shown(
                    a.OperStatus == IfOperStatusUp,
                    hardware(luid),
                    on_internet,
                    a.IfType,
                ) {
                    adapters.push(Adapter {
                        name: wide(a.FriendlyName),
                        description: wide(a.Description),
                        receive: speed(a.ReceiveLinkSpeed),
                        transmit: speed(a.TransmitLinkSpeed),
                        internet: on_internet,
                        wireless: a.IfType == IF_TYPE_IEEE80211,
                    });
                }
                at = a.Next;
            }
            break;
        }
        drop(buffer);
        adapters.sort_by(|a, b| {
            b.internet
                .cmp(&a.internet)
                .then_with(|| a.name.cmp(&b.name))
        });
        Network { adapters, router }
    }

    /// One echo to `to`, 32 bytes as `ping`'s: its round trip (ms), or
    /// none when nothing came back within `timeout_ms`.
    pub fn echo(to: Ipv4Addr, timeout_ms: u32) -> Option<u32> {
        const DATA: &[u8; 32] = b"abcdefghijklmnopqrstuvwabcdefghi";
        // SAFETY: a handle closed below; the data and an aligned reply
        // buffer, larger than a reply with its data and an error's 8
        // bytes, outlive the call.
        unsafe {
            let handle = IcmpCreateFile().ok()?;
            let mut reply = [0u64; 32];
            let got = IcmpSendEcho(
                handle,
                u32::from_ne_bytes(to.octets()),
                DATA.as_ptr().cast(),
                32,
                None,
                reply.as_mut_ptr().cast(),
                u32::try_from(std::mem::size_of_val(&reply)).unwrap_or(0),
                timeout_ms,
            );
            let _ = IcmpCloseHandle(handle);
            if got == 0 {
                return None;
            }
            let r = reply.as_ptr().cast::<ICMP_ECHO_REPLY>().read();
            (r.Status == IP_SUCCESS).then_some(r.RoundTripTime)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_adapters_shown() {
        // Wi-Fi, up, the internet's.
        assert!(shown(true, true, true, 71));
        // A second card, up.
        assert!(shown(true, true, false, 6));
        // A virtual machine's adapter, up.
        assert!(!shown(true, false, false, 6));
        // A VPN the internet goes through.
        assert!(shown(true, false, true, 6));
        // Not connected.
        assert!(!shown(false, true, false, 6));
        // The loopback.
        assert!(!shown(true, false, true, 24));
        assert_eq!(speed(u64::MAX), 0);
        assert_eq!(speed(866_700_000), 866_700_000);
    }

    #[test]
    fn echoes_in_numbers() {
        let e = Echoes {
            sent: 10,
            answered: vec![12, 14, 13, 15, 11, 12, 13, 14],
        };
        assert_eq!(e.lost(), 2);
        assert_eq!(e.lost_percent(), 20);
        // 104 / 8 = 13.
        assert_eq!(e.average(), Some(13));
        let e = Echoes {
            sent: 3,
            answered: vec![1, 1, 2],
        };
        // 4 / 3 = 1.33.
        assert_eq!(e.average(), Some(1));
        assert_eq!(e.lost_percent(), 0);
        let e = Echoes {
            sent: 3,
            answered: vec![1, 2, 2],
        };
        assert_eq!(e.average(), Some(2));
        let none = Echoes {
            sent: 10,
            answered: vec![],
        };
        assert_eq!(none.average(), None);
        assert_eq!(none.lost(), 10);
        assert_eq!(none.lost_percent(), 100);
        let e = Echoes {
            sent: 3,
            answered: vec![5],
        };
        // As ping: 2 of 3 is 66 %.
        assert_eq!(e.lost_percent(), 66);
        assert_eq!(Echoes::default().lost_percent(), 0);
    }

    #[test]
    fn echoes_are_sent_one_a_step_and_told_each_time() {
        let mut answers = [Some(3), None, Some(5), Some(4)].into_iter();
        let mut told = Vec::new();
        let start = Instant::now();
        let e = measure(
            4,
            Duration::from_millis(20),
            || answers.next().flatten(),
            |e| told.push((e.sent, e.answered.len())),
        );
        // Three steps after the first.
        assert!(start.elapsed() >= Duration::from_millis(60));
        assert_eq!(e.sent, 4);
        assert_eq!(e.answered, [3, 5, 4]);
        assert_eq!(told, [(1, 1), (2, 1), (3, 2), (4, 3)]);
    }
}
