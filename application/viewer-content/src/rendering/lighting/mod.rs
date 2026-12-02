mod debug_channels;
mod light_pass;
mod light_source;
mod shadow;
mod shadow_cascade;

use debug_channels::*;
pub use light_pass::*;
pub use light_source::*;
pub use shadow::*;
pub use shadow_cascade::*;

use crate::*;

pub fn use_lighting(
  cx: &mut QueryGPUHookCx,
  lighting_sys: &LightSystem,
  ndc: ViewerNDC,
  viewports: &[ViewerViewPort],
) -> Option<LightingRenderingCxPrepareCtx> {
  let size = Size::from_u32_pair_min_one((2048, 2048));
  // note: the atlas is packed without padding, and the comparison sampler clamps
  // to the atlas edge instead of the shadow map region edge. pcf samples that
  // fall outside of a shadow map region can therefore bleed into the neighboring
  // regions, we do not handle this case for now
  let config = MultiLayerTexturePackerConfig {
    max_size: SizeWithDepth {
      depth: NonZeroU32::new(3).unwrap(),
      size,
    },
    init_size: SizeWithDepth {
      depth: NonZeroU32::new(2).unwrap(), // start with 2 layers to support webgl
      size,
    },
  };

  let dir_lights = use_directional_light_uniform(cx, &config, viewports, lighting_sys, ndc);
  let spot_lights = use_scene_spot_light_uniform(cx, &config, lighting_sys, ndc);
  let point_lights = use_scene_point_light_uniform(cx, &config, lighting_sys, ndc);
  let area_lights = use_area_light_uniform(cx);
  let ibl = use_ibl(cx);

  let scene_ids = use_scene_id_provider(cx);

  cx.when_render(|| LightingRenderingCxPrepareCtx {
    dir_lights: dir_lights.unwrap(),
    spot_lights: spot_lights.unwrap(),
    point_lights: point_lights.unwrap(),
    area_lights: area_lights.unwrap(),
    ibl: ibl.unwrap(),
    scene_ids,
  })
}

pub struct LightingRenderingCxPrepareCtx {
  dir_lights: SceneDirectionalLightingPreparer,
  spot_lights: SceneSpotLightingPreparer,
  point_lights: ScenePointLightingPreparer,
  area_lights: SceneAreaLightingProvider,
  ibl: IBLLightingComponentProvider,
  scene_ids: SceneIdUniformBufferAccess,
}

impl LightSystem {
  // todo, avoid update shadows when using ray tracing backend
  pub fn prepare(
    &self,
    instance: LightingRenderingCxPrepareCtx,
    frame_ctx: &mut FrameCtx,
    reversed_depth: bool,
    renderer: &dyn SceneRenderer,
    extractor: &dyn SceneBatchBasicExtractAbility,
    current_lod_camera: &CurrentLODCameraControl,
    lod_error_threshold_pixels: f32,
  ) -> LightingRenderingCx<'_> {
    frame_ctx.next_scope_index();
    self.tonemap.update(frame_ctx.gpu);

    let key = SceneContentKey {
      only_alpha_blend_objects: None,
    };

    // it's a bit hacky, but it works
    let mut shadow_id = 0;

    let mut content = |frame_ctx: &mut FrameCtx<'_>, request, scene_id| {
      let ShadowMapDrawRequest {
        shadow_camera_proj,
        shadow_camera_world,
        map_desc,
        ..
      } = request;

      let camera_uniform = UniformBufferDataView::create(
        &frame_ctx.gpu.device,
        CameraGPUTransform::from(CameraTransform::new(
          shadow_camera_proj,
          shadow_camera_world,
        )),
        "camera for shadow",
      );

      // we could just use empty pass dispatcher, because the color channel not exist at all
      let depth = ();
      let camera = Box::new(CameraGPU {
        ubo: camera_uniform.clone(),
      }) as Box<dyn RenderComponent>;
      let batch = extractor.extract_scene_batch(scene_id, key, renderer);

