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
    // A number that may be absent (`IReference<Double>`) is a number.
    if value_type.contains("IReference") {
        for plain in ["Double", "Single", "Int32", "Boolean"] {
            if value_type.contains(plain) {
                return Some(plain.to_owned());
            }
        }
        return None;
    }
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
    // A brush that is more than one colour is put together piece by piece.
    if let Some(wanted) = compound(value) {
        if !value_type.ends_with("Brush") {
            log(&format!(
                "styler: \"{value}\" is a brush, not a {value_type}"
            ));
            return None;
        }
        return make_compound(vts, value_type, &wanted);
    }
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

/// A brush a rule asks for that is more than one colour.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Compound {
    /// `gradient(#AARRGGBB,#AARRGGBB)`: the first colour into the second,
    /// from the element's left edge to its right.
    Gradient(String, String),
    /// `acrylic(tint,strength,light,fallback)`: frosted glass drawn by
    /// Windows' own compositor over what is behind the window. `tint` and
    /// `fallback` are colours, `strength` (how much of the tint shows) is
    /// 0–1, and `light` (how much of what is behind is let through as
    /// light, 0–1) may be `-` to leave it to Windows.
    Acrylic {
        tint: String,
        strength: f32,
        light: Option<f32>,
        fallback: String,
    },
}

