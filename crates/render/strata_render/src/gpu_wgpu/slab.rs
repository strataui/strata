use super::*;

#[derive(Clone, Copy)]
pub(super) struct SlabEntry {
    pub(super) revision: u64,
    pub(super) offset: u32,
    pub(super) len: u32,
    pub(super) grid_res: u32,
    pub(super) has_skirts: bool,
    pub(super) bounding_radius: f32,
    pub(super) last_used_frame: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SlabAllocPlan {
    /// Satisfied in-place inside the existing buffer without reallocating.
    InPlace { offset: u32 },
    /// Replaced the backing buffer (either compacted at the same capacity or grown within `max_vertices`).
    /// `copies` are coalesced `(src_vertex_offset, dst_vertex_offset, vertex_count)` spans.
    Rebuild {
        new_capacity: u32,
        copies: Vec<(u32, u32, u32)>,
        offset: u32,
    },
    /// Live current-frame tiles plus `needed` exceed the device's hard `max_vertices` ceiling.
    Exhausted,
}

/// Pure free-list + contiguous LRU eviction + compaction planner for `GpuTileSlabAllocator`.
pub(super) struct SlabRegionIndex {
    pub(super) capacity_vertices: u32,
    pub(super) max_vertices: u32,
    pub(super) resident: HashMap<TileKeyId, SlabEntry>,
    pub(super) free_blocks: Vec<(u32, u32)>, // (offset, len)
    pub(super) bump_cursor: u32,
}

impl SlabRegionIndex {
    pub(super) fn new(initial_capacity_vertices: u32, max_vertices: u32) -> Self {
        let max_v = max_vertices.max(1);
        let cap = initial_capacity_vertices.max(65_536).min(max_v);
        Self {
            capacity_vertices: cap,
            max_vertices: max_v,
            resident: HashMap::new(),
            free_blocks: Vec::new(),
            bump_cursor: 0,
        }
    }

