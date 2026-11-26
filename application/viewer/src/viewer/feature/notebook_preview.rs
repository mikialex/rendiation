//! A live preview of `notebook-model` (worknotes `ink/app/paperwork/notebook/model`): the
//! notebook of a spec in a pose, rebuilt whenever the panel changes either, and keyframed
//! animations to play. Model millimetres are scene centimetres (one scene unit is 100 mm).

use notebook_model::*;

use crate::*;

pub fn use_notebook_preview(cx: &mut ViewerCx) {
  let (cx, preview) = cx.use_state_init(|_| NotebookPreview::new());

  if let ViewerCxStage::Gui {
    egui_ui, global, ..
  } = &mut cx.stage
  {
    let opened = global.features.entry("notebook").or_insert(true);
    egui::Window::new("Notebook")
      .open(opened)
      .default_size((320., 520.))
      .vscroll(true)
      .show(egui_ui, |ui| preview.ui(ui));
  }

  if let ViewerCxStage::SceneContentUpdate { writer, .. } = &mut cx.stage {
    preview.advance(cx.time_delta_seconds);
    preview.sync(writer, cx.default_scene.scene);
  }
}

const MM_TO_SCENE: f64 = 0.01;

struct NotebookPreview {
  preset: Preset,
  spec: NotebookSpec,
  notebook: Notebook,
  pose: PoseEdit,
  playing: Option<Playing>,
  look: Look,
  /// The spec, the pose or the look changed since the scene was built.
  dirty: bool,
  scene: Option<PreviewScene>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Preset {
  Hardcover,
  Softcover,
  Spiral,
}

impl Preset {
  const ALL: [Preset; 3] = [Preset::Hardcover, Preset::Softcover, Preset::Spiral];

  fn spec(self) -> NotebookSpec {
    match self {
      Preset::Hardcover => NotebookSpec::hardcover_a5(),
      Preset::Softcover => NotebookSpec::softcover_a5(),
      Preset::Spiral => NotebookSpec::spiral_a5(),
    }
  }
}

/// The pose as the panel edits it.
struct PoseEdit {
  resting: bool,
  open: f32,
  page: f32,
}

impl PoseEdit {
  fn pose(&self) -> Pose {
    let open = if self.resting {
      Open::Resting
    } else {
      Open::Angle(self.open)
    };
    Pose {
      open,
      page: self.page,
    }
  }

  fn set(&mut self, notebook: &Notebook, pose: Pose) {
    self.resting = matches!(pose.open, Open::Resting);
    self.open = notebook.open_angle(pose);
    self.page = pose.page;
  }
}

struct Playing {
  keys: Vec<Keyframe>,
  time: f32,
  seconds: f32,
}

struct Look {
  cover: [f32; 3],
  cover_inside: [f32; 3],
  paper: [f32; 3],
  page_edge: [f32; 3],
}

impl Default for Look {
  fn default() -> Self {
    Self {
      cover: [0.55, 0.12, 0.1],
      cover_inside: [0.85, 0.8, 0.7],
      paper: [0.95, 0.94, 0.9],
      page_edge: [0.85, 0.83, 0.78],
    }
  }
}

impl NotebookPreview {
  fn new() -> Self {
    let preset = Preset::Hardcover;
    let spec = preset.spec();
    Self {
      preset,
      spec,
      notebook: Notebook::new(spec),
      pose: PoseEdit {
        resting: false,
        open: 0.0,
        page: 0.0,
      },
      playing: None,
      look: Look::default(),
      dirty: true,
      scene: None,
    }
  }

