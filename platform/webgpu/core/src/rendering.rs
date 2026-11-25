use std::alloc::Allocator;

use rendiation_shader_api::*;
use rendiation_shader_backend_naga::ShaderAPINagaImpl;

use crate::*;

pub enum RenderMethod<'a> {
  TraditionalDraw(DrawCommand),
  MeshPipelineDraw(&'a dyn MeshComponent),
}

pub enum MeshDispatchCommand {
  Direct(DispatchIndirectArgs),
  Indirect(GPUBufferResourceView),
}

pub trait MeshComponent: MeshShaderLogic + ShaderHashProvider {
  fn bind_shader(&self, cx: &mut GPURenderPassCtx);
  fn dispatch_command(&self) -> MeshDispatchCommand;
  fn as_shading_logic(&self) -> &dyn MeshShaderLogic;
}

/// RenderComponent is a composable unit for user to express and compose the rendering logic.
pub trait RenderComponent: ShaderHashProvider + GraphicsShaderProvider + ShaderPassBuilder {
  /// Create and cache the pipeline of a [`RenderMethod::TraditionalDraw`] render of this
  /// component without drawing, so the first real render hits the cache. Only the types of the
  /// component's bindings matter; their content is never read.
  fn preflight_pso(&self, gpu: &GPU) -> Result<(), GPUPipelineBuildError> {
    self.get_or_create_pipeline(gpu, None).map(|_| ())
  }

  /// The pipeline [`Self::preflight_pso`] creates, taken from the device's cache or built
  /// without touching the cache: the build holds no lock of the device, so many components can
  /// prebuild in parallel, then cache their pipelines at once with
  /// [`GPUDevice::insert_render_pipelines`]. A failed build is logged as in
  /// [`Self::get_or_create_pipeline`].
  fn prebuild_pipeline(&self, gpu: &GPU) -> PrebuiltRenderPipeline {
    let (key, label) = render_pipeline_hasher(self, None).finish_with_label();
    let result = match gpu.device.get_cached_render_pipeline(key) {
      Some(cached) => cached,
      None => build_render_pipeline(self, gpu, None, &label),
    };
    PrebuiltRenderPipeline { key, result }
  }

  /// Calling this method to do the real drawcall on given pass. if the implementation is efficient enough to specify a draw logic.
  ///
  /// If the pipeline build failed, the error is logged once and the draw is skipped. Use
  /// [`Self::get_or_create_pipeline`] or [`Self::preflight_pso`] to get the error.
  fn render(&self, ctx: &mut GPURenderPassCtx, draw: RenderMethod) {
    let (draw_cmd, mesh) = match &draw {
      RenderMethod::TraditionalDraw(draw_command) => (Some(draw_command), None),
      RenderMethod::MeshPipelineDraw(mesh) => (None, Some(*mesh)),
    };

    let Ok(pipeline) = self.get_or_create_pipeline(&ctx.gpu, mesh) else {
      return;
    };

    ctx.binding.reset();
    ctx.reset_vertex_binding_index();

    if ctx.enable_bind_check {
      ctx.binding.setup_checking_layout(&pipeline.bg_layouts);
    }

    if let RenderMethod::MeshPipelineDraw(draw) = draw {
      draw.bind_shader(ctx);
    }

    self.setup_pass_self(ctx);

    ctx
      .binding
      .setup_render_pass(&mut ctx.pass, &ctx.gpu.device, &pipeline);

    if let Some(draw_cmd) = draw_cmd {
      ctx.pass.draw_by_command(draw_cmd.clone())
    } else if let RenderMethod::MeshPipelineDraw(draw) = draw {
      ctx.pass.dispatch_mesh_draw_command(draw.dispatch_command())
    }
  }

  /// The pipeline [`Self::render`] draws with: looked up by the pipeline hash of the component
  /// (and of the mesh component, for a mesh pipeline draw), built and cached on a miss. It only
  /// depends on the component and the device, not on the pass.
  ///
  /// The failed result is cached as well, and the error is logged when the build failed.
  fn get_or_create_pipeline(
    &self,
    gpu: &GPU,
    mesh: Option<&dyn MeshComponent>,
  ) -> Result<GPURenderPipeline, GPUPipelineBuildError> {
    let hasher = render_pipeline_hasher(self, mesh);
    gpu
      .device
      .get_or_cache_create_render_pipeline(hasher, |_, label| {
        build_render_pipeline(self, gpu, mesh, label)
      })
  }
}

