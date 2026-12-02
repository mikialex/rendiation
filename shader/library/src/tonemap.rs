//! The tone mapping operators, map the linear hdr color into the ldr range.
//!
//! All operators take the linear hdr color and the exposure, the color is scaled by
//! the exposure before the mapping.

use crate::*;

#[shader_fn]
pub fn linear_tone_mapping(color: Node<Vec3<f32>>, exposure: Node<f32>) -> Node<Vec3<f32>> {
  exposure * color
}

/// source: https://www.cs.utah.edu/docs/techreports/2002/pdf/UUCS-02-001.pdf
#[shader_fn]
pub fn reinhard_tone_mapping(color: Node<Vec3<f32>>, exposure: Node<f32>) -> Node<Vec3<f32>> {
  let color = exposure * color;
  let mapped = color / (val(Vec3::one()) + color);
  mapped.saturate()
}

// val vec3 splat
fn val_v3s(f: f32) -> Node<Vec3<f32>> {
  val(Vec3::splat(f))
}

/// optimized filmic operator by Jim Hejl and Richard Burgess-Dawson
/// source: http://filmicworlds.com/blog/filmic-tonemapping-operators/
pub fn optimized_cineon_tone_mapping(
  color: Node<Vec3<f32>>,
  exposure: Node<f32>,
) -> Node<Vec3<f32>> {
  let color = exposure * color;
  let color = (color - val_v3s(0.004)).max(Vec3::zero());
  let color = (color * (val(6.2) * color + val_v3s(0.5)))
    / (color * (val(6.2) * color + val_v3s(1.7)) + val_v3s(0.06));
  color.pow(Vec3::splat(2.2))
}

// source: https://github.com/selfshadow/ltc_code/blob/master/webgl/shaders/ltc/ltc_blit.fs
fn rrt_and_odt_fit(v: Node<Vec3<f32>>) -> Node<Vec3<f32>> {
  let a = v * (v + val_v3s(0.0245786)) - val_v3s(0.000090537);
  let b = v * (val(0.983729) * v + val_v3s(0.432951)) + val_v3s(0.238081);
  a / b
}

/// this implementation of ACES is modified to accommodate a brighter viewing environment.
/// the scale factor of 1/0.6 is subjective. see discussion in #19621 in three.js repo.
pub fn aces_filmic_tone_mapping(color: Node<Vec3<f32>>, exposure: Node<f32>) -> Node<Vec3<f32>> {
  // sRGB => XYZ => D65_2_D60 => AP1 => RRT_SAT
  let aces_input_mat = mat3_node((
    (val(0.59719), val(0.07600), val(0.02840)).into(), // transposed from source
    (val(0.35458), val(0.90834), val(0.13383)).into(),
    (val(0.04823), val(0.01566), val(0.83777)).into(),
  ));

  // ODT_SAT => XYZ => D60_2_D65 => sRGB
  let aces_output_mat = mat3_node((
    (val(1.60475), val(-0.10208), val(-0.00327)).into(), // transposed from source
    (val(-0.53108), val(1.10813), val(-0.07276)).into(),
    (val(-0.07367), val(-0.00605), val(1.07602)).into(),
  ));

  let mut color = color;
  color *= exposure / val(0.6);

  color = aces_input_mat * color;

  // Apply RRT and ODT
  color = rrt_and_odt_fit(color);

  color = aces_output_mat * color;

  color.saturate()
}

/// the Khronos PBR Neutral tone mapper, the colors below the compression start are kept
/// almost unchanged so the base color of the pbr materials is preserved, the highlights are
/// compressed into [0, 1] and desaturated toward white.
/// source: https://github.com/KhronosGroup/ToneMapping/blob/main/PBR_Neutral/README.md
#[shader_fn]
pub fn pbr_neutral_tone_mapping(color: Node<Vec3<f32>>, exposure: Node<f32>) -> Node<Vec3<f32>> {
  let start_compression = 0.8 - 0.04;
  let desaturation = 0.15;

  let color = exposure * color;

  // the toe, subtracts the offset of the 4% fresnel reflection, smoothly faded out near black
  let x = color.min_channel();
  let offset = x.less_than(0.08).select(x - val(6.25) * x * x, val(0.04));
  let color = color - offset.splat::<Vec3<f32>>();

  // the shoulder, compresses the peak channel into [start_compression, 1]
  let peak = color.max_channel();
  let d = 1. - start_compression;
  let new_peak = val(1.) - val(d * d) / (peak + val(d - start_compression));
  let compressed = color * (new_peak / peak);

  // desaturate the compressed highlights toward white
  let g = val(1.) - val(1.) / (val(desaturation) * (peak - new_peak) + val(1.));
  let desaturated = g.mix(compressed, new_peak.splat::<Vec3<f32>>());

  peak.less_than(start_compression).select(color, desaturated)
}
