use super::super::*;

impl AppRuntime {
    /// Recomputes `active_scrollbars` in final post-scroll, post-portal coordinates along with
    /// each scrollbar's clipped viewport rect so top-layer `<Portal>` scrollbars render and
    /// hit-test in their translated, clipped coordinates.
    pub(crate) fn rebuild_active_scrollbars(&mut self) {
        self.active_scrollbars.clear();
        let viewport_clip = if self.viewport_width > 0.0 && self.viewport_height > 0.0 {
            Some(strata_layout::Rect::new(
                0.0,
                0.0,
                self.viewport_width,
                self.viewport_height,
            ))
        } else {
            None
        };
        let mut path = Vec::new();
        let identity = strata_primitives::geom::Matrix4x4::identity();
        Self::collect_active_scrollbars_walk(
            &self.root_blueprint,
            &self.layout_root,
            &mut path,
            &[],
            &identity,
            false,
            viewport_clip,
            &self.scroll_offsets,
            &self.scroll_offsets_by_id,
            &self.applied_scroll_offsets,
            &mut self.active_scrollbars,
        );
        self.active_scrollbars.sort_by_key(|b| b.is_top_layer);
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_active_scrollbars_walk(
        blueprint: &NodeBlueprint,
        layout: &LayoutNode,
        current_path: &mut Vec<usize>,
        inherited_steps: &[super::super::hit_test::HitClipStep],
        parent_transform: &strata_primitives::geom::Matrix4x4,
        in_top_layer: bool,
        viewport_clip: Option<strata_layout::Rect>,
        scroll_offsets: &std::collections::HashMap<Vec<usize>, (f32, f32)>,
        scroll_offsets_by_id: &std::collections::HashMap<String, (f32, f32)>,
        applied_scroll_offsets: &std::collections::HashMap<Vec<usize>, (f32, f32)>,
        out: &mut Vec<ActiveScrollbar>,
    ) {
        if current_path.len() >= 256
            || matches!(layout.style.display, strata_style::types::Display::None)
        {
            return;
        }

        let node_in_top_layer = in_top_layer || layout.is_top_layer;
        let eff_inherited = if layout.is_top_layer {
            &[][..]
        } else {
            Self::effective_hit_clip_steps(layout, inherited_steps)
        };
        let base_transform = if layout.is_top_layer {
            strata_primitives::geom::Matrix4x4::identity()
        } else {
            *parent_transform
        };
        let node_transform = Self::apply_node_transform(&base_transform, layout);

        let is_scroll_y = matches!(
            layout.style.overflow_y,
            strata_style::types::Overflow::Auto | strata_style::types::Overflow::Scroll
        );
        let viewport_h = layout.geometry.content_box.height;
        if is_scroll_y && viewport_h > 0.0 {
            let elem_id = match blueprint {
                NodeBlueprint::Element { attributes, .. } => attributes.iter().find_map(|a| {
                    if let strata_dom::Attribute::Property { key, value } = a {
                        if key == "id" {
                            Some(value.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }),
                _ => None,
            };
            let (applied_x, applied_y) = applied_scroll_offsets
                .get(current_path)
                .copied()
                .unwrap_or((0.0, 0.0));
            let (_, content_h, _, max_scroll_y) =
                Self::compute_container_scroll_extents(layout, applied_x, applied_y);

            if max_scroll_y > 0.0 {
                let stored_y = if let Some(ref id) = elem_id {
                    scroll_offsets_by_id
                        .get(id)
                        .copied()
                        .or_else(|| scroll_offsets.get(current_path).copied())
                        .map(|(_, y)| y)
                        .unwrap_or(applied_y)
                } else {
                    scroll_offsets
                        .get(current_path)
                        .copied()
                        .map(|(_, y)| y)
                        .unwrap_or(applied_y)
                };
                let clamped_y = stored_y.clamp(0.0, max_scroll_y);

                let border_box =
                    Self::transform_rect_aabb(&node_transform, layout.geometry.border_box);
                let padding_box =
                    Self::transform_rect_aabb(&node_transform, layout.geometry.padding_box);
                let mut clip_bounds = border_box;
                if let Some(vp) = viewport_clip {
                    clip_bounds = clip_bounds
                        .intersect(vp)
                        .unwrap_or_else(|| strata_layout::Rect::new(0.0, 0.0, 0.0, 0.0));
                }
                for step in eff_inherited {
                    if let Some(c) = step.clip {
                        clip_bounds = clip_bounds
                            .intersect(c)
                            .unwrap_or_else(|| strata_layout::Rect::new(0.0, 0.0, 0.0, 0.0));
                    }
                }

                let track_width = 10.0;
                let inner_track_box = if padding_box.width > 0.0 && padding_box.height > 0.0 {
                    padding_box
                } else {
                    border_box
                };
                let track_x = (inner_track_box.x + inner_track_box.width - track_width)
                    .max(inner_track_box.x);
                let track_y = inner_track_box.y;
                let track_h = inner_track_box.height;
                let track_bounds = strata_layout::Rect::new(track_x, track_y, track_width, track_h);

                let min_thumb = 24.0_f32.min(track_h);
                let thumb_h =
                    ((viewport_h / content_h.max(1.0)) * track_h).clamp(min_thumb, track_h);
                let available_travel = (track_h - thumb_h).max(0.0);
                let thumb_y = if max_scroll_y > 0.0 && available_travel > 0.0 {
                    track_y + (clamped_y / max_scroll_y) * available_travel
                } else {
                    track_y
                };
                let thumb_bounds = strata_layout::Rect::new(track_x, thumb_y, track_width, thumb_h);

                out.push(ActiveScrollbar {
                    bounds: border_box,
                    clip_bounds,
                    border_radius: layout.style.border_radius,
                    is_top_layer: node_in_top_layer,
                    track_bounds,
                    thumb_bounds,
                    scroll_y: clamped_y,
                    max_scroll_y,
                    content_h,
                    is_id: elem_id.is_some(),
                    id: elem_id.unwrap_or_default(),
                    path: current_path.clone(),
                    available_travel,
                });
            }
        }

        let mut next_steps = Vec::with_capacity(eff_inherited.len() + 1);
        next_steps.extend_from_slice(eff_inherited);
        let own_step = Self::hit_clip_step_for(layout);
        if own_step.clip.is_some() || own_step.is_abs_cb || own_step.is_fixed_cb {
            next_steps.push(own_step);
        }

        for (i, child_bp, child_layout) in Self::paired_blueprint_children(blueprint, layout) {
            current_path.push(i);
            Self::collect_active_scrollbars_walk(
                child_bp,
                child_layout,
                current_path,
                &next_steps,
                &node_transform,
                node_in_top_layer,
                viewport_clip,
                scroll_offsets,
                scroll_offsets_by_id,
                applied_scroll_offsets,
                out,
            );
            current_path.pop();
        }
    }

    pub(super) fn canvas_depth_for_path(&self, hp: &[usize]) -> Option<usize> {
        let mut cur_bp = &self.root_blueprint;
        let mut deepest = None;
        if matches!(
            cur_bp,
            NodeBlueprint::Element {
                tag: Tag::Canvas | Tag::Custom("Canvas3D"),
                ..
            }
        ) {
            deepest = Some(0);
        }
        for (depth, &idx) in hp.iter().enumerate() {
            let mut flat = Vec::new();
            match cur_bp {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for c in children {
                        Self::flatten_blueprints(c, &mut flat);
                    }
                }
                _ => break,
            }
            let Some(next) = flat.get(idx).copied() else {
                break;
            };
            cur_bp = next;
            if matches!(
                cur_bp,
                NodeBlueprint::Element {
                    tag: Tag::Canvas | Tag::Custom("Canvas3D"),
                    ..
                }
            ) {
                deepest = Some(depth + 1);
            }
        }
        deepest
    }

    pub(super) fn hit_path_and_canvas_depth(
        &self,
        px: f32,
        py: f32,
    ) -> (Option<Vec<usize>>, Option<usize>) {
        let hit_path = Self::hit_test_node_path(&self.root_blueprint, &self.layout_root, px, py);
        let canvas_depth = hit_path
            .as_deref()
            .and_then(|hp| self.canvas_depth_for_path(hp));
        (hit_path, canvas_depth)
    }

    #[inline]
    pub(super) fn matching_scrollbars_at(&self, px: f32, py: f32) -> Vec<ActiveScrollbar> {
        let (hit_path, canvas_depth) = self.hit_path_and_canvas_depth(px, py);
        let Some(ref hp) = hit_path else {
            return Vec::new();
        };
        self.active_scrollbars
            .iter()
            .filter(|bar| {
                bar.clip_bounds.contains_point(px, py)
                    && hp.starts_with(&bar.path)
                    && canvas_depth.is_none_or(|cd| bar.path.len() > cd)
            })
            .cloned()
            .collect()
    }

    pub(super) fn find_scrollbar_thumb_bounds(
        &self,
        path: &[usize],
        is_id: bool,
        id: &str,
    ) -> Option<Rect> {
        self.active_scrollbars
            .iter()
            .find(|bar| {
                if is_id && !id.is_empty() && bar.is_id {
                    bar.id == id
                } else {
                    bar.path == path
                }
            })
            .map(|b| b.thumb_bounds)
    }
}
