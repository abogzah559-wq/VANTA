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
            if found.is_none() && property_matches(&pname, name) {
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

/// Whether a property the element has (`has`, as Windows names it) is the
/// one a rule names: the same, or one of them the other with its owner in
/// front (`Grid.Row` and `Row`).
pub(crate) fn property_matches(has: &str, rule: &str) -> bool {
    has == rule || has.ends_with(&format!(".{rule}")) || rule.ends_with(&format!(".{has}"))
}

/// The type the diagnostics are asked to make a value of, for a property
/// of `value_type`; `None` when the type says nothing. Plain values go by
/// their short name (a full name for a number crashes Explorer's XAML on
/// 24H2), and an abstract brush becomes a solid one.
pub(crate) fn type_to_make(value_type: &str) -> Option<String> {
    let short = value_type.rsplit('.').next().unwrap_or(value_type);
    if matches!(short, "Object" | "") {
        return None;
    }
    let value_type = match short {
        "Double" | "Single" | "Int32" | "Boolean" | "String" => short,
        _ => value_type,
    };
    Some(if value_type.ends_with(".Brush") {
        value_type.replace(".Brush", ".SolidColorBrush")
    } else {
        value_type.to_owned()
    })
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
    let _ = diag;
    let Some(ty) = type_to_make(value_type) else {
        log(&format!("styler: unknown type for \"{value}\""));
        return None;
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

#[cfg(test)]
mod tests {
    use super::{property_matches, type_to_make};

    #[test]
    fn plain_values_go_by_their_short_name_and_a_brush_is_made_solid() {
        assert_eq!(type_to_make("System.Double").as_deref(), Some("Double"));
        assert_eq!(type_to_make("Boolean").as_deref(), Some("Boolean"));
        assert_eq!(
            type_to_make("Windows.UI.Xaml.Media.Brush").as_deref(),
            Some("Windows.UI.Xaml.Media.SolidColorBrush")
        );
        assert_eq!(
            type_to_make("Windows.UI.Xaml.Visibility").as_deref(),
            Some("Windows.UI.Xaml.Visibility")
        );
        assert_eq!(type_to_make("Windows.Foundation.Object"), None);
        assert_eq!(type_to_make(""), None);
    }

    #[test]
    fn a_property_is_found_with_or_without_its_owner_in_front() {
        assert!(property_matches("Fill", "Fill"));
        assert!(property_matches("Grid.Row", "Row"));
        assert!(property_matches("Row", "Grid.Row"));
        assert!(!property_matches("GridRow", "Row"));
        assert!(!property_matches("Fill", "Background"));
    }

    proptest::proptest! {
        /// A number, a switch or text is never asked for by a full name,
        /// whatever stands in front of it.
        #[test]
        fn a_plain_value_never_keeps_a_full_name(
            owner in "([A-Z][a-z]{1,8}\\.){0,4}",
            plain in proptest::sample::select(vec!["Double", "Single", "Int32", "Boolean", "String"]),
        ) {
            let made = type_to_make(&format!("{owner}{plain}"));
            proptest::prop_assert_eq!(made.as_deref(), Some(plain));
        }

        /// No type is ever made as an abstract brush, and a type that says
        /// nothing is never made at all.
        #[test]
        fn nothing_abstract_and_nothing_unknown_is_made(ty in "([A-Z][A-Za-z]{0,8}\\.){0,3}(Brush|Object|Thickness|Color|[A-Z][a-z]{0,6})?") {
            match type_to_make(&ty) {
                Some(made) => {
                    proptest::prop_assert!(!made.ends_with(".Brush"), "{}", made);
                    proptest::prop_assert!(!made.is_empty());
                    proptest::prop_assert!(!made.ends_with("Object") || made.rsplit('.').next() != Some("Object"));
                }
                None => {
                    let short = ty.rsplit('.').next().unwrap_or("");
                    proptest::prop_assert!(short.is_empty() || short == "Object");
                }
            }
        }

        /// Matching a property's name does not care which side carries the
        /// owner, and never panics on any text.
        #[test]
        fn property_matching_is_the_same_both_ways(a in "\\PC{0,12}", b in "\\PC{0,12}") {
            proptest::prop_assert_eq!(property_matches(&a, &b), property_matches(&b, &a));
            proptest::prop_assert!(property_matches(&a, &a));
        }
    }
}
