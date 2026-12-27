//! Effect graphs for composition effect brushes.
//!
//! `Compositor::CreateEffectFactory` takes a graph of effect descriptions:
//! objects that name a Direct2D built-in effect, give its properties in
//! order and list its sources (other effects, or named parameters that a
//! brush fills in). Windows has no such objects for desktop apps, so this
//! module makes them: one description type, [`Effect`], and a constructor
//! per effect the toolkit uses. Each gives every property of its effect,
//! with Direct2D's defaults for the ones not set, and names the ones a
//! brush may set or animate after it was made (`"Blur.BlurAmount"`).
//!
//! `#![allow(unsafe_code)]`: the interop interface hands its answers back
//! through out-pointers.
#![allow(unsafe_code)]

use std::sync::Mutex;

use windows::core::{implement, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG, E_POINTER};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Border, CLSID_D2D1Composite, CLSID_D2D1Exposure, CLSID_D2D1Flood,
    CLSID_D2D1GaussianBlur, CLSID_D2D1Opacity, CLSID_D2D1Saturation,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
    GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
};
use windows::UI::Composition::CompositionEffectSourceParameter;

use crate::tokens::Color;

/// A property value as Direct2D reads it.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Float(f32),
    Uint(u32),
    Floats(Vec<f32>),
}

/// How a property may be named in a brush's property path.
struct Named {
    name: &'static str,
    index: u32,
    mapping: GRAPHICS_EFFECT_PROPERTY_MAPPING,
}

/// One effect of a graph: see the module.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
pub struct Effect {
    id: GUID,
    name: Mutex<HSTRING>,
    properties: Vec<Value>,
    named: Vec<Named>,
    sources: Vec<IGraphicsEffectSource>,
}

/// A whole graph, as `Compositor::CreateEffectFactory` takes it.
pub type Graph = IGraphicsEffect;

/// A source a brush fills in under `name`.
pub fn source(name: &str) -> Result<IGraphicsEffectSource> {
    CompositionEffectSourceParameter::Create(&HSTRING::from(name))?.cast()
}

fn effect(
    id: GUID,
    name: &str,
    properties: Vec<Value>,
    named: Vec<Named>,
    sources: Vec<IGraphicsEffectSource>,
) -> Result<IGraphicsEffectSource> {
    let effect: IGraphicsEffect = Effect {
        id,
        name: Mutex::new(HSTRING::from(name)),
        properties,
        named,
        sources,
    }
    .into();
    effect.cast()
}

fn direct(name: &'static str, index: u32) -> Named {
    Named {
        name,
        index,
        mapping: GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
    }
}

/// Blurs `input` by a Gaussian of standard deviation `amount` (the unit of
/// the visual it paints); the edges are kept hard, as a backdrop's must be.
/// Settable: `BlurAmount`.
pub fn blur(
    name: &str,
    input: IGraphicsEffectSource,
    amount: f32,
) -> Result<IGraphicsEffectSource> {
    // Standard deviation; optimisation balanced (Direct2D's default);
    // border hard.
    effect(
        CLSID_D2D1GaussianBlur,
        name,
        vec![Value::Float(amount), Value::Uint(1), Value::Uint(1)],
        vec![direct("BlurAmount", 0)],
        vec![input],
    )
}

/// Scales the saturation of `input` by `amount` (1 leaves it, 0 makes it
/// grey, above 1 makes it more vivid). Settable: `Saturation`.
pub fn saturation(
    name: &str,
    input: IGraphicsEffectSource,
    amount: f32,
) -> Result<IGraphicsEffectSource> {
    effect(
        CLSID_D2D1Saturation,
        name,
        vec![Value::Float(amount)],
        vec![direct("Saturation", 0)],
        vec![input],
    )
}

/// An endless plane of `colour`. Settable: `Color`.
pub fn colour(name: &str, colour: Color) -> Result<IGraphicsEffectSource> {
    effect(
        CLSID_D2D1Flood,
        name,
        vec![Value::Floats(vec![colour.r, colour.g, colour.b, colour.a])],
        vec![Named {
            name: "Color",
            index: 0,
            mapping: GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4,
        }],
        vec![],
    )
}

/// How [`composite`] puts its inputs together (Direct2D's numbering).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    /// Each input over the ones before it.
    SourceOver = 0,
    /// The first input where the second is.
    DestinationIn = 3,
    /// The first input where the second is not.
    DestinationOut = 5,
}

/// `inputs` put together by `mode`, the first at the bottom.
pub fn composite(
    name: &str,
    mode: Mode,
    inputs: Vec<IGraphicsEffectSource>,
) -> Result<IGraphicsEffectSource> {
    effect(
        CLSID_D2D1Composite,
        name,
        vec![Value::Uint(mode as u32)],
        vec![direct("Mode", 0)],
        inputs,
    )
}

/// `input` repeated in both directions without end.
pub fn tiled(name: &str, input: IGraphicsEffectSource) -> Result<IGraphicsEffectSource> {
    // Edge modes x and y: wrap.
    effect(
        CLSID_D2D1Border,
        name,
        vec![Value::Uint(1), Value::Uint(1)],
        vec![],
        vec![input],
    )
}

/// `input` at `opacity`. Settable: `Opacity`.
pub fn opacity(
    name: &str,
    input: IGraphicsEffectSource,
    opacity: f32,
) -> Result<IGraphicsEffectSource> {
    effect(
        CLSID_D2D1Opacity,
        name,
        vec![Value::Float(opacity)],
        vec![direct("Opacity", 0)],
        vec![input],
    )
}

/// `input` exposed by `stops` (+1 doubles its light). Settable:
/// `ExposureValue`.
pub fn exposure(
    name: &str,
    input: IGraphicsEffectSource,
    stops: f32,
) -> Result<IGraphicsEffectSource> {
    effect(
        CLSID_D2D1Exposure,
        name,
        vec![Value::Float(stops)],
        vec![direct("ExposureValue", 0)],
        vec![input],
    )
}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.lock().map(|n| n.clone()).unwrap_or_default())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        if let Ok(mut n) = self.name.lock() {
            *n = name.clone();
        }
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }

    // The interface's own signature: its pointers cannot be made safe here.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        if index.is_null() || mapping.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: the caller passes a valid string for the call.
        let name = unsafe { name.to_string() }.map_err(|_| E_INVALIDARG)?;
        let found = self
            .named
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case(&name))
            .ok_or(E_INVALIDARG)?;
        // SAFETY: both pointers were checked and point at the caller's
        // slots.
        unsafe {
            *index = found.index;
            *mapping = found.mapping;
        }
        Ok(())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.properties.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        let value = match self.properties.get(index as usize).ok_or(E_BOUNDS)? {
            Value::Float(v) => PropertyValue::CreateSingle(*v)?,
            Value::Uint(v) => PropertyValue::CreateUInt32(*v)?,
            Value::Floats(v) => PropertyValue::CreateSingleArray(v)?,
        };
        value.cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        Ok(self.sources.get(index as usize).ok_or(E_BOUNDS)?.clone())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}
