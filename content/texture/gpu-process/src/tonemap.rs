use rendiation_shader_library::tonemap::*;

use crate::*;

#[derive(Clone)]
pub struct ToneMap {
  pub ty: ToneMapType,
  exposure: UniformBufferCachedDataView<Vec4<f32>>, // vec4 for webgl compatibility
}

impl ToneMap {
  pub fn new(gpu: &GPU) -> Self {
    Self {
      ty: ToneMapType::ACESFilmic,
      exposure: create_uniform_with_cache(Vec4::splat(1.), gpu, "exposure"),
    }
  }

  pub fn set_exposure(&self, exposure: f32) {
    self.exposure.set(Vec4::splat(exposure));
  }

  pub fn mutate_exposure(&self, f: impl FnOnce(&mut f32)) {
    self.exposure.mutate(|v| f(&mut v.x));
  }

  pub fn update(&self, gpu: &GPU) {
    self.exposure.upload(&gpu.queue);
  }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToneMapType {
  None,
  Linear,
  Reinhard,
  Cineon,
  ACESFilmic,
  PBRNeutral,
}
impl ShaderHashProvider for ToneMap {
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    hasher.hash(std::mem::discriminant(&self.ty));
  }
  shader_hash_type_id! {}
}

#[derive(Clone)]
pub struct ToneMapInvocation {
  exposure: Node<f32>,
  ty: ToneMapType,
}

impl ToneMapInvocation {
  pub fn compute_ldr(&self, hdr: Node<Vec3<f32>>) -> Node<Vec3<f32>> {
    let exposure = self.exposure;
    match self.ty {
      ToneMapType::None => hdr,
      ToneMapType::Linear => linear_tone_mapping(hdr, exposure),
      ToneMapType::Reinhard => reinhard_tone_mapping(hdr, exposure),
      ToneMapType::Cineon => optimized_cineon_tone_mapping(hdr, exposure),
      ToneMapType::ACESFilmic => aces_filmic_tone_mapping(hdr, exposure),
      ToneMapType::PBRNeutral => pbr_neutral_tone_mapping(hdr, exposure),
    }
  }
}

impl ToneMap {
  pub fn build(&self, builder: &mut ShaderBindGroupBuilder) -> ToneMapInvocation {
    ToneMapInvocation {
      exposure: builder.bind_by(&self.exposure).load().x(),
      ty: self.ty,
    }
  }
  pub fn bind(&self, builder: &mut BindingBuilder) {
    builder.bind(&self.exposure);
  }
}

impl ShaderPassBuilder for ToneMap {
  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    self.bind(&mut ctx.binding);
  }
}
impl GraphicsShaderProvider for ToneMap {
  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    builder.fragment(|builder, binding| {
      let tonemap = self.build(binding);

      // in some case like deferred lighting, we direct write ldr for unlit surface
      // in this case we are not suppose to override it
      let should_use_ldr_if_already_exist_ldr = builder
        .try_query::<ShouldUsePreSetLDRResult>()
        .unwrap_or(val(false));

      let ldr = builder
        .try_query::<LDRLightResult>()
        .unwrap_or(val(Vec3::zero()))
        .make_local_var();

      let hdr = builder.query::<HDRLightResult>();

      if_by(should_use_ldr_if_already_exist_ldr.not(), || {
        ldr.store(tonemap.compute_ldr(hdr));
      });

      builder.register::<LDRLightResult>(ldr.load());
    })
  }
}

pub struct ForwardLightingEmissiveAdd;
impl ShaderHashProvider for ForwardLightingEmissiveAdd {
  shader_hash_type_id! {}
}
impl ShaderPassBuilder for ForwardLightingEmissiveAdd {}
impl GraphicsShaderProvider for ForwardLightingEmissiveAdd {
  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    builder.fragment(|builder, _| {
      let hdr = builder.query::<HDRLightResult>();

      let emissive = builder
        .try_query::<EmissiveChannel>()
        .unwrap_or_else(|| val(Vec3::zero()));

      let hdr = hdr + emissive;

      builder.register::<HDRLightResult>(hdr);
    })
  }
}
