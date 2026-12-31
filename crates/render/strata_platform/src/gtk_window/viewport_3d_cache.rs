use super::{ACTIVE_MSAA_SAMPLES, IS_CLOSING};

///// One rasterized 3D viewport frame, keyed by stable retained handle ID (or scene Arc pointer), retained generations, and pixel size.
pub(super) struct Viewport3DCacheEntry {
    /// Held so the allocation, and therefore the pointer identity, stays valid.
    scene: std::sync::Arc<strata_render::scene3d::Scene3D>,
    /// Stable [`RetainedScene3D::identity_id`] when the scene carries a retained handle, allowing
    /// cache hits even when a fresh wrapper `Arc<Scene3D>` is built across ancestor reparenting.
    retained_id: Option<usize>,
    generations: (u64, u64, u64),
    width: usize,
    height: usize,
    is_half_res: bool,
    surface: cairo::ImageSurface,
}

#[inline]
fn scene_retained_id(scene: &strata_render::scene3d::Scene3D) -> Option<usize> {
    scene.retained_handle().map(|h| h.identity_id())
}

#[inline]
fn cache_entry_matches_scene(
    entry: &Viewport3DCacheEntry,
    scene: &std::sync::Arc<strata_render::scene3d::Scene3D>,
    retained_id: Option<usize>,
) -> bool {
    if let (Some(a), Some(b)) = (entry.retained_id, retained_id) {
        a == b
    } else {
        std::sync::Arc::ptr_eq(&entry.scene, scene)
    }
}

#[inline]
fn scene_retained_generations(scene: &strata_render::scene3d::Scene3D) -> (u64, u64, u64) {
    scene
        .retained_handle()
        .map(|h| h.generations())
        .unwrap_or_default()
}

pub(super) struct Viewport3DSurfaceResult {
    pub(super) surface: cairo::ImageSurface,
    pub(super) src_width: usize,
    pub(super) src_height: usize,
    pub(super) needs_debounced_full_res: bool,
}

thread_local! {
    pub(super) static VIEWPORT_3D_CACHE: std::cell::RefCell<Vec<Viewport3DCacheEntry>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static VIEWPORT_3D_SCRATCH_FB: std::cell::RefCell<Option<strata_render::rasterizer::FrameBuffer>> =
        const { std::cell::RefCell::new(None) };
    static VIEWPORT_3D_LAST_RASTER_AT: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
    static VIEWPORT_3D_RESIZE_DEBOUNCE: std::cell::Cell<Option<(usize, usize, std::time::Instant)>> =
        const { std::cell::Cell::new(None) };
    static VIEWPORT_3D_DEBOUNCE_SCHEDULED: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
    pub(super) static IN_LIVE_GTK_DRAW: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
    pub(super) static CURRENT_DRAWING_AREA: std::cell::RefCell<Option<gtk::DrawingArea>> =
        const { std::cell::RefCell::new(None) };
}

/// Maximum number of rasterized viewport frames kept alive.
const VIEWPORT_3D_CACHE_CAPACITY: usize = 4;
const VIEWPORT_3D_RESIZE_DEBOUNCE_MS: u64 = 80;
const VIEWPORT_3D_INTERACTIVE_WINDOW_MS: u64 = 45;

pub(super) fn schedule_viewport_3d_debounced_redraw() {
    let already = VIEWPORT_3D_DEBOUNCE_SCHEDULED.with(|s| {
        if s.get() {
            true
        } else {
            s.set(true);
            false
        }
    });
    if already {
        return;
    }
    gtk::glib::timeout_add_local_once(
        std::time::Duration::from_millis(VIEWPORT_3D_RESIZE_DEBOUNCE_MS + 5),
        move || {
            VIEWPORT_3D_DEBOUNCE_SCHEDULED.with(|s| s.set(false));
            CURRENT_DRAWING_AREA.with(|da| {
                if let Some(widget) = da.borrow().as_ref() {
                    use gtk::prelude::WidgetExt;
                    widget.queue_draw();
                }
            });
        },
    );
}

fn rasterize_scene_3d_to_cairo_surface(
    scene: &std::sync::Arc<strata_render::scene3d::Scene3D>,
    w: usize,
    h: usize,
) -> Option<cairo::ImageSurface> {
    let mut surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).ok()?;
    #[cfg(feature = "wgpu-backend")]
    if !IS_CLOSING.with(|c| c.get())
        && (scene.retained_handle().is_some() || scene.retained_terrain().is_some())
    {
        let msaa_samples = ACTIVE_MSAA_SAMPLES.with(|m| m.get());
        if let Some(bgra) = crate::wgpu_surface::render_scene_3d_wgpu_bgra_msaa(
            scene,
            w as u32,
            h as u32,
            msaa_samples,
        ) {
            let copied = if let Ok(mut data) = surface.data() {
                let copy_len = data.len().min(bgra.len());
                data[..copy_len].copy_from_slice(&bgra[..copy_len]);
                true
            } else {
                false
            };
            if copied {
                return Some(surface);
            }
        }
    }
    VIEWPORT_3D_SCRATCH_FB.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        let fb = match scratch.as_mut() {
            Some(fb) if fb.width == w && fb.height == h => {
                fb.pixels.fill(0);
                fb
            }
            _ => {
                *scratch = Some(strata_render::rasterizer::FrameBuffer::new(w, h));
                scratch.as_mut().expect("just initialized")
            }
        };
        strata_render::rasterizer3d::render_scene_3d_with_textures(
            fb,
            strata_layout::Rect::new(0.0, 0.0, w as f32, h as f32),
            scene,
            None,
            scene.textures_deref(),
        );

        let mut data = surface.data().ok()?;
        for (src, dst) in fb.pixels.chunks_exact(4).zip(data.chunks_exact_mut(4)) {
            let r = src[0] as u32;
            let g = src[1] as u32;
            let b = src[2] as u32;
            let a = src[3] as u32;
            if a == 255 {
                dst[0] = b as u8;
                dst[1] = g as u8;
                dst[2] = r as u8;
                dst[3] = 255;
            } else if a == 0 {
                dst[0] = 0;
                dst[1] = 0;
                dst[2] = 0;
                dst[3] = 0;
            } else {
                dst[0] = ((b * a + 127) / 255) as u8;
                dst[1] = ((g * a + 127) / 255) as u8;
                dst[2] = ((r * a + 127) / 255) as u8;
                dst[3] = a as u8;
            }
        }
        Some(())
    })?;
    Some(surface)
}