  fn ui(&mut self, ui: &mut egui::Ui) {
    let mut spec_changed = false;

    egui::ComboBox::from_label("preset")
      .selected_text(format!("{:?}", self.preset))
      .show_ui(ui, |ui| {
        for preset in Preset::ALL {
          if ui
            .selectable_value(&mut self.preset, preset, format!("{preset:?}"))
            .changed()
          {
            self.spec = preset.spec();
            spec_changed = true;
          }
        }
      });

    ui.collapsing("spec (mm)", |ui| {
      let spec = &mut self.spec;
      let mut slider = |ui: &mut egui::Ui, value: &mut f32, range, text| {
        spec_changed |= ui
          .add(egui::Slider::new(value, range).text(text))
          .changed();
      };
      slider(ui, &mut spec.width, 60.0..=300.0, "width");
      slider(ui, &mut spec.height, 60.0..=320.0, "height");
      slider(ui, &mut spec.corner_radius, 0.0..=15.0, "corner radius");
      slider(ui, &mut spec.paper_thickness, 0.03..=0.3, "paper thickness");
      match &mut spec.binding {
        Binding::Case(case) => {
          slider(ui, &mut case.board_thickness, 0.2..=4.0, "board thickness");
          slider(ui, &mut case.hinge_width, 0.5..=12.0, "hinge width");
          slider(ui, &mut case.square, 0.0..=6.0, "square");
          slider(ui, &mut case.spine_turn, 0.0..=2.5, "spine turn (rad)");
        }
        Binding::Spiral(spiral) => {
          slider(ui, &mut spiral.cover_thickness, 0.2..=2.0, "cover thickness");
          slider(ui, &mut spiral.pitch, 4.0..=15.0, "pitch");
          slider(ui, &mut spiral.wire_radius, 0.2..=1.5, "wire radius");
          slider(ui, &mut spiral.hole_margin, 3.0..=12.0, "hole margin");
          slider(ui, &mut spiral.clearance, 0.5..=4.0, "clearance");
        }
      }
      spec_changed |= ui
        .add(egui::Slider::new(&mut spec.sheets, 1..=400).text("sheets"))
        .changed();
    });

    if spec_changed {
      self.notebook = Notebook::new(self.spec);
      self.pose.page = self.pose.page.min(self.spec.sheets as f32);
      self.dirty = true;
    }

    ui.separator();
    ui.label("pose");
    let sheets = self.spec.sheets as f32;
    let mut pose_changed = false;
    pose_changed |= ui.checkbox(&mut self.pose.resting, "resting").changed();
    ui.add_enabled_ui(!self.pose.resting, |ui| {
      pose_changed |= ui
        .add(egui::Slider::new(&mut self.pose.open, 0.0..=4.7).text("open (rad)"))
        .changed();
    });
    pose_changed |= ui
      .add(egui::Slider::new(&mut self.pose.page, 0.0..=sheets).text("page"))
      .changed();
    ui.label(format!(
      "resting angle {:.3} rad, thickness {:.1} mm",
      self.notebook.resting_open_angle(self.pose.page),
      self.notebook.thickness()
    ));
    if pose_changed {
      self.playing = None;
      self.dirty = true;
    }

    ui.separator();
    ui.label("animations");
    let key = |time: f32, pose: Pose| Keyframe { time, pose };
    let current = self.pose.pose();
    let page = self.pose.page.round();
    ui.horizontal_wrapped(|ui| {
      if ui.button("open cover").clicked() {
        self.play(vec![key(0., Pose::CLOSED), key(1., Pose::resting(0.))], 1.2);
      }
      if ui.button("close").clicked() {
        self.play(vec![key(0., current), key(1., Pose::CLOSED)], 1.2);
      }
      if ui.button("flip 3").clicked() {
        let to = (page + 3.).min(sheets);
        self.play(
          vec![key(0., Pose::resting(page)), key(1., Pose::resting(to))],
          2.0,
        );
      }
      if ui.button("flip back 3").clicked() {
        let to = (page - 3.).max(0.);
        self.play(
          vec![key(0., Pose::resting(page)), key(1., Pose::resting(to))],
          2.0,
        );
      }
      if ui.button("flip through").clicked() {
        self.play(
          vec![key(0., Pose::resting(0.)), key(1., Pose::resting(sheets))],
          6.0,
        );
      }
      if self.playing.is_some() && ui.button("stop").clicked() {
        self.playing = None;
      }
    });

    ui.separator();
    ui.label("look");
    let mut look_changed = false;
    let mut color = |ui: &mut egui::Ui, value: &mut [f32; 3], text| {
      ui.horizontal(|ui| {
        look_changed |= ui.color_edit_button_rgb(value).changed();
        ui.label(text);
      });
    };
    color(ui, &mut self.look.cover, "cover");
    color(ui, &mut self.look.cover_inside, "cover inside");
    color(ui, &mut self.look.paper, "paper");
    color(ui, &mut self.look.page_edge, "page edge");
    self.dirty |= look_changed;
  }

  fn play(&mut self, keys: Vec<Keyframe>, seconds: f32) {
    self.playing = Some(Playing {
      keys,
      time: 0.,
      seconds,
    });
  }

  fn advance(&mut self, dt: f32) {
    let Some(playing) = &mut self.playing else {
      return;
    };
    playing.time = (playing.time + dt / playing.seconds).min(1.);
    let pose = self.notebook.sample(&playing.keys, playing.time);
    if playing.time >= 1. {
      self.playing = None;
    }
    self.pose.set(&self.notebook, pose);
    self.dirty = true;
  }

  fn sync(&mut self, writer: &mut SceneWriter, scene: EntityHandle<SceneEntity>) {
    if !self.dirty {
      return;
    }
    self.dirty = false;

    let scene = self.scene.get_or_insert_with(|| PreviewScene::new(writer, scene));
    let mesh = self.notebook.mesh(self.pose.pose());
    scene.rebuild(writer, &mesh, &self.look, self.spec.height);
  }
}

impl CanCleanUpFrom<ViewerDropCx<'_>> for NotebookPreview {
  fn drop_from_cx(&mut self, cx: &mut ViewerDropCx) {
    if let Some(scene) = self.scene.take() {
      scene.destroy(&mut cx.writer);
    }
  }
}

/// The scene entities: lights and a desk made once, the notebook's models rebuilt.
struct PreviewScene {
  scene: EntityHandle<SceneEntity>,
  lights: CommonTestLights,
  desk: PartModel,
  node: EntityHandle<SceneNodeEntity>,
  parts: Vec<PartModel>,
}