      frame_ctx.keyed_scope(&shadow_id, |frame_ctx| {
        current_lod_camera.set(Some(LODCameraInfo {
          camera: camera_uniform,
          view_resolution: create_uniform(
            // todo, avoid recreate
            Vec4::new(
              map_desc.address.size.x as u32,
              map_desc.address.size.y as u32,
              0,
              0,
            ),
            &frame_ctx.gpu.device,
            "viewport resolution",
          ),
          lod_error_threshold: create_uniform(
            Vec4::new(lod_error_threshold_pixels, 0., 0., 0.),
            &frame_ctx.gpu.device,
            "lod error threshold",
          ),
        }));

        let content = renderer.use_make_scene_batch_pass_content(batch, frame_ctx);

        map_desc
          .render_ctx(frame_ctx)
          .by(&mut content.as_pass_content(&camera, &depth));

        current_lod_camera.set(None);
      });
      shadow_id += 1;
    };

    let ds = instance
      .dir_lights
      .update_shadow_maps(frame_ctx, &mut content, reversed_depth);

    let ss = instance
      .spot_lights
      .update_shadow_maps(frame_ctx, &mut content, reversed_depth);

    let ps = instance
      .point_lights
      .update_shadow_maps(frame_ctx, &mut content, reversed_depth);

    let imp = Box::new(LightingComputeComponentGroupProvider {
      lights: vec![
        ds,
        Box::new(ss),
        Box::new(ps),
        Box::new(instance.area_lights),
        Box::new(instance.ibl),
      ],
    });

    let sys = SceneLightSystem {
      scene_ids: instance.scene_ids,
      system: self,
      imp,
    };

    LightingRenderingCx {
      lighting: sys,
      tonemap: &self.tonemap,
      deferred_mat_supports: &self.material_defer_lighting_supports,
      lighting_method: self.opaque_scene_content_lighting_technique,
    }
  }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum ViewerLightSurfaceType {
  Pbr,
  SimplePhong,
}

impl ViewerLightSurfaceType {
  pub fn create_impl(self) -> Box<dyn LightableSurfaceProvider> {
    match self {
      ViewerLightSurfaceType::Pbr => {
        Box::new(LightableSurfaceShadingLogicProviderAsLightableSurfaceProvider(PhysicalShading))
      }
      ViewerLightSurfaceType::SimplePhong => {
        Box::new(LightableSurfaceShadingLogicProviderAsLightableSurfaceProvider(PhongShading))
      }
    }
  }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum ViewerShadowFilterType {
  #[default]
  PCF,
  VSM,
}

pub struct LightSystem {
  enable_channel_debugger: bool,
  channel_debugger: ScreenChannelDebugger,
  pub lighting_surface_ty: Box<dyn LightableSurfaceProvider>,
  pub lighting_surface_ty_value: ViewerLightSurfaceType,
  pub tonemap: ToneMap,
  pub material_defer_lighting_supports: DeferLightingMaterialRegistry,
  pub opaque_scene_content_lighting_technique: LightingTechniqueKind,
  pub enable_shadow: bool,
  pub use_cascade_shadowmap_for_directional_lights: bool,
  pub cascade_shadow_split_linear_log_blend_ratio: f32,
  pub filter_ty: ViewerShadowFilterType,
  pub vsm_config: VSMConfig,
  pub pcf_config: ShadowPCFConfig,
  pub bias_behavior: ShadowBiasBehaviorConfig,
  pub filter_across_cascades: bool,
}

impl LightSystem {
  pub fn new(gpu: &GPU, init_config: &ViewerInitConfig) -> Self {
    Self {
      lighting_surface_ty: init_config.light_surface_ty.create_impl(),
      lighting_surface_ty_value: init_config.light_surface_ty,
      enable_shadow: init_config.enable_shadow,
      enable_channel_debugger: false,
      cascade_shadow_split_linear_log_blend_ratio: 0.95,
      channel_debugger: ScreenChannelDebugger::default_useful(),
      use_cascade_shadowmap_for_directional_lights: false,
      pcf_config: ShadowPCFConfig::default(),
      vsm_config: Default::default(),
      bias_behavior: ShadowBiasBehaviorConfig::default(),
      filter_across_cascades: false,
      tonemap: ToneMap::new(gpu),
      material_defer_lighting_supports: DeferLightingMaterialRegistry::default()
        .register_material_impl::<PbrSurfaceEncodeDecode>()
        .register_material_impl::<UnlitSurfaceEncodeDecode>(),
      opaque_scene_content_lighting_technique: LightingTechniqueKind::Forward,
      filter_ty: Default::default(),
    }
  }

