use super::*;

fn tile_key(id: u32) -> TileKeyId {
    TileKeyId {
        level: 4,
        col: id,
        row: 0,
        face: 0,
    }
}

fn insert_resident(index: &mut SlabRegionIndex, id: u32, off: u32, len: u32, frame: u64) {
    index.resident.insert(
        tile_key(id),
        SlabEntry {
            revision: 1,
            offset: off,
            len,
            grid_res: 16,
            has_skirts: true,
            bounding_radius: 100.0,
            last_used_frame: frame,
        },
    );
}

#[test]
fn test_slab_lru_evicts_until_contiguous_block_without_spurious_growth() {
    // Capacity = 65_536 vertices; cap = 131_072 vertices.
    // Fill the slab with interleaved stale (frame 1) and live (frame 2) tiles so
    // the first two oldest stale tiles are NOT adjacent (reclaimed >= needed, yet
    // no contiguous block of size 16_384 exists until additional stale tiles evict).
    let mut idx = SlabRegionIndex::new(65_536, 131_072);
    // Layout across [0 .. 65_536):
    // [0..8192)     stale (f=1, id=1)
    // [8192..16384) live  (f=2, id=2)
    // [16384..24576) stale (f=1, id=3)
    // [24576..32768) live  (f=2, id=4)
    // [32768..40960) stale (f=1, id=5)
    // [40960..49152) stale (f=1, id=6) <- adjacent to id=5! together = 16_384
    // [49152..65536) live  (f=2, id=7)
    insert_resident(&mut idx, 1, 0, 8_192, 1);
    insert_resident(&mut idx, 2, 8_192, 8_192, 2);
    insert_resident(&mut idx, 3, 16_384, 8_192, 1);
    insert_resident(&mut idx, 4, 24_576, 8_192, 2);
    insert_resident(&mut idx, 5, 32_768, 8_192, 1);
    insert_resident(&mut idx, 6, 40_960, 8_192, 1);
    insert_resident(&mut idx, 7, 49_152, 16_384, 2);
    idx.bump_cursor = 65_536;

    let plan = idx.plan_alloc(16_384, 2);
    assert_eq!(
        plan,
        SlabAllocPlan::InPlace { offset: 32_768 },
        "LRU must continue evicting until a real contiguous 16_384-vertex span exists rather than growing the slab"
    );
    assert_eq!(idx.capacity_vertices, 65_536);
    assert!(idx.resident.contains_key(&tile_key(2)));
    assert!(idx.resident.contains_key(&tile_key(4)));
    assert!(idx.resident.contains_key(&tile_key(7)));
}

#[test]
fn test_slab_compacts_fragmented_live_tiles_without_exceeding_max_vertices() {
    // Hard ceiling == 65_536 vertices (simulating device max_storage_buffer_binding_size).
    let mut idx = SlabRegionIndex::new(65_536, 65_536);
    // Alternating live (f=5) and stale (f=1) 8192-vertex tiles:
    // Total live = 4 * 8192 = 32_768; total stale = 4 * 8192 = 32_768.
    // After evicting all 4 stale tiles, every hole is only 8192 vertices wide!
    // Requesting 20_000 vertices cannot fit in any single hole, yet 32_768 + 20_000 <= 65_536.
    for i in 0..8u32 {
        let frame = if i % 2 == 0 { 5 } else { 1 };
        insert_resident(&mut idx, i, i * 8_192, 8_192, frame);
    }
    idx.bump_cursor = 65_536;

    let plan = idx.plan_alloc(20_000, 5);
    match plan {
        SlabAllocPlan::Rebuild {
            new_capacity,
            copies,
            offset,
        } => {
            assert_eq!(
                new_capacity, 65_536,
                "must compact within hard max_vertices ceiling"
            );
            assert_eq!(offset, 32_768);
            assert_eq!(
                copies,
                vec![
                    (0, 0, 8_192),
                    (16_384, 8_192, 8_192),
                    (32_768, 16_384, 8_192),
                    (49_152, 24_576, 8_192),
                ]
            );
        }
        other => panic!("expected compacted Rebuild, got {other:?}"),
    }
    assert_eq!(idx.resident.get(&tile_key(0)).unwrap().offset, 0);
    assert_eq!(idx.resident.get(&tile_key(2)).unwrap().offset, 8_192);
    assert_eq!(idx.resident.get(&tile_key(4)).unwrap().offset, 16_384);
    assert_eq!(idx.resident.get(&tile_key(6)).unwrap().offset, 24_576);
    assert_eq!(idx.bump_cursor, 52_768);
    assert!(idx.free_blocks.is_empty());
}