/// A render pipeline built outside the device's cache ([`RenderComponent::prebuild_pipeline`]),
/// to cache with [`GPUDevice::insert_render_pipelines`].
pub struct PrebuiltRenderPipeline {
  /// The pipeline hash the cache looks it up by.
  pub key: u64,
  pub result: GPUPipelineBuildResult<gpu::RenderPipeline>,
}

/// The pipeline hash of `component` (and of `mesh`, for a mesh pipeline draw).
fn render_pipeline_hasher(
  component: &(impl RenderComponent + ?Sized),
  mesh: Option<&dyn MeshComponent>,
) -> PipelineHasher {
  let mut hasher = PipelineHasher::default();
  component.hash_pipeline_with_type_info(&mut hasher);
  if let Some(mesh) = mesh {
    mesh.hash_pipeline_with_type_info(&mut hasher);
  }
  hasher
}

/// Build the pipeline of `component` (and `mesh`), uncached; a failed build is logged.
fn build_render_pipeline(
  component: &(impl RenderComponent + ?Sized),
  gpu: &GPU,
  mesh: Option<&dyn MeshComponent>,
  label: &str,
) -> GPUPipelineBuildResult<gpu::RenderPipeline> {
  let device = &gpu.device;
  let mesh_shading = mesh.map(|mesh| mesh.as_shading_logic());

  let result = component
    .build_self(
      &|stage| Box::new(ShaderAPINagaImpl::new(stage)),
      mesh_shading,
      gpu.info.clone(),
      device.inner.default_shader_checks,
    )
    .map_err(GPUPipelineBuildError::ShaderBuildMultiple)
    .and_then(|builder| device.build_pipeline_by_shader_api(builder, label));
  if let Err(err) = &result {
    log::error!("render pipeline <{label}> build failed: {err}");
  }
  result
}

impl<T> RenderComponent for T where
  T: ShaderHashProvider + GraphicsShaderProvider + ShaderPassBuilder
{
}

impl ShaderHashProvider for &dyn RenderComponent {
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    (*self).hash_pipeline_with_type_info(hasher)
  }

  shader_hash_type_id! {&'static dyn RenderComponent}
}

impl ShaderPassBuilder for &dyn RenderComponent {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    (*self).setup_pass(ctx);
  }

  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    (*self).post_setup_pass(ctx);
  }
}
impl GraphicsShaderProvider for &dyn RenderComponent {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    (*self).build(builder)
  }

  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    (*self).post_build(builder)
  }
}
/// The render component allocated in the given allocator, usually a scratch allocator that only
/// lives during the render call.
pub type RenderComponentBox<'a> = Box<dyn RenderComponent + 'a, &'a dyn Allocator>;

impl<A: Allocator> ShaderHashProvider for Box<dyn RenderComponent + '_, A> {
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    (**self).hash_pipeline_with_type_info(hasher);
  }
  // the allocator is not hashed, so the pipeline hash is not affected by where it is allocated
  shader_hash_type_id! {Box<dyn RenderComponent>}
}
impl<A: Allocator> ShaderPassBuilder for Box<dyn RenderComponent + '_, A> {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    (**self).setup_pass(ctx);
  }

  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    (**self).post_setup_pass(ctx);
  }
}
impl<A: Allocator> GraphicsShaderProvider for Box<dyn RenderComponent + '_, A> {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    (**self).build(builder)
  }

  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    (**self).post_build(builder)
  }
}

pub struct RenderSlice<'a, T>(pub &'a [T]);

impl<T: RenderComponent> ShaderPassBuilder for RenderSlice<'_, T> {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    self.0.iter().for_each(|c| c.setup_pass(ctx));
  }
  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    self.0.iter().rev().for_each(|c| c.post_setup_pass(ctx));
  }
}

impl<T: RenderComponent> ShaderHashProvider for RenderSlice<'_, T> {
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    self
      .0
      .iter()
      .for_each(|com| com.hash_pipeline_with_type_info(hasher))
  }

  fn hash_type_info(&self, hasher: &mut PipelineHasher) {
    hasher.hash_type::<RenderSlice<'static, ()>>();
    // is it ok??
    if let Some(com) = self.0.last() {
      com.hash_type_info(hasher);
    }
  }
}

impl<T: RenderComponent> GraphicsShaderProvider for RenderSlice<'_, T> {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    for c in self.0 {
      c.build(builder);
    }
  }

  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    for c in self.0.iter().rev() {
      c.post_build(builder);
    }
  }
}

pub struct RenderArray<const N: usize, T>(pub [T; N]);

impl<const N: usize, T: RenderComponent> RenderArray<N, T> {
  pub fn as_slice(&self) -> impl RenderComponent + '_ {
    RenderSlice(self.0.as_slice())
  }
}

