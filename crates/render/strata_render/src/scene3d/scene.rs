use super::*;

/// Top-Level 3D Scene representation embedded in a Strata Viewport.
///
/// The background, celestial, cloud, overlay, and texture store state are private so adding
/// them does not break struct literals written by existing callers. Use the
/// `with_*` builders; the accessors below read them back.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Scene3D {
    pub camera: Camera3D,
    pub lights: Vec<Light3D>,
    pub meshes: Vec<Mesh3D>,
    background: Background3D,
    celestial: Vec<CelestialBody3D>,
    cloud_shells: Vec<CloudShell3D>,
    overlay: Option<Overlay3D>,
    /// Camera up hint in world space. `None` uses the renderer's fallback.
    camera_up: Option<[f64; 3]>,
    /// Optional shared texture registry resolved automatically by software, Cairo, and GPU viewport rasterizers.
    textures: Option<std::sync::Arc<crate::texture3d::TextureStore>>,
    /// Optional retained terrain snapshot attached for zero-rebuild GPU vertex pulling.
    retained_terrain: Option<std::sync::Arc<RetainedTerrainFrame>>,
    /// Optional retained scene handle allowing out-of-band O(1) camera/worker updates.
    retained_handle: Option<RetainedScene3D>,
    /// Requested MSAA sample count for hardware wgpu rendering (`0` = inherit renderer default, `1` = off, `4` = 4x MSAA).
    msaa_samples: u32,
}

impl Scene3D {
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests a specific MSAA sample count (`1` or `4`) when rendered via `Wgpu3DRenderer`.
    /// Passing `0` inherits the renderer's configured sample count.
    pub fn with_msaa_samples(mut self, samples: u32) -> Self {
        self.msaa_samples = match samples {
            0 => 0,
            1..=3 => 1,
            _ => 4,
        };
        self
    }

    pub fn set_msaa_samples(&mut self, samples: u32) {
        self.msaa_samples = match samples {
            0 => 0,
            1..=3 => 1,
            _ => 4,
        };
    }

    /// Returns the requested MSAA sample count (`0` = inherit renderer setting, `1` or `4`).
    #[inline]
    pub fn msaa_samples(&self) -> u32 {
        self.msaa_samples
    }

    pub fn with_retained_terrain(mut self, terrain: std::sync::Arc<RetainedTerrainFrame>) -> Self {
        self.retained_terrain = Some(terrain);
        self
    }

    pub fn set_retained_terrain(&mut self, terrain: Option<std::sync::Arc<RetainedTerrainFrame>>) {
        self.retained_terrain = terrain;
    }

    pub fn retained_terrain(&self) -> Option<&std::sync::Arc<RetainedTerrainFrame>> {
        self.retained_terrain.as_ref()
    }

    pub fn with_retained_handle(mut self, handle: RetainedScene3D) -> Self {
        self.retained_handle = Some(handle);
        self
    }

    pub fn set_retained_handle(&mut self, handle: Option<RetainedScene3D>) {
        self.retained_handle = handle;
    }

    pub fn retained_handle(&self) -> Option<&RetainedScene3D> {
        self.retained_handle.as_ref()
    }

    /// Computes a deterministic 64-bit fingerprint capturing scene generation, camera state,
    /// terrain/mesh geometry revisions, background, lighting, and atmosphere settings so GPU
    /// presenters can reuse a cached offscreen 3D color attachment whenever only the 2D UI changes.
    pub fn cache_fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mix_u64 = |acc: &mut u64, v: u64| {
            *acc ^= v;
            *acc = acc.wrapping_mul(0x100_0000_01b3);
        };
        let mix_f32 = |acc: &mut u64, v: f32| mix_u64(acc, v.to_bits() as u64);
        let mix_f64 = |acc: &mut u64, v: f64| mix_u64(acc, v.to_bits());
        let mix_color = |acc: &mut u64, c: Color| {
            mix_u64(acc, u32::from_le_bytes([c.r, c.g, c.b, c.a]) as u64);
        };
        mix_u64(&mut h, self.msaa_samples as u64);

