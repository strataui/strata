//! Pointer capture identity tracking, reconciliation, and window/global release hooks.

use super::super::*;
use super::{blueprint_explicit_key, blueprint_nonempty_attr, blueprint_tag};

fn anchor_has_explicit_identity(anchor: &CapturedAncestorAnchor) -> bool {
    anchor.element_id.is_some() || anchor.dom_uid.is_some() || anchor.element_key.is_some()
}

fn anchor_matches_node(
    anchor: &CapturedAncestorAnchor,
    bp: &NodeBlueprint,
    layout: &LayoutNode,
) -> bool {
    if let Some(ref target_id) = anchor.element_id {
        if blueprint_nonempty_attr(bp, "id") == Some(target_id.as_str()) {
            return true;
        }
    }
    if let Some(target_uid) = anchor.dom_uid {
        if bp.dom_uid() == Some(target_uid) {
            return true;
        }
    }
    if let Some((ref key_attr, ref key_val)) = anchor.element_key {
        if blueprint_nonempty_attr(bp, key_attr) == Some(key_val.as_str())
            && (anchor.tag.is_none() || blueprint_tag(bp) == anchor.tag)
        {
            return true;
        }
    }
    if let Some(eid) = anchor.entity_id {
        if layout.entity_id.is_valid() && layout.entity_id == eid {
            return true;
        }
    }
    false
}

impl AppRuntime {
    /// Iteratively collects all layout-indexed paths whose `(NodeBlueprint, LayoutNode)` satisfies `pred`.
    pub(crate) fn collect_matching_layout_paths(
        &self,
        mut pred: impl FnMut(&NodeBlueprint, &LayoutNode) -> bool,
    ) -> Vec<Vec<usize>> {
        let mut out = Vec::new();
        if pred(&self.root_blueprint, &self.layout_root) {
            out.push(Vec::new());
        }
        let root_children =
            Self::paired_blueprint_children(&self.root_blueprint, &self.layout_root);
        if root_children.is_empty() {
            return out;
        }
        let mut path = Vec::new();
        let mut stack: Vec<(Vec<(usize, &NodeBlueprint, &LayoutNode)>, usize)> =
            vec![(root_children, 0)];
        while let Some((children, next)) = stack.last_mut() {
            if *next >= children.len() {
                stack.pop();
                path.pop();
                continue;
            }
            let (child_idx, child_bp, child_layout) = children[*next];
            *next += 1;
            path.push(child_idx);
            if pred(child_bp, child_layout) {
                out.push(path.clone());
            }
            if !child_layout.children.is_empty() && stack.len() < 256 {
                let grand = Self::paired_blueprint_children(child_bp, child_layout);
                if !grand.is_empty() {
                    stack.push((grand, 0));
                    continue;
                }
            }
            path.pop();
        }
        out
    }

    fn node_has_pointer_move_or_up_listener(bp: &NodeBlueprint) -> bool {
        matches!(
            bp,
            NodeBlueprint::Element { attributes, .. }
                if attributes.iter().any(|a| matches!(
                    a,
                    strata_dom::Attribute::EventListener {
                        event: strata_dom::EventType::PointerMove
                            | strata_dom::EventType::MouseMove
                            | strata_dom::EventType::PointerUp
                            | strata_dom::EventType::MouseUp,
                        ..
                    }
                ))
        )
    }

