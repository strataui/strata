use super::*;

/// Builds the column-major 3x3 linear matrix `R_yzx(rotation) * diag(scale)` matching
/// [`crate::math3d::Mat4::from_trs`] (`YZX` Euler order).
pub(crate) fn transform3d_model_cols(rotation: [f32; 3], scale: [f32; 3]) -> [[f32; 3]; 3] {
    let mat = crate::math3d::Mat4::from_trs(
        crate::math3d::Vec3::new(0.0, 0.0, 0.0),
        crate::math3d::Vec3::new(rotation[0], rotation[1], rotation[2]),
        crate::math3d::Vec3::new(scale[0], scale[1], scale[2]),
    );
    [
        [mat.m[0], mat.m[1], mat.m[2]],
        [mat.m[4], mat.m[5], mat.m[6]],
        [mat.m[8], mat.m[9], mat.m[10]],
    ]
}

pub(super) fn hash_mesh_geometry(geom: &Geometry3D, uv_tf: crate::texture3d::UvTransform) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    let mix_f = |m: &mut dyn FnMut(u64), f: f32| m(if f == 0.0 { 0 } else { f.to_bits() as u64 });
    mix_f(&mut mix, uv_tf.scale[0]);
    mix_f(&mut mix, uv_tf.scale[1]);
    mix_f(&mut mix, uv_tf.offset[0]);
    mix_f(&mut mix, uv_tf.offset[1]);
    match geom {
        Geometry3D::Box {
            width,
            height,
            depth,
        } => {
            mix(1);
            mix_f(&mut mix, *width);
            mix_f(&mut mix, *height);
            mix_f(&mut mix, *depth);
        }
        Geometry3D::Sphere {
            radius,
            width_segments,
            height_segments,
        } => {
            mix(2);
            mix_f(&mut mix, *radius);
            mix(*width_segments as u64);
            mix(*height_segments as u64);
        }
        Geometry3D::Plane { width, height } => {
            mix(3);
            mix_f(&mut mix, *width);
            mix_f(&mut mix, *height);
        }
        Geometry3D::Cylinder {
            radius_top,
            radius_bottom,
            height,
            radial_segments,
        } => {
            mix(4);
            mix_f(&mut mix, *radius_top);
            mix_f(&mut mix, *radius_bottom);
            mix_f(&mut mix, *height);
            mix(*radial_segments as u64);
        }
        Geometry3D::Custom { vertices, indices }
        | Geometry3D::CustomTextured { vertices, indices } => {
            mix(5);
            mix(vertices.len() as u64);
            mix(indices.len() as u64);
            for &v in vertices.iter().take(16) {
                mix_f(&mut mix, v);
            }
            for &v in vertices.iter().rev().take(8) {
                mix_f(&mut mix, v);
            }
            for &i in indices.iter().take(16) {
                mix(i as u64);
            }
        }
    }
    h.max(1)
}