        if let Some(ref handle) = self.retained_handle {
            mix_u64(&mut h, 0x5245_5441_494e_4544);
            mix_u64(&mut h, handle.identity_id() as u64);
            let (cam_gen, geom_gen, ov_gen) = handle.generations();
            mix_u64(&mut h, cam_gen);
            mix_u64(&mut h, geom_gen);
            mix_u64(&mut h, ov_gen);
            let cam = handle.camera();
            for row in cam.view_proj_rte {
                for v in row {
                    mix_f32(&mut h, v);
                }
            }
            for v in cam.eye_ecef {
                mix_f64(&mut h, v);
            }
            for v in cam.sun_dir {
                mix_f32(&mut h, v);
            }
            mix_f32(&mut h, cam.near);
            mix_f32(&mut h, cam.far);
            mix_f32(&mut h, cam.day_night_strength);
            mix_f32(&mut h, cam.city_lights_intensity);
            mix_f32(&mut h, cam.local_25d_blend);
            mix_f32(&mut h, cam.cloud_layer_opacity);
            mix_f32(&mut h, cam.local_cloud_opacity);
            mix_f32(&mut h, cam.time_s);
            mix_f32(&mut h, cam.realistic_25d_sky);
            mix_f32(&mut h, cam.shadow_radius_override_m);
            mix_u64(&mut h, cam.stars_visible as u64);
            mix_u64(&mut h, cam.sun_visible as u64);
            mix_u64(&mut h, cam.moon_visible as u64);
            if let Some(ref ov) = self.overlay {
                mix_u64(&mut h, ov.primitives.len() as u64);
            }
            return h;
        }

