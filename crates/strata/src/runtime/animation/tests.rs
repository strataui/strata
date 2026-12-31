use super::super::*;
use crate::prelude::*;

#[test]
fn unchanged_update_view_skips_layout_and_tracks_only_animated_nodes() {
    let make_view = || {
        rsx! {
            <div class="flex flex-col w-[400px] h-[300px]">
                <div class="w-[100px] h-[20px]">"Static A"</div>
                <div class="w-[100px] h-[20px]">"Static B"</div>
                <div id="anim-box" class="w-[100px] h-[20px] bg-blue-500 transition-colors duration-150">"Animated"</div>
            </div>
        }
    };

    let mut rt = AppRuntime::new(make_view(), 400.0, 300.0, 1.0);
    rt.compile_display_list();
    assert_eq!(
        rt.base_node_styles.len(),
        1,
        "sync_tree_animations should only retain style clones for transitioning/animated nodes"
    );

    let layouts_before = rt.layout_compute_count();
    rt.update_view(make_view());
    assert_eq!(
        rt.layout_compute_count(),
        layouts_before,
        "unchanged update_view must skip compute_layout_rebuild"
    );
}
