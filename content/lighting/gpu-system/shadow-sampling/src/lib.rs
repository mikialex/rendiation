//! The shader side of the shadow maps: the shadow map addressing, the shadow position
//! projection and bias, and the PCF and VSM sampling of the shadow map atlas.
//!
//! This crate knows nothing about how the shadow maps are allocated or rendered, the
//! atlas management and the scene integration live in rendiation-lighting-shadow-map.

use rendiation_algebra::*;
use rendiation_shader_api::*;
use rendiation_shader_library::*;
use rendiation_webgpu::*;

mod bias;
pub use bias::*;

mod shadow_position;
pub use shadow_position::*;

mod linear_depth;
pub use linear_depth::*;

mod pcf_sampling;
pub use pcf_sampling::*;

mod vsm;
pub use vsm::*;

/// The shadow occlusion of the shading point, 0 is fully occluded and 1 is fully lit.
pub trait ShadowOcclusionQuery {
  fn query_shadow_occlusion(
    &self,
    render_position: Node<Vec3<f32>>,
    render_normal: Node<Vec3<f32>>,
    screen_position: Node<Vec2<f32>>,
    camera_world_position: Node<HighPrecisionTranslation>,
    camera_world_none_translation_mat: Node<Mat4<f32>>,
  ) -> Node<f32>;
}

/// The shadow map filtering method, binds the shadow map atlas and computes the
/// occlusion from the projected shadow position, see [AbstractShadowComputerInvocation].
pub trait AbstractShadowComputer:
  AbstractBindingSource
  + ShaderHashProvider
  + AbstractShaderBindingSource<ShaderBindResult = Box<dyn AbstractShadowComputerInvocation>>
{
}
impl<T> AbstractShadowComputer for T where
  T: AbstractBindingSource
    + ShaderHashProvider
    + AbstractShaderBindingSource<ShaderBindResult = Box<dyn AbstractShadowComputerInvocation>>
{
}

pub trait AbstractShadowComputerInvocation {
  fn compute_shadow(
    &self,
    shadow_position: Node<Vec3<f32>>,
    screen_position: Node<Vec2<f32>>,
    map_info: Node<ShadowMapAddressInfo>,
    cascade_scale: Node<f32>,
    proj_linear_depth_recover_helper: ShaderReadonlyPtrOf<ProjLinearDepthRecoverHelper>,
  ) -> Node<f32>;
}

/// The region of one shadow map in the shadow map atlas.
#[repr(C)]
#[shader_struct(std140)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ShadowMapAddressInfo {
  pub layer_index: i32,
  /// in pixel unit
  pub size: Vec2<f32>,
  /// in pixel unit
  pub offset: Vec2<f32>,
}

impl ShadowMapAddressInfo {
  pub fn new(layer_index: i32, size: Vec2<f32>, offset: Vec2<f32>) -> Self {
    Self {
      layer_index,
      size,
      offset,
      ..Zeroable::zeroed()
    }
  }
}

/// all pcf modes use the linear filter, note the grid pcf coverage weights
/// assume single texel comparisons and the MJP reference uses a point filter
/// for it, but the point filter makes the single sample fallback completely
/// hard edged, so we keep the linear filter for all modes
pub fn create_shadow_depth_sampler_desc(reversed_depth: bool) -> SamplerDescriptor<'static> {
  SamplerDescriptor {
    mag_filter: rendiation_webgpu::FilterMode::Linear,
    min_filter: rendiation_webgpu::FilterMode::Linear,
    mipmap_filter: rendiation_webgpu::MipmapFilterMode::Nearest,
    compare: Some(if reversed_depth {
      CompareFunction::Greater
    } else {
      CompareFunction::Less
    }),
    ..Default::default()
  }
}
