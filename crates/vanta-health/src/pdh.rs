//! Windows' performance counters, read without rights: one query of
//! counters by their English paths, a value or one per instance.

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT, PDH_FMT_COUNTERVALUE,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};

const OK: u32 = ERROR_SUCCESS.0;

/// A counters' query, closed when dropped.
pub(crate) struct Query(PDH_HQUERY);

impl Query {
    pub(crate) fn open() -> Option<Query> {
        let mut q = PDH_HQUERY::default();
        // SAFETY: an out-parameter written on success.
        (unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut q) } == OK).then_some(Query(q))
    }

    /// A counter by its English path (the same on every language of
    /// Windows).
    pub(crate) fn add(&self, path: PCWSTR) -> Option<PDH_HCOUNTER> {
        let mut c = PDH_HCOUNTER::default();
        // SAFETY: an open query; the path is a NUL-terminated literal;
        // an out-parameter written on success.
        (unsafe { PdhAddEnglishCounterW(self.0, path, 0, &mut c) } == OK).then_some(c)
    }

    pub(crate) fn collect(&self) -> bool {
        // SAFETY: an open query.
        unsafe { PdhCollectQueryData(self.0) == OK }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: the query this value opened, closed once.
        unsafe { PdhCloseQuery(self.0) };
    }
}

/// One counter's value.
pub(crate) fn value(c: PDH_HCOUNTER, format: PDH_FMT) -> Option<PDH_FMT_COUNTERVALUE> {
    let mut v = PDH_FMT_COUNTERVALUE::default();
    // SAFETY: a counter of a collected query; an out-parameter.
    (unsafe { PdhGetFormattedCounterValue(c, format, None, &mut v) } == OK).then_some(v)
}

/// One counter's value for each instance, by the instance's name.
pub(crate) fn values<T>(
    c: PDH_HCOUNTER,
    format: PDH_FMT,
    take: impl Fn(&PDH_FMT_COUNTERVALUE) -> T,
) -> Vec<(String, T)> {
    let (mut size, mut count) = (0u32, 0u32);
    // SAFETY: a size probe: no buffer, PDH writes the two sizes.
    let rc = unsafe { PdhGetFormattedCounterArrayW(c, format, &mut size, &mut count, None) };
    if rc != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    // The items, then their names' text, in one block of `size` bytes,
    // held as items so the block is aligned for them.
    let item = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    let mut buf: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> =
        Vec::with_capacity((size as usize).div_ceil(item).max(count as usize));
    // SAFETY: `buf` has room for `size` bytes, aligned; PDH fills it.
    let rc = unsafe {
        PdhGetFormattedCounterArrayW(c, format, &mut size, &mut count, Some(buf.as_mut_ptr()))
    };
    if rc != OK {
        return Vec::new();
    }
    // SAFETY: PDH wrote `count` items at the block's start.
    let items = unsafe { std::slice::from_raw_parts(buf.as_ptr(), count as usize) };
    items
        .iter()
        .filter(|i| !i.szName.is_null() && i.FmtValue.CStatus == OK)
        .map(|i| {
            // SAFETY: each name is NUL-terminated text inside the block.
            let name = unsafe { i.szName.as_wide() };
            (String::from_utf16_lossy(name), take(&i.FmtValue))
        })
        .collect()
}

pub(crate) fn large(v: &PDH_FMT_COUNTERVALUE) -> u64 {
    // SAFETY: asked for as PDH_FMT_LARGE: the large arm is written.
    u64::try_from(unsafe { v.Anonymous.largeValue }).unwrap_or(0)
}

pub(crate) fn double(v: &PDH_FMT_COUNTERVALUE) -> f64 {
    // SAFETY: asked for as PDH_FMT_DOUBLE: the double arm is written.
    unsafe { v.Anonymous.doubleValue }
}
