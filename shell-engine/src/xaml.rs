//! Windows' XAML diagnostics interface (xamlOM.h): the structures and the
//! COM interfaces this engine uses; the `windows` crate doesn't carry them.
#![allow(non_camel_case_types, dead_code)]
use std::ffi::c_void;
use windows::core::{interface, BOOL, BSTR, HRESULT, PCWSTR};

/// A BSTR the caller keeps (read, never freed here).
pub type BorrowedBstr = *const u16;

#[repr(C)]
pub struct SourceInfo {
    pub file_name: BorrowedBstr,
    pub line: u32,
    pub column: u32,
    pub char_position: u32,
    pub hash: BorrowedBstr,
}

#[repr(C)]
pub struct ParentChildRelation {
    pub parent: u64,
    pub child: u64,
    pub child_index: u32,
}

#[repr(C)]
pub struct VisualElement {
    pub handle: u64,
    pub src_info: SourceInfo,
    pub type_name: BorrowedBstr,
    pub name: BorrowedBstr,
    pub num_children: u32,
}

/// Strings in these two are ours to free (dropped as BSTRs).
#[repr(C)]
pub struct PropertyChainSource {
    pub handle: u64,
    pub target_type: BSTR,
    pub name: BSTR,
    pub source: i32,
    pub src_file: BSTR,
    pub src_line: u32,
    pub src_column: u32,
    pub src_char: u32,
    pub src_hash: BSTR,
}

#[repr(C)]
pub struct PropertyChainValue {
    pub index: u32,
    pub type_name: BSTR,
    pub declaring_type: BSTR,
    pub value_type: BSTR,
    pub item_type: BSTR,
    pub value: BSTR,
    pub overridden: BOOL,
    pub metadata_bits: i64,
    pub property_name: BSTR,
    pub property_chain_index: u32,
}

/// The text of a borrowed BSTR.
pub fn text(b: BorrowedBstr) -> String {
    if b.is_null() {
        return String::new();
    }
    // SAFETY: a BSTR keeps its byte length just before its first
    // character, and stays alive for the call it came with.
    unsafe {
        let bytes = *(b.cast::<u8>().sub(4).cast::<u32>());
        String::from_utf16_lossy(std::slice::from_raw_parts(b, bytes as usize / 2))
    }
}

#[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
pub(crate) unsafe trait IVisualTreeServiceCallback: windows::core::IUnknown {
    pub(crate) unsafe fn OnVisualTreeChange(
        &self,
        relation: ParentChildRelation,
        element: VisualElement,
        mutation: i32,
    ) -> HRESULT;
}

/// The second callback: newer XAML gives the whole tree to watchers
/// that also take element state changes.
#[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
pub(crate) unsafe trait IVisualTreeServiceCallback2:
    IVisualTreeServiceCallback
{
    pub(crate) unsafe fn OnElementStateChanged(
        &self,
        element: u64,
        state: i32,
        context: PCWSTR,
    ) -> HRESULT;
}

#[interface("A593B11A-D17F-48BB-8F66-83910731C8A5")]
pub(crate) unsafe trait IVisualTreeService: windows::core::IUnknown {
    pub(crate) unsafe fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    pub(crate) unsafe fn UnadviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    pub(crate) unsafe fn GetEnums(&self, count: *mut u32, enums: *mut *mut c_void) -> HRESULT;
    pub(crate) unsafe fn CreateInstance(
        &self,
        type_name: BorrowedBstr,
        value: BorrowedBstr,
        instance: *mut u64,
    ) -> HRESULT;
    pub(crate) unsafe fn GetPropertyValuesChain(
        &self,
        instance: u64,
        source_count: *mut u32,
        sources: *mut *mut PropertyChainSource,
        property_count: *mut u32,
        values: *mut *mut PropertyChainValue,
    ) -> HRESULT;
    pub(crate) unsafe fn SetProperty(
        &self,
        instance: u64,
        value: u64,
        property_index: u32,
    ) -> HRESULT;
    pub(crate) unsafe fn ClearProperty(&self, instance: u64, property_index: u32) -> HRESULT;
    pub(crate) unsafe fn GetCollectionCount(&self, instance: u64, count: *mut u32) -> HRESULT;
    pub(crate) unsafe fn GetCollectionElements(
        &self,
        instance: u64,
        start: u32,
        count: *mut u32,
        values: *mut *mut c_void,
    ) -> HRESULT;
    pub(crate) unsafe fn AddChild(&self, parent: u64, child: u64, index: u32) -> HRESULT;
    pub(crate) unsafe fn RemoveChild(&self, parent: u64, index: u32) -> HRESULT;
    pub(crate) unsafe fn ClearChildren(&self, parent: u64) -> HRESULT;
}

#[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
pub(crate) unsafe trait IXamlDiagnostics: windows::core::IUnknown {
    pub(crate) unsafe fn GetDispatcher(&self, out: *mut *mut c_void) -> HRESULT;
    pub(crate) unsafe fn GetUiLayer(&self, out: *mut *mut c_void) -> HRESULT;
    pub(crate) unsafe fn GetApplication(&self, out: *mut *mut c_void) -> HRESULT;
    pub(crate) unsafe fn GetIInspectableFromHandle(
        &self,
        handle: u64,
        out: *mut *mut c_void,
    ) -> HRESULT;
    pub(crate) unsafe fn GetHandleFromIInspectable(
        &self,
        object: *mut c_void,
        out: *mut u64,
    ) -> HRESULT;
}