    pub(super) fn take_best_fit(&mut self, needed: u32) -> Option<u32> {
        let (idx, (off, len)) = self
            .free_blocks
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, (_, l))| *l >= needed)
            .min_by_key(|(_, (_, l))| *l)?;
        self.free_blocks.swap_remove(idx);
        if len > needed {
            self.free_blocks.push((off + needed, len - needed));
        }
        Some(off)
    }

    pub(super) fn try_bump(&mut self, needed: u32) -> Option<u32> {
        let end = self.bump_cursor.checked_add(needed)?;
        if end <= self.capacity_vertices {
            let off = self.bump_cursor;
            self.bump_cursor = end;
            Some(off)
        } else {
            None
        }
    }

    pub(super) fn reclaim_tail(&mut self) {
        while let Some(&(o, l)) = self.free_blocks.last() {
            if o.saturating_add(l) == self.bump_cursor {
                self.bump_cursor = o;
                self.free_blocks.pop();
            } else {
                break;
            }
        }
    }

    pub(super) fn coalesce_free_blocks(&mut self) {
        if self.free_blocks.is_empty() {
            return;
        }
        if self.free_blocks.len() >= 2 {
            self.free_blocks.sort_unstable_by_key(|(o, _)| *o);
            let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.free_blocks.len());
            for (o, l) in self.free_blocks.drain(..) {
                if l == 0 {
                    continue;
                }
                if let Some(last) = merged.last_mut() {
                    if last.0.saturating_add(last.1) == o {
                        last.1 = last.1.saturating_add(l);
                        continue;
                    }
                }
                merged.push((o, l));
            }
            self.free_blocks = merged;
        }
        self.reclaim_tail();
    }

    /// Inserts `(off, len)` into an already-sorted, coalesced `free_blocks` list, merges with
    /// immediate neighbors, reclaims any trailing space into `bump_cursor`, and returns the
    /// merged contiguous length of the affected free span.
    pub(super) fn insert_free_block_sorted(&mut self, off: u32, len: u32) -> u32 {
        if len == 0 {
            return 0;
        }
        let pos = self.free_blocks.partition_point(|&(o, _)| o < off);
        let idx = if pos > 0
            && self.free_blocks[pos - 1]
                .0
                .saturating_add(self.free_blocks[pos - 1].1)
                == off
        {
            self.free_blocks[pos - 1].1 = self.free_blocks[pos - 1].1.saturating_add(len);
            pos - 1
        } else {
            self.free_blocks.insert(pos, (off, len));
            pos
        };
        if idx + 1 < self.free_blocks.len()
            && self.free_blocks[idx]
                .0
                .saturating_add(self.free_blocks[idx].1)
                == self.free_blocks[idx + 1].0
        {
            let next_len = self.free_blocks[idx + 1].1;
            self.free_blocks[idx].1 = self.free_blocks[idx].1.saturating_add(next_len);
            self.free_blocks.remove(idx + 1);
        }
        let merged_len = self.free_blocks[idx].1;
        self.reclaim_tail();
        merged_len
    }

    pub(super) fn plan_alloc(&mut self, needed: u32, current_frame: u64) -> SlabAllocPlan {
        if needed == 0 || needed > self.max_vertices {
            return SlabAllocPlan::Exhausted;
        }

        // 1. Reuse best-fit free block.
        if let Some(off) = self.take_best_fit(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }

        // 2. Bump allocate if space remains in the current slab.
        if let Some(off) = self.try_bump(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }

        // 3. Coalesce existing free spans and evict stale LRU tiles until a contiguous
        //    free block >= needed (or reclaimed tail space) actually exists.
        self.coalesce_free_blocks();
        if let Some(off) = self.take_best_fit(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }
        if let Some(off) = self.try_bump(needed) {
            return SlabAllocPlan::InPlace { offset: off };
        }

        let mut stale: Vec<(TileKeyId, SlabEntry)> = self
            .resident
            .iter()
            .filter(|(_, e)| e.last_used_frame < current_frame)
            .map(|(k, e)| (*k, *e))
            .collect();
        stale.sort_unstable_by_key(|(_, e)| (e.last_used_frame, e.offset));

        for (k, e) in stale {
            self.resident.remove(&k);
            let merged_len = self.insert_free_block_sorted(e.offset, e.len);
            if merged_len >= needed {
                if let Some(off) = self.take_best_fit(needed) {
                    return SlabAllocPlan::InPlace { offset: off };
                }
            }
            if let Some(off) = self.try_bump(needed) {
                return SlabAllocPlan::InPlace { offset: off };
            }
        }

        // 4. All stale tiles are evicted; compact resident tiles (and grow only if needed and
        //    strictly within `self.max_vertices` so we never exceed `max_storage_buffer_binding_size`).
        let live_vertices: u64 = self.resident.values().map(|e| e.len as u64).sum();
        let required_total = live_vertices.saturating_add(needed as u64);
        if required_total > self.max_vertices as u64 {
            return SlabAllocPlan::Exhausted;
        }

        let new_capacity = if required_total <= self.capacity_vertices as u64 {
            // Fragmentation compaction within the existing slab capacity (zero growth).
            self.capacity_vertices
        } else {
            let doubled = (self.capacity_vertices as u64).saturating_mul(2);
            let padded = required_total.saturating_add(65_536);
            doubled.max(padded).min(self.max_vertices as u64) as u32
        };

        let mut live_entries: Vec<(TileKeyId, u32, u32)> = self
            .resident
            .iter()
            .map(|(k, e)| (*k, e.offset, e.len))
            .collect();
        live_entries.sort_unstable_by_key(|&(_, old_off, _)| old_off);

        let mut copies: Vec<(u32, u32, u32)> = Vec::new();
        let mut dst_cursor = 0u32;
        for (key, old_off, len) in live_entries {
            if let Some(entry) = self.resident.get_mut(&key) {
                entry.offset = dst_cursor;
            }
            if len > 0 {
                if let Some(last) = copies.last_mut() {
                    if last.0.saturating_add(last.2) == old_off
                        && last.1.saturating_add(last.2) == dst_cursor
                    {
                        last.2 = last.2.saturating_add(len);
                    } else {
                        copies.push((old_off, dst_cursor, len));
                    }
                } else {
                    copies.push((old_off, dst_cursor, len));
                }
                dst_cursor = dst_cursor.saturating_add(len);
            }
        }

        self.free_blocks.clear();
        self.capacity_vertices = new_capacity;
        let alloc_offset = dst_cursor;
        self.bump_cursor = dst_cursor.saturating_add(needed);

        SlabAllocPlan::Rebuild {
            new_capacity,
            copies,
            offset: alloc_offset,
        }
    }
}