/// `#RRGGBB` or `#AARRGGBB`.
fn is_colour(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| {
        matches!(digits.len(), 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// A share from 0 to 1, as rules write it.
fn share(text: &str) -> Option<f32> {
    text.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

/// The compound brush `value` asks for; `None` for a plain value, and for
/// one written wrongly (which then fails as a plain value does, loudly).
pub(crate) fn compound(value: &str) -> Option<Compound> {
    let value = value.trim();
    let inside = |name: &str| {
        value
            .strip_prefix(name)?
            .strip_prefix('(')?
            .strip_suffix(')')
            .map(|args| args.split(',').map(str::trim).collect::<Vec<_>>())
    };
    if let Some(args) = inside("gradient") {
        return match args.as_slice() {
            [a, b] if is_colour(a) && is_colour(b) => {
                Some(Compound::Gradient((*a).to_owned(), (*b).to_owned()))
            }
            _ => None,
        };
    }
    if let Some(args) = inside("acrylic") {
        return match args.as_slice() {
            [tint, strength, light, fallback] if is_colour(tint) && is_colour(fallback) => {
                let light = match *light {
                    "-" => None,
                    text => Some(share(text)?),
                };
                Some(Compound::Acrylic {
                    tint: (*tint).to_owned(),
                    strength: share(strength)?,
                    light,
                    fallback: (*fallback).to_owned(),
                })
            }
            _ => None,
        };
    }
    None
}

/// The type beside an abstract brush's own: `…Media.Brush` and
/// "LinearGradientBrush" give `…Media.LinearGradientBrush`, in whichever
/// XAML the element is of.
pub(crate) fn sibling_type(brush_type: &str, name: &str) -> String {
    match brush_type.rsplit_once('.') {
        Some((space, _)) => format!("{space}.{name}"),
        None => name.to_owned(),
    }
}

/// A new object of `ty`, as its own defaults make it.
fn new_object(vts: &IVisualTreeService, ty: &str) -> Option<u64> {
    let ty_b = BSTR::from(ty);
    let mut h = 0u64;
    // SAFETY: the type's name is alive for the call and lent; no value is
    // given (the object's own defaults), which the service allows.
    let hr =
        unsafe { vts.CreateInstance(std::mem::transmute_copy(&ty_b), std::ptr::null(), &mut h) };
    if hr.is_err() || h == 0 {
        log(&format!("styler: no {ty} (0x{:08x})", hr.0));
        return None;
    }
    Some(h)
}

/// Sets property `name` of the object `object` from text.
fn set_on(vts: &IVisualTreeService, object: u64, name: &str, text: &str) -> bool {
    let Some((index, value_type, _, _)) = property_info(vts, object, name) else {
        log(&format!("styler: a brush has no {name}"));
        return false;
    };
    let Some(v) = make_value(vts, None, &value_type, text) else {
        return false;
    };
    // SAFETY: handles from this service.
    let hr = unsafe { vts.SetProperty(object, v, index) };
    if hr.is_err() {
        log(&format!(
            "styler: a brush's {name} not set (0x{:08x})",
            hr.0
        ));
    }
    hr.is_ok()
}

/// What a brush is made of, as far as glass goes (for the log): nothing
/// for a brush that is no glass.
pub(crate) fn describe_brush(vts: &IVisualTreeService, brush: u64) -> String {
    [
        "BackgroundSource",
        "TintColor",
        "TintOpacity",
        "TintLuminosityOpacity",
        "FallbackColor",
        "AlwaysUseFallback",
        "Color",
        "Opacity",
    ]
    .iter()
    .filter_map(|name| {
        property_info(vts, brush, name).map(|(_, ty, now, _)| format!("{name}={now} [{ty}]"))
    })
    .collect::<Vec<_>>()
    .join(", ")
}

/// Puts a compound brush together: the object first, then its pieces. A
/// piece that can't be set leaves nothing made, so a half-made brush is
/// never shown.
fn make_compound(vts: &IVisualTreeService, brush_type: &str, wanted: &Compound) -> Option<u64> {
    match wanted {
        Compound::Gradient(from, to) => {
            let brush = new_object(vts, &sibling_type(brush_type, "LinearGradientBrush"))?;
            let ok = set_on(vts, brush, "StartPoint", "0,0.5")
                && set_on(vts, brush, "EndPoint", "1,0.5");
            if !ok {
                return None;
            }
            // Its stops are a list the brush already has.
            let (_, _, stops, _) = property_info(vts, brush, "GradientStops")?;
            let stops: u64 = stops.parse().ok()?;
            for (i, (colour, offset)) in [(from, "0"), (to, "1")].into_iter().enumerate() {
                let stop = new_object(vts, &sibling_type(brush_type, "GradientStop"))?;
                if !(set_on(vts, stop, "Color", colour) && set_on(vts, stop, "Offset", offset)) {
                    return None;
                }
                // SAFETY: handles from this service.
                let hr = unsafe { vts.AddChild(stops, stop, i as u32) };
                if hr.is_err() {
                    log(&format!(
                        "styler: a gradient's stop not added (0x{:08x})",
                        hr.0
                    ));
                    return None;
                }
            }
            Some(brush)
        }
        Compound::Acrylic {
            tint,
            strength,
            light,
            fallback,
        } => {
            let brush = new_object(vts, &sibling_type(brush_type, "AcrylicBrush"))?;
            let ok = set_on(vts, brush, "BackgroundSource", "Backdrop")
                && set_on(vts, brush, "TintColor", tint)
                && set_on(vts, brush, "TintOpacity", &strength.to_string())
                && set_on(vts, brush, "FallbackColor", fallback)
                && light
                    .is_none_or(|l| set_on(vts, brush, "TintLuminosityOpacity", &l.to_string()));
            if ok {
                // What the brush holds now, said once: a piece that was
                // taken but not understood shows here.
                log(&format!(
                    "styler: glass made ({})",
                    describe_brush(vts, brush)
                ));
            }
            ok.then_some(brush)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{compound, property_matches, sibling_type, type_to_make, Compound};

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

    #[test]
    fn a_number_that_may_be_absent_is_made_as_a_number() {
        assert_eq!(
            type_to_make("Windows.Foundation.IReference`1<Double>").as_deref(),
            Some("Double")
        );
        assert_eq!(
            type_to_make("Windows.Foundation.IReference`1<Windows.UI.Color>"),
            None
        );
    }

    #[test]
    fn compound_brushes_are_read_and_wrong_ones_are_not() {
        assert_eq!(
            compound("gradient(#FF101014, #D9462456)"),
            Some(Compound::Gradient("#FF101014".into(), "#D9462456".into()))
        );
        assert_eq!(
            compound(" acrylic(#1C1C20,0.35,-,#E61C1C20) "),
            Some(Compound::Acrylic {
                tint: "#1C1C20".into(),
                strength: 0.35,
                light: None,
                fallback: "#E61C1C20".into(),
            })
        );
        assert_eq!(
            compound("acrylic(#1C1C20,1,0.8,#E61C1C20)"),
            Some(Compound::Acrylic {
                tint: "#1C1C20".into(),
                strength: 1.0,
                light: Some(0.8),
                fallback: "#E61C1C20".into(),
            })
        );
        for wrong in [
            "",
            "#FF101014",
            "Transparent",
            "gradient()",
            "gradient(#FF101014)",
            "gradient(#FF101014,red)",
            "gradient(#FF101014,#12345)",
            "gradient(#FF101014,#D9462456",
            "acrylic(#1C1C20,2,-,#E61C1C20)",
            "acrylic(#1C1C20,NaN,-,#E61C1C20)",
            "acrylic(#1C1C20,0.3,x,#E61C1C20)",
            "acrylic(#1C1C20,0.3,-)",
            "glass(#1C1C20)",
        ] {
            assert_eq!(compound(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_compound_brush_is_of_the_elements_own_xaml() {
        assert_eq!(
            sibling_type("Windows.UI.Xaml.Media.Brush", "AcrylicBrush"),
            "Windows.UI.Xaml.Media.AcrylicBrush"
        );
        assert_eq!(
            sibling_type("Microsoft.UI.Xaml.Media.Brush", "GradientStop"),
            "Microsoft.UI.Xaml.Media.GradientStop"
        );
        assert_eq!(sibling_type("Brush", "AcrylicBrush"), "AcrylicBrush");
    }

    proptest::proptest! {
        /// Reading a value as a compound brush never panics, and what is
        /// read holds only colours and shares.
        #[test]
        fn reading_any_value_as_a_brush_never_panics(value in "\\PC{0,60}") {
            if let Some(Compound::Acrylic { strength, light, .. }) = compound(&value) {
                proptest::prop_assert!((0.0..=1.0).contains(&strength));
                proptest::prop_assert!(light.is_none_or(|l| (0.0..=1.0).contains(&l)));
            }
        }

        #[test]
        fn brush_like_text_never_panics(value in "(gradient|acrylic)\\([#0-9A-Fa-f,. \\-]{0,40}\\)?") {
            let _ = compound(&value);
        }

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
