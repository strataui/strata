use super::*;

impl AppRuntime {
    /// Number of full layout computations performed by this runtime.
    pub fn layout_computations(&self) -> u64 {
        self.layout_computations
    }

    /// True when the most recent `update_view` reconciled the existing layout tree in place.
    pub fn last_update_reconciled(&self) -> bool {
        self.last_update_reconciled
    }

    /// Per-update reconciliation statistics (reused subtrees vs rebuilt nodes).
    pub fn last_reconcile_stats(&self) -> ReconcileStats {
        self.last_reconcile_stats
    }

    /// Reason the most recent `update_view` bailed out of incremental reconciliation, if any.
    pub fn last_reconcile_bailout(&self) -> Option<&str> {
        self.last_reconcile_bailout.as_deref()
    }

    /// True when the most recent paint-only hover update succeeded via `restyle_hover_subtrees_fast`.
    pub fn last_hover_fast_path_used(&self) -> bool {
        self.last_hover_fast_path_used
    }

    /// Reason the most recent paint-only hover update bailed out of `restyle_hover_subtrees_fast`, if any.
    pub fn last_hover_fast_path_bailout(&self) -> Option<&str> {
        self.last_hover_fast_path_bailout.as_deref()
    }

    /// Cumulative number of full layout tree rebuilds performed by this runtime.
    pub fn full_rebuilds_count(&self) -> u64 {
        self.full_rebuilds_count
    }

    /// Cumulative number of incremental reconciled updates performed by this runtime.
    pub fn reconciled_updates_count(&self) -> u64 {
        self.reconciled_updates_count
    }

    /// Structured reason attributing why the latest frame ran work.
    pub fn last_rebuild_reason(&self) -> &RebuildReason {
        &self.last_rebuild_reason
    }

    /// Records the primary reason why the current frame was triggered.
    pub fn set_rebuild_reason(&mut self, reason: RebuildReason) {
        self.last_rebuild_reason = reason;
    }

    /// Phase timings accumulated since the last presented frame.
    pub fn frame_profile(&self) -> FrameProfile {
        self.frame_profile
    }

    /// Most recent completed per-frame telemetry record (for host HUDs & profiling overlays).
    pub fn last_frame_profile(&self) -> Option<&FrameProfileRecord> {
        self.profile_history.last()
    }

    /// Rolling p50/p95/p99 performance distribution and cache hit summary over recent frames.
    pub fn perf_profile_summary(&self) -> PerfProfileSummary {
        self.profile_history.summary(
            self.frame_count,
            self.full_rebuilds_count,
            self.reconciled_updates_count,
        )
    }

    /// Registers an observer called with each completed [`FrameProfile`].
    pub fn set_frame_profile_hook(&mut self, hook: Option<Box<dyn FnMut(&FrameProfile)>>) {
        self.frame_profile_hook = hook.map(FrameProfileHook);
    }