/// Fast 64-bit content hash used for render-cache signatures.
pub(super) fn hash_bytes64(bytes: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

fn scene_texture_to_retained(
    scene: &Scene3D,
    tex_id: crate::texture3d::TextureId,
) -> Option<Arc<RetainedTileTexture>> {
    let store = scene.textures_deref()?;
    let tex = store.get(tex_id)?;
    let w = tex.data.desc.width;
    let h = tex.data.desc.height;
    if w == 0 || h == 0 || tex.data.pixels.len() < (w as usize) * (h as usize) * 4 {
        return None;
    }
    let store_gen = store.generation().max(1);
    let unique_id = 0xE000_0000_0000_0000u64 | (tex_id.0 as u64);
    Some(Arc::new(RetainedTileTexture {
        id: unique_id,
        revision: store_gen,
        width: w,
        height: h,
        rgba8: Arc::new(tex.data.pixels.to_vec()),
    }))
}

/// Converts a regular declarative [`Scene3D`] (primitives/custom meshes with PBR `Material3D`
/// and full `Transform3D` TRS rotations) into a [`RetainedTerrainFrame`] rendered through the
/// PBR instanced `GEO_OBJECT_WGSL` pipeline in [`Wgpu3DRenderer`].
pub fn fallback_frame_from_scene3d(
    scene: &Scene3D,
    viewport_w: f32,
    viewport_h: f32,
) -> RetainedTerrainFrame {
    let camera = retained_camera_from_scene3d(scene, viewport_w, viewport_h);
    let scene_fp = scene.cache_fingerprint().max(1);
    let mut geo_mesh_assets: Vec<Arc<RetainedMeshAsset>> = Vec::with_capacity(scene.meshes.len());
    let mut geo_instances: Vec<RetainedGeoInstance> = Vec::with_capacity(scene.meshes.len());
    let mut next_asset_slot: u64 = 1;

    for (mesh_idx, mesh) in scene.meshes.iter().enumerate() {
        let anchor_ecef = [
            mesh.transform.position[0] as f64,
            mesh.transform.position[1] as f64,
            mesh.transform.position[2] as f64,
        ];
        let model_cols = transform3d_model_cols(mesh.transform.rotation, mesh.transform.scale);

        if let Material3D::TexturedBatch(tb) = &mesh.material {
            let Some((base_verts, base_inds)) =
                mesh3d_geometry_to_rte(&mesh.geometry, crate::texture3d::UvTransform::IDENTITY)
            else {
                continue;
            };
            let verts_arc = Arc::new(base_verts);
            for draw in &tb.draws {
                let start = draw.index_start as usize;
                let end = start
                    .saturating_add(draw.index_count as usize)
                    .min(base_inds.len());
                if start >= end {
                    continue;
                }
                let asset_id = 0xD000_0000_0000_0000u64 | next_asset_slot;
                next_asset_slot += 1;
                let slice_inds: Vec<u32> = base_inds[start..end].to_vec();
                let mut draw_verts = (*verts_arc).clone();
                if draw.material.uv_transform != crate::texture3d::UvTransform::IDENTITY {
                    for v in &mut draw_verts {
                        let (u, vv) = draw.material.uv_transform.apply((v.pos_u[3], v.norm_v[3]));
                        v.pos_u[3] = u;
                        v.norm_v[3] = vv;
                    }
                }
                let rev = hash_mesh_geometry(&mesh.geometry, draw.material.uv_transform)
                    ^ ((start as u64) << 17)
                    ^ (end as u64);
                geo_mesh_assets.push(Arc::new(RetainedMeshAsset {
                    id: asset_id,
                    revision: rev.max(1),
                    vertices: Arc::new(draw_verts),
                    indices: Arc::new(slice_inds),
                    vertex_colors: None,
                    albedo_texture: None,
                }));
                let tm = &draw.material;
                geo_instances.push(RetainedGeoInstance {
                    mesh_id: asset_id,
                    anchor_ecef,
                    model_cols,
                    base_color: [
                        tm.tint.r(),
                        tm.tint.g(),
                        tm.tint.b(),
                        tm.tint.a() * tm.opacity,
                    ],
                    emissive_rgb: [0.0; 3],
                    roughness: 0.55,
                    metalness: 0.0,
                    unlit: !tm.lit,
                    accent_mix: 0.0,
                    albedo_texture: scene_texture_to_retained(scene, tm.texture),
                    ..Default::default()
                });
            }
            continue;
        }

        let uv_tf = match &mesh.material {
            Material3D::Textured(tm) => tm.uv_transform,
            _ => crate::texture3d::UvTransform::IDENTITY,
        };
        let Some((verts, inds)) = mesh3d_geometry_to_rte(&mesh.geometry, uv_tf) else {
            continue;
        };
        let asset_id = if matches!(mesh.material, Material3D::Shader { .. }) {
            0xD800_0000_0000_0000u64 | (mesh_idx as u64 + 1)
        } else {
            let id = 0xD000_0000_0000_0000u64 | next_asset_slot;
            next_asset_slot += 1;
            id
        };
        let rev = hash_mesh_geometry(&mesh.geometry, uv_tf);
        geo_mesh_assets.push(Arc::new(RetainedMeshAsset {
            id: asset_id,
            revision: rev,
            vertices: Arc::new(verts),
            indices: Arc::new(inds),
            vertex_colors: None,
            albedo_texture: None,
        }));

        let inst = match &mesh.material {
            Material3D::Standard {
                color,
                roughness,
                metalness,
                emissive,
            } => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [color.r(), color.g(), color.b(), color.a()],
                emissive_rgb: emissive
                    .map(|e| [e.r(), e.g(), e.b()])
                    .unwrap_or([0.0, 0.0, 0.0]),
                roughness: *roughness,
                metalness: *metalness,
                unlit: false,
                ..Default::default()
            },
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
                let k = emissive_intensity.clamp(0.0, 50.0);
                RetainedGeoInstance {
                    mesh_id: asset_id,
                    anchor_ecef,
                    model_cols,
                    base_color: [color.r(), color.g(), color.b(), color.a()],
                    emissive_rgb: [
                        emissive_color[0].max(0.0) * k,
                        emissive_color[1].max(0.0) * k,
                        emissive_color[2].max(0.0) * k,
                    ],
                    roughness: *roughness,
                    metalness: *metalness,
                    unlit: false,
                    accent_mix: 0.0,
                    alpha_mode: *alpha_mode,
                    alpha_cutoff: *alpha_cutoff,
                    ao_strength: *ao_strength,
                    normal_scale: *normal_scale,
                    ior: *ior,
                    specular_factor: *specular_factor,
                    specular_color: *specular_color,
                    albedo_texture: albedo_texture.clone(),
                    normal_texture: normal_texture.clone(),
                    metallic_roughness_texture: metallic_roughness_texture.clone(),
                    ao_texture: ao_texture.clone(),
                    emissive_texture: emissive_texture.clone(),
                    clearcoat: *clearcoat,
                    clearcoat_roughness: *clearcoat_roughness,
                    clearcoat_normal_scale: *clearcoat_normal_scale,
                    clearcoat_texture: clearcoat_texture.clone(),
                    anisotropy: *anisotropy,
                    anisotropy_rotation_rad: *anisotropy_rotation_rad,
                    anisotropy_texture: anisotropy_texture.clone(),
                    sheen_color: *sheen_color,
                    sheen_roughness: *sheen_roughness,
                    sheen_texture: sheen_texture.clone(),
                    transmission: *transmission,
                    thickness: *thickness,
                    attenuation_color: *attenuation_color,
                    attenuation_distance: *attenuation_distance,
                    transmission_texture: transmission_texture.clone(),
                    subsurface: *subsurface,
                    subsurface_color: *subsurface_color,
                    subsurface_radius: *subsurface_radius,
                    iridescence: *iridescence,
                    iridescence_ior: *iridescence_ior,
                    iridescence_thickness_nm: *iridescence_thickness_nm,
                    height_scale: *height_scale,
                    height_texture: height_texture.clone(),
                    uv_offset: *uv_offset,
                    uv_scale: *uv_scale,
                    uv_rotation_rad: *uv_rotation_rad,
                    wireframe: *wireframe,
                    double_sided: *double_sided,
                    cast_shadows: *cast_shadows,
                    receive_shadows: *receive_shadows,
                }
            }
            Material3D::Basic { color } => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [color.r(), color.g(), color.b(), color.a()],
                roughness: 0.5,
                metalness: 0.0,
                unlit: true,
                ..Default::default()
            },
            Material3D::Textured(tm) => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [
                    tm.tint.r(),
                    tm.tint.g(),
                    tm.tint.b(),
                    tm.tint.a() * tm.opacity,
                ],
                roughness: 0.55,
                metalness: 0.0,
                unlit: !tm.lit,
                albedo_texture: scene_texture_to_retained(scene, tm.texture),
                ..Default::default()
            },
            Material3D::TexturedBatch(_) => unreachable!(),
            Material3D::Shader { .. } => RetainedGeoInstance {
                mesh_id: asset_id,
                anchor_ecef,
                model_cols,
                base_color: [0.8, 0.8, 0.8, 1.0],
                roughness: 0.45,
                metalness: 0.1,
                unlit: false,
                ..Default::default()
            },
        };
        geo_instances.push(inst);
    }

    RetainedTerrainFrame {
        camera,
        geometry_revision: scene_fp,
        geo_revision: scene_fp,
        meshes: Vec::new(),
        instances: Vec::new(),
        textures: Vec::new(),
        dynamic_meshes: Vec::new(),
        geo_mesh_assets: Arc::new(geo_mesh_assets),
        geo_instances: Arc::new(geo_instances),
        ..Default::default()
    }
}

