use crate::*;

/// project the render space position into the shadow map space of one shadow
/// map, xy is the shadow map uv and z is the depth, the normal bias and the
/// depth bias are applied
pub fn compute_shadow_position(
  render_position: Node<Vec3<f32>>,
  render_normal: Node<Vec3<f32>>,
  shadow_world_position: Node<HighPrecisionTranslationUniform>,
  camera_world_position: Node<HighPrecisionTranslation>,
  bias: Node<ShadowBias>,
  map_info: Node<ShadowMapAddressInfo>,
  shadow_center_without_translation_to_shadowmap_ndc: Node<Mat4<f32>>,
  use_n_dot_l_normal_offset: bool,
  reversed_depth: bool,
) -> Node<Vec3<f32>> {
  let bias = bias.expand();

  let shadow_center_in_render_space = hpt_sub_hpt(
    hpt_uniform_to_hpt(shadow_world_position),
    camera_world_position,
  );

  let position_in_shadow_center_without_translation_space =
    render_position - shadow_center_in_render_space;

  // the normal bias is in texel units, so that it scales with the shadow
  // map resolution, note for perspective projections this is the texel
  // size at the near plane
  let texel_world_size = shadow_texel_world_size(
    shadow_center_without_translation_to_shadowmap_ndc,
    position_in_shadow_center_without_translation_space,
    map_info,
  );

  // apply normal bias, optionally scaled by (1 - nDotL) to be smaller on the lit side
  let normal_offset = compute_normal_offset(
    position_in_shadow_center_without_translation_space,
    render_normal,
    texel_world_size,
    bias.normal_bias,
    use_n_dot_l_normal_offset,
  );

  let shadow_position = shadow_center_without_translation_to_shadowmap_ndc
    * (
      position_in_shadow_center_without_translation_space + normal_offset,
      val(1.),
    )
      .into();

  let shadow_position = shadow_position.xyz() / shadow_position.w();

  // convert to uv space
  let shadow_position =
    shadow_position * val(Vec3::new(0.5, -0.5, 1.)) + val(Vec3::new(0.5, 0.5, 0.));

  apply_direct_depth_bias(reversed_depth, bias.bias, shadow_position)
}
