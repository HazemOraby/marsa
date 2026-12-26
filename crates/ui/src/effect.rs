//! Extra blur and saturation, run by the Windows compositor on the GPU.
//!
//! The compositor takes a description of a Direct2D effect graph. .NET apps use Win2D for
//! that; `Node` is the small part of it we need.
use windows::Foundation::Collections::IIterable;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::*;
use windows::UI::Composition::*;
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG};
use windows::Win32::Graphics::Direct2D::Common::D2D1_BORDER_MODE_HARD;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, h, implement};

/// Name of the graph's input: whatever is behind the dock.
const INPUT: &HSTRING = h!("behind");

enum Value {
    Float(f32),
    Int(i32),
}

/// One Direct2D effect with one input. Plain data, so it is safe to use from any thread.
struct Recipe {
    id: GUID,
    name: &'static str,
    properties: &'static [Value],
    /// Name of the first property, which may change after the effect is built.
    animatable: &'static str,
    /// The effect to run first, or `None` for the graph's input.
    source: Option<&'static Recipe>,
}

static SATURATION: Recipe = Recipe {
    id: CLSID_D2D1Saturation,
    name: "Saturation",
    properties: &[Value::Float(1.0)],
    animatable: "Saturation",
    source: None,
};

static BLUR: Recipe = Recipe {
    id: CLSID_D2D1GaussianBlur,
    name: "Blur",
    properties: &[
        Value::Float(0.0),
        Value::Int(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0),
        // Hard edges, otherwise the rim of the dock would fade to transparent.
        Value::Int(D2D1_BORDER_MODE_HARD.0),
    ],
    animatable: "BlurAmount",
    source: Some(&SATURATION),
};

pub struct FrostBrush {
    pub brush: CompositionEffectBrush,
}

impl FrostBrush {
    pub fn new(compositor: &Compositor, behind: &CompositionBackdropBrush) -> Result<Self> {
        let graph: IGraphicsEffect = Node::build(&BLUR)?.into();
        // Declaring the two values as animatable lets a theme change them without rebuilding.
        let names = vec![HSTRING::from("Saturation.Saturation"), HSTRING::from("Blur.BlurAmount")];
        let brush = compositor.CreateEffectFactoryWithProperties(&graph, &IIterable::from(names))?.CreateBrush()?;
        brush.SetSourceParameter(INPUT, behind)?;
        Ok(Self { brush })
    }

    pub fn set(&self, blur_px: f32, saturation: f32) -> Result<()> {
        let values = self.brush.Properties()?;
        values.InsertScalar(h!("Blur.BlurAmount"), blur_px)?;
        values.InsertScalar(h!("Saturation.Saturation"), saturation)
    }
}

/// The compositor may ask for the source several times and compare the answers, so it must
/// always get the same object back.
struct Source(IGraphicsEffectSource);

// SAFETY: both kinds of source are free-threaded. `Node` is plain data plus a `Source`, and
// the system documents `CompositionEffectSourceParameter` as agile.
unsafe impl Send for Source {}
unsafe impl Sync for Source {}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Node(&'static Recipe, Source);

impl Node {
    fn build(recipe: &'static Recipe) -> Result<Self> {
        let source = match recipe.source {
            Some(inner) => Node::build(inner)?.into(),
            None => CompositionEffectSourceParameter::Create(INPUT)?.cast()?,
        };
        Ok(Self(recipe, Source(source)))
    }
}

impl IGraphicsEffectSource_Impl for Node_Impl {}

impl IGraphicsEffect_Impl for Node_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.0.name.into())
    }

    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Node_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.0.id)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        unsafe {
            if name.to_string().is_ok_and(|n| n == self.0.animatable) {
                index.write(0);
                mapping.write(GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT);
                Ok(())
            } else {
                Err(E_INVALIDARG.into())
            }
        }
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.0.properties.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match self.0.properties.get(index as usize).ok_or(E_BOUNDS)? {
            Value::Float(v) => PropertyValue::CreateSingle(*v)?,
            Value::Int(v) => PropertyValue::CreateUInt32(*v as u32)?,
        }
        .cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 { Ok(self.1.0.clone()) } else { Err(E_BOUNDS.into()) }
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}
