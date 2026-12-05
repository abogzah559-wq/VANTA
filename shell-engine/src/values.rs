//! Reading an element's properties and making the values rules set.
use crate::util::log;
use crate::xaml::{IVisualTreeService, IXamlDiagnostics, PropertyChainSource, PropertyChainValue};
use windows::core::BSTR;
use windows::Win32::System::Com::CoTaskMemFree;

/// The index and the value type of property `name` on `handle`, and its
/// current value as text.
/// A value set on the element itself (`BaseValueSourceLocal`).
const SOURCE_LOCAL: i32 = 4;
/// `MetadataBit`s: the value's text is a handle, a binding, nothing.
const VALUE_IS_HANDLE: i64 = 0x1;
const VALUE_IS_BINDING: i64 = 0x10;
const VALUE_IS_NULL: i64 = 0x20;

/// Where a property's value comes from, as far as undoing a rule cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A style or the default: clearing the rule's value brings it back.
    Elsewhere,
    /// Put on the element itself by Windows' code, as plain text (a
    /// number, a switch).
    LocalPlain,
    /// Put on the element itself: an object (a brush…), by its handle.
    LocalObject(u64),
    /// Put on the element itself in a way that can't be put back.
    LocalOther,
}

pub(crate) fn property_info(
    vts: &IVisualTreeService,
    handle: u64,
    name: &str,
) -> Option<(u32, String, String, Source)> {
    let mut source_count = 0u32;
    let mut sources: *mut PropertyChainSource = std::ptr::null_mut();
    let mut count = 0u32;
    let mut values: *mut PropertyChainValue = std::ptr::null_mut();
    // SAFETY: as in `property_index`.
    unsafe {
        vts.GetPropertyValuesChain(
            handle,
            &mut source_count,
            &mut sources,
            &mut count,
            &mut values,
        )
        .ok()
        .ok()?;
        let mut found = None;
        for i in 0..count as usize {
            let v = std::ptr::read(values.add(i));
            let pname = v.property_name.to_string();
            let hit = pname == name
                || pname.ends_with(&format!(".{name}"))
                || name.ends_with(&format!(".{pname}"));
            if found.is_none() && hit {
                let ty = v.type_name.to_string();
                let ty = if ty.is_empty() || ty == "Windows.Foundation.Object" {
                    v.value_type.to_string()
                } else {
                    ty
                };
                // Whether the element itself was given this value (by
                // Windows' own code), rather than a style or the default.
                let local = (v.property_chain_index as usize) < source_count as usize
                    && (*sources.add(v.property_chain_index as usize)).source == SOURCE_LOCAL;
                let source = if !local {
                    Source::Elsewhere
                } else if v.metadata_bits & (VALUE_IS_BINDING | VALUE_IS_NULL) != 0 {
                    Source::LocalOther
                } else if v.metadata_bits & VALUE_IS_HANDLE != 0 {
                    v.value
                        .to_string()
                        .parse()
                        .map_or(Source::LocalOther, Source::LocalObject)
                } else {
                    Source::LocalPlain
                };
                found = Some((v.index, ty, v.value.to_string(), source));
            }
        }
        for i in 0..source_count as usize {
            drop(std::ptr::read(sources.add(i)));
        }
        CoTaskMemFree(Some(values.cast()));
        CoTaskMemFree(Some(sources.cast()));
        found
    }
}

/// A value of `value_type` from text. Plain numbers, switches and text
/// are boxed by Windows itself and handed over by handle; everything
/// else (enums, brushes, thickness…) is made by the diagnostics from
/// its XAML text (an abstract brush becomes a solid one).
pub(crate) fn make_value(
    vts: &IVisualTreeService,
    diag: Option<&IXamlDiagnostics>,
    value_type: &str,
    value: &str,
) -> Option<u64> {
    let short = value_type.rsplit('.').next().unwrap_or(value_type);
    // Plain values the diagnostics make from text by their short name
    // (a full name for a number crashes Explorer's XAML on 24H2).
    let _ = diag;
    let value_type = match short {
        "Double" | "Single" | "Int32" | "Boolean" | "String" => short,
        _ => value_type,
    };
    if matches!(short, "Object" | "") {
        log(&format!("styler: unknown type for \"{value}\""));
        return None;
    }
    let ty = if value_type.ends_with(".Brush") {
        value_type.replace(".Brush", ".SolidColorBrush")
    } else {
        value_type.to_owned()
    };
    let ty = BSTR::from(ty.as_str());
    let val = BSTR::from(value);
    let mut h = 0u64;
    // SAFETY: both strings alive for the call; the BSTRs are lent.
    let hr = unsafe {
        vts.CreateInstance(
            std::mem::transmute_copy(&ty),
            std::mem::transmute_copy(&val),
            &mut h,
        )
    };
    if hr.is_err() {
        log(&format!(
            "styler: no {ty} from \"{value}\" (0x{:08x})",
            hr.0
        ));
        return None;
    }
    Some(h)
}
