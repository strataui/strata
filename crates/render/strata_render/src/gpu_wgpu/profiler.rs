use super::*;

/// Hardware GPU pass durations resolved asynchronously from `wgpu::Features::TIMESTAMP_QUERY`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuPassTimings {
    /// True when the active adapter/device supports `wgpu::Features::TIMESTAMP_QUERY`.
    pub supported: bool,
    /// Directional shadow-map pass duration on GPU (microseconds).
    pub shadow_pass_us: u32,
    /// Main 3D scene pass (terrain/atmosphere/ocean/buildings/clouds/objects) duration on GPU (microseconds).
    pub scene_3d_pass_us: u32,
    /// Standalone 2D overlay / cached-3D blit+composite pass duration on GPU (microseconds).
    pub overlay_pass_us: u32,
    /// Combined 3D GPU duration (`shadow_pass_us + scene_3d_pass_us`).
    pub total_3d_gpu_us: u32,
}

const GPU_TS_SLOTS: usize = 3;
const GPU_TS_QUERY_COUNT: u32 = 6; // [0..2]=shadow, [2..4]=main 3D, [4..6]=overlay/blit
const GPU_TS_RESOLVE_STRIDE: u64 = 256; // WebGPU QUERY_RESOLVE_BUFFER_ALIGNMENT

pub(super) struct TimestampSlot {
    pub(super) query_set: wgpu::QuerySet,
    resolve_buffer: wgpu::Buffer,
    readback_buffer: wgpu::Buffer,
    mapped_ready: Arc<std::sync::atomic::AtomicBool>,
    in_flight: bool,
    pub(super) wrote_shadow: bool,
    pub(super) wrote_main: bool,
    pub(super) wrote_overlay: bool,
}

pub(super) struct GpuTimestampProfiler {
    pub(super) slots: Vec<TimestampSlot>,
    pub(super) next_slot: usize,
    pub(super) timestamp_period_ns: f64,
    pub(super) last_timings: GpuPassTimings,
}

