use super::{
    Canvas2DPaintSlot, DrawCommand, IsolatedPaintSlot, NodePaintSlot, ScrollPaintSlot,
    ScrollbarOverlay,
};
use strata_layout::Rect;

/// A serialized sequence of render instructions for a single frame.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DisplayList {
    pub commands: Vec<DrawCommand>,
}

impl DisplayList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, cmd: DrawCommand) {
        self.commands.push(cmd);
    }

    pub fn commands(&self) -> &[DrawCommand] {
        &self.commands
    }

    pub fn clear(&mut self) {
        self.commands.clear();
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Removes redundant `PushClip`/`PopClip` and `PushTransform`/`PopTransform` pairs:
    /// 1. Empty clips (`PushClip` immediately followed by `PopClip`).
    /// 2. Superset nested clips (`inner` has zero border radius and contains the outer clip rect).
    /// 3. Contained-content clips (zero border radius, every command inside is bounded and fits within `bounds`).
    /// 4. Adjacent identical `PopClip`/`PushClip` and `PopTransform`/`PushTransform` pairs.
    ///
    /// Must not be used on display lists whose command indices are recorded in paint slots; use
    /// [`Self::coalesce_redundant_clips_with_slots`] when slot indices must remain valid.
    pub fn coalesce_redundant_clips(&mut self) {
        let mut no_iso = [];
        let mut no_scroll = [];
        let mut no_c2d = [];
        self.coalesce_redundant_clips_with_slots(&mut no_iso, &mut no_scroll, &mut no_c2d);
    }

    /// Runs redundant clip/transform elision while remapping all paint slot indices and preventing
    /// contained-content clip elision across `ScrollPaintSlot` / `IsolatedPaintSlot` boundaries.
    pub fn coalesce_redundant_clips_with_slots(
        &mut self,
        isolated: &mut [IsolatedPaintSlot],
        scroll: &mut [ScrollPaintSlot],
        canvas2d: &mut [Canvas2DPaintSlot],
    ) {
        let mut no_nodes = [];
        self.coalesce_redundant_clips_with_all_slots(isolated, scroll, canvas2d, &mut no_nodes);
    }

    /// Runs redundant clip/transform elision while remapping isolated, scroll, Canvas2D, and
    /// per-node paint slot indices and keeping every recorded slot clip/transform-balanced.
    pub fn coalesce_redundant_clips_with_all_slots(
        &mut self,
        isolated: &mut [IsolatedPaintSlot],
        scroll: &mut [ScrollPaintSlot],
        canvas2d: &mut [Canvas2DPaintSlot],
        nodes: &mut [NodePaintSlot],
    ) {
        self.coalesce_redundant_clips_inner(isolated, scroll, canvas2d, nodes, &[]);
    }

    pub(crate) fn coalesce_redundant_clips_inner(
        &mut self,
        isolated: &mut [IsolatedPaintSlot],
        scroll: &mut [ScrollPaintSlot],
        canvas2d: &mut [Canvas2DPaintSlot],
        nodes: &mut [NodePaintSlot],
        scrollbars: &[ScrollbarOverlay],
    ) {
        #[inline]
        fn is_zero_radius(r: strata_style::types::BorderRadius) -> bool {
            r.top_left <= 0.001
                && r.top_right <= 0.001
                && r.bottom_right <= 0.001
                && r.bottom_left <= 0.001
        }
        #[inline]
        fn rect_contains(outer: Rect, inner: Rect) -> bool {
            const EPS: f32 = 0.01;
            inner.x >= outer.x - EPS
                && inner.y >= outer.y - EPS
                && inner.x + inner.width <= outer.x + outer.width + EPS
                && inner.y + inner.height <= outer.y + outer.height + EPS
        }

        // Collect dynamic-layout slot ranges (isolated/scroll + in-place mutated scrollbar thumbs)
        // whose contents may shift/overflow on future ticks so contained-content elision never
        // removes a clip wrapping them.
        let mut slot_ranges: Vec<(usize, usize)> = Vec::with_capacity(isolated.len() + scroll.len() * 2);
        for s in isolated.iter() {
            slot_ranges.push((s.start, s.end));
        }
        for s in scroll.iter() {
            slot_ranges.push((s.start, s.end));
            if let Some(ti) = s.thumb_cmd_idx {
                slot_ranges.push((ti, ti + 1));
            }
        }
        // Also collect all splittable slot ranges (including NodePaintSlot) so we never elide a
        // clip pair whose open and close straddle a slot edge.
        let mut all_slot_ranges: Vec<(usize, usize)> =
            Vec::with_capacity(slot_ranges.len() + nodes.len());
        all_slot_ranges.extend_from_slice(&slot_ranges);
        for s in nodes.iter() {
            all_slot_ranges.push((s.start, s.end));
        }
        let spans_any_slot = |open: usize, close: usize| -> bool {
            slot_ranges
                .iter()
                .any(|&(s, e)| s > open && s <= close || e > open && e <= close)
        };

        // Pass 1: Elide empty, superset-nested, and contained-content PushClip/PopClip pairs.
        // Never elide clips around transformed geometry, SVG/GPU paths, shadows, text, layers,
        // scrollbar overlay thumbs, or any command whose post-transform paint AABB is not
        // strictly proven inside the clip.
        let n = self.commands.len();
        let mut keep = vec![true; n];
        let mut pinned_scrollbar_ranges: Vec<(usize, usize)> = Vec::new();
        struct ClipFrame {
            idx: usize,
            bounds: Rect,
            zero_radius: bool,
            transform_depth: usize,
            all_children_contained: bool,
            elided_as_superset_or_empty: bool,
            pinned_scrollbar: bool,
        }
        let mut stack: Vec<ClipFrame> = Vec::new();
        let mut transform_depth = 0usize;
        for i in 0..n {
            match &self.commands[i] {
                DrawCommand::PushClip { bounds, radius } => {
                    let is_scrollbar_clip = !scrollbars.is_empty()
                        && i + 2 < n
                        && matches!(self.commands[i + 2], DrawCommand::PopClip)
                        && match &self.commands[i + 1] {
                            DrawCommand::DrawRoundedRect { bounds: tb, .. } => scrollbars
                                .iter()
                                .any(|b| b.clip_bounds == *bounds && b.thumb_bounds == *tb),
                            _ => false,
                        };
                    if is_scrollbar_clip {
                        pinned_scrollbar_ranges.push((i, i + 3));
                    }
                    let zero_r = is_zero_radius(*radius);
                    let superset = !is_scrollbar_clip
                        && zero_r
                        && transform_depth == 0
                        && stack
                            .iter()
                            .rev()
                            .find(|f| !f.elided_as_superset_or_empty)
                            .is_some_and(|outer| {
                                // Only elide when the inner zero-radius clip is a superset of an
                                // enclosing clip (i.e., `*bounds` completely contains `outer.bounds`).
                                outer.transform_depth == 0 && rect_contains(*bounds, outer.bounds)
                            });
                    stack.push(ClipFrame {
                        idx: i,
                        bounds: *bounds,
                        zero_radius: zero_r,
                        transform_depth,
                        all_children_contained: !is_scrollbar_clip && zero_r && transform_depth == 0,
                        elided_as_superset_or_empty: superset,
                        pinned_scrollbar: is_scrollbar_clip,
                    });
                }
                DrawCommand::PopClip => {
                    if let Some(frame) = stack.pop() {
                        let is_empty = frame.idx + 1 == i;
                        let contained_ok = !frame.pinned_scrollbar
                            && frame.zero_radius
                            && frame.transform_depth == 0
                            && frame.all_children_contained
                            && !spans_any_slot(frame.idx, i);
                        if !frame.pinned_scrollbar
                            && (is_empty || frame.elided_as_superset_or_empty || contained_ok)
                        {
                            // Only drop if it does not split a slot across one endpoint.
                            let crosses_slot = all_slot_ranges.iter().any(|&(s, e)| {
                                (frame.idx < s && s <= i && e > i + 1)
                                    || (frame.idx >= s && frame.idx < e && i >= e)
                            });
                            if !crosses_slot {
                                keep[frame.idx] = false;
                                keep[i] = false;
                            }
                        }
                        // Propagate containment conservatism up to parent clip frames.
                        if let Some(parent) = stack.last_mut() {
                            if !frame.all_children_contained
                                && !rect_contains(parent.bounds, frame.bounds)
                            {
                                parent.all_children_contained = false;
                            }
                        }
                    }
                }
                DrawCommand::PushTransform { .. } => {
                    transform_depth += 1;
                    for f in &mut stack {
                        f.all_children_contained = false;
                    }
                }
                DrawCommand::PopTransform => {
                    transform_depth = transform_depth.saturating_sub(1);
                    for f in &mut stack {
                        f.all_children_contained = false;
                    }
                }
                DrawCommand::DrawRect { bounds, .. }
                | DrawCommand::DrawRoundedRect { bounds, .. }
                | DrawCommand::DrawBorder { bounds, .. }
                | DrawCommand::DrawLinearGradient { bounds, .. }
                | DrawCommand::DrawRadialGradient { bounds, .. }
                | DrawCommand::DrawImage { bounds, .. } => {
                    for f in &mut stack {
                        if !f.all_children_contained {
                            continue;
                        }
                        if transform_depth > 0 || !rect_contains(f.bounds, *bounds) {
                            f.all_children_contained = false;
                        }
                    }
                }
                // Conservatively preserve clips around SVG/GPU paths, shadows, text, layers,
                // filters, clip-paths, Canvas2D, GPU surfaces, 3D viewports, and anything else.
                _ => {
                    for f in &mut stack {
                        f.all_children_contained = false;
                    }
                }
            }
        }

        // Rebuild command vec and build old->new index map (prefix sum of kept items).
        let old_cmds = std::mem::take(&mut self.commands);
        let mut remap = vec![0usize; n + 1];
        let mut mid: Vec<DrawCommand> = Vec::with_capacity(n);
        for (i, cmd) in old_cmds.into_iter().enumerate() {
            remap[i] = mid.len();
            if keep[i] {
                mid.push(cmd);
            }
        }
        remap[n] = mid.len();

        // Remap slot indices after Pass 1.
        for s in isolated.iter_mut() {
            s.start = remap[s.start.min(n)];
            s.end = remap[s.end.min(n)];
        }
        for s in scroll.iter_mut() {
            s.start = remap[s.start.min(n)];
            s.end = remap[s.end.min(n)];
            if let Some(ref mut ti) = s.thumb_cmd_idx {
                *ti = remap[(*ti).min(n)];
            }
        }
        for c in canvas2d.iter_mut() {
            c.cmd_idx = remap[c.cmd_idx.min(n)];
        }
        for ns in nodes.iter_mut() {
            ns.start = remap[ns.start.min(n)];
            ns.end = remap[ns.end.min(n)];
        }

        // Pass 2: Adjacent identical PopClip/PushClip and PopTransform/PushTransform coalescing.
        // Recompute slot boundaries in post-Pass-1 coordinates (including NodePaintSlot edges so
        // splicing any recorded node slice remains strictly clip/transform-balanced).
        let mut mid_boundaries: Vec<usize> =
            Vec::with_capacity(isolated.len() * 2 + scroll.len() * 2 + nodes.len() * 2);
        for s in isolated.iter() {
            mid_boundaries.push(s.start);
            mid_boundaries.push(s.end);
        }
        for s in scroll.iter() {
            mid_boundaries.push(s.start);
            mid_boundaries.push(s.end);
        }
        for ns in nodes.iter() {
            mid_boundaries.push(ns.start);
            mid_boundaries.push(ns.end);
        }
        for &(ps, pe) in &pinned_scrollbar_ranges {
            mid_boundaries.push(remap[ps.min(n)]);
            mid_boundaries.push(remap[pe.min(n)]);
        }
        for s in scroll.iter() {
            if let Some(ti) = s.thumb_cmd_idx {
                if ti > 0 {
                    mid_boundaries.push(ti - 1);
                }
                mid_boundaries.push(ti + 2);
            }
        }
        mid_boundaries.sort_unstable();
        mid_boundaries.dedup();
        let at_mid_boundary = |idx: usize| mid_boundaries.binary_search(&idx).is_ok();

        let mn = mid.len();
        let mut keep2 = vec![true; mn];
        let mut out: Vec<DrawCommand> = Vec::with_capacity(mn);
        let mut out_old_idx: Vec<usize> = Vec::with_capacity(mn);
        let mut open_clips: Vec<DrawCommand> = Vec::new();
        let mut open_txs: Vec<DrawCommand> = Vec::new();
        let mut popped: Vec<(DrawCommand, usize)> = Vec::new();

        for (i, cmd) in mid.into_iter().enumerate() {
            match cmd {
                DrawCommand::PushClip { .. } => {
                    if !at_mid_boundary(i)
                        && matches!(out.last(), Some(DrawCommand::PopClip))
                        && popped.last().is_some_and(|(p, _)| p == &cmd)
                    {
                        let (_, pop_i) = popped.pop().unwrap();
                        keep2[pop_i] = false;
                        keep2[i] = false;
                        out.pop();
                        out_old_idx.pop();
                        open_clips.push(cmd);
                    } else {
                        popped.clear();
                        open_clips.push(cmd.clone());
                        out.push(cmd);
                        out_old_idx.push(i);
                    }
                }
                DrawCommand::PushTransform { .. } => {
                    if !at_mid_boundary(i)
                        && matches!(out.last(), Some(DrawCommand::PopTransform))
                        && popped.last().is_some_and(|(p, _)| p == &cmd)
                    {
                        let (_, pop_i) = popped.pop().unwrap();
                        keep2[pop_i] = false;
                        keep2[i] = false;
                        out.pop();
                        out_old_idx.pop();
                        open_txs.push(cmd);
                    } else {
                        popped.clear();
                        open_txs.push(cmd.clone());
                        out.push(cmd);
                        out_old_idx.push(i);
                    }
                }
                DrawCommand::PopClip => {
                    if !at_mid_boundary(i) {
                        match open_clips.pop() {
                            Some(push) => popped.push((push, i)),
                            None => popped.clear(),
                        }
                    } else {
                        open_clips.pop();
                        popped.clear();
                    }
                    out.push(cmd);
                    out_old_idx.push(i);
                }
                DrawCommand::PopTransform => {
                    if !at_mid_boundary(i) {
                        match open_txs.pop() {
                            Some(push) => popped.push((push, i)),
                            None => popped.clear(),
                        }
                    } else {
                        open_txs.pop();
                        popped.clear();
                    }
                    out.push(cmd);
                    out_old_idx.push(i);
                }
                other => {
                    popped.clear();
                    out.push(other);
                    out_old_idx.push(i);
                }
            }
        }

        let mut remap2 = vec![0usize; mn + 1];
        let mut cursor = 0usize;
        for i in 0..mn {
            remap2[i] = cursor;
            if keep2[i] {
                cursor += 1;
            }
        }
        remap2[mn] = cursor;
        for s in isolated.iter_mut() {
            s.start = remap2[s.start.min(mn)];
            s.end = remap2[s.end.min(mn)];
        }
        for s in scroll.iter_mut() {
            s.start = remap2[s.start.min(mn)];
            s.end = remap2[s.end.min(mn)];
            if let Some(ref mut ti) = s.thumb_cmd_idx {
                *ti = remap2[(*ti).min(mn)];
            }
        }
        for c in canvas2d.iter_mut() {
            c.cmd_idx = remap2[c.cmd_idx.min(mn)];
        }
        for ns in nodes.iter_mut() {
            ns.start = remap2[ns.start.min(mn)];
            ns.end = remap2[ns.end.min(mn)];
        }

        self.commands = out;
    }
}