  pub fn egui(&mut self, ui: &mut UiWithChangeInfo, is_hdr_rendering: bool) {
    ui.checkbox(&mut self.enable_channel_debugger, "enable channel debug");
    ui.checkbox(
      &mut self.use_cascade_shadowmap_for_directional_lights,
      "use cascade shadowmap for directional lights",
    );

    if self.use_cascade_shadowmap_for_directional_lights {
      ui.add(
        egui::Slider::new(
          &mut self.cascade_shadow_split_linear_log_blend_ratio,
          0.0..=1.0,
        )
        .step_by(0.01)
        .text("split_linear_log_blend_ratio"),
      );
      ui.checkbox(&mut self.filter_across_cascades, "filter across cascades");
    }

    egui::ComboBox::from_label("Shadow filter type")
      .selected_text(format!("{:?}", self.filter_ty))
      .show_ui_changed(ui, |ui| {
        ui.selectable_value(&mut self.filter_ty, ViewerShadowFilterType::PCF, "PCF");
        ui.selectable_value(&mut self.filter_ty, ViewerShadowFilterType::VSM, "VSM");
      });

    if matches!(self.filter_ty, ViewerShadowFilterType::VSM) {
      ui.add(
        egui::Slider::new(&mut self.vsm_config.filter_size, 1.0..=MAX_VSM_FILTER_SIZE)
          .step_by(0.5)
          .text("VSM filter size"),
      );
      ui.add(
        egui::Slider::new(&mut self.vsm_config.vsm_bias, 0.0..=1.0)
          .step_by(0.01)
          .text("VSM bias"),
      );
      ui.add(
        egui::Slider::new(&mut self.vsm_config.light_bleeding_reduction, 0.0..=1.0)
          .step_by(0.01)
          .text("VSM light bleeding reduction"),
      );
    }

    if matches!(self.filter_ty, ViewerShadowFilterType::PCF) {
      egui::ComboBox::from_label("Shadow PCF mode")
        .selected_text(format!("{:?}", self.pcf_config.pcf_mode))
        .show_ui_changed(ui, |ui| {
          ui.selectable_value(
            &mut self.pcf_config.pcf_mode,
            ShadowPCFMode::FixedSizePCF,
            "FixedSizePCF",
          );

          ui.selectable_value(
            &mut self.pcf_config.pcf_mode,
            ShadowPCFMode::OptimizedPCF,
            "OptimizedPCF",
          );
          ui.selectable_value(
            &mut self.pcf_config.pcf_mode,
            ShadowPCFMode::GridPCF,
            "GridPCF",
          );
          ui.selectable_value(
            &mut self.pcf_config.pcf_mode,
            ShadowPCFMode::RandomDiscPCF,
            "RandomDiscPCF",
          );
        });

      if matches!(self.pcf_config.pcf_mode, ShadowPCFMode::FixedSizePCF) {
        egui::ComboBox::from_label("Fixed filter size")
          .selected_text(format!("{:?}", self.pcf_config.fixed_filter_size))
          .show_ui_changed(ui, |ui| {
            ui.selectable_value(
              &mut self.pcf_config.fixed_filter_size,
              FixedFilterSize::Filter3x3,
              "3x3",
            );
            ui.selectable_value(
              &mut self.pcf_config.fixed_filter_size,
              FixedFilterSize::Filter5x5,
              "5x5",
            );
            ui.selectable_value(
              &mut self.pcf_config.fixed_filter_size,
              FixedFilterSize::Filter7x7,
              "7x7",
            );
            ui.selectable_value(
              &mut self.pcf_config.fixed_filter_size,
              FixedFilterSize::Filter9x9,
              "9x9",
            );
          });
      }

      if matches!(
        self.pcf_config.pcf_mode,
        ShadowPCFMode::GridPCF | ShadowPCFMode::RandomDiscPCF
      ) {
        ui.add(
          egui::Slider::new(&mut self.pcf_config.filter_size, 1.0..=MAX_PCF_FILTER_SIZE)
            .step_by(0.5)
            .text("filter size"),
        );
      }

      if matches!(self.pcf_config.pcf_mode, ShadowPCFMode::RandomDiscPCF) {
        ui.add(
          egui::Slider::new(&mut self.pcf_config.num_disc_samples, 4..=64)
            .step_by(4.0)
            .text("disc samples"),
        );
      }

      ui.checkbox(
        &mut self.pcf_config.use_receiver_plane_depth_bias,
        "PCF receiver plane depth bias",
      );
    }

    ui.checkbox(
      &mut self.bias_behavior.use_n_dot_l_normal_offset,
      "nDotL normal offset",
    );

    let old = self.lighting_surface_ty_value;
    egui::ComboBox::from_label("Light surface ty")
      .selected_text(format!("{:?}", self.lighting_surface_ty_value))
      .show_ui_changed(ui, |ui| {
        ui.selectable_value(
          &mut self.lighting_surface_ty_value,
          ViewerLightSurfaceType::Pbr,
          "Pbr",
        );
        ui.selectable_value(
          &mut self.lighting_surface_ty_value,
          ViewerLightSurfaceType::SimplePhong,
          "SimplePhong",
        );
      });

    if self.lighting_surface_ty_value != old {
      self.lighting_surface_ty = self.lighting_surface_ty_value.create_impl();
    }

    if is_hdr_rendering {
      ui.label("tonemap is disabled when hdr display enabled");
      self.tonemap.ty = ToneMapType::None;
    } else {
      if self.tonemap.ty == ToneMapType::None {
        self.tonemap.ty = ToneMapType::ACESFilmic;
      }
      egui::ComboBox::from_label("Tone mapping type")
        .selected_text(format!("{:?}", self.tonemap.ty))
        .show_ui_changed(ui, |ui| {
          ui.selectable_value(&mut self.tonemap.ty, ToneMapType::Linear, "Linear");
          ui.selectable_value(&mut self.tonemap.ty, ToneMapType::Cineon, "Cineon");
          ui.selectable_value(&mut self.tonemap.ty, ToneMapType::Reinhard, "Reinhard");
          ui.selectable_value(&mut self.tonemap.ty, ToneMapType::ACESFilmic, "ACESFilmic");
          ui.selectable_value(&mut self.tonemap.ty, ToneMapType::PBRNeutral, "PBRNeutral");
        });

      self.tonemap.mutate_exposure(|e| {
        ui.add(
          egui::Slider::new(e, 0.0..=2.0)
            .step_by(0.05)
            .text("exposure"),
        );
      });
    }
  }
}

pub struct SceneLightSystem<'a> {
  pub(crate) system: &'a LightSystem,
  scene_ids: SceneIdUniformBufferAccess,
  imp: Box<dyn LightSystemSceneProvider>,
}

