use crate::*;

/// the pass that converts the rendered ndc depth of one shadow map region
/// into the linear depth moments, reads the depth atlas layer and writes
/// the moments into the vsm atlas layer
pub(super) struct VsmConvertTask<'a> {
  pub input: &'a GPU2DArrayDepthTextureView,
  pub config: &'a UniformBufferDataView<VsmMapProcessor>,
  pub map_info: &'a UniformBufferDataView<ShadowMapAddressInfo>,
  pub reversed_depth: bool,
}

impl ShaderHashProvider for VsmConvertTask<'_> {
  shader_hash_type_id! {VsmConvertTask<'static>}
}

impl GraphicsShaderProvider for VsmConvertTask<'_> {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    builder.fragment(|builder, binding| {
      let input = binding.bind_by(self.input);
      let config = binding.bind_by(self.config).load().expand();
      let info = binding.bind_by(self.map_info).load().expand();

      let coord = builder.query::<FragmentPosition>().xy().floor().into_u32();
      let layer = info.layer_index.into_u32();
      let depth = input.load_texel_layer(coord, layer, val(0));

      let linear_depth = recover_linear_depth(
        depth,
        config.proj_linear_depth_recover_helper,
        val(self.reversed_depth),
      );
      let moments = (linear_depth, linear_depth * linear_depth, val(0.), val(0.)).into();
      builder.store_fragment_out(0, moments);
    });
  }
}

impl ShaderPassBuilder for VsmConvertTask<'_> {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    ctx.binding.bind(self.input);
    ctx.binding.bind(self.config);
    ctx.binding.bind(self.map_info);
  }
}