    fn subtree_has_pointer_move_or_up_listener(bp: &NodeBlueprint) -> bool {
        let mut stack = vec![bp];
        while let Some(node) = stack.pop() {
            if Self::node_has_pointer_move_or_up_listener(node) {
                return true;
            }
            match node {
                NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                    for child in children.iter().rev() {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn compute_listener_rank(
        anc_bp: &NodeBlueprint,
        anc_layout: &LayoutNode,
        child_idx: usize,
    ) -> (Option<usize>, usize) {
        let paired = Self::paired_blueprint_children(anc_bp, anc_layout);
        let mut rank = None;
        let mut total = 0usize;
        for (idx, child_bp, _) in paired {
            if Self::subtree_has_pointer_move_or_up_listener(child_bp) {
                if idx == child_idx {
                    rank = Some(total);
                }
                total += 1;
            }
        }
        (rank, total)
    }

    fn candidate_matches_captured_signature(
        &self,
        path: &[usize],
        cap: &PointerCaptureTarget,
    ) -> bool {
        let chain = Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, path);
        if chain.len() != path.len() + 1 {
            return false;
        }
        let Some(&(target_bp, _)) = chain.last() else {
            return false;
        };
        if let Some(expected_tag) = cap.tag {
            if blueprint_tag(target_bp) != Some(expected_tag) {
                return false;
            }
        }
        if cap.had_move_or_up_listener
            && !chain
                .iter()
                .any(|(bp, _)| Self::node_has_pointer_move_or_up_listener(bp))
        {
            return false;
        }
        true
    }

    fn resolve_tail_under_ancestor(
        &self,
        anc_path: &[usize],
        anchor: &CapturedAncestorAnchor,
        cap: &PointerCaptureTarget,
    ) -> CaptureResolution {
        let mut direct_path = anc_path.to_vec();
        direct_path.extend_from_slice(&anchor.relative_tail);
        if self.candidate_matches_captured_signature(&direct_path, cap) {
            return CaptureResolution::Resolved(direct_path);
        }

        // If a non-listening sibling overlay (e.g. snap preview or drag ghost) was inserted or
        // removed directly under this ancestor before an unkeyed captured child/subtree, recover
        // the shifted sibling using its rank among listener-bearing children under this ancestor.
        if let (Some(expected_rank), Some(first_tail_idx)) =
            (anchor.listener_rank, anchor.relative_tail.first().copied())
        {
            let anc_chain =
                Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, anc_path);
            if anc_chain.len() == anc_path.len() + 1 {
                if let Some(&(anc_bp, anc_layout)) = anc_chain.last() {
                    let paired = Self::paired_blueprint_children(anc_bp, anc_layout);
                    let listener_children: Vec<usize> = paired
                        .into_iter()
                        .filter_map(|(idx, child_bp, _)| {
                            Self::subtree_has_pointer_move_or_up_listener(child_bp).then_some(idx)
                        })
                        .collect();
                    // Only shift when the count of listener-bearing siblings is preserved so an
                    // unmounted captured sibling never jumps onto a different listener sibling.
                    if listener_children.len() == anchor.total_listener_siblings {
                        if let Some(&shifted_child_idx) = listener_children.get(expected_rank) {
                            if shifted_child_idx != first_tail_idx {
                                let mut shifted_path = anc_path.to_vec();
                                shifted_path.push(shifted_child_idx);
                                shifted_path.extend_from_slice(&anchor.relative_tail[1..]);
                                if self.candidate_matches_captured_signature(&shifted_path, cap) {
                                    return CaptureResolution::Resolved(shifted_path);
                                }
                            }
                        }
                    }
                }
            }
        }

        CaptureResolution::Unmounted
    }

    /// Captures stable DOM identity metadata for a newly acquired pointer capture target.
    pub(crate) fn build_pointer_capture_target(
        &self,
        target_path: Vec<usize>,
        explicit: bool,
        cap_eid: strata_primitives::EntityId,
        button: i16,
    ) -> PointerCaptureTarget {
        let chain =
            Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, &target_path);
        let (element_id, element_key, dom_uid, entity_id, tag) =
            if let Some(&(bp, layout)) = chain.last() {
                (
                    blueprint_nonempty_attr(bp, "id").map(str::to_string),
                    blueprint_explicit_key(bp),
                    bp.dom_uid(),
                    if layout.entity_id.is_valid() {
                        Some(layout.entity_id)
                    } else if cap_eid.is_valid() {
                        Some(cap_eid)
                    } else {
                        None
                    },
                    blueprint_tag(bp),
                )
            } else {
                (
                    None,
                    None,
                    None,
                    cap_eid.is_valid().then_some(cap_eid),
                    None,
                )
            };

        let had_move_or_up_listener = chain
            .iter()
            .any(|(bp, _)| Self::node_has_pointer_move_or_up_listener(bp));
        let lost_capture_handler = Self::find_event_at_or_above_path(
            &self.root_blueprint,
            &self.layout_root,
            &target_path,
            strata_dom::EventType::LostPointerCapture,
        )
        .map(|(h, _, _)| h);

        let key_was_unique_at_capture = if let Some((ref key_attr, ref key_val)) = element_key {
            let matches = self.collect_matching_layout_paths(|bp, _| {
                blueprint_nonempty_attr(bp, key_attr) == Some(key_val.as_str())
                    && (tag.is_none() || blueprint_tag(bp) == tag)
            });
            matches.len() <= 1
        } else {
            false
        };

        let mut ancestor_anchors = Vec::new();
        if chain.len() > 1 {
            for (depth, &(anc_bp, anc_layout)) in chain[..chain.len() - 1].iter().enumerate() {
                let anc_id = blueprint_nonempty_attr(anc_bp, "id").map(str::to_string);
                let anc_key = blueprint_explicit_key(anc_bp);
                let anc_uid = anc_bp.dom_uid();
                let anc_eid = anc_layout
                    .entity_id
                    .is_valid()
                    .then_some(anc_layout.entity_id);
                let relative_tail = target_path[depth..].to_vec();
                let (listener_rank, total_listener_siblings) =
                    if let Some(&first_child_idx) = relative_tail.first() {
                        Self::compute_listener_rank(anc_bp, anc_layout, first_child_idx)
                    } else {
                        (None, 0)
                    };
                if anc_id.is_some()
                    || anc_key.is_some()
                    || anc_uid.is_some()
                    || anc_eid.is_some()
                    || listener_rank.is_some()
                {
                    ancestor_anchors.push(CapturedAncestorAnchor {
                        element_id: anc_id,
                        element_key: anc_key,
                        dom_uid: anc_uid,
                        entity_id: anc_eid,
                        tag: blueprint_tag(anc_bp),
                        relative_tail,
                        listener_rank,
                        total_listener_siblings,
                    });
                }
            }
        }

        PointerCaptureTarget {
            path: target_path,
            explicit,
            entity_id,
            element_id,
            element_key,
            dom_uid,
            tag,
            key_was_unique_at_capture,
            ancestor_anchors,
            pointer_id: 1,
            button,
            had_move_or_up_listener,
            lost_capture_handler,
        }
    }

    fn score_candidate_path(
        &self,
        cand_path: &[usize],
        expected_tag: Option<strata_dom::Tag>,
        expected_ancestors: &[CapturedAncestorAnchor],
        fallback_path: &[usize],
    ) -> (usize, usize, usize) {
        let chain =
            Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, cand_path);
        let tag_bonus = usize::from(
            expected_tag.is_some()
                && chain.last().and_then(|(bp, _)| blueprint_tag(bp)) == expected_tag,
        );
        let cand_ancestors = &chain[..chain.len().saturating_sub(1)];
        let mut explicit_anc_score = 0usize;
        // Weight nearest explicit ancestor matches highest so duplicate keys in distinct subtrees disambiguate cleanly.
        for (weight_idx, anchor) in expected_ancestors.iter().enumerate() {
            if !anchor_has_explicit_identity(anchor) {
                continue;
            }
            if cand_ancestors
                .iter()
                .any(|&(bp, layout)| anchor_matches_node(anchor, bp, layout))
            {
                explicit_anc_score += (weight_idx + 1) * 4;
            }
        }
        let shared_prefix = cand_path
            .iter()
            .zip(fallback_path.iter())
            .take_while(|(a, b)| a == b)
            .count();
        (explicit_anc_score, tag_bonus, shared_prefix)
    }

