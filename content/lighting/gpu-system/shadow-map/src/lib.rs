use std::sync::Arc;

use database::RawEntityHandle;
use dyn_clone::*;
use rendiation_algebra::*;
pub use rendiation_lighting_shadow_sampling::*;
use rendiation_shader_api::*;
use rendiation_shader_library::*;
use rendiation_texture_core::*;
pub use rendiation_texture_packer::pack_2d_to_3d::{
  MultiLayerTexturePackerConfig, PackResult2dWithDepth,
};
use rendiation_webgpu::*;
use rendiation_webgpu_frame::*;
use rendiation_webgpu_hook_utils::*;

mod basic;
pub use basic::*;

mod cascade;
pub use cascade::*;

mod cube;
pub use cube::*;

mod vsm;
pub use vsm::*;

mod depth_atlas;
pub use depth_atlas::*;

pub struct ShadowMapUpdateRequest {
  pub shadow_camera_proj: ShadowCameraProjectionMatrixes,
  pub shadow_camera_world: Mat4<f64>,
  pub light_id: RawEntityHandle,
  pub address: ShadowMapAddressInfo,
}

pub trait AbstractShadowMapGPUData: DynClone {
  fn check_rebuild(&mut self, required_size: SizeWithDepth, gpu: &GPU);
  fn clear_shadow_map(&self, frame_ctx: &mut FrameCtx);
  fn update_shadow_map(
    &mut self,
    frame_ctx: &mut FrameCtx,
    request: ShadowMapUpdateRequest,
    scene_content: &mut dyn FnMut(&mut FrameCtx, ShadowMapDrawRequest),
  );
  fn create_abstract_shadow_computer(&self) -> Arc<dyn AbstractShadowComputer>;
}
dyn_clone::clone_trait_object!(AbstractShadowMapGPUData);

pub const MAX_SHADOW_COUNT: usize = 8;

pub struct ShadowMapDrawRequest {
  pub shadow_camera_proj: Mat4<f32>,
  pub shadow_camera_world: Mat4<f64>,
  pub light_id: RawEntityHandle,
  pub map_desc: ShadowPassDesc,
}

pub struct ShadowPassDesc {
  pub desc: RenderPassDescription,
  pub address: ShadowMapAddressInfo,
}

impl ShadowPassDesc {
  #[must_use]
  pub fn render_ctx(self, ctx: &mut FrameCtx) -> ActiveRenderPass {
    let mut pass = self.desc.render_ctx(ctx);

    let raw_pass = &mut pass.pass.ctx.pass;
    let x = self.address.offset.x;
    let y = self.address.offset.y;
    let w = self.address.size.x;
    let h = self.address.size.y;
    raw_pass.set_viewport(x, y, w, h, 0., 1.);

    pass
  }
}

fn convert_pack_result(r: PackResult2dWithDepth) -> ShadowMapAddressInfo {
  let size = Vec2::new(
    usize::from(r.result.range.size.width) as f32,
    usize::from(r.result.range.size.height) as f32,
  );
  let offset = Vec2::new(
    r.result.range.origin.x as f32,
    r.result.range.origin.y as f32,
  );
  ShadowMapAddressInfo::new(r.depth as i32, size, offset)
}