    /// Adds time spent dispatching platform or MCP input events.
    pub fn record_input_dispatch_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.input_dispatch += elapsed;
    }

    /// Adds time spent in visual hit-testing (sub-phase of `input_dispatch`, R7).
    pub fn record_hit_test_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.hit_test += elapsed;
    }

    /// Adds time spent invoking DOM pointer/mouse/boundary listeners (sub-phase of `input_dispatch`, R7).
    pub fn record_dom_listener_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.dom_listener += elapsed;
    }

    /// Adds time spent in hover restyle checks & subtree restyling (sub-phase of `input_dispatch`, R7).
    pub fn record_hover_restyle_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.hover_restyle += elapsed;
    }

    /// Adds time spent draining reactive signals and flushing subscribers.
    pub fn record_signal_drain_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.signal_drain += elapsed;
    }

    /// Adds time spent evaluating the host RSX view closure.
    pub fn record_view_render_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.view_render += elapsed;
    }

    /// Adds time spent rasterizing, for presenting backends that rasterize outside the runtime.
    pub fn record_raster_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.raster += elapsed;
    }

    /// Adds CPU time spent submitting wgpu 3D passes and compositing commands.
    pub fn record_wgpu_3d_submit_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.wgpu_3d_submit += elapsed;
    }

    /// Adds time spent presenting, for backends that present outside the runtime.
    pub fn record_present_time(&mut self, elapsed: std::time::Duration) {
        self.frame_profile.present += elapsed;
    }

    /// Computes a real Cumulative Layout Shift (CLS) score against the previous frame's
    /// top-level layout rectangles and updates `self.prev_layout_cls_rects`.
    fn compute_real_layout_shift_score(&mut self) -> f32 {
        let mut cur_rects: Vec<(f32, f32, f32, f32)> = Vec::new();
        for child in self.layout_root.children.iter().take(32) {
            let b = child.geometry.border_box;
            cur_rects.push((b.x, b.y, b.width, b.height));
        }
        let mut max_shift = 0.0f32;
        let vw = self.viewport_width.max(1.0);
        let vh = self.viewport_height.max(1.0);
        let max_dim = vw.max(vh);
        let vp_area = (vw * vh).max(1.0);
        for (prev, cur) in self.prev_layout_cls_rects.iter().zip(cur_rects.iter()) {
            let dx = (cur.0 - prev.0).abs();
            let dy = (cur.1 - prev.1).abs();
            if dx > 0.5 || dy > 0.5 {
                let dist = (dx.max(dy) / max_dim).clamp(0.0, 1.0);
                let impact = ((prev.2 * prev.3).max(cur.2 * cur.3) / vp_area).clamp(0.0, 1.0);
                max_shift = max_shift.max(impact * dist);
            }
        }
        self.prev_layout_cls_rects = cur_rects;
        max_shift
    }

    /// Publishes the accumulated profile to the hook and starts a fresh frame.
    /// Returns the profile that was completed.
    pub fn finish_frame_profile(&mut self) -> FrameProfile {
        let done = std::mem::take(&mut self.frame_profile);
        if let Some(hook) = self.frame_profile_hook.as_mut() {
            (hook.0)(&done);
        }
        done
    }

    #[cfg(feature = "devtools")]
    #[allow(clippy::too_many_arguments)]
    fn record_devtools_frame_telemetry(
        &mut self,
        outcome: &'static str,
        reason_str: String,
        record: &FrameProfileRecord,
        gpu_tel: &strata_platform::PlatformGpuTelemetry,
        dom_nodes: usize,
        layout_nodes: usize,
        display_cmds: usize,
    ) {
        let Some(ref mut dt) = self.devtools else {
            return;
        };
        let ui_tid = strata_devtools::current_thread_id_u64();
        let gpu_tid = ui_tid.wrapping_add(1).max(2);
        let gpu_total_hw = gpu_tel
            .gpu_shadow_pass_us
            .saturating_add(gpu_tel.gpu_3d_pass_us)
            .saturating_add(gpu_tel.gpu_2d_overlay_pass_us);
        let sample = strata_devtools::FrameTimingSample {
            frame_index: self.frame_count,
            timestamp_us: record.timestamp_us,
            pid: std::process::id(),
            ui_thread_id: ui_tid,
            worker_thread_id: 0,
            gpu_thread_id: gpu_tid,
            vsync_wait_us: 0,
            input_dispatch_us: record.input_dispatch_us,
            signal_drain_us: record.signal_drain_us,
            view_render_us: record.view_render_us,
            parallel_reconcile_us: record.reconcile_us,
            style_cascade_us: record.style_cascade_us,
            layout_solve_us: record.layout_us,
            display_list_build_us: record.display_list_build_us,
            raster_2d_us: record.raster_us,
            gpu_submit_us: record.wgpu_3d_submit_us,
            present_us: record.present_us,
            gpu_raster_duration_us: if gpu_tel.gpu_timestamps_supported {
                gpu_total_hw
            } else {
                record.raster_us.saturating_add(record.wgpu_3d_submit_us)
            },
            gpu_shadow_pass_us: gpu_tel.gpu_shadow_pass_us,
            gpu_3d_pass_us: gpu_tel.gpu_3d_pass_us,
            gpu_2d_overlay_pass_us: gpu_tel.gpu_2d_overlay_pass_us,
            gpu_timestamps_valid: gpu_tel.gpu_timestamps_supported,
            total_cpu_frame_us: record.total_cpu_us,
            frame_budget_us: dt.profiler.frame_budget_us(),
            layout_shift_score: record.layout_shift_score,
        };
        dt.profiler.record_sample(sample);

        let react_snap = strata_dom::reactive_telemetry_snapshot();
        let arena_est_bytes = dom_nodes
            .saturating_mul(std::mem::size_of::<NodeBlueprint>())
            .saturating_add(
                layout_nodes.saturating_mul(std::mem::size_of::<strata_layout::LayoutNode>()),
            )
            .saturating_add(
                display_cmds.saturating_mul(std::mem::size_of::<strata_render::DrawCommand>()),
            );
        let arena_cap_bytes = (arena_est_bytes.max(64 * 1024)).next_power_of_two();
        dt.arena_inspector
            .record_sample(strata_devtools::ArenaTelemetrySample::new(
                0,
                arena_est_bytes,
                arena_cap_bytes,
                arena_est_bytes,
                self.frame_count,
            ));
        if record.heap_alloc_bytes > 0 {
            dt.heap_tracker
                .record_allocation(record.heap_alloc_bytes as usize);
        }
        dt.live_telemetry = strata_devtools::HudLiveTelemetry {
            reactive_active_signals: react_snap.active_signals,
            reactive_active_subscribers: react_snap.active_subscribers,
            reactive_total_reads: react_snap.total_reads,
            reactive_total_writes: react_snap.total_writes,
            reactive_total_flushes: react_snap.total_flushes,
            reactive_cycle_guard_trips: react_snap.cycle_guard_trips,
            last_rebuild_reason: reason_str.clone(),
            dirty_signal_names: react_snap.dirty_signal_names,
            top_signals: react_snap
                .signals
                .iter()
                .take(8)
                .map(|s| {
                    (
                        s.name.clone(),
                        s.write_count,
                        s.read_count,
                        s.subscriber_count,
                    )
                })
                .collect(),
            dom_node_count: dom_nodes,
            layout_node_count: layout_nodes,
            display_cmd_count: display_cmds,
            arena_allocated_bytes: arena_est_bytes,
            arena_capacity_bytes: arena_cap_bytes,
            heap_alloc_bytes: record.heap_alloc_bytes,
            heap_alloc_count: record.heap_alloc_count,
            gpu_memory_bytes: gpu_tel.gpu_memory_bytes,
            tiles_dirty: record.tiles_dirty,
            tiles_total: record.tiles_total,
            tile_cache_hit_pct: record.tile_cache_hit_pct,
            scene3d_cache_hit_pct: record.scene3d_cache_hit_pct,
            glyph_cache_hit_pct: record.glyph_atlas_hit_pct,
            reconciled_updates: self.reconciled_updates_count,
            full_rebuilds: self.full_rebuilds_count,
        };

        if outcome == "Dirty" || dt.time_travel.is_empty() {
            let mut ir_hash: u64 = 0xcbf2_9ce4_8422_2325;
            ir_hash ^= (dom_nodes as u64).wrapping_mul(0x100_0000_01b3);
            ir_hash ^= (layout_nodes as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            ir_hash ^= (display_cmds as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
            ir_hash ^= self.layout_computations;
            let sig_values: Vec<(usize, String)> = react_snap
                .signals
                .iter()
                .take(16)
                .map(|s| {
                    (
                        s.signal_id,
                        format!("{}:w{}r{}", s.name, s.write_count, s.read_count),
                    )
                })
                .collect();
            dt.time_travel
                .record_snapshot(record.timestamp_us, reason_str, sig_values, ir_hash);
        }
        dt.cdp_dispatcher.update_from_ir(
            &self.ir_graph,
            &self.base_node_styles,
            self.frame_count,
            self.layout_computations,
        );
    }

    /// Finalizes a presented frame: snapshots all real monotonic CPU phase timings, GPU hardware
    /// timestamp queries, 64x64 tile cache stats, Scene3D offscreen cache stats, text/glyph cache
    /// hit rate, heap allocation deltas, and DevTools live HUD / Time-Travel / Perfetto state.
    pub fn finalize_frame_telemetry(&mut self, outcome: &'static str) -> FrameProfileRecord {
        let gpu_tel = strata_platform::gtk_last_gpu_telemetry();
        let (tiles_dirty, tiles_total) = strata_platform::gtk_last_tile_cache_stats();
        let (text_hits, text_misses) = strata_layout::text_measure_cache_stats();
        let text_total = text_hits + text_misses;
        let glyph_atlas_hit_pct = if text_total > 0 {
            (text_hits as f32 / text_total as f32) * 100.0
        } else {
            100.0
        };

        self.frame_profile.gpu_3d_us = gpu_tel
            .gpu_shadow_pass_us
            .saturating_add(gpu_tel.gpu_3d_pass_us);
        self.frame_profile.gpu_2d_overlay_us = gpu_tel.gpu_2d_overlay_pass_us;
        self.frame_profile.gpu_timestamps_valid = gpu_tel.gpu_timestamps_supported;

        let done = self.finish_frame_profile();
        let cls_score = self.compute_real_layout_shift_score();
        let timestamp_us = self.runtime_epoch.elapsed().as_micros() as u64;
        let (heap_alloc_count, heap_alloc_bytes) = profile::take_frame_heap_alloc_delta();

        let dom_nodes = perf_count_blueprint_nodes(&self.root_blueprint);
        let layout_nodes = perf_count_layout_nodes(&self.layout_root);
        let display_cmds = self.display_list.len();

        let reconcile_us = if !done.reconcile.is_zero() {
            done.reconcile.as_micros() as u32
        } else {
            done.rebuild.as_micros() as u32
        };
        let style_cascade_us = done.style_cascade.as_micros() as u32;
        let input_dispatch_us = done.input_dispatch.as_micros() as u32;
        let hit_test_us = done.hit_test.as_micros() as u32;
        let dom_listener_us = done.dom_listener.as_micros() as u32;
        let hover_restyle_us = done.hover_restyle.as_micros() as u32;
        let signal_drain_us = done.signal_drain.as_micros() as u32;
        let view_render_us = done.view_render.as_micros() as u32;
        let layout_us = done.layout.as_micros() as u32;
        let display_list_build_us = done.compile.as_micros() as u32;
        let raster_us = done.raster.as_micros() as u32;
        let wgpu_3d_submit_us = done.wgpu_3d_submit.as_micros() as u32;
        let present_us = done.present.as_micros() as u32;
        let total_cpu_us = done.total().as_micros() as u32;

        // R7: Eliminate 0/0 = 100% blind spots when rasterization or 3D work ran without cache hits.
        let tile_cache_hit_pct = if tiles_total > 0 {
            ((tiles_total.saturating_sub(tiles_dirty)) as f32 / tiles_total as f32) * 100.0
        } else if raster_us > 0 {
            0.0
        } else {
            100.0
        };
        let s3d_total = gpu_tel.scene3d_cache_hits + gpu_tel.scene3d_cache_misses;
        let scene3d_cache_hit_pct = if s3d_total > 0 {
            (gpu_tel.scene3d_cache_hits as f32 / s3d_total as f32) * 100.0
        } else if done.gpu_3d_us > 0 || wgpu_3d_submit_us > 0 {
            0.0
        } else {
            100.0
        };

        let overlay_only_reuse_3d = self.last_overlay_only_reuse_3d;
        let display_list_patch_mode = self.last_display_list_patch_mode.to_string();
        self.last_overlay_only_reuse_3d = false;
        self.last_display_list_patch_mode = "None";

        let reason_str = self.last_rebuild_reason.to_string();
        let record = FrameProfileRecord {
            frame_index: self.frame_count,
            timestamp_us,
            rebuild_reason: reason_str.clone(),
            outcome: outcome.to_string(),
            input_dispatch_us,
            hit_test_us,
            dom_listener_us,
            hover_restyle_us,
            signal_drain_us,
            view_render_us,
            reconcile_us,
            style_cascade_us,
            layout_us,
            display_list_build_us,
            raster_us,
            wgpu_3d_submit_us,
            present_us,
            total_cpu_us,
            gpu_3d_us: done.gpu_3d_us,
            gpu_2d_overlay_us: done.gpu_2d_overlay_us,
            gpu_timestamps_valid: done.gpu_timestamps_valid,
            dom_nodes: dom_nodes as u32,
            layout_nodes: layout_nodes as u32,
            display_cmds: display_cmds as u32,
            tiles_dirty,
            tiles_total,
            tile_cache_hit_pct,
            reconciled_subtrees: self.last_reconcile_stats.reused_subtrees,
            rebuilt_nodes: self.last_reconcile_stats.rebuilt_nodes,
            full_rebuilds: self.full_rebuilds_count,
            reconciled: self.last_update_reconciled,
            hover_fast_path_used: self.last_hover_fast_path_used,
            hover_fast_path_bailout: self.last_hover_fast_path_bailout.clone(),
            reconcile_bailout: self.last_reconcile_bailout.clone(),
            overlay_only_reuse_3d,
            display_list_patch_mode,
            scene3d_cache_hits: gpu_tel.scene3d_cache_hits,
            scene3d_cache_misses: gpu_tel.scene3d_cache_misses,
            scene3d_cache_hit_pct,
            glyph_atlas_hit_pct,
            gpu_memory_bytes: gpu_tel.gpu_memory_bytes,
            heap_alloc_count,
            heap_alloc_bytes,
            layout_shift_score: cls_score,
        };
        self.profile_history.push(record.clone());

        #[cfg(feature = "devtools")]
        self.record_devtools_frame_telemetry(
            outcome,
            reason_str,
            &record,
            &gpu_tel,
            dom_nodes,
            layout_nodes,
            display_cmds,
        );

        record
    }
}