    fn resolve_ancestor_anchor(
        &self,
        anchor: &CapturedAncestorAnchor,
        outer_ancestors: &[CapturedAncestorAnchor],
        fallback_path: &[usize],
    ) -> Option<CaptureResolution> {
        // 1. Surviving EntityId on this ancestor
        if let Some(eid) = anchor.entity_id {
            if let Some(path) = self.layout_root.find_path_by_entity_id(eid) {
                if Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, &path)
                    .len()
                    == path.len() + 1
                {
                    return Some(CaptureResolution::Resolved(path));
                }
            }
        }
        // 2. Explicit id
        if let Some(ref anc_id) = anchor.element_id {
            let candidates = self.collect_matching_layout_paths(|bp, _| {
                blueprint_nonempty_attr(bp, "id") == Some(anc_id.as_str())
            });
            return Some(match candidates.len() {
                0 => CaptureResolution::Unmounted,
                1 => CaptureResolution::Resolved(candidates.into_iter().next().unwrap()),
                _ => {
                    let best = candidates
                        .into_iter()
                        .max_by_key(|p| {
                            self.score_candidate_path(p, anchor.tag, outer_ancestors, fallback_path)
                        })
                        .unwrap();
                    CaptureResolution::Resolved(best)
                }
            });
        }
        // 3. Explicit dom_uid
        if let Some(uid) = anchor.dom_uid {
            let candidates = self.collect_matching_layout_paths(|bp, _| bp.dom_uid() == Some(uid));
            return Some(
                candidates
                    .into_iter()
                    .next()
                    .map_or(CaptureResolution::Unmounted, CaptureResolution::Resolved),
            );
        }
        // 4. Explicit key / data-key
        if let Some((ref key_attr, ref key_val)) = anchor.element_key {
            let candidates = self.collect_matching_layout_paths(|bp, _| {
                blueprint_nonempty_attr(bp, key_attr) == Some(key_val.as_str())
                    && (anchor.tag.is_none() || blueprint_tag(bp) == anchor.tag)
            });
            return Some(match candidates.len() {
                0 => CaptureResolution::Unmounted,
                1 => CaptureResolution::Resolved(candidates.into_iter().next().unwrap()),
                _ => {
                    let best = candidates
                        .into_iter()
                        .max_by_key(|p| {
                            self.score_candidate_path(p, anchor.tag, outer_ancestors, fallback_path)
                        })
                        .unwrap();
                    CaptureResolution::Resolved(best)
                }
            });
        }
        // No explicit identity and EntityId was replaced on rebuild -> keep searching outward
        None
    }

    /// Resolves a [`PointerCaptureTarget`] to its current layout path using stable identity:
    /// 1. Surviving `EntityId`
    /// 2. Explicit `id="..."`
    /// 3. Explicit `data-strata-node-uid`
    /// 4. Explicit `key="..."` / `data-key="..."` (disambiguated by ancestor chain)
    /// 5. Nearest stable ancestor anchor + relative child tail (with non-listening overlay shift recovery)
    /// 6. Raw `path` / root listener-rank fallback ONLY when no stable identity was recorded
    pub(crate) fn resolve_pointer_capture(&self, cap: &PointerCaptureTarget) -> CaptureResolution {
        // 1. Surviving EntityId
        if let Some(eid) = cap.entity_id {
            if let Some(path) = self.layout_root.find_path_by_entity_id(eid) {
                if Self::resolve_chain_for_path(&self.root_blueprint, &self.layout_root, &path)
                    .len()
                    == path.len() + 1
                {
                    return CaptureResolution::Resolved(path);
                }
            }
        }

        // 2. Explicit id="..."
        if let Some(ref target_id) = cap.element_id {
            let candidates = self.collect_matching_layout_paths(|bp, _| {
                blueprint_nonempty_attr(bp, "id") == Some(target_id.as_str())
            });
            return match candidates.len() {
                0 => CaptureResolution::Unmounted,
                1 => CaptureResolution::Resolved(candidates.into_iter().next().unwrap()),
                _ => {
                    let best = candidates
                        .into_iter()
                        .max_by_key(|p| {
                            self.score_candidate_path(p, cap.tag, &cap.ancestor_anchors, &cap.path)
                        })
                        .unwrap();
                    CaptureResolution::Resolved(best)
                }
            };
        }

        // 3. Explicit data-strata-node-uid
        if let Some(uid) = cap.dom_uid {
            let candidates = self.collect_matching_layout_paths(|bp, _| bp.dom_uid() == Some(uid));
            return candidates
                .into_iter()
                .next()
                .map_or(CaptureResolution::Unmounted, CaptureResolution::Resolved);
        }

        // 4. Explicit key / data-key
        if let Some((ref key_attr, ref key_val)) = cap.element_key {
            let mut candidates = self.collect_matching_layout_paths(|bp, _| {
                blueprint_nonempty_attr(bp, key_attr) == Some(key_val.as_str())
                    && (cap.tag.is_none() || blueprint_tag(bp) == cap.tag)
            });
            if candidates.is_empty() && cap.tag.is_some() {
                candidates = self.collect_matching_layout_paths(|bp, _| {
                    blueprint_nonempty_attr(bp, key_attr) == Some(key_val.as_str())
                });
            }
            if candidates.is_empty() {
                return CaptureResolution::Unmounted;
            }
            if candidates.len() == 1 && cap.key_was_unique_at_capture {
                return CaptureResolution::Resolved(candidates.into_iter().next().unwrap());
            }
            // Disambiguate duplicate keys (or verify non-unique key did not vanish from its still-mounted container)
            let nearest_explicit_anc = cap
                .ancestor_anchors
                .iter()
                .enumerate()
                .rev()
                .find(|(_, a)| anchor_has_explicit_identity(a));
            let nearest_anc_still_mounted = nearest_explicit_anc.is_some_and(|(idx, anc)| {
                matches!(
                    self.resolve_ancestor_anchor(anc, &cap.ancestor_anchors[..idx], &cap.path),
                    Some(CaptureResolution::Resolved(_))
                )
            });
            let (best_path, best_score) = candidates
                .into_iter()
                .map(|p| {
                    let s =
                        self.score_candidate_path(&p, cap.tag, &cap.ancestor_anchors, &cap.path);
                    (p, s)
                })
                .max_by_key(|(_, s)| *s)
                .unwrap();
            if !cap.key_was_unique_at_capture && nearest_anc_still_mounted && best_score.0 == 0 {
                return CaptureResolution::Unmounted;
            }
            return CaptureResolution::Resolved(best_path);
        }

        // 5. Nearest stable ancestor anchor + relative tail (unkeyed descendant inside an identified ancestor)
        for idx in (0..cap.ancestor_anchors.len()).rev() {
            let anchor = &cap.ancestor_anchors[idx];
            let Some(res) =
                self.resolve_ancestor_anchor(anchor, &cap.ancestor_anchors[..idx], &cap.path)
            else {
                continue;
            };
            match res {
                CaptureResolution::Unmounted => return CaptureResolution::Unmounted,
                CaptureResolution::Resolved(anc_path) => {
                    return self.resolve_tail_under_ancestor(&anc_path, anchor, cap);
                }
            }
        }

        // 6. Fallback to raw path (plus unkeyed root overlay shift recovery) only when no stable identity existed
        if self.candidate_matches_captured_signature(&cap.path, cap) {
            return CaptureResolution::Resolved(cap.path.clone());
        }
        if let Some(root_anchor) = cap.ancestor_anchors.first() {
            if root_anchor.relative_tail == cap.path {
                return self.resolve_tail_under_ancestor(&[], root_anchor, cap);
            }
        }
        CaptureResolution::Unmounted
    }

    /// Reconciles active `pointer_capture_target` after `update_view` rebuilds or reconciles
    /// the DOM/layout tree: refreshes `path`, `entity_id`, ancestor anchors, and handlers when
    /// the target shifted siblings or moved across portals, or clears capture and delivers
    /// W3C `lostpointercapture` immediately if an explicitly captured subtree unmounted.
    pub(crate) fn reconcile_pointer_capture_after_view_update(&mut self) {
        let Some(cap) = self.pointer_capture_target.clone() else {
            return;
        };
        match self.resolve_pointer_capture(&cap) {
            CaptureResolution::Resolved(resolved_path) => {
                let refreshed_eid = Self::resolve_chain_for_path(
                    &self.root_blueprint,
                    &self.layout_root,
                    &resolved_path,
                )
                .last()
                .map(|(_, l)| l.entity_id)
                .unwrap_or(strata_primitives::EntityId::NONE);
                let mut refreshed = self.build_pointer_capture_target(
                    resolved_path,
                    cap.explicit,
                    refreshed_eid,
                    cap.button,
                );
                refreshed.pointer_id = cap.pointer_id;
                if cap.element_key.is_some() {
                    refreshed.key_was_unique_at_capture = cap.key_was_unique_at_capture;
                }
                self.pointer_capture_target = Some(refreshed);
            }
            CaptureResolution::Unmounted => {
                let lost = self.pointer_capture_target.take();
                if let Some(cap) = lost {
                    if self.is_mouse_down || cap.explicit {
                        self.capture_lost_while_mouse_down = true;
                    }
                    if cap.explicit {
                        if let Some(handler) = cap.lost_capture_handler {
                            let (px, py) = self.last_mouse_pos;
                            let mut ev = self.create_mouse_event(
                                strata_dom::EventType::LostPointerCapture,
                                px,
                                py,
                                cap.button,
                                0,
                                None,
                            );
                            ev.pointer_id = cap.pointer_id;
                            ev.data = Some("target_unmounted".to_string());
                            handler(ev);
                        }
                    }
                }
            }
        }
    }

    /// Dispatches `EventType::LostPointerCapture` at or above `path` if a listener exists.
    pub(crate) fn dispatch_lost_pointer_capture_at_path(
        &self,
        path: &[usize],
        px: f32,
        py: f32,
        button: i16,
        pointer_id: i32,
    ) -> bool {
        if let Some((handler, target_box, _)) = Self::find_event_at_or_above_path(
            &self.root_blueprint,
            &self.layout_root,
            path,
            strata_dom::EventType::LostPointerCapture,
        ) {
            let target_box_copy = *target_box;
            let mut ev = self.create_mouse_event(
                strata_dom::EventType::LostPointerCapture,
                px,
                py,
                button,
                0,
                Some(&target_box_copy),
            );
            ev.pointer_id = pointer_id;
            handler(ev);
            return true;
        }
        false
    }

    /// Invokes all registered runtime window-level and global `on_pointer_up` listeners.
    /// Returns `true` if at least one listener was invoked.
    pub(crate) fn dispatch_window_and_global_pointer_up(&self, event: &strata_dom::Event) -> bool {
        let mut invoked = false;
        if !self.window_pointer_up_listeners.is_empty() {
            for cb in self.window_pointer_up_listeners.snapshot() {
                cb(event.clone());
                invoked = true;
            }
        }
        if strata_dom::hooks::dispatch_global_pointer_up(event) {
            invoked = true;
        }
        invoked
    }

    /// Invokes all registered runtime window-level and global `on_pointer_cancel` listeners.
    /// Returns `true` if at least one listener was invoked.
    pub(crate) fn dispatch_window_and_global_pointer_cancel(
        &self,
        event: &strata_dom::Event,
    ) -> bool {
        let mut invoked = false;
        if !self.window_pointer_cancel_listeners.is_empty() {
            for cb in self.window_pointer_cancel_listeners.snapshot() {
                cb(event.clone());
                invoked = true;
            }
        }
        if strata_dom::hooks::dispatch_global_pointer_cancel(event) {
            invoked = true;
        }
        invoked
    }
}
