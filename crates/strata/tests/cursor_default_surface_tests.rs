use strata::AppRuntime;
use strata_dom::Event;
use strata_macro::rsx;
use strata_platform::window::CursorIcon;

#[test]
fn default_surface_blocks_ancestor_click_pointer_inference() {
    let view = rsx! {
        <div class="w-[400px] h-[200px] flex flex-col" onclick={|_ev: Event| {}}>
            <div class="w-full h-[100px] cursor-default" />
            <div class="w-full h-[50px]" data-app-region="drag" />
            <button class="w-full h-[50px]" />
        </div>
    };
    let mut runtime = AppRuntime::new(view, 400.0, 200.0, 1.0);
    runtime.tick_frame();
    assert_eq!(runtime.resolved_cursor_at(50.0, 50.0), CursorIcon::Default);
    assert_eq!(runtime.resolved_cursor_at(50.0, 125.0), CursorIcon::Default);
    assert_eq!(runtime.resolved_cursor_at(50.0, 175.0), CursorIcon::Pointer);
}

#[test]
fn dismiss_backdrop_root_does_not_leak_pointer() {
    let view = rsx! {
        <div class="w-[400px] h-[200px] flex flex-col" data-dismiss-backdrop="true" onclick={|_ev: Event| {}}>
            <div class="w-full h-[100px]" />
            <button class="w-full h-[100px]" />
        </div>
    };
    let mut runtime = AppRuntime::new(view, 400.0, 200.0, 1.0);
    runtime.tick_frame();
    assert_eq!(runtime.resolved_cursor_at(50.0, 50.0), CursorIcon::Default);
    assert_eq!(runtime.resolved_cursor_at(50.0, 150.0), CursorIcon::Pointer);
}
