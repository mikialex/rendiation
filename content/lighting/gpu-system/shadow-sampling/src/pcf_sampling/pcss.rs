use super::*;

/// The parameters of [sample_shadow_pcss_linear_depth].
#[repr(C)]
#[shader_struct(std140)]
#[derive(Clone, Copy, Default, Debug)]
pub struct PCSSConfigParameter {
  /// the penumbra radius per unit of depth between the blocker and the receiver, in texels. For
  /// an orthographic shadow map of a directional light it is
  /// `tan(light angular radius) * depth range / texel size`, both in world units
  pub penumbra_texels_per_depth: f32,
  /// the filter radius at zero distance to the blocker, in texels: the hardest edge
  pub min_filter_radius: f32,
  /// the largest blocker search and filter radius, in texels
  pub max_filter_radius: f32,
  /// how many of the [POISSON_SAMPLES] the blocker search takes
  pub blocker_search_samples: u32,
  /// how many of the [POISSON_SAMPLES] the filtering takes
  pub filter_samples: u32,
}

impl PCSSConfigParameter {
  pub fn new(
    penumbra_texels_per_depth: f32,
    min_filter_radius: f32,
    max_filter_radius: f32,
    blocker_search_samples: u32,
    filter_samples: u32,
  ) -> Self {
    Self {
      penumbra_texels_per_depth,
      min_filter_radius,
      max_filter_radius,
      blocker_search_samples: blocker_search_samples.min(POISSON_SAMPLES.len() as u32),
      filter_samples: filter_samples.min(POISSON_SAMPLES.len() as u32),
      ..Zeroable::zeroed()
    }
  }
}

/// Percentage-closer soft shadows (Fernando 2005) for a shadow map whose depth is linear in the
/// distance to the light, as the orthographic projection of a directional light gives: the
/// average depth of the blockers found around the receiver sets the penumbra radius, and a
/// random disc PCF of that radius filters the shadow. 0 is fully occluded and 1 is fully lit.
///
/// The blocker search reaches as far as a blocker on the near plane could cast its penumbra, so
/// the search and filter radius are clamped by [PCSSConfigParameter::max_filter_radius]. Both
/// kernels are rotated by `kernel_rotation` (radians): a constant keeps the result smooth, the
/// few samples showing as faint steps in a wide penumbra; a per pixel noise (for example
/// [interleaved_gradient_noise] of the fragment position times tau) turns the steps into grain,
/// which suits a temporal accumulation. Only the explicit level texture accesses are used, so the
/// function can be called in non uniform control flow; the receiver plane depth bias (derivative
/// based) should be computed by the caller beforehand.
#[shader_fn]
pub fn sample_shadow_pcss_linear_depth(
  map: BindingNode<ShaderDepthTexture2DArray>,
  d_sampler: BindingNode<ShaderCompareSampler>,
  shadow_position: Node<Vec3<f32>>,
  kernel_rotation: Node<f32>,
  info: Node<ShadowMapAddressInfo>,
  config: Node<PCSSConfigParameter>,
  receiver_plane_depth_bias: Node<Vec2<f32>>,
  reversed_depth: Node<bool>,
) -> Node<f32> {
  let map_size = map.texture_dimension_2d(None).into_f32();
  let info_node = info;
  let info = info_node.expand();
  let config = config.expand();
  let layer = info.layer_index;

  let receiver_depth = shadow_position.z();
  let depth_toward_light =
    |from: Node<f32>, to: Node<f32>| reversed_depth.select(to - from, from - to);

  let (cos_theta, sin_theta) = (kernel_rotation.cos(), kernel_rotation.sin());
  let samples = global_const_val(POISSON_SAMPLES);
  // the poisson sample `idx` on the disc of `radius` texels, rotated, in the map's uv
  let disc_offset = move |idx: Node<u32>, radius: Node<f32>| {
    let s = samples.index(idx);
    let rotated = vec2_node((
      s.x() * cos_theta - s.y() * sin_theta,
      s.x() * sin_theta + s.y() * cos_theta,
    ));
    rotated * radius / info.size
  };

  // blocker search: no blocker is closer to the light than the near plane
  let depth_to_near = depth_toward_light(receiver_depth, reversed_depth.select(val(1.), val(0.)));
  let search_radius = (depth_to_near * config.penumbra_texels_per_depth)
    .clamp(config.min_filter_radius, config.max_filter_radius);

  let tile_min = info.offset;
  let tile_max = info.offset + info.size - val(Vec2::one());
  let blocker_depth_sum = val(0.).make_local_var();
  let blocker_count = val(0.).make_local_var();
  config
    .blocker_search_samples
    .into_shader_iter()
    .for_each(|idx, _| {
      let offset = disc_offset(idx, search_radius);
      let atlas_uv = map_uv_to_atlas_uv(shadow_position.xy() + offset, info_node, map_size);
      let texel = (atlas_uv * map_size)
        .floor()
        .clamp(tile_min, tile_max)
        .into_u32();
      let depth = map.load_texel_layer(texel, layer.into_u32(), val(0));

      let receiver = receiver_depth + offset.dot(receiver_plane_depth_bias);
      let is_blocker = depth_toward_light(receiver, depth).greater_than(val(0.));
      if_by(is_blocker, || {
        blocker_depth_sum.store(blocker_depth_sum.load() + depth);
        blocker_count.store(blocker_count.load() + val(1.));
      });
    });

  let blocker_count = blocker_count.load();
  let result = val(1.).make_local_var();
  if_by(blocker_count.greater_than(val(0.)), || {
    let blocker_depth = blocker_depth_sum.load() / blocker_count;
    let penumbra = depth_toward_light(receiver_depth, blocker_depth).max(val(0.));
    let filter_radius = (penumbra * config.penumbra_texels_per_depth)
      .clamp(config.min_filter_radius, config.max_filter_radius);

    let fractional_sampling_error = fractional_sampling_error(info_node, receiver_plane_depth_bias);
    let receiver_depth =
      apply_fractional_sampling_error(receiver_depth, fractional_sampling_error, reversed_depth);

    let lit = config
      .filter_samples
      .into_shader_iter()
      .map(|idx| {
        let offset = disc_offset(idx, filter_radius);
        let depth = receiver_depth + offset.dot(receiver_plane_depth_bias);
        let atlas_uv = map_uv_to_atlas_uv(shadow_position.xy() + offset, info_node, map_size);
        map
          .build_compare_sample_call(d_sampler, atlas_uv, depth)
          .with_array_index(layer)
          .sample()
      })
      .sum();
    result.store(lit / config.filter_samples.max(val(1)).into_f32());
  });

  result.load()
}

/// Jimenez's interleaved gradient noise of a pixel position, `0..1`: neighbouring pixels take
/// values far apart, so a kernel rotated by it averages out on screen.
pub fn interleaved_gradient_noise(pixel_position: Node<Vec2<f32>>) -> Node<f32> {
  let magic = val(Vec3::new(0.067_110_56, 0.005_837_15, 52.982_918));
  (magic.z() * pixel_position.dot(magic.xy()).fract()).fract()
}