impl GpuTimestampProfiler {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mut slots = Vec::with_capacity(GPU_TS_SLOTS);
        let resolve_bytes = GPU_TS_RESOLVE_STRIDE * 3;
        let readback_bytes = (GPU_TS_QUERY_COUNT as u64) * 8;
        for i in 0..GPU_TS_SLOTS {
            let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some(&format!("strata_gpu_ts_query_set_{i}")),
                ty: wgpu::QueryType::Timestamp,
                count: GPU_TS_QUERY_COUNT,
            });
            let resolve_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("strata_gpu_ts_resolve_{i}")),
                size: resolve_bytes,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let readback_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("strata_gpu_ts_readback_{i}")),
                size: readback_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            slots.push(TimestampSlot {
                query_set,
                resolve_buffer,
                readback_buffer,
                mapped_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                in_flight: false,
                wrote_shadow: false,
                wrote_main: false,
                wrote_overlay: false,
            });
        }
        Self {
            slots,
            next_slot: 0,
            timestamp_period_ns: (queue.get_timestamp_period() as f64).max(0.0),
            last_timings: GpuPassTimings {
                supported: true,
                ..Default::default()
            },
        }
    }

    pub(super) fn poll_ready(&mut self, device: &wgpu::Device) {
        device.poll(wgpu::Maintain::Poll);
        let period_ns = self.timestamp_period_ns;
        for slot in &mut self.slots {
            if !slot.in_flight || !slot.mapped_ready.load(std::sync::atomic::Ordering::Acquire) {
                continue;
            }
            {
                let view = slot.readback_buffer.slice(..).get_mapped_range();
                if view.len() >= (GPU_TS_QUERY_COUNT as usize) * 8 {
                    let read_u64 = |idx: usize| -> u64 {
                        let off = idx * 8;
                        u64::from_le_bytes(view[off..off + 8].try_into().unwrap_or([0; 8]))
                    };
                    let ticks_to_us = |start: u64, end: u64| -> u32 {
                        let delta = end.saturating_sub(start) as f64;
                        ((delta * period_ns) / 1000.0)
                            .round()
                            .clamp(0.0, u32::MAX as f64) as u32
                    };
                    if slot.wrote_shadow {
                        self.last_timings.shadow_pass_us = ticks_to_us(read_u64(0), read_u64(1));
                    } else if slot.wrote_main {
                        self.last_timings.shadow_pass_us = 0;
                    }
                    if slot.wrote_main {
                        self.last_timings.scene_3d_pass_us = ticks_to_us(read_u64(2), read_u64(3));
                        self.last_timings.total_3d_gpu_us = self
                            .last_timings
                            .shadow_pass_us
                            .saturating_add(self.last_timings.scene_3d_pass_us);
                    }
                    if slot.wrote_overlay {
                        self.last_timings.overlay_pass_us = ticks_to_us(read_u64(4), read_u64(5));
                    }
                }
            }
            slot.readback_buffer.unmap();
            slot.mapped_ready
                .store(false, std::sync::atomic::Ordering::Release);
            slot.in_flight = false;
            slot.wrote_shadow = false;
            slot.wrote_main = false;
            slot.wrote_overlay = false;
        }
    }

    pub(super) fn acquire_idle_slot(&mut self, device: &wgpu::Device) -> Option<usize> {
        self.poll_ready(device);
        let n = self.slots.len();
        for off in 0..n {
            let idx = (self.next_slot + off) % n;
            if !self.slots[idx].in_flight {
                self.next_slot = (idx + 1) % n;
                let s = &mut self.slots[idx];
                s.wrote_shadow = false;
                s.wrote_main = false;
                s.wrote_overlay = false;
                return Some(idx);
            }
        }
        None
    }

    pub(super) fn resolve_and_copy(&self, slot_idx: usize, encoder: &mut wgpu::CommandEncoder) {
        let slot = &self.slots[slot_idx];
        // Vulkan requires resolving ONLY query indices that were actually written in this submission;
        // resolving unwritten queries blocks forever on VK_QUERY_RESULT_WAIT_BIT.
        if slot.wrote_shadow {
            encoder.resolve_query_set(&slot.query_set, 0..2, &slot.resolve_buffer, 0);
            encoder.copy_buffer_to_buffer(&slot.resolve_buffer, 0, &slot.readback_buffer, 0, 16);
        }
        if slot.wrote_main {
            encoder.resolve_query_set(
                &slot.query_set,
                2..4,
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE,
            );
            encoder.copy_buffer_to_buffer(
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE,
                &slot.readback_buffer,
                16,
                16,
            );
        }
        if slot.wrote_overlay {
            encoder.resolve_query_set(
                &slot.query_set,
                4..6,
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE * 2,
            );
            encoder.copy_buffer_to_buffer(
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE * 2,
                &slot.readback_buffer,
                32,
                16,
            );
        }
    }

    pub(super) fn resolve_overlay_only(&self, slot_idx: usize, encoder: &mut wgpu::CommandEncoder) {
        let slot = &self.slots[slot_idx];
        if slot.wrote_overlay {
            encoder.resolve_query_set(
                &slot.query_set,
                4..6,
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE * 2,
            );
            encoder.copy_buffer_to_buffer(
                &slot.resolve_buffer,
                GPU_TS_RESOLVE_STRIDE * 2,
                &slot.readback_buffer,
                32,
                16,
            );
        }
    }

    pub(super) fn begin_async_map(&mut self, slot_idx: usize) {
        let slot = &mut self.slots[slot_idx];
        if !slot.wrote_shadow && !slot.wrote_main && !slot.wrote_overlay {
            return;
        }
        slot.in_flight = true;
        slot.mapped_ready
            .store(false, std::sync::atomic::Ordering::Release);
        let ready = Arc::clone(&slot.mapped_ready);
        slot.readback_buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |res| {
                if res.is_ok() {
                    ready.store(true, std::sync::atomic::Ordering::Release);
                }
            });
    }
}

