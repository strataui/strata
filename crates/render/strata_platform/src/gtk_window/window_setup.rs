use super::*;

pub(super) fn setup_gtk_window_instance<F, E, S>(
    win_id: crate::window::WindowId,
    is_primary: bool,
    config: &crate::window::WindowConfig,
    on_draw: F,
    on_event: E,
    next_wakeup: S,
    on_close: Option<Box<dyn FnOnce()>>,
) -> Result<(), String>
where
    F: FnMut(f32, f32, &cairo::Context) + 'static,
    E: FnMut(&crate::events::PlatformEvent) -> bool + 'static,
    S: FnMut() -> Option<std::time::Duration> + 'static,
{
    use gtk::prelude::*;

    let width = config.width.max(1);
    let height = config.height.max(1);
    let win_w = width as i32;
    let win_h = height as i32;
    let effective_anchor = config.effective_anchor();
    let docked = config.is_docked();
    let decorated = config.decoration == crate::window::WindowDecoration::NativeOs;
    let transparent = config.uses_transparent_surface();
    let resizable = if docked { false } else { config.resizable };
    let always_on_top = docked || config.always_on_top;

    let win_closing = std::rc::Rc::new(std::cell::Cell::new(false));
    let win_maximized = std::rc::Rc::new(std::cell::Cell::new(false));
    let win_fullscreen = std::rc::Rc::new(std::cell::Cell::new(false));
    let win_normal_geom = std::rc::Rc::new(std::cell::Cell::new((100, 100, win_w, win_h)));

    if is_primary {
        IS_WINDOW_DOCKED.with(|d| d.set(docked));
    }

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(&config.title);
    window.set_default_size(win_w, win_h);
    if resizable {
        let min_w = config.min_width.unwrap_or(1).max(1) as i32;
        let min_h = config.min_height.unwrap_or(1).max(1) as i32;
        window.set_size_request(min_w, min_h);
    } else {
        window.set_size_request(win_w, win_h);
    }
    window.resize(win_w, win_h);
    window.set_decorated(decorated);
    window.set_resizable(resizable);
    window.set_keep_above(always_on_top);
    window.add_events(
        gtk::gdk::EventMask::STRUCTURE_MASK
            | gtk::gdk::EventMask::KEY_PRESS_MASK
            | gtk::gdk::EventMask::KEY_RELEASE_MASK
            | gtk::gdk::EventMask::FOCUS_CHANGE_MASK,
    );

    if transparent {
        window.set_app_paintable(true);
        attach_rgba_visual(&window);
        window.connect_screen_changed(|win, _prev_screen| {
            attach_rgba_visual(win);
        });
    }

    match effective_anchor {
        Some(crate::window::WindowAnchor::Center) | None => {
            window.set_position(gtk::WindowPosition::Center);
        }
        Some(anchor) => {
            let gravity = match anchor {
                crate::window::WindowAnchor::TopLeft => gtk::gdk::Gravity::NorthWest,
                crate::window::WindowAnchor::TopRight => gtk::gdk::Gravity::NorthEast,
                crate::window::WindowAnchor::BottomLeft => gtk::gdk::Gravity::SouthWest,
                crate::window::WindowAnchor::BottomRight => gtk::gdk::Gravity::SouthEast,
                crate::window::WindowAnchor::Center => gtk::gdk::Gravity::Center,
            };
            window.set_gravity(gravity);
            snap_window_to_anchor(&window, anchor, win_w, win_h);
        }
    }

    if !docked {
        match config.mode {
            crate::window::WindowMode::Maximized => {
                win_maximized.set(true);
                IS_MAXIMIZED_TRACKER.with(|t| t.set(true));
                window.maximize();
            }
            crate::window::WindowMode::Minimized => {
                window.iconify();
            }
            crate::window::WindowMode::BorderlessFullscreen
            | crate::window::WindowMode::ExclusiveFullscreen => {
                win_fullscreen.set(true);
                window.fullscreen();
            }
            crate::window::WindowMode::Windowed => {}
        }
    }

    if is_primary {
        CURRENT_GTK_WINDOW.with(|w| {
            *w.borrow_mut() = Some(window.clone());
        });
    }

    let drawing_area = gtk::DrawingArea::new();
    drawing_area.set_app_paintable(true);
    drawing_area.add_events(
        gtk::gdk::EventMask::BUTTON_PRESS_MASK
            | gtk::gdk::EventMask::BUTTON_RELEASE_MASK
            | gtk::gdk::EventMask::POINTER_MOTION_MASK
            | gtk::gdk::EventMask::KEY_PRESS_MASK
            | gtk::gdk::EventMask::KEY_RELEASE_MASK
            | gtk::gdk::EventMask::FOCUS_CHANGE_MASK
            | gtk::gdk::EventMask::STRUCTURE_MASK
            | gtk::gdk::EventMask::ENTER_NOTIFY_MASK
            | gtk::gdk::EventMask::LEAVE_NOTIFY_MASK
            | gtk::gdk::EventMask::SCROLL_MASK
            | gtk::gdk::EventMask::SMOOTH_SCROLL_MASK,
    );
    drawing_area.set_can_focus(true);
    drawing_area.set_hexpand(true);
    drawing_area.set_vexpand(true);
    if resizable {
        let min_w = config.min_width.unwrap_or(1).max(1) as i32;
        let min_h = config.min_height.unwrap_or(1).max(1) as i32;
        drawing_area.set_size_request(min_w, min_h);
    } else {
        drawing_area.set_size_request(win_w, win_h);
    }

    // Initialize OS Input Method Editor (IME) context for CJK and international text entry
    let im_context = gtk::IMMulticontext::new();
    let ime_composing = std::rc::Rc::new(std::cell::Cell::new(false));
    let ime_had_preedit = std::rc::Rc::new(std::cell::Cell::new(false));
    if is_primary {
        CURRENT_IM_CONTEXT.with(|im| {
            *im.borrow_mut() = Some(im_context.clone());
        });
    }

    let im_realize = im_context.clone();
    drawing_area.connect_realize(move |widget| {
        use gtk::prelude::*;
        if let Some(gdk_win) = widget.window() {
            im_realize.set_client_window(Some(&gdk_win));
        }
        #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
        gtk_gpu_x11::disable_x11_window_background(widget);
    });

    let im_unrealize = im_context.clone();
    drawing_area.connect_unrealize(move |_widget| {
        use gtk::prelude::*;
        if is_primary {
            gtk_destroy_gpu_state();
        }
        im_unrealize.set_client_window(None::<&gtk::gdk::Window>);
    });

    drawing_area.connect_enter_notify_event(move |_widget, _event| {
        set_active_gtk_window(win_id);
        gtk::glib::Propagation::Proceed
    });

    let im_focus_in = im_context.clone();
    drawing_area.connect_focus_in_event(move |_widget, _event| {
        use gtk::prelude::*;
        set_active_gtk_window(win_id);
        im_focus_in.focus_in();
        gtk::glib::Propagation::Proceed
    });

    let im_focus_out = im_context.clone();
    let ime_composing_focus_out = ime_composing.clone();
    let ime_had_preedit_focus_out = ime_had_preedit.clone();
    drawing_area.connect_focus_out_event(move |_widget, _event| {
        use gtk::prelude::*;
        DRAG_STATE.with(|d| d.set(None));
        ime_composing_focus_out.set(false);
        ime_had_preedit_focus_out.set(false);
        im_focus_out.focus_out();
        gtk::glib::Propagation::Proceed
    });

    let on_draw_rc = std::rc::Rc::new(std::cell::RefCell::new(on_draw));
    let on_draw_cb = on_draw_rc.clone();
    drawing_area.connect_draw(move |widget, cr| {
        let w = widget.allocated_width() as f32;
        let h = widget.allocated_height() as f32;
        // Live paint must use the same font options as measurement.
        cr.set_font_options(&parity_font_options());
        CURRENT_DRAWING_AREA.with(|da| *da.borrow_mut() = Some(widget.clone()));
        IN_LIVE_GTK_DRAW.with(|live| live.set(true));
        (on_draw_cb.borrow_mut())(w, h, cr);
        IN_LIVE_GTK_DRAW.with(|live| live.set(false));
        #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
        if is_primary && gtk_gpu_x11::has_pending_unmap() {
            gtk_gpu_x11::schedule_post_paint_unmap(widget);
        }
        gtk::glib::Propagation::Stop
    });

    let tick_gen = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let armed_deadline: std::rc::Rc<std::cell::Cell<Option<std::time::Instant>>> =
        std::rc::Rc::new(std::cell::Cell::new(None));
    let next_wakeup_rc: std::rc::Rc<
        std::cell::RefCell<dyn FnMut() -> Option<std::time::Duration>>,
    > = std::rc::Rc::new(std::cell::RefCell::new(next_wakeup));

    /// Maximum wakeup delay routed through `gdk::FrameClock` (`add_tick_callback`) so high-refresh
    /// animation/render ticks lock to hardware VSync without 1 ms integer timer truncation jitter,
    /// while longer idle delays (caret blink, tooltips, distant timers) sleep via one-shot timers.
    const FRAME_CLOCK_SYNC_MAX_DELAY: std::time::Duration = std::time::Duration::from_millis(20);

    fn arm_next_tick(
        da: gtk::DrawingArea,
        on_event: std::rc::Weak<
            std::cell::RefCell<dyn FnMut(&crate::events::PlatformEvent) -> bool>,
        >,
        next_wakeup: std::rc::Rc<std::cell::RefCell<dyn FnMut() -> Option<std::time::Duration>>>,
        tick_gen: std::rc::Rc<std::cell::Cell<u64>>,
        armed_deadline: std::rc::Rc<std::cell::Cell<Option<std::time::Instant>>>,
        win_closing: std::rc::Rc<std::cell::Cell<bool>>,
    ) {
        if IS_CLOSING.with(|c| c.get()) || win_closing.get() {
            armed_deadline.set(None);
            tick_gen.set(tick_gen.get().wrapping_add(1));
            return;
        }
        let delay = (next_wakeup.borrow_mut())();
        let now = std::time::Instant::now();
        let (target_deadline, delay) =
            match compute_tick_rearm_decision(armed_deadline.get(), now, delay) {
                TickRearmDecision::KeepPending => return,
                TickRearmDecision::CancelPending => {
                    armed_deadline.set(None);
                    tick_gen.set(tick_gen.get().wrapping_add(1));
                    return;
                }
                TickRearmDecision::ArmAt(target, d) => (target, d),
            };
        let primary_refresh = gtk_primary_refresh_interval();
        let active_vsync = gtk_active_present_mode_is_vsync() == Some(true);
        let vsync_idle_pace = should_use_vsync_idle_pacing(
            delay,
            primary_refresh,
            CURR_TICK_VSYNC_PRESENTED.with(|v| v.get()),
            active_vsync,
        );
        let next_gen = tick_gen.get().wrapping_add(1);
        tick_gen.set(next_gen);
        armed_deadline.set(Some(if vsync_idle_pace {
            now
        } else {
            target_deadline
        }));
        let armed_tick = armed_deadline.clone();
        let tick_gen_run = tick_gen.clone();

        if delay.is_zero() || vsync_idle_pace {
            let mut run_opt = Some(move || {
                if IS_CLOSING.with(|c| c.get())
                    || win_closing.get()
                    || tick_gen_run.get() != next_gen
                {
                    return;
                }
                armed_tick.set(None);
                let Some(on_event_strong) = on_event.upgrade() else {
                    return;
                };
                let prev_vsync = CURR_TICK_VSYNC_PRESENTED.with(|v| v.replace(false));
                PREV_TICK_VSYNC_PRESENTED.with(|v| v.set(prev_vsync));
                let tick_ev = crate::events::PlatformEvent::AnimationTick;
                let changed = (on_event_strong.borrow_mut())(&tick_ev);
                if changed {
                    queue_draw_with_pending_damage(&da);
                }
                arm_next_tick(
                    da,
                    on_event,
                    next_wakeup,
                    tick_gen_run,
                    armed_tick,
                    win_closing,
                );
            });
            // Must be strictly greater (lower priority) than GTK_PRIORITY_RESIZE (110)
            // and GDK_PRIORITY_REDRAW (120) so continuous 0ms/VSync wakeups cannot starve
            // initial/pending layout or connect_draw, while still beating DEFAULT_IDLE (200).
            const ZERO_DELAY_TICK_PRIORITY: i32 = 130;
            gtk::glib::idle_add_local_full(
                gtk::glib::Priority::from(ZERO_DELAY_TICK_PRIORITY),
                move || {
                    if let Some(f) = run_opt.take() {
                        f();
                    }
                    gtk::glib::ControlFlow::Break
                },
            );
        } else {
            use gtk::prelude::WidgetExt;
            let use_frame_clock = delay <= FRAME_CLOCK_SYNC_MAX_DELAY
                && !FRAME_CLOCK_EMPIRICAL_SLOW.with(|s| s.get())
                && da.is_realized()
                && da.is_mapped()
                && da.frame_clock().is_some_and(|fc| {
                    let (refresh_us, _) = fc.refresh_info(fc.frame_time());
                    gdk_frame_clock_matches_monitor_refresh(refresh_us, primary_refresh)
                });
            if use_frame_clock {
                let frame_clock_tol =
                    (primary_refresh / 3).min(std::time::Duration::from_micros(1_200));
                let slow_threshold = primary_refresh.mul_f32(1.35);
                let current_deadline = std::cell::Cell::new(target_deadline);
                let last_cb_instant: std::cell::Cell<Option<std::time::Instant>> =
                    std::cell::Cell::new(None);
                da.add_tick_callback(move |widget, frame_clock| {
                    if IS_CLOSING.with(|c| c.get())
                        || win_closing.get()
                        || tick_gen_run.get() != next_gen
                    {
                        return gtk::glib::ControlFlow::Break;
                    }
                    let now = std::time::Instant::now();
                    // Re-check GdkFrameClock refresh rate and empirical tick spacing so a
                    // 60 Hz GdkFrameClockIdle fallback can never throttle a high-refresh monitor.
                    let (refresh_us, _) = frame_clock.refresh_info(frame_clock.frame_time());
                    let clock_slow =
                        !gdk_frame_clock_matches_monitor_refresh(refresh_us, primary_refresh)
                            || last_cb_instant
                                .get()
                                .is_some_and(|prev| now.duration_since(prev) > slow_threshold);
                    last_cb_instant.set(Some(now));
                    if clock_slow {
                        FRAME_CLOCK_EMPIRICAL_SLOW.with(|s| s.set(true));
                    }
                    if now + frame_clock_tol < current_deadline.get() {
                        if clock_slow {
                            armed_tick.set(None);
                            arm_next_tick(
                                widget.clone(),
                                on_event.clone(),
                                next_wakeup.clone(),
                                tick_gen_run.clone(),
                                armed_tick.clone(),
                                win_closing.clone(),
                            );
                            return gtk::glib::ControlFlow::Break;
                        }
                        return gtk::glib::ControlFlow::Continue;
                    }
                    armed_tick.set(None);
                    let Some(on_event_strong) = on_event.upgrade() else {
                        return gtk::glib::ControlFlow::Break;
                    };
                    let prev_vsync = CURR_TICK_VSYNC_PRESENTED.with(|v| v.replace(false));
                    PREV_TICK_VSYNC_PRESENTED.with(|v| v.set(prev_vsync));
                    let tick_ev = crate::events::PlatformEvent::AnimationTick;
                    let changed = (on_event_strong.borrow_mut())(&tick_ev);
                    if changed {
                        queue_draw_with_pending_damage(widget);
                    }
                    if IS_CLOSING.with(|c| c.get())
                        || win_closing.get()
                        || tick_gen_run.get() != next_gen
                    {
                        return gtk::glib::ControlFlow::Break;
                    }
                    let next_delay = (next_wakeup.borrow_mut())();
                    let handoff_to_vsync_idle = next_delay.is_some_and(|d| {
                        should_use_vsync_idle_pacing(
                            d,
                            primary_refresh,
                            CURR_TICK_VSYNC_PRESENTED.with(|v| v.get()),
                            gtk_active_present_mode_is_vsync() == Some(true),
                        )
                    });
                    if !clock_slow && !handoff_to_vsync_idle {
                        if let Some(d) = next_delay {
                            if !d.is_zero() && d <= FRAME_CLOCK_SYNC_MAX_DELAY {
                                let next_target = std::time::Instant::now() + d;
                                current_deadline.set(next_target);
                                armed_tick.set(Some(next_target));
                                return gtk::glib::ControlFlow::Continue;
                            }
                        }
                    }
                    arm_next_tick(
                        widget.clone(),
                        on_event.clone(),
                        next_wakeup.clone(),
                        tick_gen_run.clone(),
                        armed_tick.clone(),
                        win_closing.clone(),
                    );
                    gtk::glib::ControlFlow::Break
                });
            } else {
                let rounded_ms = ((delay.as_micros() + 500) / 1000).max(1) as u64;
                gtk::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(rounded_ms),
                    move || {
                        if IS_CLOSING.with(|c| c.get())
                            || win_closing.get()
                            || tick_gen_run.get() != next_gen
                        {
                            return;
                        }
                        armed_tick.set(None);
                        let Some(on_event_strong) = on_event.upgrade() else {
                            return;
                        };
                        let prev_vsync = CURR_TICK_VSYNC_PRESENTED.with(|v| v.replace(false));
                        PREV_TICK_VSYNC_PRESENTED.with(|v| v.set(prev_vsync));
                        let tick_ev = crate::events::PlatformEvent::AnimationTick;
                        let changed = (on_event_strong.borrow_mut())(&tick_ev);
                        if changed {
                            queue_draw_with_pending_damage(&da);
                        }
                        arm_next_tick(
                            da,
                            on_event,
                            next_wakeup,
                            tick_gen_run,
                            armed_tick,
                            win_closing,
                        );
                    },
                );
            }
        }
    }

    let on_event_rc: std::rc::Rc<
        std::cell::RefCell<dyn FnMut(&crate::events::PlatformEvent) -> bool>,
    > = std::rc::Rc::new(std::cell::RefCell::new(on_event));

    // Only re-arm when no AnimationTick is currently pending or the newly requested wakeup is strictly earlier.
    let rearm_da = drawing_area.clone();
    let rearm_weak = std::rc::Rc::downgrade(&on_event_rc);
    let rearm_wakeup = next_wakeup_rc.clone();
    let rearm_gen = tick_gen.clone();
    let rearm_deadline = armed_deadline.clone();
    let rearm_closing = win_closing.clone();
    let inner_rc = on_event_rc.clone();
    let inner_weak = std::rc::Rc::downgrade(&inner_rc);
    let on_event_rc: std::rc::Rc<
        std::cell::RefCell<dyn FnMut(&crate::events::PlatformEvent) -> bool>,
    > = std::rc::Rc::new(std::cell::RefCell::new(
        move |event: &crate::events::PlatformEvent| -> bool {
            let changed = (inner_rc.borrow_mut())(event);
            if !matches!(event, crate::events::PlatformEvent::AnimationTick) {
                arm_next_tick(
                    rearm_da.clone(),
                    rearm_weak.clone(),
                    rearm_wakeup.clone(),
                    rearm_gen.clone(),
                    rearm_deadline.clone(),
                    rearm_closing.clone(),
                );
            }
            changed
        },
    ));

    let last_allocated_size = std::cell::Cell::new((0u32, 0u32));
    let on_event_resize = on_event_rc.clone();
    drawing_area.connect_size_allocate(move |widget, alloc| {
        use gtk::prelude::WidgetExt;
        let w = alloc.width().max(1) as u32;
        let h = alloc.height().max(1) as u32;
        #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
        if is_primary {
            gtk_gpu_x11::resize_active(w, h);
        }
        if last_allocated_size.get() != (w, h) {
            last_allocated_size.set((w, h));
            let ev = crate::events::PlatformEvent::WindowResized {
                width: w,
                height: h,
            };
            if let Ok(mut cb) = on_event_resize.try_borrow_mut() {
                let _ = (*cb)(&ev);
            }
            widget.queue_draw();
        }
    });

    if is_primary {
        DRAWING_AREA_HANDLE.with(|da| {
            *da.borrow_mut() = Some(drawing_area.clone());
        });
        let on_event_dispatch = on_event_rc.clone();
        EVENT_DISPATCH_CALLBACK.with(|cb| {
            *cb.borrow_mut() = Some(Box::new(move |ev| (on_event_dispatch.borrow_mut())(&ev)));
        });
    }

    // Register this window in the live multi-window registry so cross-window helpers
    // (title, focus, fullscreen, redraw broadcast) can address it by `WindowId`.
    {
        let notify_event = on_event_rc.clone();
        let notify_da = drawing_area.clone();
        let notify_closing = win_closing.clone();
        let notify_dirty: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(move || {
            use gtk::prelude::WidgetExt;
            if notify_closing.get() {
                return;
            }
            if let Ok(mut cb) = notify_event.try_borrow_mut() {
                let _ = (*cb)(&crate::events::PlatformEvent::RedrawRequested);
            }
            notify_da.queue_draw();
        });
        WINDOW_REGISTRY.with(|r| {
            r.borrow_mut().insert(
                win_id,
                GtkWindowSlot {
                    window: window.clone(),
                    drawing_area: drawing_area.clone(),
                    im_context: Some(im_context.clone()),
                    is_maximized: win_maximized.clone(),
                    is_fullscreen: win_fullscreen.clone(),
                    is_docked: docked,
                    normal_geometry: win_normal_geom.clone(),
                    is_closing: win_closing.clone(),
                    notify_dirty: Some(notify_dirty),
                },
            );
        });
        set_active_gtk_window(win_id);
    }

    // OS file drag-and-drop destination handler (`text/uri-list` / `text/plain`)
    {
        use gtk::prelude::{DragContextExtManual, WidgetExt, WidgetExtManual};
        let targets = [
            gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::OTHER_APP, 0),
            gtk::TargetEntry::new("text/plain", gtk::TargetFlags::OTHER_APP, 1),
        ];
        drawing_area.drag_dest_set(
            gtk::DestDefaults::DROP,
            &targets,
            gtk::gdk::DragAction::COPY | gtk::gdk::DragAction::MOVE,
        );
        let on_event_drag_over = on_event_rc.clone();
        drawing_area.connect_drag_motion(move |widget, context, x, y, time| {
            context.drag_status(gtk::gdk::DragAction::COPY, time);
            let hover_ev = crate::events::PlatformEvent::FileDragOver {
                x: x as f32,
                y: y as f32,
            };
            let mut redraw = false;
            if let Ok(mut cb) = on_event_drag_over.try_borrow_mut() {
                if (*cb)(&hover_ev) {
                    redraw = true;
                }
            }
            if redraw {
                widget.queue_draw();
            }
            true
        });
        let on_event_drag_leave = on_event_rc.clone();
        drawing_area.connect_drag_leave(move |widget, _context, _time| {
            let leave_ev = crate::events::PlatformEvent::FileDragLeave;
            let mut redraw = false;
            if let Ok(mut cb) = on_event_drag_leave.try_borrow_mut() {
                if (*cb)(&leave_ev) {
                    redraw = true;
                }
            }
            if redraw {
                widget.queue_draw();
            }
        });
        let on_event_drop = on_event_rc.clone();
        drawing_area.connect_drag_data_received(
            move |widget, context, x, y, selection_data, _info, time| {
                let mut paths = Vec::new();
                for uri in selection_data.uris() {
                    if let Some(p) = crate::events::decode_file_uri_to_path(uri.as_str()) {
                        paths.push(p);
                    }
                }
                if paths.is_empty() {
                    if let Some(text) = selection_data.text() {
                        paths = crate::events::parse_dropped_uri_list_to_paths(text.as_str());
                    }
                }
                if !paths.is_empty() {
                    let move_ev = crate::events::PlatformEvent::MouseMove {
                        x: x as f32,
                        y: y as f32,
                    };
                    let drop_ev = crate::events::PlatformEvent::FileDrop(paths);
                    let mut redraw = false;
                    if let Ok(mut cb) = on_event_drop.try_borrow_mut() {
                        if (*cb)(&move_ev) {
                            redraw = true;
                        }
                        if (*cb)(&drop_ev) {
                            redraw = true;
                        }
                    }
                    if redraw {
                        widget.queue_draw();
                    }
                    context.drag_finish(true, false, time);
                } else {
                    context.drag_finish(false, false, time);
                }
            },
        );
    }

    // Mouse button click handler
    let frameless_resizable = config.supports_frameless_resize();
    let window_for_resize = window.clone();
    let active_gtk_buttons = std::rc::Rc::new(std::cell::Cell::new(0u8));

    let on_event_grab_broken = on_event_rc.clone();
    let active_btns_grab_broken = active_gtk_buttons.clone();
    drawing_area.connect_grab_broken_event(move |widget, _event| {
        use gtk::prelude::WidgetExt;
        DRAG_STATE.with(|d| d.set(None));
        active_btns_grab_broken.set(0);
        if let Ok(mut cb) = on_event_grab_broken.try_borrow_mut() {
            if cb(&crate::events::PlatformEvent::PointerCancel) {
                widget.queue_draw();
            }
        }
        gtk::glib::Propagation::Proceed
    });

    let on_event_mouse = on_event_rc.clone();
    let active_btns_press = active_gtk_buttons.clone();
    let win_maximized_press = win_maximized.clone();
    let win_fullscreen_press = win_fullscreen.clone();
    drawing_area.connect_button_press_event(move |widget, event| {
        use gtk::prelude::GtkWindowExt;
        use gtk::prelude::WidgetExt;
        let (x, y) = event.position();
        let (root_x, root_y) = event.root();

        if frameless_resizable
            && !win_maximized_press.get()
            && !win_fullscreen_press.get()
            && event.button() == 1
            && event.event_type() == gtk::gdk::EventType::ButtonPress
        {
            let alloc = widget.allocation();
            if let Some((edge, _)) = frameless_resize_edge(x, y, alloc.width(), alloc.height()) {
                window_for_resize.begin_resize_drag(
                    edge,
                    1,
                    root_x as i32,
                    root_y as i32,
                    event.time(),
                );
                return gtk::glib::Propagation::Stop;
            }
        }

        LAST_PRESS.with(|p| p.set((root_x, root_y, event.button(), event.time())));

        let state = event.state();
        let modifiers = crate::events::Modifiers {
            shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gtk::gdk::ModifierType::MOD1_MASK),
            meta: state.contains(gtk::gdk::ModifierType::META_MASK)
                || state.contains(gtk::gdk::ModifierType::SUPER_MASK),
        };
        CURRENT_MODIFIERS.with(|m| m.set(modifiers));

        let btn = match event.button() {
            1 => crate::events::MouseButton::Left,
            2 => crate::events::MouseButton::Middle,
            3 => crate::events::MouseButton::Right,
            b => crate::events::MouseButton::Other(b as u16),
        };

        let plat_event = match event.event_type() {
            gtk::gdk::EventType::DoubleButtonPress => crate::events::PlatformEvent::DoubleClick {
                button: btn,
                x: x as f32,
                y: y as f32,
            },
            gtk::gdk::EventType::TripleButtonPress => return gtk::glib::Propagation::Proceed,
            _ => {
                let bit = match event.button() {
                    1 => 1u8,
                    2 => 2u8,
                    3 => 4u8,
                    _ => 0u8,
                };
                active_btns_press.set(active_btns_press.get() | bit);
                crate::events::PlatformEvent::MouseDown {
                    button: btn,
                    x: x as f32,
                    y: y as f32,
                }
            }
        };

        if (on_event_mouse.borrow_mut())(&plat_event) {
            queue_draw_with_pending_damage(widget);
        }

        gtk::glib::Propagation::Proceed
    });

    // Mouse button release handler
    let on_event_release = on_event_rc.clone();
    let active_btns_release = active_gtk_buttons.clone();
    drawing_area.connect_button_release_event(move |widget, event| {
        // Clear manual window drag state upon mouse release
        DRAG_STATE.with(|d| d.set(None));
        let bit = match event.button() {
            1 => 1u8,
            2 => 2u8,
            3 => 4u8,
            _ => 0u8,
        };
        active_btns_release.set(active_btns_release.get() & !bit);

        let (x, y) = event.position();
        let state = event.state();
        let modifiers = crate::events::Modifiers {
            shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gtk::gdk::ModifierType::MOD1_MASK),
            meta: state.contains(gtk::gdk::ModifierType::META_MASK)
                || state.contains(gtk::gdk::ModifierType::SUPER_MASK),
        };
        CURRENT_MODIFIERS.with(|m| m.set(modifiers));

        let btn = match event.button() {
            1 => crate::events::MouseButton::Left,
            2 => crate::events::MouseButton::Middle,
            3 => crate::events::MouseButton::Right,
            b => crate::events::MouseButton::Other(b as u16),
        };

        let plat_event = crate::events::PlatformEvent::MouseUp {
            button: btn,
            x: x as f32,
            y: y as f32,
        };

        if (on_event_release.borrow_mut())(&plat_event) {
            queue_draw_with_pending_damage(widget);
        }

        gtk::glib::Propagation::Proceed
    });

    // Pointer motion handler
    let on_event_motion = on_event_rc.clone();
    let active_btns_motion = active_gtk_buttons.clone();
    let win_maximized_motion = win_maximized.clone();
    let win_fullscreen_motion = win_fullscreen.clone();
    drawing_area.connect_motion_notify_event(move |widget, event| {
        use gtk::prelude::WidgetExt;
        let (x, y) = event.position();
        let (root_x, root_y) = event.root();

        let state = event.state();
        let modifiers = crate::events::Modifiers {
            shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gtk::gdk::ModifierType::MOD1_MASK),
            meta: state.contains(gtk::gdk::ModifierType::META_MASK)
                || state.contains(gtk::gdk::ModifierType::SUPER_MASK),
        };
        CURRENT_MODIFIERS.with(|m| m.set(modifiers));

        // If the window manager or an external popup swallowed a button-release event,
        // synthesize the missed MouseUp before dispatching MouseMove so drags never stick.
        let held = active_btns_motion.get();
        if held != 0 && !IS_CLOSING.with(|c| c.get()) {
            let mut released_mask = 0u8;
            let mut synth_buttons = [None; 3];
            let mut synth_count = 0usize;
            if (held & 1) != 0 && !state.contains(gtk::gdk::ModifierType::BUTTON1_MASK) {
                released_mask |= 1;
                synth_buttons[synth_count] = Some(crate::events::MouseButton::Left);
                synth_count += 1;
            }
            if (held & 2) != 0 && !state.contains(gtk::gdk::ModifierType::BUTTON2_MASK) {
                released_mask |= 2;
                synth_buttons[synth_count] = Some(crate::events::MouseButton::Middle);
                synth_count += 1;
            }
            if (held & 4) != 0 && !state.contains(gtk::gdk::ModifierType::BUTTON3_MASK) {
                released_mask |= 4;
                synth_buttons[synth_count] = Some(crate::events::MouseButton::Right);
                synth_count += 1;
            }
            if released_mask != 0 {
                active_btns_motion.set(held & !released_mask);
                for btn in synth_buttons.into_iter().take(synth_count).flatten() {
                    let up_event = crate::events::PlatformEvent::MouseUp {
                        button: btn,
                        x: x as f32,
                        y: y as f32,
                    };
                    if (on_event_motion.borrow_mut())(&up_event) {
                        queue_draw_with_pending_damage(widget);
                    }
                }
            }
        }

        // If manual window drag fallback is active, update window position only while left button is held
        if let Some((next_x, next_y)) = step_window_drag_motion(
            state.contains(gtk::gdk::ModifierType::BUTTON1_MASK),
            IS_WINDOW_DOCKED.with(|d| d.get()),
            root_x,
            root_y,
        ) {
            CURRENT_GTK_WINDOW.with(|w| {
                use gtk::prelude::*;
                if let Some(win) = w.borrow().as_ref() {
                    win.move_(next_x, next_y);
                }
            });
        }

        if IS_CLOSING.with(|c| c.get()) {
            return gtk::glib::Propagation::Proceed;
        }

        let is_synthetic_warp = PENDING_CURSOR_WARP.with(|w| {
            if let Some((wx, wy)) = w.get() {
                if (x - wx).abs() <= 2.5 && (y - wy).abs() <= 2.5 {
                    w.set(None);
                    return true;
                }
            }
            false
        });
        if is_synthetic_warp {
            return gtk::glib::Propagation::Proceed;
        }

        let plat_event = crate::events::PlatformEvent::MouseMove {
            x: x as f32,
            y: y as f32,
        };

        if (on_event_motion.borrow_mut())(&plat_event) {
            queue_draw_with_pending_damage(widget);
        }

        if frameless_resizable && !win_maximized_motion.get() && !win_fullscreen_motion.get() {
            let alloc = widget.allocation();
            if let Some((_, cursor)) = frameless_resize_edge(x, y, alloc.width(), alloc.height()) {
                gtk_set_cursor(cursor);
            }
        }

        gtk::glib::Propagation::Proceed
    });

    let on_event_leave = on_event_rc.clone();
    drawing_area.connect_leave_notify_event(move |widget, event| {
        if event.mode() != gtk::gdk::CrossingMode::Normal {
            return gtk::glib::Propagation::Proceed;
        }
        let plat_event = crate::events::PlatformEvent::CursorLeft;
        if (on_event_leave.borrow_mut())(&plat_event) {
            queue_draw_with_pending_damage(widget);
        }
        gtk::glib::Propagation::Proceed
    });

    let on_event_enter = on_event_rc.clone();
    drawing_area.connect_enter_notify_event(move |widget, _event| {
        let plat_event = crate::events::PlatformEvent::CursorEntered;
        if (on_event_enter.borrow_mut())(&plat_event) {
            widget.queue_draw();
        }
        gtk::glib::Propagation::Proceed
    });

    let on_event_scroll = on_event_rc.clone();
    let last_smooth_scroll_time = std::cell::Cell::new(None::<u32>);
    let last_hires_mouse_time = std::cell::Cell::new(None::<std::time::Instant>);
    drawing_area.connect_scroll_event(move |widget, event| {
        use gtk::gdk::prelude::DeviceExt;
        if IS_CLOSING.with(|c| c.get()) {
            return gtk::glib::Propagation::Proceed;
        }
        let state = event.state();
        let modifiers = crate::events::Modifiers {
            shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gtk::gdk::ModifierType::MOD1_MASK),
            meta: state.contains(gtk::gdk::ModifierType::META_MASK)
                || state.contains(gtk::gdk::ModifierType::SUPER_MASK),
        };
        CURRENT_MODIFIERS.with(|m| m.set(modifiers));

        let smooth_deltas = event.scroll_deltas();
        let direction = event.direction();
        let is_smooth = smooth_deltas.is_some() || direction == gtk::gdk::ScrollDirection::Smooth;
        let mut last_smooth = last_smooth_scroll_time.get();
        let dedup_skip =
            should_dedup_discrete_scroll_event(&mut last_smooth, is_smooth, event.time());
        last_smooth_scroll_time.set(last_smooth);
        if dedup_skip {
            return gtk::glib::Propagation::Proceed;
        }

        let is_continuous_device = event
            .source_device()
            .or_else(|| event.device())
            .is_some_and(|d| {
                matches!(
                    d.source(),
                    gtk::gdk::InputSource::Touchpad
                        | gtk::gdk::InputSource::Touchscreen
                        | gtk::gdk::InputSource::Trackpoint
                )
            });
        let now = std::time::Instant::now();
        let recent_hires = last_hires_mouse_time
            .get()
            .is_some_and(|t| now.duration_since(t) <= std::time::Duration::from_millis(150));
        let Some((dx, dy, is_continuous, is_hires_sample)) = classify_gtk_scroll_event(
            smooth_deltas,
            direction,
            event.is_stop(),
            is_continuous_device,
            recent_hires,
        ) else {
            return gtk::glib::Propagation::Proceed;
        };
        if is_hires_sample {
            last_hires_mouse_time.set(Some(now));
        }

        // Pass scroll pointer coordinates and device continuity directly without firing a
        // synthetic PlatformEvent::MouseMove (avoids mid-scroll hover recalculation & cursor stalls).
        let (x, y) = event.position();
        LAST_SCROLL_POINTER_POS.with(|p| p.set(Some((x as f32, y as f32))));
        LAST_SCROLL_IS_CONTINUOUS.with(|c| c.set(is_continuous));

        let scroll_ev = crate::events::PlatformEvent::Scroll {
            delta_x: dx,
            delta_y: dy,
            is_momentum: false,
        };

        let redraw = (on_event_scroll.borrow_mut())(&scroll_ev);
        LAST_SCROLL_POINTER_POS.with(|p| p.set(None));
        LAST_SCROLL_IS_CONTINUOUS.with(|c| c.set(false));
        if redraw {
            widget.queue_draw();
        }

        gtk::glib::Propagation::Proceed
    });

    // Connect IME signals (preedit-changed, commit, retrieve-surrounding, delete-surrounding)
    let on_event_preedit = on_event_rc.clone();
    let da_preedit = drawing_area.clone();
    let ime_composing_preedit = ime_composing.clone();
    let ime_had_preedit_preedit = ime_had_preedit.clone();
    im_context.connect_preedit_changed(move |ctx| {
        use gtk::prelude::*;
        let (text, _attrs, cursor_pos) = ctx.preedit_string();
        let text_str = text.to_string();
        ime_composing_preedit.set(!text_str.is_empty());
        if !text_str.is_empty() {
            ime_had_preedit_preedit.set(true);
        }
        let cursor = if cursor_pos >= 0 {
            Some((cursor_pos as usize, cursor_pos as usize))
        } else {
            None
        };
        let plat_event = crate::events::PlatformEvent::ImePreedit {
            text: text_str,
            cursor,
        };
        if (on_event_preedit.borrow_mut())(&plat_event) {
            da_preedit.queue_draw();
        }
    });

    let on_event_commit = on_event_rc.clone();
    let da_commit = drawing_area.clone();
    let ime_composing_commit = ime_composing.clone();
    let ime_had_preedit_commit = ime_had_preedit.clone();
    im_context.connect_commit(move |_ctx, text| {
        ime_composing_commit.set(false);
        // `GtkIMContextSimple` commits every plain printable key through this signal right
        // after the physical `KeyDown`. A single-character commit with no preceding preedit
        // is a plain typed character, so it is delivered as `ReceivedCharacter` (which the
        // runtime de-duplicates against the consumed `KeyDown`) instead of a composed
        // `ImeCommit`, which would otherwise type every key twice in focusable widgets.
        let had_preedit = ime_had_preedit_commit.replace(false);
        let mut chars = text.chars();
        let plat_event = match (chars.next(), chars.next()) {
            (Some(ch), None) if !had_preedit && !ch.is_control() => {
                crate::events::PlatformEvent::ReceivedCharacter(ch)
            }
            _ => crate::events::PlatformEvent::ImeCommit(text.to_string()),
        };
        if (on_event_commit.borrow_mut())(&plat_event) {
            da_commit.queue_draw();
        }
    });

    im_context.connect_retrieve_surrounding(move |ctx| {
        use gtk::prelude::*;
        let (text, cursor) = IME_SURROUNDING_TEXT.with(|st| st.borrow().clone());
        ctx.set_surrounding(&text, cursor);
        true
    });

    let on_event_del = on_event_rc.clone();
    let da_del = drawing_area.clone();
    im_context.connect_delete_surrounding(move |_ctx, offset, n_chars| {
        let plat_event = crate::events::PlatformEvent::ImeDeleteSurrounding {
            offset,
            n_chars: n_chars as u32,
        };
        if (on_event_del.borrow_mut())(&plat_event) {
            da_del.queue_draw();
        }
        true
    });

    // Keyboard handlers on Window: always emit physical KeyDown/KeyUp for printable keys
    // (unless an active multi-keystroke IME preedit composition consumes the navigation key),
    // and only suppress fallback ReceivedCharacter when IMMulticontext already committed text.
    let im_key_press = im_context.clone();
    let ime_composing_press = ime_composing.clone();
    let on_event_key = on_event_rc.clone();
    let da_key = drawing_area.clone();
    window.connect_key_press_event(move |_widget, event| {
        use gtk::prelude::*;

        struct PhysicalKeyEventGuard(u64, Option<char>);
        impl Drop for PhysicalKeyEventGuard {
            fn drop(&mut self) {
                ACTIVE_PHYSICAL_KEY_EVENT_ID.with(|c| c.set(self.0));
                ACTIVE_PHYSICAL_KEY_CHAR.with(|c| c.set(self.1));
            }
        }
        let prev_phys_id = ACTIVE_PHYSICAL_KEY_EVENT_ID.with(|c| c.get());
        let prev_phys_char = ACTIVE_PHYSICAL_KEY_CHAR.with(|c| c.get());
        let phys_id = NEXT_PHYSICAL_KEY_EVENT_ID.with(|n| {
            let id = n.get().max(1);
            n.set(id.wrapping_add(1).max(1));
            id
        });
        let keyval = event.keyval();
        let phys_char = keyval.to_unicode().filter(|c| !c.is_control());
        ACTIVE_PHYSICAL_KEY_EVENT_ID.with(|c| c.set(phys_id));
        ACTIVE_PHYSICAL_KEY_CHAR.with(|c| c.set(phys_char));
        let _phys_guard = PhysicalKeyEventGuard(prev_phys_id, prev_phys_char);

        let state = event.state();
        let modifiers = crate::events::Modifiers {
            shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gtk::gdk::ModifierType::MOD1_MASK),
            meta: state.contains(gtk::gdk::ModifierType::META_MASK)
                || state.contains(gtk::gdk::ModifierType::SUPER_MASK),
        };
        CURRENT_MODIFIERS.with(|m| m.set(modifiers));

        if ime_composing_press.get() && im_key_press.filter_keypress(event) {
            return gtk::glib::Propagation::Stop;
        }

        let key_name = keyval.name().unwrap_or_default();
        let key_code = resolve_gtk_keycode(key_name.as_str(), event.hardware_keycode());

        let mut redraw = false;

        let plat_event = crate::events::PlatformEvent::KeyDown {
            key: key_code,
            modifiers,
        };

        if (on_event_key.borrow_mut())(&plat_event) {
            redraw = true;
        }

        let command_chord = modifiers.ctrl || modifiers.alt || modifiers.meta;
        let ime_handled = if command_chord && !ime_composing_press.get() {
            false
        } else {
            im_key_press.filter_keypress(event)
        };

        // If printable character and not handled by IME or Ctrl/Alt/Meta command, emit ReceivedCharacter
        if !ime_handled && !modifiers.ctrl && !modifiers.alt && !modifiers.meta {
            if let Some(ch) = keyval.to_unicode() {
                if !ch.is_control() {
                    let char_event = crate::events::PlatformEvent::ReceivedCharacter(ch);
                    if (on_event_key.borrow_mut())(&char_event) {
                        redraw = true;
                    }
                }
            }
        }

        if redraw {
            da_key.queue_draw();
        }

        if ime_handled || redraw {
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });

    let im_key_release = im_context.clone();
    let ime_composing_release = ime_composing;
    let on_event_key_up = on_event_rc.clone();
    let da_key_up = drawing_area.clone();
    window.connect_key_release_event(move |_widget, event| {
        use gtk::prelude::*;

        let state = event.state();
        let modifiers = crate::events::Modifiers {
            shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gtk::gdk::ModifierType::MOD1_MASK),
            meta: state.contains(gtk::gdk::ModifierType::META_MASK)
                || state.contains(gtk::gdk::ModifierType::SUPER_MASK),
        };
        CURRENT_MODIFIERS.with(|m| m.set(modifiers));

        let was_composing = ime_composing_release.get();
        let ime_handled = im_key_release.filter_keypress(event);
        if was_composing && ime_handled {
            return gtk::glib::Propagation::Stop;
        }

        let keyval = event.keyval();
        let key_name = keyval.name().unwrap_or_default();
        let key_code = resolve_gtk_keycode(key_name.as_str(), event.hardware_keycode());

        let plat_event = crate::events::PlatformEvent::KeyUp {
            key: key_code,
            modifiers,
        };

        if (on_event_key_up.borrow_mut())(&plat_event) {
            da_key_up.queue_draw();
        }

        gtk::glib::Propagation::Proceed
    });

    // Maximize & fullscreen state tracking so the UI can swap its affordance and disable
    // frameless edge resizing while maximized or fullscreen.
    let on_event_state = on_event_rc.clone();
    let da_state = drawing_area.clone();
    let win_maximized_state = win_maximized.clone();
    let win_fullscreen_state = win_fullscreen.clone();
    window.connect_window_state_event(move |_widget, event| {
        let new_state = event.new_window_state();
        let changed_mask = event.changed_mask();
        if changed_mask.contains(gtk::gdk::WindowState::FULLSCREEN) {
            win_fullscreen_state.set(new_state.contains(gtk::gdk::WindowState::FULLSCREEN));
        }
        let maximized = new_state.contains(gtk::gdk::WindowState::MAXIMIZED);
        let changed = changed_mask.contains(gtk::gdk::WindowState::MAXIMIZED);
        if changed {
            win_maximized_state.set(maximized);
            if is_primary {
                IS_MAXIMIZED_TRACKER.with(|t| t.set(maximized));
            }
            if let Ok(mut cb) = on_event_state.try_borrow_mut() {
                let _ = cb(&crate::events::PlatformEvent::WindowMaximized(maximized));
            }
            da_state.queue_draw();
        }
        gtk::glib::Propagation::Proceed
    });

    let on_event_focus_in = on_event_rc.clone();
    let da_focus_in = drawing_area.clone();
    window.connect_focus_in_event(move |_widget, _event| {
        if let Ok(mut cb) = on_event_focus_in.try_borrow_mut() {
            if cb(&crate::events::PlatformEvent::WindowFocused(true)) {
                da_focus_in.queue_draw();
            }
        }
        gtk::glib::Propagation::Proceed
    });

    let on_event_focus_out = on_event_rc.clone();
    let da_focus_out = drawing_area.clone();
    let active_btns_focus_out = active_gtk_buttons.clone();
    window.connect_focus_out_event(move |_widget, _event| {
        active_btns_focus_out.set(0);
        if let Ok(mut cb) = on_event_focus_out.try_borrow_mut() {
            if cb(&crate::events::PlatformEvent::WindowFocused(false)) {
                da_focus_out.queue_draw();
            }
        }
        gtk::glib::Propagation::Proceed
    });

    if let Some(anchor) = effective_anchor {
        if anchor.is_sticky_dock() {
            window.connect_realize(move |win| {
                snap_window_to_anchor(win, anchor, win_w, win_h);
            });
            window.connect_map_event(move |win, _event| {
                snap_window_to_anchor(win, anchor, win_w, win_h);
                gtk::glib::Propagation::Proceed
            });
            window.connect_size_allocate(move |win, alloc| {
                if let Some((wx, wy, ww, wh)) = query_primary_workarea() {
                    let aw = if alloc.width() > 0 {
                        alloc.width()
                    } else {
                        win_w
                    };
                    let ah = if alloc.height() > 0 {
                        alloc.height()
                    } else {
                        win_h
                    };
                    let (tx, ty) = anchor.compute_position(wx, wy, ww, wh, aw, ah);
                    if win.position() != (tx, ty) {
                        win.move_(tx, ty);
                    }
                }
            });
            window.connect_configure_event(move |win, event| {
                if let Some((wx, wy, ww, wh)) = query_primary_workarea() {
                    let (ew, eh) = event.size();
                    let cw = if ew > 0 { ew as i32 } else { win_w };
                    let ch = if eh > 0 { eh as i32 } else { win_h };
                    let (tx, ty) = anchor.compute_position(wx, wy, ww, wh, cw, ch);
                    if event.position() != (tx, ty) {
                        win.move_(tx, ty);
                    }
                }
                false
            });
        }
    }

    let on_close_cell: std::rc::Rc<std::cell::RefCell<Option<Box<dyn FnOnce()>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(on_close));

    // Per-window teardown. Runs once per window (delete-event followed by destroy). The GTK
    // main loop and the shared GPU/session state are only torn down when the LAST window closes.
    let finalize_close = {
        let win_closing = win_closing.clone();
        let on_close_cell = on_close_cell.clone();
        let finalized = std::rc::Rc::new(std::cell::Cell::new(false));
        move || {
            // `win_closing` may already be set by `gtk_close_window` to quiesce the tick
            // scheduler, so teardown is guarded by its own flag.
            if finalized.replace(true) {
                return;
            }
            win_closing.set(true);
            let removed = WINDOW_REGISTRY.with(|r| r.borrow_mut().remove(&win_id));
            drop(removed);
            let remaining: Vec<crate::window::WindowId> =
                WINDOW_REGISTRY.with(|r| r.borrow().keys().copied().collect());
            ACTIVE_WINDOW_ID.with(|a| {
                if a.get() == Some(win_id) {
                    a.set(remaining.iter().copied().min());
                }
            });
            if is_primary {
                let _old_cb = EVENT_DISPATCH_CALLBACK
                    .try_with(|cb| cb.try_borrow_mut().ok().and_then(|mut g| g.take()));
                let _old_da = DRAWING_AREA_HANDLE
                    .try_with(|da| da.try_borrow_mut().ok().and_then(|mut g| g.take()));
            }
            let cb = on_close_cell.borrow_mut().take();
            if let Some(cb) = cb {
                cb();
            }
            if remaining.is_empty() {
                clear_gtk_session_tls();
                gtk::main_quit();
            }
        }
    };

    let finalize_delete = finalize_close.clone();
    window.connect_delete_event(move |_, _| {
        finalize_delete();
        gtk::glib::Propagation::Proceed
    });

    window.connect_destroy(move |_| {
        finalize_close();
    });

    window.add(&drawing_area);
    window.show_all();
    if let Some(anchor) = effective_anchor {
        if anchor.is_sticky_dock() {
            snap_window_to_anchor(&window, anchor, win_w, win_h);
        }
    }
    drawing_area.grab_focus();
    if is_primary {
        gtk_set_cursor(crate::window::CursorIcon::Default);
    }

    // Single unified wakeup scheduler: arms one timer for the minimum of any
    // active animation, caret blink, JS/native timer, or periodic on_frame hook.
    // When nothing is pending (next_wakeup returns None), no timer is armed.
    arm_next_tick(
        drawing_area.clone(),
        inner_weak,
        next_wakeup_rc,
        tick_gen,
        armed_deadline,
        win_closing,
    );

    Ok(())
}
