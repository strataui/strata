//! Animation coordinator managing active CSS keyframe animations across DOM nodes.

use std::collections::HashMap;

use crate::transition::apply_animatable_value;
use crate::types::{AnimationFillMode, AnimationTimeline, ComputedStyle};

use super::{ActiveKeyframeAnimation, AnimationLifecycleEvent, KeyframeRegistry};

/// Comprehensive animation coordinator managing active CSS keyframe animations across DOM nodes.
#[derive(Debug, Default, Clone)]
pub struct AnimationManager {
    registry: KeyframeRegistry,
    node_animations: HashMap<u64, Vec<ActiveKeyframeAnimation>>,
}

impl AnimationManager {
    /// Creates a new `AnimationManager` with default Tailwind animation tracks.
    pub fn new() -> Self {
        Self {
            registry: KeyframeRegistry::new(),
            node_animations: HashMap::new(),
        }
    }

    /// Returns a mutable reference to the internal `KeyframeRegistry`.
    pub fn registry_mut(&mut self) -> &mut KeyframeRegistry {
        &mut self.registry
    }

    /// Returns true if there are any active running or forward-filling keyframe animations.
    #[inline]
    pub fn has_node_animations(&self, node_id: u64) -> bool {
        self.node_animations
            .get(&node_id)
            .is_some_and(|v| !v.is_empty())
    }

    pub fn has_active_animations(&self) -> bool {
        self.node_animations
            .values()
            .any(|anims| anims.iter().any(|a| !a.is_finished))
    }

    /// Returns true when any running keyframe animation targets a property that participates in
    /// box layout, so the layout tree must be recomputed as the value changes.
    pub fn has_layout_affecting_animations(&self) -> bool {
        self.node_animations.values().any(|list| {
            list.iter().filter(|anim| !anim.is_finished).any(|anim| {
                anim.current_values
                    .keys()
                    .any(|property| property.is_layout_affecting())
            })
        })
    }

    /// Returns all node IDs currently driven by a layout-affecting keyframe animation.
    pub fn layout_affecting_node_ids(&self) -> Vec<u64> {
        self.node_animations
            .iter()
            .filter_map(|(&node_id, list)| {
                if list.iter().filter(|a| !a.is_finished).any(|a| {
                    a.current_values
                        .keys()
                        .any(|property| property.is_layout_affecting())
                }) {
                    Some(node_id)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Returns all node IDs currently driven by at least one unfinished keyframe animation.
    pub fn active_node_ids(&self) -> Vec<u64> {
        self.node_animations
            .iter()
            .filter_map(|(&node_id, list)| {
                if list.iter().any(|a| !a.is_finished) {
                    Some(node_id)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Returns true if there are any active time-based animations (requiring continuous timer ticks).
    pub fn has_time_based_animations(&self) -> bool {
        self.node_animations.values().any(|list| {
            list.iter()
                .any(|a| !a.is_finished && matches!(a.spec.timeline, AnimationTimeline::Time))
        })
    }

    /// Retains only active animations whose `node_id` satisfies `keep`.
    pub fn retain_nodes<F: FnMut(&u64) -> bool>(&mut self, mut keep: F) {
        self.node_animations.retain(|id, _| keep(id));
    }

    /// Steps active scroll-driven animations on `node_id` at progress `progress` in [0.0, 1.0].
    pub fn step_node_scroll_progress(
        &mut self,
        node_id: u64,
        progress: f32,
        base_style: &ComputedStyle,
    ) -> Vec<AnimationLifecycleEvent> {
        let mut events = Vec::new();
        if let Some(list) = self.node_animations.get_mut(&node_id) {
            for anim in list.iter_mut() {
                if matches!(
                    anim.spec.timeline,
                    AnimationTimeline::Scroll(..) | AnimationTimeline::View(..)
                ) {
                    events.extend(anim.step_progress(node_id, progress, base_style));
                }
            }
        }
        events
    }

    /// Updates animation instances for `node_id` matching the new `style.animations` list.
    pub fn update_styles(
        &mut self,
        node_id: u64,
        style: &ComputedStyle,
        now_ms: f64,
    ) -> Vec<AnimationLifecycleEvent> {
        let mut events = Vec::new();

        if style.animations.is_empty() {
            if let Some(existing_anims) = self.node_animations.remove(&node_id) {
                for anim in existing_anims {
                    if !anim.end_emitted {
                        events.push(AnimationLifecycleEvent::Cancel {
                            node_id,
                            name: anim.name,
                            elapsed_time_sec: ((now_ms - anim.start_time_ms).max(0.0) / 1000.0)
                                as f32,
                        });
                    }
                }
            }
            return events;
        }

        let active_list = self.node_animations.entry(node_id).or_default();

        // 1. Check for removed animations
        let mut i = 0;
        while i < active_list.len() {
            let active_name = &active_list[i].name;
            if !style
                .animations
                .iter()
                .any(|spec| &spec.name == active_name)
            {
                let removed = active_list.remove(i);
                if !removed.end_emitted {
                    events.push(AnimationLifecycleEvent::Cancel {
                        node_id,
                        name: removed.name,
                        elapsed_time_sec: ((now_ms - removed.start_time_ms).max(0.0) / 1000.0)
                            as f32,
                    });
                }
            } else {
                i += 1;
            }
        }

        // 2. Add or update animations from style.animations
        for spec in &style.animations {
            if spec.name.is_empty() || spec.name == "none" {
                continue;
            }

            if let Some(existing) = active_list.iter_mut().find(|a| a.name == spec.name) {
                // Update play state or iteration count if mutated dynamically
                existing.spec.play_state = spec.play_state;
                existing.spec.iteration_count = spec.iteration_count;
            } else if let Some(track) = self.registry.get(&spec.name).cloned() {
                let mut new_anim = ActiveKeyframeAnimation::new(spec.clone(), track, now_ms);
                events.extend(new_anim.step(node_id, now_ms, style));
                active_list.push(new_anim);
            }
        }

        if active_list.is_empty() {
            self.node_animations.remove(&node_id);
        }

        events
    }

    /// Advances all running keyframe animations to timestamp `now_ms`.
    pub fn advance(
        &mut self,
        now_ms: f64,
        base_styles: &HashMap<u64, ComputedStyle>,
    ) -> Vec<AnimationLifecycleEvent> {
        let mut events = Vec::new();

        for (&node_id, anims) in self.node_animations.iter_mut() {
            let default_style = ComputedStyle::default();
            let base_style = base_styles.get(&node_id).unwrap_or(&default_style);

            for anim in anims.iter_mut() {
                if !anim.is_finished {
                    events.extend(anim.step(node_id, now_ms, base_style));
                }
            }
        }

        // Remove animations that have completed and do not fill forwards
        for anims in self.node_animations.values_mut() {
            anims.retain(|a| {
                !a.is_finished
                    || a.spec.fill_mode == AnimationFillMode::Forwards
                    || a.spec.fill_mode == AnimationFillMode::Both
            });
        }

        self.node_animations.retain(|_, v| !v.is_empty());

        events
    }

    /// Applies all active animation property overrides onto `style` for `node_id`.
    pub fn apply_to_style(&self, node_id: u64, style: &mut ComputedStyle) {
        if let Some(anims) = self.node_animations.get(&node_id) {
            for anim in anims {
                for (prop, val) in &anim.current_values {
                    apply_animatable_value(style, prop, val);
                }
            }
        }
    }

    /// Clears all active animations across all nodes.
    pub fn clear(&mut self) {
        self.node_animations.clear();
    }
}