impl SceneLightSystem<'_> {
  pub fn get_scene_forward_lighting_component(
    &self,
    scene: EntityHandle<SceneEntity>,
    camera: EntityHandle<SceneCameraEntity>,
  ) -> Box<dyn RenderComponent + '_> {
    self.get_scene_lighting_component(
      scene,
      camera,
      Box::new(DirectGeometryProvider),
      self.system.lighting_surface_ty.as_ref(),
    )
  }

  pub fn get_scene_lighting_component<'a>(
    &'a self,
    scene: EntityHandle<SceneEntity>,
    camera: EntityHandle<SceneCameraEntity>,
    geometry_constructor: Box<dyn GeometryCtxProvider + 'a>,
    surface_constructor: &'a (dyn LightableSurfaceProvider + 'a),
  ) -> Box<dyn RenderComponent + 'a> {
    let mut light = RenderVec::default();

    let system = &self.system;

    if system.enable_channel_debugger {
      light.push(&system.channel_debugger as &dyn RenderComponent);
    } else {
      light.push(LDROutput);
    }

    let scene_id = self.scene_ids.get(&scene.into_raw()).unwrap().clone();

    light
      .push(&system.tonemap as &dyn RenderComponent)
      // if we can not do a single draw for all light, this should not be used!
      // because the emissive will be added multiple times
      .push(&ForwardLightingEmissiveAdd as &dyn RenderComponent)
      .push(LightingComputeComponentAsRenderComponent {
        scene_id,
        geometry_constructor,
        surface_constructor,
        lighting: self.imp.get_scene_lighting(scene, camera).unwrap(),
      });

    Box::new(light)
  }
}

