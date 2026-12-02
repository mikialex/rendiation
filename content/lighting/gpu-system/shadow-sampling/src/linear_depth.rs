use crate::*;

/// the data for recovering the linear depth from the render space ndc depth,
/// see recover_linear_depth
#[repr(C)]
#[shader_struct(std140)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ProjLinearDepthRecoverHelper {
  /// the near and far plane distances of the shadow projection
  pub near: f32,
  pub far: f32,
  /// the w row of the opengl ndc projection, 0/1 for the orthographic
  /// projection and -1/0 for the perspective projection
  pub w_row: Vec2<f32>,
}

/// extract the helper for recovering the linear depth from the render space
/// ndc depth, the proj must be the opengl ndc projection of the shadow camera,
/// the w row values are 0/1 for the orthographic projection and -1/0 for the
/// perspective projection, see recover_linear_depth
pub fn extract_shadow_proj_linear_depth_recover_helper(
  proj: Mat4<f32>,
) -> ProjLinearDepthRecoverHelper {
  let (near, far) = proj.get_near_far_assume_is_common_projection();
  ProjLinearDepthRecoverHelper {
    near,
    far,
    w_row: Vec2::new(proj.c4, proj.d4),
    ..Default::default()
  }
}

/// recover the linear depth in [0, 1], 0 at the near plane and 1 at the far
/// plane, from the render space ndc depth, the render depth is first mapped
/// into the opengl ndc space with the reversed_depth flag, the helper is
/// extracted from the opengl ndc projection of the shadow camera
#[shader_fn]
pub fn recover_linear_depth(
  // the depth in the webgpu ndc space of the shadow camera, in [0, 1]
  z_render: Node<f32>,
  helper: Node<ProjLinearDepthRecoverHelper>,
  reversed_depth: Node<bool>,
) -> Node<f32> {
  let helper = helper.expand();
  let z_opengl = reversed_depth.select(val(1.) - z_render * val(2.), z_render * val(2.) - val(1.));

  let near = helper.near;
  let far = helper.far;
  let m33 = helper.w_row.y();

  // the orthographic projection has m33 = 1 and the perspective has m33 = 0,
  // for the orthographic projection the ndc depth is already linear
  let linear_ortho = (z_opengl + val(1.)) * val(0.5);

  // for the perspective projection, reconstruct the view depth from the
  // z row coefficients of the opengl ndc projection
  let range = far - near;
  let m22 = -(far + near) / range;
  let m23 = -(val(2.) * near * far) / range;
  let z_view = m23 / (-z_opengl - m22);
  let linear_persp = (-z_view - near) / range;

  m33.less_than(val(0.5)).select(linear_persp, linear_ortho)
}
