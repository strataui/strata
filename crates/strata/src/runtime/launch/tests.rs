use super::{compute_next_wakeup, should_log_slow_frame};
use std::time::Duration;
use strata_dom::{mark_dirty, reactive::take_dirty_signals, reset_component_hooks, Signal};
use strata_macro::rsx;

#[test]
fn compute_next_wakeup_wakes_immediately_on_dirty_signals_and_mark_dirty() {
    reset_component_hooks();
    let _ = take_dirty_signals();

    let sig = Signal::new(0i32);
    let rt = crate::AppRuntime::from_root(
        || {
            let v = sig.get();
            rsx! { <div>{format!("{v}")}</div> }
        },
        200.0,
        100.0,
        1.0,
    );

    let _ = take_dirty_signals();
    assert_eq!(
        compute_next_wakeup(&rt, None, false),
        None,
        "idle runtime without dirty signals or timers should not schedule wakeup"
    );

    // Programmatic signal mutation must request an immediate wakeup even with a future frame deadline.
    sig.set(42);
    assert_eq!(
        compute_next_wakeup(&rt, Some(Duration::from_secs(5)), false),
        Some(Duration::ZERO),
        "Signal::set must override future idle/frame deadlines with Duration::ZERO"
    );

    assert!(take_dirty_signals());
    assert_eq!(compute_next_wakeup(&rt, None, false), None);

    // Explicit mark_dirty() must also request immediate wakeup.
    mark_dirty();
    assert_eq!(compute_next_wakeup(&rt, None, false), Some(Duration::ZERO));
    let _ = take_dirty_signals();
}

#[test]
fn slow_frame_gate_ignores_healthy_vsync_vblank_wait_and_flags_real_spikes() {
    let target_144hz = 1000.0 / 144.0; // ~6.944 ms
                                       // Healthy 144 Hz Fifo VSync frame: present blocks ~6.7 ms waiting for VBlank.
    assert!(
        !should_log_slow_frame(6.94, 0.22, 6.72, target_144hz, true),
        "Healthy 144 Hz Fifo frame must not emit slow_frame warning"
    );
    // Healthy 60 Hz Fifo VSync frame: present blocks ~16.2 ms waiting for VBlank.
    let target_60hz = 1000.0 / 60.0;
    assert!(
        !should_log_slow_frame(16.67, 0.40, 16.27, target_60hz, true),
        "Healthy 60 Hz Fifo frame must not emit slow_frame warning"
    );
    // Genuine CPU spike on VSync frame must still be flagged.
    assert!(
        should_log_slow_frame(6.94, 4.10, 2.84, target_144hz, true),
        "Slow inner CPU frame must still be flagged under VSync"
    );
    // Dropped VSync frame (> 1.5x refresh period) must still be flagged.
    assert!(
        should_log_slow_frame(13.9, 0.25, 6.8, target_144hz, true),
        "Dropped VSync frame (>1.5x target) must be flagged"
    );
    // Non-blocking Immediate/Mailbox present stall (> 5 ms) must still be flagged.
    assert!(
        should_log_slow_frame(6.94, 0.25, 6.2, target_144hz, false),
        "Blocking present stall under uncapped mode must be flagged"
    );
}