/// Returns the cairo surface for a 3D viewport, software-rasterizing it only
/// when this exact `Arc<Scene3D>` has not been drawn at this size before.
///
/// During interactive resize or rapid camera pan/zoom in live GTK windows, returns a fast
/// scaled cached surface or half-res rasterization and schedules a debounced full-res redraw.
pub(super) fn viewport_3d_surface_with_fallback(
    scene: &std::sync::Arc<strata_render::scene3d::Scene3D>,
    w: usize,
    h: usize,
    allow_interactive_fallback: bool,
) -> Option<Viewport3DSurfaceResult> {
    let now = std::time::Instant::now();
    let gens = scene_retained_generations(scene);
    let retained_id = scene_retained_id(scene);
    let is_gpu_retained = scene.retained_handle().is_some() || scene.retained_terrain().is_some();

    // 1. Exact full-res cache hit.
    let exact_hit = VIEWPORT_3D_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let idx = cache.iter().position(|e| {
            cache_entry_matches_scene(e, scene, retained_id)
                && e.generations == gens
                && e.width == w
                && e.height == h
                && !e.is_half_res
        })?;
        let entry = cache.remove(idx);
        let surface = entry.surface.clone();
        cache.push(entry);
        Some(Viewport3DSurfaceResult {
            surface,
            src_width: w,
            src_height: h,
            needs_debounced_full_res: false,
        })
    });
    if exact_hit.is_some() {
        VIEWPORT_3D_RESIZE_DEBOUNCE.with(|d| d.set(None));
        return exact_hit;
    }

    // 2. Interactive resize fallback: same scene identity + generations at a different cached size.
    if allow_interactive_fallback {
        let debounce_elapsed = VIEWPORT_3D_RESIZE_DEBOUNCE.with(|d| {
            let cur = d.get();
            match cur {
                Some((dw, dh, deadline)) if dw == w && dh == h => {
                    if now >= deadline {
                        d.set(None);
                        true
                    } else {
                        false
                    }
                }
                _ => {
                    d.set(Some((
                        w,
                        h,
                        now + std::time::Duration::from_millis(VIEWPORT_3D_RESIZE_DEBOUNCE_MS),
                    )));
                    false
                }
            }
        });
        if !debounce_elapsed {
            let resize_hit = VIEWPORT_3D_CACHE.with(|cache| {
                let cache = cache.borrow();
                cache
                    .iter()
                    .rev()
                    .find(|e| {
                        cache_entry_matches_scene(e, scene, retained_id) && e.generations == gens
                    })
                    .map(|e| Viewport3DSurfaceResult {
                        surface: e.surface.clone(),
                        src_width: e.width,
                        src_height: e.height,
                        needs_debounced_full_res: true,
                    })
            });
            if resize_hit.is_some() {
                return resize_hit;
            }
        }
    }

    // 3. Interactive camera pan/zoom half-res fallback when software rasterizing rapidly.
    let use_half_res = allow_interactive_fallback
        && !is_gpu_retained
        && w >= 128
        && h >= 128
        && VIEWPORT_3D_LAST_RASTER_AT.with(|last| {
            last.get()
                .map(|t| {
                    now.duration_since(t).as_millis() < VIEWPORT_3D_INTERACTIVE_WINDOW_MS as u128
                })
                .unwrap_or(false)
        });

    let (raster_w, raster_h) = if use_half_res {
        ((w / 2).max(1), (h / 2).max(1))
    } else {
        (w, h)
    };

    let surface = rasterize_scene_3d_to_cairo_surface(scene, raster_w, raster_h)?;
    VIEWPORT_3D_LAST_RASTER_AT.with(|last| last.set(Some(now)));

    VIEWPORT_3D_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= VIEWPORT_3D_CACHE_CAPACITY {
            cache.remove(0);
        }
        cache.push(Viewport3DCacheEntry {
            scene: std::sync::Arc::clone(scene),
            retained_id,
            generations: gens,
            width: raster_w,
            height: raster_h,
            is_half_res: use_half_res,
            surface: surface.clone(),
        });
    });

    Some(Viewport3DSurfaceResult {
        surface,
        src_width: raster_w,
        src_height: raster_h,
        needs_debounced_full_res: use_half_res,
    })
}

#[allow(dead_code)]
fn viewport_3d_surface(
    scene: &std::sync::Arc<strata_render::scene3d::Scene3D>,
    w: usize,
    h: usize,
) -> Option<cairo::ImageSurface> {
    viewport_3d_surface_with_fallback(scene, w, h, false).map(|res| res.surface)
}