#[test]
fn test_slab_growth_never_exceeds_storage_binding_limit_and_returns_exhausted_when_full() {
    // Simulates default 128 MiB storage binding limit (4_194_304 vertices * 32 B).
    let max_v = (134_217_728u64 / std::mem::size_of::<RteTileVertex>() as u64) as u32;
    let mut idx = SlabRegionIndex::new(262_144, max_v);
    // Simulate slab already grown to 3_000_000 live vertices on frame 10.
    idx.capacity_vertices = 3_000_000;
    insert_resident(&mut idx, 1, 0, 3_000_000, 10);
    idx.bump_cursor = 3_000_000;

    // Doubling 3_000_000 -> 6_000_000 would exceed max_v (4_194_304); must clamp strictly to max_v!
    let plan = idx.plan_alloc(500_000, 10);
    match plan {
        SlabAllocPlan::Rebuild {
            new_capacity,
            offset,
            ..
        } => {
            assert_eq!(new_capacity, max_v);
            assert!(
                (new_capacity as u64) * (std::mem::size_of::<RteTileVertex>() as u64)
                    <= 134_217_728,
                "grown slab byte size must never exceed max_storage_buffer_binding_size"
            );
            assert_eq!(offset, 3_000_000);
        }
        other => panic!("expected capped Rebuild, got {other:?}"),
    }
    insert_resident(&mut idx, 2, 3_000_000, 500_000, 10);

    // Requesting another 1_000_000 vertices on the same frame exceeds max_v:
    // must return Exhausted cleanly instead of overflowing the storage binding limit.
    assert_eq!(idx.plan_alloc(1_000_000, 10), SlabAllocPlan::Exhausted);
}

#[test]
fn shadow_frustum_culls_distant_and_giant_coarse_tiles_at_low_altitude() {
    let mut cam = RetainedCameraUniforms::default();
    // Low-altitude planetary camera (alt ~ 100 m above WGS84 equator -> shadow_radius_m = 380 m).
    cam.eye_ecef = [6_378_237.0, 0.0, 0.0];
    cam.sun_dir = [0.6, 0.6, 0.529_150_26];
    cam.local_25d_blend = 1.0;
    cam.terrain_25d_shadows = 1.0;
    cam.shadow_map_size = 2048;

    let frustum = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
    assert!(frustum.active);
    assert!(
        (frustum.shadow_radius_m - 380.0).abs() < 1.0,
        "expected 380m low-alt shadow radius, got {}",
        frustum.shadow_radius_m
    );

    // 1. Fine terrain tile directly under camera (r = 500 m) MUST pass shadow culling.
    assert!(
        frustum.tile_intersects_shadow_frustum([6_378_137.0, 50.0, 0.0], 500.0),
        "nearby fine terrain tile must remain in shadow pass"
    );

    // 2. Distant fine tile 25 km away MUST be culled.
    assert!(
        !frustum.tile_intersects_shadow_frustum([6_378_137.0, 25_000.0, 0.0], 500.0),
        "distant fine tile outside shadow_radius_m must be culled"
    );

    // 3. Giant coarse horizon / back-of-globe tiles (r = 100 km and 6,378 km) MUST be culled
    //    even when their bounding spheres overlap the camera (preventing ±5,000..±25,000 NDC stalls).
    assert!(
        !frustum.tile_intersects_shadow_frustum([6_378_137.0, 0.0, 0.0], 100_000.0),
        "100 km coarse tile must be culled from 380 m shadow frustum"
    );
    assert!(
        !frustum.tile_intersects_shadow_frustum([0.0, 0.0, 0.0], 6_378_137.0),
        "globe-spanning root tile must be culled from 380 m shadow frustum"
    );
    // 4. Antipodal tile on far side of globe MUST be culled.
    assert!(
        !frustum.tile_intersects_shadow_frustum([-6_378_137.0, 0.0, 0.0], 500.0),
        "antipodal tile must be culled"
    );
}