#[test]
fn compute_next_wakeup_scroll_rides_armed_vsync_and_wakes_immediately_when_idle() {
    reset_component_hooks();
    let _ = take_dirty_signals();

    let mut rt = crate::AppRuntime::new(
        rsx! {
            <div id="sc" class="flex flex-col w-[300px] h-[200px] overflow-y-auto">
                <div class="h-[1000px] w-full shrink-0" />
            </div>
        },
        300.0,
        200.0,
        1.0,
    );
    let _ = take_dirty_signals();
    assert_eq!(compute_next_wakeup(&rt, None, false), None);

    let refresh = super::primary_refresh_interval();
    let (_, queued) = rt.dispatch_scroll_input(50.0, 50.0, 0.0, 64.0, false, true, refresh);
    assert!(queued);
    assert!(rt.has_pending_scroll_frame());

    // When window is idle (no armed on_frame), request immediate next-idle Frame 1.
    assert_eq!(
        compute_next_wakeup(&rt, None, false),
        Some(Duration::ZERO),
        "Idle window must wake immediately on next idle pass to coalesce and paint Frame 1"
    );

    // When a slow timer (500 ms) is armed, scroll must still wake immediately.
    assert_eq!(
        compute_next_wakeup(&rt, Some(Duration::from_millis(500)), false),
        Some(Duration::ZERO),
        "Slow background frame hook must not delay scroll Frame 1"
    );

    // When a VSync-paced on_frame tick is ALREADY armed within 1 refresh period (e.g. 2 ms away),
    // ride that exact VSync tick instead of waking off-phase at Duration::ZERO!
    let armed_in = Duration::from_millis(2).min(refresh);
    assert_eq!(
        compute_next_wakeup(&rt, Some(armed_in), false),
        Some(armed_in),
        "Active VSync-paced on_frame tick must be ridden without off-phase Duration::ZERO collision"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn high_freq_mouse_move_burst_coalesces_canvas2d_dirty_to_single_animation_tick() {
    use std::cell::Cell;
    use std::rc::Rc;

    reset_component_hooks();
    let _ = take_dirty_signals();
    let _ = strata_dom::take_canvas2d_dirty();

    let render_count = Rc::new(Cell::new(0usize));
    let paint_count = Rc::new(Cell::new(0usize));
    let move_count = Rc::new(Cell::new(0usize));

    let render_count_view = render_count.clone();
    let paint_count_view = paint_count.clone();
    let move_count_view = move_count.clone();

    let config = super::WindowConfig {
        width: 400,
        height: 300,
        ..Default::default()
    };

    let mut handlers = super::build_gtk_window_handlers(
        move || {
            render_count_view.set(render_count_view.get() + 1);
            let paint_cb = paint_count_view.clone();
            let move_cb = move_count_view.clone();
            let paint_handle = strata_render::canvas2d::Canvas2DPaintCallback::new(Rc::new(
                move |ctx: &mut strata_render::Canvas2DContext, w, h| {
                    paint_cb.set(paint_cb.get() + 1);
                    ctx.fill_rect(0.0, 0.0, w, h);
                },
            ));
            let canvas_payload: std::sync::Arc<dyn std::any::Any + Send + Sync> = paint_handle;
            let canvas_node = strata_dom::NodeBlueprint::element(
                strata_dom::Tag::Canvas,
                vec!["w-[400px] h-[300px]".to_string()],
                vec![
                    strata_dom::Attribute::scene_payload_arc(canvas_payload),
                    strata_dom::Attribute::EventListener {
                        event: strata_dom::EventType::MouseMove,
                        handler: Rc::new(move |_| {
                            move_cb.set(move_cb.get() + 1);
                            strata_dom::mark_canvas2d_dirty();
                        }),
                    },
                ],
                Vec::new(),
            );
            let root = strata_dom::NodeBlueprint::element(
                strata_dom::Tag::Div,
                vec!["w-[400px] h-[300px]".to_string()],
                Vec::new(),
                vec![canvas_node],
            );
            strata_dom::View::new(root)
        },
        &config,
        |_ev, _rt| false,
        None,
        false,
    );

    assert_eq!(render_count.get(), 1, "Initial mount must render once");
    let initial_paints = paint_count.get();

    // Burst 250 high-polling-rate MouseMove events between two AnimationTicks.
    let mut sync_redraws = 0usize;
    for i in 0..250 {
        let ev = strata_platform::PlatformEvent::MouseMove {
            x: 20.0 + (i % 300) as f32,
            y: 20.0 + (i % 200) as f32,
        };
        if (handlers.on_event)(&ev) {
            sync_redraws += 1;
        }
    }

    assert_eq!(move_count.get(), 250, "All 250 MouseMove handlers must execute");
    assert_eq!(
        sync_redraws, 0,
        "MouseMove burst must produce 0 synchronous off-VSync repaints"
    );
    assert_eq!(
        render_count.get(),
        1,
        "Canvas2D MouseMove burst must not trigger DOM rebuilds"
    );
    assert_eq!(
        paint_count.get(),
        initial_paints,
        "Canvas2D paint callback must not run off-VSync during MouseMove burst"
    );
    assert_eq!(
        (handlers.next_wakeup)(),
        Some(Duration::ZERO),
        "Idle window must schedule next AnimationTick to drain coalesced Canvas2D dirty state"
    );

    // Next AnimationTick must drain the burst in exactly 1 coalesced RepaintCanvas2D.
    let tick_redraw = (handlers.on_event)(&strata_platform::PlatformEvent::AnimationTick);
    assert!(tick_redraw, "AnimationTick must present the coalesced Canvas2D frame");
    assert_eq!(
        render_count.get(),
        1,
        "Coalesced Canvas2D AnimationTick must still avoid full DOM rebuild"
    );
    assert_eq!(
        paint_count.get(),
        initial_paints + 1,
        "AnimationTick must invoke Canvas2D paint callback exactly once for the 250-event burst"
    );
    assert_eq!(
        (handlers.next_wakeup)(),
        None,
        "Window must return to idle after draining coalesced Canvas2D tick"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn high_freq_mouse_move_signal_write_batches_rebuild_to_single_animation_tick() {
    use std::cell::Cell;
    use std::rc::Rc;

    reset_component_hooks();
    let _ = take_dirty_signals();
    let _ = strata_dom::take_canvas2d_dirty();

    let render_count = Rc::new(Cell::new(0usize));
    let last_seen = Rc::new(Cell::new(0i32));
    let counter = Signal::new(0i32);

    let render_count_view = render_count.clone();
    let last_seen_view = last_seen.clone();

    let config = super::WindowConfig {
        width: 300,
        height: 200,
        ..Default::default()
    };

    let mut handlers = super::build_gtk_window_handlers(
        move || {
            let v = counter.get();
            render_count_view.set(render_count_view.get() + 1);
            last_seen_view.set(v);
            let counter_cb = counter.clone();
            rsx! {
                <div
                    class="w-[300px] h-[200px]"
                    onmousemove={move |_| {
                        counter_cb.set(counter_cb.get() + 1);
                    }}
                >
                    <span>{format!("moves={v}")}</span>
                </div>
            }
        },
        &config,
        |_ev, _rt| false,
        None,
        false,
    );

    assert_eq!(render_count.get(), 1);
    assert_eq!(last_seen.get(), 0);

    // Burst 250 MouseMove events that each mutate a Signal.
    let mut sync_redraws = 0usize;
    for i in 0..250 {
        let ev = strata_platform::PlatformEvent::MouseMove {
            x: 10.0 + (i % 200) as f32,
            y: 10.0 + (i % 100) as f32,
        };
        if (handlers.on_event)(&ev) {
            sync_redraws += 1;
        }
    }

    assert_eq!(sync_redraws, 0, "Signal writes inside MouseMove must not redraw off-VSync");
    assert_eq!(
        render_count.get(),
        1,
        "Signal writes inside MouseMove must defer DOM rebuild until AnimationTick"
    );
    assert_eq!(
        (handlers.next_wakeup)(),
        Some(Duration::ZERO),
        "Deferred MouseMove rebuild must arm an AnimationTick"
    );

    // Next AnimationTick commits all 250 signal updates in a single coalesced rebuild.
    let tick_redraw = (handlers.on_event)(&strata_platform::PlatformEvent::AnimationTick);
    assert!(tick_redraw, "AnimationTick must commit the batched rebuild");
    assert_eq!(
        render_count.get(),
        2,
        "250 MouseMove signal writes must batch into exactly 1 DOM rebuild on AnimationTick"
    );
    assert_eq!(
        last_seen.get(),
        250,
        "Batched rebuild must observe the latest signal state (250)"
    );
}