struct LDROutput;

impl ShaderHashProvider for LDROutput {
  shader_hash_type_id! {}
}
impl ShaderPassBuilder for LDROutput {}
impl GraphicsShaderProvider for LDROutput {
  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    builder.fragment(|builder, _| {
      if builder.contains_type_tag::<LightableSurfaceTag>() {
        let l = builder.query::<LDRLightResult>();
        let alpha = builder.try_query::<AlphaChannel>().unwrap_or(val(1.0));
        builder.register::<DefaultDisplay>((l, alpha));
      }
    })
  }
}

/// we disable the base dispatch auto write in scene pass content. however in some times
/// we still need to write to the default display, use this as the outer dispatcher to inject write logic
pub struct DefaultDisplayWriter {
  pub write_channel_index: usize,
}

impl DefaultDisplayWriter {
  pub fn extend_pass_desc(
    pass: &mut RenderPassDescription,
    target: &RenderTargetView,
    op: impl Into<Operations<rendiation_webgpu::Color>>,
  ) -> Self {
    Self {
      write_channel_index: pass.push_color(target, op),
    }
  }
}

impl ShaderHashProvider for DefaultDisplayWriter {
  shader_hash_type_id! {}
  fn hash_pipeline(&self, hasher: &mut PipelineHasher) {
    hasher.hash(self.write_channel_index);
  }
}
impl ShaderPassBuilder for DefaultDisplayWriter {}
impl GraphicsShaderProvider for DefaultDisplayWriter {
  fn build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    if ENABLE_DEFAULT_DISPLAY_DEBUG {
      builder.fragment(|_, _| {
        DEFAULT_DISPLAY_DEBUG
          .with_borrow_mut(|v| *v = Some(zeroed_val::<Vec3<f32>>().make_local_var()));
      })
    }
  }

  fn post_build(&self, builder: &mut ShaderRenderPipelineBuilder) {
    builder.fragment(|builder, _| {
      let debug = DEFAULT_DISPLAY_DEBUG.with_borrow_mut(|v| v.take());

      if let Some(debug) = debug {
        builder.store_fragment_out(self.write_channel_index, vec4_node((debug.load(), val(1.))));
      } else {
        let default = builder.query_or_insert_default::<DefaultDisplay>();
        builder.store_fragment_out(self.write_channel_index, default)
      }
    })
  }
}
