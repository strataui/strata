use super::*;

impl AppRuntime {
    /// Renders the current frame and presents it to the given surface presenter via the swapchain compositor.
    pub fn render_frame<P: SurfacePresenter>(
        &mut self,
        compositor: &mut SwapchainCompositor,
        presenter: &mut P,
        force_redraw: bool,
    ) -> Result<bool, PresentError> {
        let retained_3d_dirty = self.poll_retained_3d_dirty();
        let canvas_2d_dirty = self.poll_canvas2d_dirty();
        let did_dirty_tick = self.paint_dirty || self.frame_count == 0 || force_redraw;
        let mut canvas_2d_repainted = false;
        if did_dirty_tick {
            self.tick_frame();
        } else {
            self.compiles_skipped += 1;
            if canvas_2d_dirty {
                let dirty_rects = self.repaint_canvas2d_in_place();
                for rect in dirty_rects {
                    compositor.damage_tracker.add_damage(rect);
                    canvas_2d_repainted = true;
                }
            }
            if retained_3d_dirty || canvas_2d_repainted {
                self.frame_count += 1;
            }
        }

        #[cfg(feature = "devtools")]
        if let Some(ref mut dt) = self.devtools {
            if dt.hud.state.is_visible {
                dt.render_hud_overlay(&mut self.display_list);
            }
        }

        let present_start = std::time::Instant::now();
        let res = compositor.render_and_present(
            &self.display_list,
            presenter,
            force_redraw || retained_3d_dirty,
        );
        self.acknowledge_retained_3d_presented();
        self.frame_profile.present += present_start.elapsed();

        let outcome = if did_dirty_tick {
            "Dirty"
        } else if canvas_2d_repainted && retained_3d_dirty {
            "RepaintCanvases"
        } else if canvas_2d_repainted {
            "RepaintCanvas2D"
        } else if retained_3d_dirty {
            "RepaintCanvas3D"
        } else {
            "Clean"
        };
        self.finalize_frame_telemetry(outcome);

        res
    }

    #[cfg(feature = "devtools")]
    /// Initializes and mounts the in-process DevTools diagnostics suite.
    pub fn enable_devtools(&mut self) -> &mut strata_devtools::DevTools {
        if self.devtools.is_none() {
            let mut dt = strata_devtools::DevTools::new();
            dt.hud
                .update_bounds(self.viewport_width, self.viewport_height);
            self.devtools = Some(dt);
        }
        self.devtools.as_mut().unwrap()
    }

    #[cfg(feature = "devtools")]
    /// Returns reference to DevTools diagnostics suite if active.
    pub fn devtools(&self) -> Option<&strata_devtools::DevTools> {
        self.devtools.as_ref()
    }

    #[cfg(feature = "devtools")]
    /// Returns mutable reference to DevTools diagnostics suite if active.
    pub fn devtools_mut(&mut self) -> Option<&mut strata_devtools::DevTools> {
        self.devtools.as_mut()
    }

    /// Runs the reactive event loop against a live platform window and surface presenter.
    pub fn run_with_window<W, E, P>(
        &mut self,
        window: &mut W,
        event_loop: &mut E,
        compositor: &mut SwapchainCompositor,
        presenter: &mut P,
    ) where
        W: PlatformWindow,
        E: EventLoop,
        P: SurfacePresenter,
    {
        // Initial frame presentation
        let _ = self.render_frame(compositor, presenter, true);

        event_loop.run(|event, control| {
            match event {
                PlatformEvent::WindowResized { width, height } => {
                    compositor.resize(width, height, self.dpr);
                    let _ = presenter.resize(width, height);
                }
                PlatformEvent::ScaleFactorChanged { scale_factor } => {
                    compositor.resize(
                        self.viewport_width as u32,
                        self.viewport_height as u32,
                        scale_factor,
                    );
                }
                PlatformEvent::WindowCloseRequested => {
                    *control = EventLoopControl::Exit;
                    return;
                }
                _ => {}
            }

            let needs_redraw = self.step_event(&event);
            window.set_cursor(self.current_cursor());

            if needs_redraw || window.is_redraw_requested() {
                let _ = self.render_frame(compositor, presenter, false);
            }

            // Power-saving sleep mode: if no events pending, wait for next input
            *control = EventLoopControl::Wait;
        });
    }

    /// Rasterizes the current application frame to an offscreen headless FrameBuffer.
    pub fn render_to_framebuffer(&mut self) -> strata_render::rasterizer::FrameBuffer {
        self.tick_frame();
        let width = (self.viewport_width * self.dpr).max(1.0).ceil() as usize;
        let height = (self.viewport_height * self.dpr).max(1.0).ceil() as usize;
        let mut fb = strata_render::rasterizer::FrameBuffer::new(width, height);
        fb.execute_display_list(&self.display_list);
        fb
    }

    /// Captures a headless screenshot of the current application state and writes it to a PNG file.
    pub fn export_png<P: AsRef<std::path::Path>>(&mut self, path: P) -> Result<(), String> {
        let fb = self.render_to_framebuffer();
        fb.export_png(path).map_err(|e| e.to_string())
    }

    #[cfg(feature = "pdf")]
    /// Compiles the current `AppRuntime` vector [`DisplayList`] directly into a PDF 1.7 byte buffer.
    pub fn export_pdf_bytes(&mut self, options: &strata_render::PdfExportOptions) -> Vec<u8> {
        self.compile_display_list();
        strata_render::export_display_list_to_pdf(
            &self.display_list,
            self.viewport_width,
            self.viewport_height,
            options,
        )
    }

    #[cfg(feature = "pdf")]
    /// Exports the current `AppRuntime` UI directly to a lossless Vector PDF 1.7 file on disk.
    pub fn export_pdf<P: AsRef<std::path::Path>>(
        &mut self,
        path: P,
        options: &strata_render::PdfExportOptions,
    ) -> Result<(), String> {
        let bytes = self.export_pdf_bytes(options);
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }

    #[cfg(feature = "devtools")]
    /// Synchronizes the current live DOM tree, computed styles, and frame metrics to a Chrome DevTools dispatcher.
    pub fn sync_to_devtools(&self, dispatcher: &strata_devtools::cdp::CdpDispatcher) {
        dispatcher.update_from_ir(
            &self.ir_graph,
            &self.base_node_styles,
            self.frame_count,
            self.layout_computations,
        );
    }
}