        mix_u64(&mut h, 0x4445_434c_4152_4154);
        match self.camera {
            Camera3D::Perspective {
                fov_horizontal_deg,
                near,
                far,
                position,
                target,
            } => {
                mix_u64(&mut h, 1);
                mix_f32(&mut h, fov_horizontal_deg);
                mix_f32(&mut h, near);
                mix_f32(&mut h, far);
                for v in position {
                    mix_f32(&mut h, v);
                }
                for v in target {
                    mix_f32(&mut h, v);
                }
            }
            Camera3D::Orthographic {
                left,
                right,
                top,
                bottom,
                near,
                far,
                position,
                target,
            } => {
                mix_u64(&mut h, 2);
                for v in [left, right, top, bottom, near, far] {
                    mix_f32(&mut h, v);
                }
                for v in position {
                    mix_f32(&mut h, v);
                }
                for v in target {
                    mix_f32(&mut h, v);
                }
            }
        }
        if let Some(up) = self.camera_up {
            for v in up {
                mix_f64(&mut h, v);
            }
        }
        match self.background {
            Background3D::Transparent => mix_u64(&mut h, 1),
            Background3D::Solid(c) => {
                mix_u64(&mut h, 2);
                mix_color(&mut h, c);
            }
            Background3D::VerticalGradient { top, bottom } => {
                mix_u64(&mut h, 3);
                mix_color(&mut h, top);
                mix_color(&mut h, bottom);
            }
        }
        if let Some(ref terrain) = self.retained_terrain {
            mix_u64(&mut h, std::sync::Arc::as_ptr(terrain) as usize as u64);
            mix_u64(&mut h, terrain.geometry_revision);
            mix_u64(&mut h, terrain.geo_revision);
            mix_u64(&mut h, terrain.instances.len() as u64);
            mix_u64(&mut h, terrain.line_batches.len() as u64);
            mix_f32(&mut h, terrain.camera.time_s);
            mix_f32(&mut h, terrain.camera.shadow_radius_override_m);
        }
        if let Some(ref tex) = self.textures {
            mix_u64(&mut h, std::sync::Arc::as_ptr(tex) as usize as u64);
        }
        mix_u64(&mut h, self.lights.len() as u64);
        for l in &self.lights {
            match *l {
                Light3D::Ambient { color, intensity } => {
                    mix_u64(&mut h, 1);
                    mix_color(&mut h, color);
                    mix_f32(&mut h, intensity);
                }
                Light3D::Directional {
                    position,
                    color,
                    intensity,
                    cast_shadow,
                } => {
                    mix_u64(&mut h, 2);
                    for v in position {
                        mix_f32(&mut h, v);
                    }
                    mix_color(&mut h, color);
                    mix_f32(&mut h, intensity);
                    mix_u64(&mut h, cast_shadow as u64);
                }
                Light3D::Point {
                    position,
                    color,
                    intensity,
                    distance,
                } => {
                    mix_u64(&mut h, 3);
                    for v in position {
                        mix_f32(&mut h, v);
                    }
                    mix_color(&mut h, color);
                    mix_f32(&mut h, intensity);
                    mix_f32(&mut h, distance);
                }
            }
        }
        mix_u64(&mut h, self.meshes.len() as u64);
        for m in &self.meshes {
            for v in m.transform.position {
                mix_f32(&mut h, v);
            }
            for v in m.transform.rotation {
                mix_f32(&mut h, v);
            }
            for v in m.transform.scale {
                mix_f32(&mut h, v);
            }
            match &m.geometry {
                Geometry3D::Box {
                    width,
                    height,
                    depth,
                } => {
                    mix_u64(&mut h, 1);
                    mix_f32(&mut h, *width);
                    mix_f32(&mut h, *height);
                    mix_f32(&mut h, *depth);
                }
                Geometry3D::Sphere {
                    radius,
                    width_segments,
                    height_segments,
                } => {
                    mix_u64(&mut h, 2);
                    mix_f32(&mut h, *radius);
                    mix_u64(&mut h, *width_segments as u64);
                    mix_u64(&mut h, *height_segments as u64);
                }
                Geometry3D::Plane { width, height } => {
                    mix_u64(&mut h, 3);
                    mix_f32(&mut h, *width);
                    mix_f32(&mut h, *height);
                }
                Geometry3D::Cylinder {
                    radius_top,
                    radius_bottom,
                    height,
                    radial_segments,
                } => {
                    mix_u64(&mut h, 4);
                    mix_f32(&mut h, *radius_top);
                    mix_f32(&mut h, *radius_bottom);
                    mix_f32(&mut h, *height);
                    mix_u64(&mut h, *radial_segments as u64);
                }
                Geometry3D::Custom { vertices, indices }
                | Geometry3D::CustomTextured { vertices, indices } => {
                    mix_u64(&mut h, 5);
                    mix_u64(&mut h, vertices.len() as u64);
                    mix_u64(&mut h, indices.len() as u64);
                    for &v in vertices.iter().take(6) {
                        mix_f32(&mut h, v);
                    }
                    if let Some(&v) = vertices.last() {
                        mix_f32(&mut h, v);
                    }
                }
            }
            match &m.material {
                Material3D::Standard {
                    color,
                    roughness,
                    metalness,
                    emissive,
                } => {
                    mix_u64(&mut h, 101);
                    mix_color(&mut h, *color);
                    mix_f32(&mut h, *roughness);
                    mix_f32(&mut h, *metalness);
                    if let Some(em) = emissive {
                        mix_u64(&mut h, 1);
                        mix_color(&mut h, *em);
                    } else {
                        mix_u64(&mut h, 0);
                    }
                }
                Material3D::Physical {
                    color,
                    roughness,
                    metalness,
                    emissive_color,
                    emissive_intensity,
                    alpha_mode,
                    alpha_cutoff,
                    ao_strength,
                    normal_scale,
                    ior,
                    specular_factor,
                    specular_color,
                    clearcoat,
                    clearcoat_roughness,
                    clearcoat_normal_scale,
                    anisotropy,
                    anisotropy_rotation_rad,
                    sheen_color,
                    sheen_roughness,
                    transmission,
                    thickness,
                    attenuation_color,
                    attenuation_distance,
                    subsurface,
                    subsurface_color,
                    subsurface_radius,
                    iridescence,
                    iridescence_ior,
                    iridescence_thickness_nm,
                    height_scale,
                    uv_offset,
                    uv_scale,
                    uv_rotation_rad,
                    double_sided,
                    wireframe,
                    cast_shadows,
                    receive_shadows,
                    albedo_texture,
                    normal_texture,
                    metallic_roughness_texture,
                    ao_texture,
                    emissive_texture,
                    clearcoat_texture,
                    anisotropy_texture,
                    sheen_texture,
                    transmission_texture,
                    height_texture,
                } => {
                    mix_u64(&mut h, 102);
                    mix_color(&mut h, *color);
                    mix_f32(&mut h, *roughness);
                    mix_f32(&mut h, *metalness);
                    for &c in emissive_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *emissive_intensity);
                    mix_u64(&mut h, *alpha_mode as u64);
                    mix_f32(&mut h, *alpha_cutoff);
                    mix_f32(&mut h, *ao_strength);
                    mix_f32(&mut h, *normal_scale);
                    mix_f32(&mut h, *ior);
                    mix_f32(&mut h, *specular_factor);
                    for &c in specular_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *clearcoat);
                    mix_f32(&mut h, *clearcoat_roughness);
                    mix_f32(&mut h, *clearcoat_normal_scale);
                    mix_f32(&mut h, *anisotropy);
                    mix_f32(&mut h, *anisotropy_rotation_rad);
                    for &c in sheen_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *sheen_roughness);
                    mix_f32(&mut h, *transmission);
                    mix_f32(&mut h, *thickness);
                    for &c in attenuation_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *attenuation_distance);
                    mix_f32(&mut h, *subsurface);
                    for &c in subsurface_color {
                        mix_f32(&mut h, c);
                    }
                    mix_f32(&mut h, *subsurface_radius);
                    mix_f32(&mut h, *iridescence);
                    mix_f32(&mut h, *iridescence_ior);
                    mix_f32(&mut h, *iridescence_thickness_nm);
                    mix_f32(&mut h, *height_scale);
                    mix_f32(&mut h, uv_offset[0]);
                    mix_f32(&mut h, uv_offset[1]);
                    mix_f32(&mut h, uv_scale[0]);
                    mix_f32(&mut h, uv_scale[1]);
                    mix_f32(&mut h, *uv_rotation_rad);
                    mix_u64(
                        &mut h,
                        u64::from(*double_sided)
                            | (u64::from(*wireframe) << 1)
                            | (u64::from(*cast_shadows) << 2)
                            | (u64::from(*receive_shadows) << 3),
                    );
                    for tex in [
                        albedo_texture,
                        normal_texture,
                        metallic_roughness_texture,
                        ao_texture,
                        emissive_texture,
                        clearcoat_texture,
                        anisotropy_texture,
                        sheen_texture,
                        transmission_texture,
                        height_texture,
                    ] {
                        if let Some(t) = tex {
                            mix_u64(&mut h, t.id);
                            mix_u64(&mut h, t.revision);
                        } else {
                            mix_u64(&mut h, 0);
                        }
                    }
                }
                Material3D::Basic { color } => {
                    mix_u64(&mut h, 103);
                    mix_color(&mut h, *color);
                }
                Material3D::Textured(tm) => {
                    mix_u64(&mut h, 104);
                    mix_u64(&mut h, tm.texture.0 as u64);
                    mix_color(&mut h, tm.tint);
                    mix_f32(&mut h, tm.uv_transform.scale[0]);
                    mix_f32(&mut h, tm.uv_transform.scale[1]);
                    mix_f32(&mut h, tm.uv_transform.offset[0]);
                    mix_f32(&mut h, tm.uv_transform.offset[1]);
                    mix_u64(&mut h, u64::from(tm.lit));
                    mix_f32(&mut h, tm.opacity);
                }
                Material3D::TexturedBatch(tb) => {
                    mix_u64(&mut h, 105);
                    mix_u64(&mut h, tb.draws.len() as u64);
                    for d in &tb.draws {
                        mix_u64(&mut h, d.index_start as u64);
                        mix_u64(&mut h, d.index_count as u64);
                        mix_u64(&mut h, d.material.texture.0 as u64);
                        mix_color(&mut h, d.material.tint);
                        mix_f32(&mut h, d.material.uv_transform.scale[0]);
                        mix_f32(&mut h, d.material.uv_transform.scale[1]);
                        mix_f32(&mut h, d.material.uv_transform.offset[0]);
                        mix_f32(&mut h, d.material.uv_transform.offset[1]);
                        mix_u64(&mut h, u64::from(d.material.lit));
                        mix_f32(&mut h, d.material.opacity);
                    }
                }
                Material3D::Shader {
                    vertex_shader,
                    fragment_shader,
                    glsl_fragment,
                    uniforms,
                } => {
                    mix_u64(&mut h, 106);
                    for src in [vertex_shader.as_ref(), fragment_shader.as_ref()]
                        .into_iter()
                        .flatten()
                    {
                        match src {
                            ShaderSource::Wgsl(s)
                            | ShaderSource::Glsl(s)
                            | ShaderSource::Msl(s) => {
                                mix_u64(&mut h, s.len() as u64);
                                for b in s.as_bytes() {
                                    mix_u64(&mut h, *b as u64);
                                }
                            }
                            ShaderSource::SpirV(words) => {
                                mix_u64(&mut h, words.len() as u64);
                                for &w in words {
                                    mix_u64(&mut h, w as u64);
                                }
                            }
                        }
                    }
                    if let Some(g) = glsl_fragment {
                        mix_u64(&mut h, g.len() as u64);
                        for b in g.as_bytes() {
                            mix_u64(&mut h, *b as u64);
                        }
                    }
                    mix_u64(&mut h, uniforms.len() as u64);
                    for (k, &v) in uniforms {
                        for b in k.as_bytes() {
                            mix_u64(&mut h, *b as u64);
                        }
                        mix_f32(&mut h, v);
                    }
                }
            }
        }
        if let Some(ref store) = self.textures {
            mix_u64(&mut h, 1);
            mix_u64(&mut h, store.generation());
            mix_u64(&mut h, store.len() as u64);
        } else {
            mix_u64(&mut h, 0);
        }
        mix_u64(&mut h, self.celestial.len() as u64);
        mix_u64(&mut h, self.cloud_shells.len() as u64);
        if let Some(ref ov) = self.overlay {
            mix_u64(&mut h, 1);
            mix_u64(&mut h, ov.primitives.len() as u64);
            for p in &ov.primitives {
                match p {
                    crate::overlay3d::OverlayPrimitive::Polyline {
                        points,
                        color,
                        width,
                    } => {
                        mix_u64(&mut h, 1);
                        mix_u64(&mut h, points.len() as u64);
                        mix_color(&mut h, *color);
                        mix_f32(&mut h, *width);
                        for pt in points.iter().take(4) {
                            mix_f64(&mut h, pt.x);
                            mix_f64(&mut h, pt.y);
                            mix_f64(&mut h, pt.z);
                        }
                    }
                    crate::overlay3d::OverlayPrimitive::Circle {
                        centre,
                        radius,
                        color,
                        width,
                    } => {
                        mix_u64(&mut h, 2);
                        mix_f64(&mut h, centre.x);
                        mix_f64(&mut h, centre.y);
                        mix_f64(&mut h, centre.z);
                        mix_f64(&mut h, *radius);
                        mix_color(&mut h, *color);
                        mix_f32(&mut h, *width);
                    }
                    crate::overlay3d::OverlayPrimitive::Marker {
                        anchor,
                        color,
                        size,
                        ..
                    } => {
                        mix_u64(&mut h, 3);
                        mix_f64(&mut h, anchor.x);
                        mix_f64(&mut h, anchor.y);
                        mix_f64(&mut h, anchor.z);
                        mix_color(&mut h, *color);
                        mix_f32(&mut h, *size);
                    }
                    crate::overlay3d::OverlayPrimitive::Label {
                        anchor,
                        text,
                        style,
                        leader,
                        ..
                    } => {
                        mix_u64(&mut h, 4);
                        mix_f64(&mut h, anchor.x);
                        mix_f64(&mut h, anchor.y);
                        mix_f64(&mut h, anchor.z);
                        mix_color(&mut h, style.color);
                        mix_u64(&mut h, style.scale as u64);
                        mix_u64(&mut h, u64::from(*leader));
                        for b in text.as_bytes() {
                            mix_u64(&mut h, *b as u64);
                        }
                    }
                    crate::overlay3d::OverlayPrimitive::Line { a, b, color, width } => {
                        mix_u64(&mut h, 5);
                        for v in [a[0], a[1], b[0], b[1], *width] {
                            mix_f32(&mut h, v);
                        }
                        mix_color(&mut h, *color);
                    }
                }
            }
        } else {
            mix_u64(&mut h, 0);
        }
        h
    }

    pub fn add_mesh(&mut self, mesh: Mesh3D) {
        self.meshes.push(mesh);
    }

    pub fn add_light(&mut self, light: Light3D) {
        self.lights.push(light);
    }

    /// Replaces the background fill used before geometry is drawn.
    pub fn with_background(mut self, background: Background3D) -> Self {
        self.background = background;
        self
    }

    /// Adds an emissive celestial body.
    pub fn with_celestial(mut self, body: CelestialBody3D) -> Self {
        self.celestial.push(body);
        self
    }

    /// Adds a translucent cloud shell.
    pub fn with_cloud_shell(mut self, shell: CloudShell3D) -> Self {
        self.cloud_shells.push(shell);
        self
    }

    /// Attaches the overlay pass drawn after geometry.
    pub fn with_overlay(mut self, overlay: Overlay3D) -> Self {
        self.overlay = Some(overlay);
        self
    }

    pub fn overlay(&self) -> Option<&Overlay3D> {
        self.overlay.as_ref()
    }

    /// Returns a mutable reference to the scene's 3D overlay pass, initializing an empty
    /// [`Overlay3D`] if none is attached yet.
    pub fn overlay_mut(&mut self) -> &mut Overlay3D {
        self.overlay.get_or_insert_with(Overlay3D::new)
    }

    /// Attaches a shared [`crate::texture3d::TextureStore`] carried with the scene through
    /// `DrawCommand::DrawViewport3D` into live window and offscreen rasterizers.
    pub fn with_textures(
        mut self,
        textures: std::sync::Arc<crate::texture3d::TextureStore>,
    ) -> Self {
        self.textures = Some(textures);
        self
    }

    /// Sets or clears the shared [`crate::texture3d::TextureStore`] attached to this scene.
    pub fn set_textures(
        &mut self,
        textures: Option<std::sync::Arc<crate::texture3d::TextureStore>>,
    ) {
        self.textures = textures;
    }

    /// Borrows the shared [`crate::texture3d::TextureStore`] handle attached to this scene, if any.
    pub fn textures(&self) -> Option<&std::sync::Arc<crate::texture3d::TextureStore>> {
        self.textures.as_ref()
    }

    /// Borrows the underlying [`crate::texture3d::TextureStore`] attached to this scene, if any.
    pub fn textures_deref(&self) -> Option<&crate::texture3d::TextureStore> {
        self.textures.as_deref()
    }

    /// Sets the camera's up direction. A downward-looking camera has no unique
    /// screen up from the world Y axis, so scenes that care about roll should
    /// declare it, for example the local east-north-up frame at a ground focus.
    pub fn with_camera_up(mut self, up: [f64; 3]) -> Self {
        self.camera_up = Some(up);
        self
    }

    /// Mutably sets or clears the camera's world up hint.
    pub fn set_camera_up(&mut self, up: Option<[f64; 3]>) {
        self.camera_up = up;
    }

    pub fn camera_up(&self) -> Option<[f64; 3]> {
        self.camera_up
    }

    pub fn background(&self) -> Background3D {
        self.background
    }

    pub fn celestial(&self) -> &[CelestialBody3D] {
        &self.celestial
    }

    pub fn cloud_shells(&self) -> &[CloudShell3D] {
        &self.cloud_shells
    }
}

/// Callback that rasterizes a text run into the framebuffer.
///
/// The 3D overlay pass needs text, but `strata_render` must not depend on the
/// platform text backend. Consumers install a rasterizer, exactly like the
/// layout crate installs a text measurer.
pub type TextRasterizer = crate::overlay3d::TextRasterizer;

thread_local! {
    static TEXT_RASTERIZER: std::cell::Cell<Option<TextRasterizer>> = const { std::cell::Cell::new(None) };
}

/// Installs the overlay text rasterizer for this thread.
pub fn register_overlay_text_rasterizer(rasterizer: TextRasterizer) {
    TEXT_RASTERIZER.with(|slot| slot.set(Some(rasterizer)));
}

/// Returns the installed overlay text rasterizer, if any.
pub fn overlay_text_rasterizer() -> Option<TextRasterizer> {
    TEXT_RASTERIZER.with(|slot| slot.get())
}