fn retained_camera_from_scene3d(
    scene: &Scene3D,
    width: f32,
    height: f32,
) -> RetainedCameraUniforms {
    let aspect = (width.max(1.0) / height.max(1.0)).max(0.01);
    let (eye, target, proj, near_clip, far_clip) = match scene.camera {
        Camera3D::Perspective {
            fov_horizontal_deg,
            near,
            far,
            position,
            target,
        } => {
            let hfov_rad = fov_horizontal_deg.to_radians().max(0.05);
            let half_w = (hfov_rad * 0.5).tan();
            let vfov_rad = 2.0 * (half_w / aspect).atan();
            let n = near.max(0.01);
            let f = far.max(n + 1.0);
            (
                position,
                target,
                perspective_rh_zo(vfov_rad, aspect, n, f),
                n,
                f,
            )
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
        } => (
            position,
            target,
            ortho_rh_zo(left, right, bottom, top, near, far),
            near,
            far,
        ),
    };

    let up_hint = scene.camera_up().unwrap_or([0.0, 1.0, 0.0]);
    let view_rot = look_rot_rh(eye, target, up_hint);
    let view_proj_rte = mul_mat4(proj, view_rot);

    let mut sun_dir = [0.577_350_26f32, 0.577_350_26, 0.577_350_26];
    let mut sun_color = [1.0f32, 0.98, 0.95];
    let mut ambient_color = [0.22f32, 0.24, 0.28];
    let mut has_directional = false;
    let mut has_explicit_lights = false;
    for light in &scene.lights {
        match light {
            Light3D::Ambient { color, intensity } => {
                has_explicit_lights = true;
                ambient_color = [
                    color.r() * intensity,
                    color.g() * intensity,
                    color.b() * intensity,
                ];
            }
            Light3D::Directional {
                position,
                color,
                intensity,
                ..
            } => {
                has_explicit_lights = true;
                has_directional = true;
                let len = (position[0] * position[0]
                    + position[1] * position[1]
                    + position[2] * position[2])
                    .sqrt()
                    .max(1e-6);
                sun_dir = [position[0] / len, position[1] / len, position[2] / len];
                sun_color = [
                    color.r() * intensity,
                    color.g() * intensity,
                    color.b() * intensity,
                ];
            }
            Light3D::Point {
                position,
                color,
                intensity,
                distance,
            } => {
                has_explicit_lights = true;
                if !has_directional {
                    let dx = position[0] - target[0];
                    let dy = position[1] - target[1];
                    let dz = position[2] - target[2];
                    let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-6);
                    let atten = if *distance > 0.0 {
                        (1.0 - (dist / *distance).min(1.0)).powi(2)
                    } else {
                        1.0
                    };
                    sun_dir = [dx / dist, dy / dist, dz / dist];
                    sun_color = [
                        color.r() * intensity * atten,
                        color.g() * intensity * atten,
                        color.b() * intensity * atten,
                    ];
                }
            }
        }
    }

    RetainedCameraUniforms {
        proj,
        view_rot,
        view_proj_rte,
        eye_ecef: [eye[0] as f64, eye[1] as f64, eye[2] as f64],
        sun_dir,
        sun_color,
        ambient_color,
        day_night_strength: if has_explicit_lights { 1.0 } else { 0.0 },
        background: scene.background(),
        near: near_clip,
        far: far_clip,
        ..Default::default()
    }
}