#[test]
fn rotated_torus_ocean_noise_period_is_full_65536m_without_short_repeat() {
    // Mirror the exact WGSL `hash_rot_torus` lattice-wrapping algebra to verify:
    // 1. Shifting by the full 65,536 m wrap boundary is bit-exact invariant (zero seams).
    // 2. Shifting by the old shrunk periods (65536/5, 65536/13, 65536/17 or 32768/c) does NOT repeat.
    let wrap_u = |ix: i32, iy: i32, rx: i32, ry: i32, period_q: i32| -> (i32, i32) {
        let c_sq = rx * rx + ry * ry;
        let period_u = period_q * c_sq;
        let ux = rx * ix + ry * iy;
        let uy = -ry * ix + rx * iy;
        (ux.rem_euclid(period_u), uy.rem_euclid(period_u))
    };

    for (inv_denom, rx, ry) in [(512, 3, 4), (512, 8, 15), (256, 5, 12), (16, 8, 15)] {
        let period_q = 65_536 / inv_denom;
        let base = wrap_u(7, 13, rx, ry, period_q);
        // Full 65,536 m shift along +X maps `i -> i + (rx * period_q, ry * period_q)`:
        assert_eq!(
            wrap_u(7 + rx * period_q, 13 + ry * period_q, rx, ry, period_q),
            base,
            "65,536 m +X wrap must be exact for rot=({rx},{ry})"
        );
        // Full 65,536 m shift along +Y maps `i -> i + (-ry * period_q, rx * period_q)`:
        assert_eq!(
            wrap_u(7 - ry * period_q, 13 + rx * period_q, rx, ry, period_q),
            base,
            "65,536 m +Y wrap must be exact for rot=({rx},{ry})"
        );
        // Old shrunk repeat period (`i -> i + (period_q, 0)`): must NOT collide!
        assert_ne!(
            wrap_u(7 + period_q, 13, rx, ry, period_q),
            base,
            "old shrunk 1/|rot| period must not repeat for rot=({rx},{ry})"
        );
        // Half-world (32,768 m) shift along +X: must NOT collide!
        if period_q >= 2 {
            let half_q = period_q / 2;
            assert_ne!(
                wrap_u(7 + rx * half_q, 13 + ry * half_q, rx, ry, period_q),
                base,
                "32,768 m half-period must not repeat for rot=({rx},{ry})"
            );
        }
    }
}

#[test]
fn local_scene_shadow_frustum_stays_tight_far_from_origin_and_honors_override() {
    let mut cam = RetainedCameraUniforms::default();
    // Low-altitude local camera translated 7 km horizontally from (0, 0, 0).
    cam.eye_ecef = [5_000.0, 20.0, 5_000.0];
    cam.sun_dir = [0.4, 0.8, 0.447_213_6];
    cam.local_25d_blend = 1.0;
    cam.terrain_25d_shadows = 1.0;
    cam.shadow_map_size = 2048;

    let frustum = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
    assert!(frustum.active);
    // Previously `eye_r * 0.5` ballooned this to 1000.0 m! Now it stays tight at 20 * 3 = 60 m.
    assert!(
        (frustum.shadow_radius_m - 60.0).abs() < 1e-3,
        "expected tight 60m local shadow radius at y=20m far from origin, got {}",
        frustum.shadow_radius_m
    );

    // Explicit shadow_radius_override_m must override automatic sizing cleanly.
    cam.shadow_radius_override_m = 25.0;
    let overridden = compute_shadow_light_vp_rte(&cam, cam.shadow_map_size);
    assert!(overridden.active);
    assert!(
        (overridden.shadow_radius_m - 25.0).abs() < 1e-3,
        "expected overridden 25m shadow radius, got {}",
        overridden.shadow_radius_m
    );
}