/// One mesh with its own material, as a scene model.
struct PartModel {
  mesh: AttributesMeshEntities,
  material: EntityHandle<PbrMRMaterialEntity>,
  std_model: EntityHandle<StandardModelEntity>,
  model: EntityHandle<SceneModelEntity>,
}

impl PreviewScene {
  fn new(writer: &mut SceneWriter, scene: EntityHandle<SceneEntity>) -> Self {
    let lights = CommonTestLights::new(writer, scene);

    let desk_node = writer.create_root_child();
    let half = 5.;
    let desk_mesh = attributes_mesh(
      &[[-half, 0., -half], [half, 0., -half], [half, 0., half], [-half, 0., half]],
      &[[0., 1., 0.]; 4],
      &[[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
      &[0, 2, 1, 0, 3, 2],
    );
    let desk_material = PhysicalMetallicRoughnessMaterialDataView {
      base_color: Vec3::new(0.45, 0.42, 0.38),
      roughness: 0.8,
      metallic: 0.,
      ..Default::default()
    };
    let desk = PartModel::new(writer, scene, desk_node, desk_mesh, desk_material);

    let node = writer.create_root_child();
    Self {
      scene,
      lights,
      desk,
      node,
      parts: Vec::new(),
    }
  }

  fn rebuild(&mut self, writer: &mut SceneWriter, mesh: &NotebookMesh, look: &Look, height: f32) {
    for part in self.parts.drain(..) {
      part.destroy(writer);
    }

    // centred on the origin over the height, lifted a hair off the desk
    let scale = Mat4::scale((MM_TO_SCENE, MM_TO_SCENE, MM_TO_SCENE));
    let offset = Mat4::translate((0., 0.001, -(height as f64) / 2. * MM_TO_SCENE));
    writer.set_local_matrix(self.node, offset * scale);

    for part in mesh.parts.iter().filter(|p| !p.indices.is_empty()) {
      let (color, roughness, metallic) = match part.kind {
        PartKind::CoverOutside => (look.cover, 0.55, 0.),
        PartKind::CoverInside => (look.cover_inside, 0.8, 0.),
        PartKind::PageEdge => (look.page_edge, 0.9, 0.),
        PartKind::Wire => ([0.75, 0.75, 0.78], 0.3, 1.),
        _ => (look.paper, 0.9, 0.),
      };
      let material = PhysicalMetallicRoughnessMaterialDataView {
        base_color: Vec3::new(color[0], color[1], color[2]),
        roughness,
        metallic,
        ..Default::default()
      };
      let mesh = attributes_mesh(&part.positions, &part.normals, &part.uvs, &part.indices);
      let model = PartModel::new(writer, self.scene, self.node, mesh, material);
      self.parts.push(model);
    }
  }

  fn destroy(self, writer: &mut SceneWriter) {
    for part in self.parts {
      part.destroy(writer);
    }
    self.desk.destroy(writer);
    writer.node_writer.delete_entity(self.node);
    self.lights.destroy(writer);
  }
}

impl PartModel {
  fn new(
    writer: &mut SceneWriter,
    scene: EntityHandle<SceneEntity>,
    node: EntityHandle<SceneNodeEntity>,
    mesh: AttributesMesh,
    material: PhysicalMetallicRoughnessMaterialDataView,
  ) -> Self {
    let material = material.write(&mut writer.pbr_mr_mat_writer);
    let mesh = writer.write_attribute_mesh(mesh);
    let std_model =
      StandardModelDataView::new(SceneMaterialDataView::PbrMRMaterial(material), mesh.mesh)
        .write(&mut writer.std_model_writer);
    let model = SceneModelDataView {
      model: std_model,
      scene,
      node,
    }
    .write(&mut writer.model_writer);
    Self {
      mesh,
      material,
      std_model,
      model,
    }
  }

  /// Leaves the node, which models share.
  fn destroy(self, writer: &mut SceneWriter) {
    writer.model_writer.delete_entity(self.model);
    writer.std_model_writer.delete_entity(self.std_model);
    self
      .mesh
      .clean_up(&mut writer.mesh_writer, &mut writer.buffer_writer);
    writer.pbr_mr_mat_writer.delete_entity(self.material);
  }
}

fn attributes_mesh(
  positions: &[[f32; 3]],
  normals: &[[f32; 3]],
  uvs: &[[f32; 2]],
  indices: &[u32],
) -> AttributesMesh {
  let bytes = |data: &[u8]| data.to_vec();
  AttributesMeshData {
    attributes: vec![
      (
        AttributeSemantic::Positions,
        bytes(bytemuck::cast_slice(positions)),
      ),
      (
        AttributeSemantic::Normals,
        bytes(bytemuck::cast_slice(normals)),
      ),
      (
        AttributeSemantic::TexCoords(0),
        bytes(bytemuck::cast_slice(uvs)),
      ),
    ],
    indices: Some((
      AttributeIndexFormat::Uint32,
      bytes(bytemuck::cast_slice(indices)),
    )),
    mode: MeshPrimitiveTopology::TriangleList,
  }
  .build()
}