fn perspective_rh_zo(vfov_rad: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
    let f = 1.0 / (vfov_rad * 0.5).tan();
    let nf = 1.0 / (near - far);
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, far * nf, -1.0],
        [0.0, 0.0, (far * near) * nf, 0.0],
    ]
}

fn ortho_rh_zo(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> [[f32; 4]; 4] {
    let rml = (r - l).max(1e-5);
    let tmb = (t - b).max(1e-5);
    let fmn = (f - n).max(1e-5);
    [
        [2.0 / rml, 0.0, 0.0, 0.0],
        [0.0, 2.0 / tmb, 0.0, 0.0],
        [0.0, 0.0, -1.0 / fmn, 0.0],
        [-(r + l) / rml, -(t + b) / tmb, -n / fmn, 1.0],
    ]
}

fn look_rot_rh(eye: [f32; 3], target: [f32; 3], up_hint: [f64; 3]) -> [[f32; 4]; 4] {
    let fx = (target[0] - eye[0]) as f64;
    let fy = (target[1] - eye[1]) as f64;
    let fz = (target[2] - eye[2]) as f64;
    let flen = (fx * fx + fy * fy + fz * fz).sqrt().max(1e-9);
    let f = [fx / flen, fy / flen, fz / flen];
    let mut s = [
        f[1] * up_hint[2] - f[2] * up_hint[1],
        f[2] * up_hint[0] - f[0] * up_hint[2],
        f[0] * up_hint[1] - f[1] * up_hint[0],
    ];
    let mut slen = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    if slen < 1e-6 {
        let alt = if f[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        s = [
            f[1] * alt[2] - f[2] * alt[1],
            f[2] * alt[0] - f[0] * alt[2],
            f[0] * alt[1] - f[1] * alt[0],
        ];
        slen = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt().max(1e-9);
    }
    let s = [s[0] / slen, s[1] / slen, s[2] / slen];
    let u = [
        s[1] * f[2] - s[2] * f[1],
        s[2] * f[0] - s[0] * f[2],
        s[0] * f[1] - s[1] * f[0],
    ];
    [
        [s[0] as f32, u[0] as f32, -f[0] as f32, 0.0],
        [s[1] as f32, u[1] as f32, -f[1] as f32, 0.0],
        [s[2] as f32, u[2] as f32, -f[2] as f32, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn mul_mat4(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] =
                a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2] + a[3][r] * b[c][3];
        }
    }
    out
}

pub(super) fn mesh3d_geometry_to_rte(
    geometry: &Geometry3D,
    uv_tf: crate::texture3d::UvTransform,
) -> Option<(Vec<RteTileVertex>, Vec<u32>)> {
    let map_uv = |u: f32, v: f32| -> [f32; 2] {
        let (mu, mv) = uv_tf.apply((u, v));
        [mu, mv]
    };

    match geometry {
        Geometry3D::Custom { vertices, indices } => {
            let mut out_v = Vec::with_capacity(vertices.len() / 6);
            for chunk in vertices.chunks_exact(6) {
                out_v.push(RteTileVertex::new(
                    [chunk[0], chunk[1], chunk[2]],
                    [chunk[3], chunk[4], chunk[5]],
                    map_uv(0.0, 0.0),
                ));
            }
            Some((out_v, indices.clone()))
        }
        Geometry3D::CustomTextured { vertices, indices } => {
            let mut out_v = Vec::with_capacity(vertices.len() / 8);
            for chunk in vertices.chunks_exact(8) {
                out_v.push(RteTileVertex::new(
                    [chunk[0], chunk[1], chunk[2]],
                    [chunk[3], chunk[4], chunk[5]],
                    map_uv(chunk[6], chunk[7]),
                ));
            }
            Some((out_v, indices.clone()))
        }
        Geometry3D::Box {
            width,
            height,
            depth,
        } => {
            let hw = width * 0.5;
            let hh = height * 0.5;
            let hd = depth * 0.5;
            let corners = [
                [-hw, -hh, -hd],
                [hw, -hh, -hd],
                [hw, hh, -hd],
                [-hw, hh, -hd],
                [-hw, -hh, hd],
                [hw, -hh, hd],
                [hw, hh, hd],
                [-hw, hh, hd],
            ];
            let faces: [([usize; 4], [f32; 3]); 6] = [
                ([4, 5, 6, 7], [0.0, 0.0, 1.0]),
                ([1, 0, 3, 2], [0.0, 0.0, -1.0]),
                ([5, 1, 2, 6], [1.0, 0.0, 0.0]),
                ([0, 4, 7, 3], [-1.0, 0.0, 0.0]),
                ([7, 6, 2, 3], [0.0, 1.0, 0.0]),
                ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ];
            let mut verts = Vec::with_capacity(24);
            let mut inds = Vec::with_capacity(36);
            for (f_idx, (c, n)) in faces.into_iter().enumerate() {
                let b = (f_idx * 4) as u32;
                verts.push(RteTileVertex::new(corners[c[0]], n, map_uv(0.0, 0.0)));
                verts.push(RteTileVertex::new(corners[c[1]], n, map_uv(1.0, 0.0)));
                verts.push(RteTileVertex::new(corners[c[2]], n, map_uv(1.0, 1.0)));
                verts.push(RteTileVertex::new(corners[c[3]], n, map_uv(0.0, 1.0)));
                inds.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
            }
            Some((verts, inds))
        }
        Geometry3D::Plane { width, height } => {
            let hw = width * 0.5;
            let hh = height * 0.5;
            let verts = vec![
                RteTileVertex::new([-hw, 0.0, -hh], [0.0, 1.0, 0.0], map_uv(0.0, 0.0)),
                RteTileVertex::new([hw, 0.0, -hh], [0.0, 1.0, 0.0], map_uv(1.0, 0.0)),
                RteTileVertex::new([hw, 0.0, hh], [0.0, 1.0, 0.0], map_uv(1.0, 1.0)),
                RteTileVertex::new([-hw, 0.0, hh], [0.0, 1.0, 0.0], map_uv(0.0, 1.0)),
            ];
            Some((verts, vec![0, 3, 2, 0, 2, 1]))
        }
        Geometry3D::Sphere {
            radius,
            width_segments,
            height_segments,
        } => {
            let ws = (*width_segments).max(6);
            let hs = (*height_segments).max(4);
            let mut verts = Vec::new();
            let mut inds = Vec::new();
            for iy in 0..=hs {
                let v = iy as f32 / hs as f32;
                let phi = v * std::f32::consts::PI;
                for ix in 0..=ws {
                    let u = ix as f32 / ws as f32;
                    let theta = u * std::f32::consts::TAU;
                    let nx = -phi.sin() * theta.cos();
                    let ny = phi.cos();
                    let nz = phi.sin() * theta.sin();
                    verts.push(RteTileVertex::new(
                        [nx * radius, ny * radius, nz * radius],
                        [nx, ny, nz],
                        map_uv(u, v),
                    ));
                }
            }
            for iy in 0..hs {
                for ix in 0..ws {
                    let a = iy * (ws + 1) + ix;
                    let b = a + 1;
                    let c = (iy + 1) * (ws + 1) + ix;
                    let d = c + 1;
                    inds.extend_from_slice(&[a, c, d, a, d, b]);
                }
            }
            Some((verts, inds))
        }
        Geometry3D::Cylinder {
            radius_top,
            radius_bottom,
            height,
            radial_segments,
        } => {
            let segs = (*radial_segments).max(6);
            let hh = height * 0.5;
            let mut verts = Vec::new();
            let mut inds = Vec::new();
            for i in 0..=segs {
                let u = i as f32 / segs as f32;
                let a = u * std::f32::consts::TAU;
                let (sa, ca) = a.sin_cos();
                verts.push(RteTileVertex::new(
                    [ca * radius_top, hh, sa * radius_top],
                    [ca, 0.0, sa],
                    map_uv(u, 0.0),
                ));
                verts.push(RteTileVertex::new(
                    [ca * radius_bottom, -hh, sa * radius_bottom],
                    [ca, 0.0, sa],
                    map_uv(u, 1.0),
                ));
            }
            for i in 0..segs {
                let t0 = i * 2;
                let b0 = t0 + 1;
                let t1 = t0 + 2;
                let b1 = t0 + 3;
                inds.extend_from_slice(&[t0, b0, b1, t0, b1, t1]);
            }
            Some((verts, inds))
        }
    }
}

// Keep unused collection imports suppressed cleanly if any.
#[allow(dead_code)]
fn _assert_collections_used(_: BTreeMap<u64, u64>, _: HashSet<u64>) {}
