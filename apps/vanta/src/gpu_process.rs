//! The graphics cards Windows lists (DXGI), by the LUID its other counters
//! name them with.
#![allow(unsafe_code)] // Thin DXGI calls, each noted below.

/// `(HighPart, LowPart)` of an adapter's LUID: what D3DKMT and Windows'
/// counters call a card by.
pub type Luid = (i32, u32);

/// Every card DXGI lists, the software one too: LUID, name, and whether it
/// is software.
#[cfg(windows)]
fn listed() -> Vec<(Luid, String, bool)> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    let mut cards = Vec::new();
    // SAFETY: plain factory creation; the interface releases itself.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return cards;
    };
    let mut i = 0u32;
    // SAFETY: a live factory; an index past the last fails and ends it.
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(i) } {
        i += 1;
        // SAFETY: a live adapter.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let end = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        cards.push((
            (desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart),
            String::from_utf16_lossy(&desc.Description[..end])
                .trim()
                .to_owned(),
            desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
        ));
    }
    cards
}

#[cfg(not(windows))]
fn listed() -> Vec<(Luid, String, bool)> {
    Vec::new()
}

/// Every hardware card's LUID and name, in DXGI's order (the one the primary
/// screen is on first).
pub fn adapter_luid_map_ordered() -> Vec<(Luid, String)> {
    let mut seen = std::collections::HashSet::new();
    listed()
        .into_iter()
        .filter(|(luid, _, software)| !software && seen.insert(*luid))
        .map(|(luid, name, _)| (luid, name))
        .collect()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn the_software_card_is_listed_but_is_no_card_of_the_pc() {
        let all = listed();
        // Windows always has its own.
        let software: Vec<Luid> = all.iter().filter(|c| c.2).map(|c| c.0).collect();
        assert!(!software.is_empty(), "{all:?}");
        let cards = adapter_luid_map_ordered();
        assert!(cards.iter().all(|(luid, _)| !software.contains(luid)));
        // Each once, named, in the order DXGI gives.
        let order: Vec<Luid> =
            all.iter()
                .filter(|c| !c.2)
                .map(|c| c.0)
                .fold(Vec::new(), |mut seen, luid| {
                    if !seen.contains(&luid) {
                        seen.push(luid);
                    }
                    seen
                });
        assert_eq!(cards.iter().map(|c| c.0).collect::<Vec<_>>(), order);
        assert!(cards.iter().all(|(_, name)| !name.is_empty()));
    }
}