/// Free-list GPU vertex slab allocator holding tile-local RTC vertices across frames.
pub(super) struct GpuTileSlabAllocator {
    pub(super) buffer: wgpu::Buffer,
    pub(super) index: SlabRegionIndex,
}

impl GpuTileSlabAllocator {
    pub(super) fn max_vertices_for_device(device: &wgpu::Device) -> u32 {
        let limits = device.limits();
        let max_bytes = (limits.max_storage_buffer_binding_size as u64).min(limits.max_buffer_size);
        let vert_size = std::mem::size_of::<RteTileVertex>() as u64;
        ((max_bytes / vert_size).min(u32::MAX as u64)).max(1) as u32
    }

    pub(super) fn new(device: &wgpu::Device, initial_capacity_vertices: u32) -> Self {
        let max_vertices = Self::max_vertices_for_device(device);
        let index = SlabRegionIndex::new(initial_capacity_vertices, max_vertices);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("strata_earth_tile_vertex_slab"),
            size: (index.capacity_vertices as u64) * (std::mem::size_of::<RteTileVertex>() as u64),
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self { buffer, index }
    }

    pub(super) fn alloc_range(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        needed: u32,
        current_frame: u64,
    ) -> Option<(u32, bool)> {
        let vert_size = std::mem::size_of::<RteTileVertex>() as u64;
        debug_assert_eq!(vert_size % wgpu::COPY_BUFFER_ALIGNMENT, 0);

        match self.index.plan_alloc(needed, current_frame) {
            SlabAllocPlan::InPlace { offset } => Some((offset, false)),
            SlabAllocPlan::Rebuild {
                new_capacity,
                copies,
                offset,
            } => {
                let new_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strata_earth_tile_vertex_slab_grown"),
                    size: (new_capacity as u64) * vert_size,
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
                if !copies.is_empty() {
                    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("strata_earth_slab_compact_copy"),
                    });
                    for (src_v, dst_v, count_v) in copies {
                        enc.copy_buffer_to_buffer(
                            &self.buffer,
                            (src_v as u64) * vert_size,
                            &new_buf,
                            (dst_v as u64) * vert_size,
                            (count_v as u64) * vert_size,
                        );
                    }
                    queue.submit(Some(enc.finish()));
                }
                self.buffer = new_buf;
                Some((offset, true))
            }
            SlabAllocPlan::Exhausted => None,
        }
    }

    pub(super) fn upload_meshes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &[Arc<RetainedTileMesh>],
        active_keys: impl IntoIterator<Item = TileKeyId>,
        frame_idx: u64,
        budget: usize,
    ) -> (bool, bool) {
        let mut bind_group_dirty = false;
        let mut deferred_any = false;
        let mut uploaded = 0usize;

        // First mark already-resident entries for visible/fallback keys as fresh this frame so LRU
        // never evicts an active tile or fallback while uploading new tiles.
        for key in active_keys {
            if let Some(entry) = self.index.resident.get_mut(&key) {
                entry.last_used_frame = frame_idx;
            }
        }
        for mesh in meshes {
            if let Some(entry) = self.index.resident.get_mut(&mesh.key) {
                if entry.len == mesh.vertices.len() as u32
                    && entry.grid_res == mesh.grid_res
                    && entry.has_skirts == mesh.has_skirts
                {
                    entry.last_used_frame = frame_idx;
                }
            }
        }

        for mesh in meshes {
            let needed = mesh.vertices.len() as u32;
            if needed == 0 {
                continue;
            }
            if let Some(entry) = self.index.resident.get(&mesh.key) {
                if entry.revision == mesh.revision
                    && entry.len == needed
                    && entry.grid_res == mesh.grid_res
                    && entry.has_skirts == mesh.has_skirts
                {
                    continue;
                }
            }
            if uploaded >= budget {
                deferred_any = true;
                continue;
            }
            if let Some(old) = self.index.resident.remove(&mesh.key) {
                self.index.free_blocks.push((old.offset, old.len));
                self.index.coalesce_free_blocks();
            }
            let Some((off, rebuilt)) = self.alloc_range(device, queue, needed, frame_idx) else {
                deferred_any = true;
                continue;
            };
            if rebuilt {
                bind_group_dirty = true;
            }
            let byte_offset = (off as u64) * (std::mem::size_of::<RteTileVertex>() as u64);
            queue.write_buffer(
                &self.buffer,
                byte_offset,
                bytemuck::cast_slice(&mesh.vertices),
            );
            let bounding_radius = if mesh.bounding_radius.is_finite() && mesh.bounding_radius > 0.0
            {
                mesh.bounding_radius
            } else {
                mesh.vertices
                    .iter()
                    .map(|v| {
                        v.pos_u[0] * v.pos_u[0] + v.pos_u[1] * v.pos_u[1] + v.pos_u[2] * v.pos_u[2]
                    })
                    .fold(0.0f32, f32::max)
                    .sqrt()
            };
            self.index.resident.insert(
                mesh.key,
                SlabEntry {
                    revision: mesh.revision,
                    offset: off,
                    len: needed,
                    grid_res: mesh.grid_res,
                    has_skirts: mesh.has_skirts,
                    bounding_radius,
                    last_used_frame: frame_idx,
                },
            );
            uploaded += 1;
        }
        (bind_group_dirty, deferred_any)
    }

    pub(super) fn resident_slot(&self, key: TileKeyId, revision: u64) -> Option<(u32, u32, bool, f32)> {
        let entry = self.index.resident.get(&key)?;
        let _ = revision;
        Some((
            entry.offset,
            entry.grid_res,
            entry.has_skirts,
            entry.bounding_radius,
        ))
    }
}