impl<const N: usize, T: RenderComponent> ShaderPassBuilder for RenderArray<N, T> {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    self.as_slice().setup_pass(ctx)
  }
  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    self.as_slice().post_setup_pass(ctx)
  }
}

impl<const N: usize, T: RenderComponent> ShaderHashProvider for RenderArray<N, T> {
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    self.as_slice().hash_pipeline(hasher)
  }
  fn hash_type_info(&self, hasher: &mut PipelineHasher) {
    self.as_slice().hash_type_info(hasher)
  }
}

impl<const N: usize, T: RenderComponent> GraphicsShaderProvider for RenderArray<N, T> {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    self.as_slice().build(builder)
  }

  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    self.as_slice().post_build(builder)
  }
}

#[derive(Default)]
pub struct RenderVec<'a>(Vec<Box<dyn RenderComponent + 'a>>);

impl<'a> RenderVec<'a> {
  pub fn with(mut self, c: impl RenderComponent + 'a) -> Self {
    self.0.push(Box::new(c));
    self
  }

  pub fn push(&mut self, c: impl RenderComponent + 'a) -> &mut Self {
    self.0.push(Box::new(c));
    self
  }

  pub fn as_slice(&self) -> impl RenderComponent + '_ {
    RenderSlice(self.0.as_slice())
  }
}

impl ShaderPassBuilder for RenderVec<'_> {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    self.as_slice().setup_pass(ctx)
  }
  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    self.as_slice().post_setup_pass(ctx)
  }
}

impl ShaderHashProvider for RenderVec<'_> {
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    self.as_slice().hash_pipeline(hasher)
  }
  fn hash_type_info(&self, hasher: &mut PipelineHasher) {
    self.as_slice().hash_type_info(hasher)
  }
}

impl GraphicsShaderProvider for RenderVec<'_> {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    self.as_slice().build(builder)
  }

  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    self.as_slice().post_build(builder)
  }
}

pub struct OptionRender<T>(pub Option<T>);

impl<T: ShaderHashProvider> ShaderHashProvider for OptionRender<T> {
  shader_hash_type_id! {OptionRender<()>}
  fn hash_pipeline_with_type_info(&self, hasher: &mut PipelineHasher) {
    if let Some(com) = &self.0 {
      com.hash_pipeline_with_type_info(hasher);
    }
  }
}

impl<T: ShaderPassBuilder> ShaderPassBuilder for OptionRender<T> {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    if let Some(com) = &self.0 {
      com.setup_pass(ctx);
    }
  }
  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    if let Some(com) = &self.0 {
      com.post_setup_pass(ctx);
    }
  }
}

impl<T: GraphicsShaderProvider> GraphicsShaderProvider for OptionRender<T> {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    if let Some(com) = &self.0 {
      com.build(builder);
    }
  }
  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    if let Some(com) = &self.0 {
      com.post_build(builder);
    }
  }
}

pub struct BindingController<T> {
  inner: T,
  target: usize,
}
pub trait BindingSlotAssign: Sized {
  fn assign_binding_index(&self, index: usize) -> BindingController<&Self> {
    BindingController {
      inner: self,
      target: index,
    }
  }
  fn into_assign_binding_index(self, index: usize) -> BindingController<Self> {
    BindingController {
      inner: self,
      target: index,
    }
  }
}
impl<T> BindingSlotAssign for T {}

impl<T: ShaderHashProvider> ShaderHashProvider for BindingController<T> {
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    hasher.hash(self.target);
    self.inner.hash_pipeline(hasher)
  }

  fn hash_type_info(&self, hasher: &mut PipelineHasher) {
    hasher.hash_type::<BindingController<()>>();
    self.inner.hash_type_info(hasher)
  }
}
impl<T: ShaderPassBuilder> ShaderPassBuilder for BindingController<T> {
  fn setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    let before = ctx.binding.set_binding_slot(self.target);
    self.inner.setup_pass(ctx);
    ctx.binding.set_binding_slot(before);
  }

  fn post_setup_pass(&self, ctx: &mut GPURenderPassCtx) {
    let before = ctx.binding.set_binding_slot(self.target);
    self.inner.post_setup_pass(ctx);
    ctx.binding.set_binding_slot(before);
  }
}
impl<T: GraphicsShaderProvider> GraphicsShaderProvider for BindingController<T> {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    let before = builder.set_binding_slot(self.target);
    self.inner.build(builder);
    builder.set_binding_slot(before);
  }

  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    let before = builder.set_binding_slot(self.target);
    self.inner.post_build(builder);
    builder.set_binding_slot(before);
  }
}