#[derive(Clone, Copy)]
pub(super) struct AtlasSlot {
    tex_id: u64,
    revision: u64,
    layer: u32,
    last_used_frame: u64,
}

/// LRU `Texture2DArray` tile imagery atlas (layer 0 = solid white fallback).
pub(super) struct GpuImageryAtlas {
    pub(super) _texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) slots_by_id: HashMap<u64, AtlasSlot>,
    pub(super) layer_owner: Vec<Option<u64>>,
}

impl GpuImageryAtlas {
    pub(super) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: u32,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let layers = layers.max(16);
        let format = if color_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("strata_earth_imagery_atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_TILE_SIZE,
                height: ATLAS_TILE_SIZE,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        // Layer 0: solid white fallback texture.
        let white = vec![255u8; (ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize];
        Self::write_layer(queue, &texture, 0, ATLAS_TILE_SIZE, ATLAS_TILE_SIZE, &white);

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("strata_earth_imagery_atlas_view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        Self {
            _texture: texture,
            view,
            slots_by_id: HashMap::new(),
            layer_owner: vec![None; layers as usize],
        }
    }

    pub(super) fn write_layer(
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        layer: u32,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) {
        if w == ATLAS_TILE_SIZE
            && h == ATLAS_TILE_SIZE
            && rgba.len() >= (ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize
        {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &rgba[..(ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ATLAS_TILE_SIZE * 4),
                    rows_per_image: Some(ATLAS_TILE_SIZE),
                },
                wgpu::Extent3d {
                    width: ATLAS_TILE_SIZE,
                    height: ATLAS_TILE_SIZE,
                    depth_or_array_layers: 1,
                },
            );
            return;
        }
        // Nearest/bilinear resample into ATLAS_TILE_SIZE x ATLAS_TILE_SIZE on CPU edge case.
        let mut resampled = vec![255u8; (ATLAS_TILE_SIZE * ATLAS_TILE_SIZE * 4) as usize];
        if w > 0 && h > 0 && rgba.len() >= (w * h * 4) as usize {
            for dy in 0..ATLAS_TILE_SIZE {
                let sy = ((dy as u64 * h as u64) / ATLAS_TILE_SIZE as u64).min(h as u64 - 1) as u32;
                for dx in 0..ATLAS_TILE_SIZE {
                    let sx =
                        ((dx as u64 * w as u64) / ATLAS_TILE_SIZE as u64).min(w as u64 - 1) as u32;
                    let si = ((sy * w + sx) * 4) as usize;
                    let di = ((dy * ATLAS_TILE_SIZE + dx) * 4) as usize;
                    resampled[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
                }
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &resampled,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_TILE_SIZE * 4),
                rows_per_image: Some(ATLAS_TILE_SIZE),
            },
            wgpu::Extent3d {
                width: ATLAS_TILE_SIZE,
                height: ATLAS_TILE_SIZE,
                depth_or_array_layers: 1,
            },
        );
    }

    pub(super) fn upload_textures(
        &mut self,
        queue: &wgpu::Queue,
        textures: &[Arc<RetainedTileTexture>],
        frame_idx: u64,
        budget: usize,
    ) -> bool {
        for tex in textures {
            if let Some(slot) = self.slots_by_id.get_mut(&tex.id) {
                if slot.revision == tex.revision {
                    slot.last_used_frame = frame_idx;
                }
            }
        }
        let mut uploaded = 0usize;
        let mut deferred_any = false;
        for tex in textures {
            if let Some(slot) = self.slots_by_id.get(&tex.id) {
                if slot.revision == tex.revision {
                    continue;
                }
            }
            if uploaded >= budget {
                deferred_any = true;
                continue;
            }
            let target_layer = if let Some(existing) = self.slots_by_id.get(&tex.id) {
                existing.layer
            } else if let Some((idx, _)) = self
                .layer_owner
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, owner)| owner.is_none())
            {
                idx as u32
            } else if let Some((victim_id, victim_layer)) = self
                .slots_by_id
                .values()
                .filter(|s| s.last_used_frame < frame_idx)
                .min_by_key(|s| s.last_used_frame)
                .map(|s| (s.tex_id, s.layer))
            {
                self.slots_by_id.remove(&victim_id);
                victim_layer
            } else {
                continue;
            };

            Self::write_layer(
                queue,
                &self._texture,
                target_layer,
                tex.width,
                tex.height,
                &tex.rgba8,
            );
            self.layer_owner[target_layer as usize] = Some(tex.id);
            self.slots_by_id.insert(
                tex.id,
                AtlasSlot {
                    tex_id: tex.id,
                    revision: tex.revision,
                    layer: target_layer,
                    last_used_frame: frame_idx,
                },
            );
            uploaded += 1;
        }
        deferred_any
    }

    #[inline]
    pub(super) fn layer_for(&self, tex_id: Option<u64>, revision: u64) -> u32 {
        let Some(id) = tex_id else {
            return 0;
        };
        let _ = revision;
        self.slots_by_id.get(&id).map(|s| s.layer).unwrap_or(0)
    }
}

