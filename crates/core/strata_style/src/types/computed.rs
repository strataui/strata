//! Fully computed and resolved element style representation.

use std::sync::Arc;

use super::{
    compute_transform_matrix, AlignItems, AlignSelf, AnimationRange, AnimationSpec,
    AnimationTimeline, AtomId, BackfaceVisibility, BlendMode, BorderCollapse, BorderRadius,
    BorderStyle, BoxShadow, BoxSizing, CaptionSide, Clear, Color, Containment, ContentVisibility,
    Cursor, CustomPropertyMap, Dimension, Display, EdgeInsets, FlexDirection, FlexWrap, Float,
    FontStyle, FontWeight, Gradient, GridAutoFlow, GridTrack, Isolation, JustifyContent,
    Matrix4x4, ObjectFit, Overflow, PointerEvents, Position, ScrollbarGutter, TableLayout,
    TextAlign, TextDecoration, TextOverflow, TextTransform, TransformOp, TransformOrigin,
    TransformStyle, TransitionSpec, UserSelect, VerticalAlign, Visibility, WhiteSpace,
};

/// Fully computed and resolved styles for an element node.
#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyle {
    // Layout Display & Box Model
    pub display: Display,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    pub box_sizing: BoxSizing,
    pub content_visibility: ContentVisibility,
    pub contain: Containment,
    pub contain_intrinsic_width: Option<Dimension>,
    pub contain_intrinsic_height: Option<Dimension>,
    pub width: Dimension,
    pub height: Dimension,
    pub min_width: Dimension,
    pub max_width: Dimension,
    pub min_height: Dimension,
    pub max_height: Dimension,
    pub margin: EdgeInsets<f32>,
    pub margin_auto_top: bool,
    pub margin_auto_right: bool,
    pub margin_auto_bottom: bool,
    pub margin_auto_left: bool,
    pub padding: EdgeInsets<f32>,
    pub insets: EdgeInsets<Dimension>, // top, right, bottom, left
    pub z_index: Option<i32>,

    // Flexbox
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub align_self: AlignSelf,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Dimension,
    pub gap: f32,
    pub gap_row: f32,
    pub gap_col: f32,

    // CSS Grid
    pub grid_template_columns: Vec<GridTrack>,
    pub grid_template_rows: Vec<GridTrack>,
    pub grid_template_areas: Vec<Vec<String>>,
    pub grid_auto_flow: GridAutoFlow,
    pub grid_area: Option<String>,
    pub grid_column_start: Option<i32>,
    pub grid_column_end: Option<i32>,
    pub grid_column_span: Option<u32>,
    pub grid_row_start: Option<i32>,
    pub grid_row_end: Option<i32>,
    pub grid_row_span: Option<u32>,

    // CSS Table
    pub table_layout: TableLayout,
    pub border_collapse: BorderCollapse,
    pub border_spacing: (f32, f32),
    pub caption_side: CaptionSide,
    pub colspan: u32,
    pub rowspan: u32,

    // Visuals & Backgrounds
    pub background_color: Option<Color>,
    pub background_gradient: Option<Gradient>,
    pub border_color: Option<Color>,
    pub border_width: EdgeInsets<f32>,
    pub border_radius: BorderRadius,
    pub opacity: f32,
    pub box_shadow: Vec<BoxShadow>,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub scrollbar_gutter: ScrollbarGutter,

    // Typography (Inheritable)
    pub color: Color,
    pub font_family: AtomId,
    pub font_size: f32,
    pub root_font_size: f32,
    pub font_weight: FontWeight,
    pub font_style: FontStyle,
    pub text_align: TextAlign,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub text_decoration: TextDecoration,
    pub text_transform: TextTransform,
    pub text_overflow: TextOverflow,
    pub white_space: WhiteSpace,
    pub vertical_align: VerticalAlign,

    // Interaction & Behavior (Inheritable)
    pub cursor: Cursor,
    pub user_select: UserSelect,
    pub pointer_events: PointerEvents,
    pub visibility: Visibility,
    pub caret_color: Option<Color>,

    // Border & Outline Styles
    pub border_style: BorderStyle,
    pub outline_width: f32,
    pub outline_style: BorderStyle,
    pub outline_color: Option<Color>,
    pub outline_offset: f32,

    // Ring Utilities (lowered into box_shadow in TailwindEngine)
    pub ring_width: Option<f32>,
    pub ring_color: Option<Color>,
    pub ring_inset: bool,
    pub ring_offset_width: f32,
    pub ring_offset_color: Option<Color>,

    // Aspect Ratio & Layout
    pub aspect_ratio: Option<f32>,
    pub object_fit: ObjectFit,

    // Visual Effects
    pub backdrop_filter: Option<crate::effects::BackdropFilter>,
    pub filter: Option<crate::effects::BackdropFilter>,
    pub clip_path: Option<crate::effects::ClipPath>,
    pub mix_blend_mode: BlendMode,
    pub isolation: Isolation,

    // Transitions (W3C CSS Transitions Level 1 & 2)
    pub transitions: Vec<TransitionSpec>,

    // Animations (W3C CSS Animations Level 1 & 2)
    pub animations: Vec<AnimationSpec>,

    // CSS 2D & 3D Transforms (Level 1 & Level 2)
    pub transform: Vec<TransformOp>,
    pub transform_origin: TransformOrigin,
    pub transform_style: TransformStyle,
    pub perspective: Option<f32>,
    pub perspective_origin: (Dimension, Dimension),
    pub backface_visibility: BackfaceVisibility,

    // CSS Custom Properties (Inheritable - Copy-On-Write Arc)
    pub custom_properties: Option<CustomPropertyMap>,

    // Next-Gen CSS Standards (Milestone 48)
    pub starting_style: Option<Box<ComputedStyle>>,
    pub view_transition_name: Option<String>,
    pub animation_timeline: AnimationTimeline,
    pub animation_range: AnimationRange,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Block,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            box_sizing: BoxSizing::BorderBox,
            content_visibility: ContentVisibility::Visible,
            contain: Containment::NONE,
            contain_intrinsic_width: None,
            contain_intrinsic_height: None,
            width: Dimension::Auto,
            height: Dimension::Auto,
            min_width: Dimension::Auto,
            max_width: Dimension::Auto,
            min_height: Dimension::Auto,
            max_height: Dimension::Auto,
            margin: EdgeInsets::ZERO,
            margin_auto_top: false,
            margin_auto_right: false,
            margin_auto_bottom: false,
            margin_auto_left: false,
            padding: EdgeInsets::ZERO,
            insets: EdgeInsets::new(
                Dimension::Auto,
                Dimension::Auto,
                Dimension::Auto,
                Dimension::Auto,
            ),
            z_index: None,

            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            align_self: AlignSelf::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dimension::Auto,
            gap: 0.0,
            gap_row: 0.0,
            gap_col: 0.0,

            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_template_areas: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_area: None,
            grid_column_start: None,
            grid_column_end: None,
            grid_column_span: None,
            grid_row_start: None,
            grid_row_end: None,
            grid_row_span: None,

            table_layout: TableLayout::Auto,
            border_collapse: BorderCollapse::Separate,
            border_spacing: (0.0, 0.0),
            caption_side: CaptionSide::Top,
            colspan: 1,
            rowspan: 1,

            background_color: None,
            background_gradient: None,
            border_color: None,
            border_width: EdgeInsets::ZERO,
            border_radius: BorderRadius::ZERO,
            opacity: 1.0,
            box_shadow: Vec::new(),
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            scrollbar_gutter: ScrollbarGutter::Auto,

            color: Color::BLACK,
            font_family: AtomId::FONT_SANS,
            font_size: 16.0,
            root_font_size: 16.0,
            font_weight: FontWeight::Normal,
            font_style: FontStyle::Normal,
            text_align: TextAlign::Left,
            line_height: 1.2,
            letter_spacing: 0.0,
            text_decoration: TextDecoration::None,
            text_transform: TextTransform::None,
            text_overflow: TextOverflow::Clip,
            white_space: WhiteSpace::Normal,
            vertical_align: VerticalAlign::Baseline,

            cursor: Cursor::Default,
            user_select: UserSelect::Auto,
            pointer_events: PointerEvents::Auto,
            visibility: Visibility::Visible,
            caret_color: None,

            border_style: BorderStyle::Solid,
            outline_width: 0.0,
            outline_style: BorderStyle::None,
            outline_color: None,
            outline_offset: 0.0,

            ring_width: None,
            ring_color: None,
            ring_inset: false,
            ring_offset_width: 0.0,
            ring_offset_color: None,

            aspect_ratio: None,
            object_fit: ObjectFit::Fill,

            backdrop_filter: None,
            filter: None,
            clip_path: None,
            mix_blend_mode: BlendMode::Normal,
            isolation: Isolation::Auto,
            transitions: Vec::new(),
            animations: Vec::new(),

            transform: Vec::new(),
            transform_origin: TransformOrigin::default(),
            transform_style: TransformStyle::default(),
            perspective: None,
            perspective_origin: (Dimension::Percent(50.0), Dimension::Percent(50.0)),
            backface_visibility: BackfaceVisibility::default(),

            custom_properties: None,

            starting_style: None,
            view_transition_name: None,
            animation_timeline: AnimationTimeline::Time,
            animation_range: AnimationRange::default(),
        }
    }
}

impl ComputedStyle {
    /// Returns true if this style defines any animations.
    #[inline(always)]
    pub fn has_animations(&self) -> bool {
        !self.animations.is_empty()
    }

    /// Returns true if this style defines any 2D or 3D transform operations.
    #[inline(always)]
    pub fn has_transform(&self) -> bool {
        !self.transform.is_empty()
    }

    /// Returns true if this style defines any visual filters, backdrop filters, clip-paths, or blend modes.
    #[inline(always)]
    pub fn has_visual_effects(&self) -> bool {
        self.mix_blend_mode != BlendMode::Normal
            || self.isolation == Isolation::Isolate
            || self.filter.as_ref().is_some_and(|f| !f.is_empty())
            || self.backdrop_filter.as_ref().is_some_and(|b| !b.is_empty())
            || self.clip_path.as_ref().is_some_and(|c| !c.is_none())
    }

    /// Computes the composite 4x4 matrix for this element's transform given layout width and height.
    #[inline(always)]
    pub fn compute_transform_matrix(&self, width: f32, height: f32) -> Matrix4x4 {
        compute_transform_matrix(&self.transform, width, height, &self.transform_origin)
    }

    /// Evaluates if this element establishes a containing block for `position: fixed`
    /// (and `position: absolute`) descendants per CSS Transforms Level 1 §2 and Filter Effects Level 1 §5.
    #[inline(always)]
    pub fn establishes_fixed_containing_block(&self) -> bool {
        self.has_transform()
            || self.filter.as_ref().is_some_and(|f| !f.is_empty())
            || self.backdrop_filter.as_ref().is_some_and(|b| !b.is_empty())
    }

    /// Evaluates if this element establishes an isolated stacking context per
    /// W3C CSS 2.1 Appendix E, CSS Flexbox §4.3, CSS Grid §5.4, CSS Positioned Layout Level 3 §3.1,
    /// and CSS Compositing Level 1.
    ///
    /// Note: Per CSS 2.1 Appendix E / CSS Overflow Level 3, `overflow != Visible` clips scrollable
    /// content without establishing an atomic stacking context.
    #[inline]
    pub fn establishes_stacking_context_in(
        &self,
        parent_display: Option<Display>,
        is_root: bool,
    ) -> bool {
        if is_root {
            return true;
        }
        let is_positioned = self.position != Position::Static;
        let is_flex_or_grid_item = matches!(
            parent_display,
            Some(Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid)
        );
        let z_index_triggers = self.z_index.is_some() && (is_positioned || is_flex_or_grid_item);
        let fixed_or_sticky = matches!(self.position, Position::Fixed | Position::Sticky);

        z_index_triggers
            || fixed_or_sticky
            || self.opacity < 0.999
            || self.has_transform()
            || self.has_visual_effects()
    }

    /// Evaluates if this element establishes an isolated stacking context without parent display context.
    #[inline]
    pub fn establishes_stacking_context(&self) -> bool {
        self.establishes_stacking_context_in(None, false)
    }
    /// Constructs an unstyled node inheriting inheritable properties from parent with zero heap allocations.
    pub fn inherit_from(parent: &Self) -> Self {
        // Inheritable properties per W3C CSS Cascading and Inheritance Level 4:
        Self {
            color: parent.color,
            font_family: parent.font_family,
            font_size: parent.font_size,
            root_font_size: parent.root_font_size,
            font_weight: parent.font_weight,
            font_style: parent.font_style,
            text_align: parent.text_align,
            line_height: parent.line_height,
            letter_spacing: parent.letter_spacing,
            text_decoration: parent.text_decoration,
            text_transform: parent.text_transform,
            text_overflow: parent.text_overflow,
            white_space: parent.white_space,
            cursor: parent.cursor,
            user_select: parent.user_select,
            pointer_events: parent.pointer_events,
            visibility: parent.visibility,
            caret_color: parent.caret_color,
            border_collapse: parent.border_collapse,
            border_spacing: parent.border_spacing,
            caption_side: parent.caption_side,
            custom_properties: parent.custom_properties.clone(),
            ..Self::default()
        }
    }

    /// Looks up a CSS custom property by AtomId.
    pub fn get_custom_property(&self, key: AtomId) -> Option<AtomId> {
        let map = self.custom_properties.as_ref()?;
        for (k, v) in map.iter().rev() {
            if *k == key {
                return Some(*v);
            }
        }
        None
    }

    /// Sets or overrides a CSS custom property using Copy-On-Write semantics.
    pub fn set_custom_property(&mut self, key: AtomId, value: AtomId) {
        let mut list = match &self.custom_properties {
            Some(arc) => (**arc).clone(),
            None => Vec::with_capacity(4),
        };
        if let Some(pos) = list.iter().position(|(k, _)| *k == key) {
            list[pos].1 = value;
        } else {
            list.push((key, value));
        }
        self.custom_properties = Some(Arc::new(list));
    }

    /// Standard vertical scrollbar gutter width in CSS pixels (matches runtime overlay track width).
    pub const SCROLLBAR_GUTTER_PX: f32 = 10.0;

    /// Returns `(left_gutter, right_gutter)` reserved by CSS `scrollbar-gutter` for vertical
    /// scroll containers (`overflow-y: auto | scroll`).
    #[inline]
    pub fn effective_scrollbar_gutter_h(&self) -> (f32, f32) {
        if !matches!(self.overflow_y, Overflow::Auto | Overflow::Scroll) {
            return (0.0, 0.0);
        }
        match self.scrollbar_gutter {
            ScrollbarGutter::Auto => (0.0, 0.0),
            ScrollbarGutter::Stable => (0.0, Self::SCROLLBAR_GUTTER_PX),
            ScrollbarGutter::StableBothEdges => {
                (Self::SCROLLBAR_GUTTER_PX, Self::SCROLLBAR_GUTTER_PX)
            }
        }
    }

    /// Returns `self.padding` augmented with any horizontal `scrollbar-gutter` reservation so
    /// child content laid out inside `content_box` never overlaps the vertical scrollbar track.
    #[inline]
    pub fn effective_padding_with_scrollbar_gutter(&self) -> EdgeInsets<f32> {
        let (gl, gr) = self.effective_scrollbar_gutter_h();
        if gl == 0.0 && gr == 0.0 {
            return self.padding;
        }
        EdgeInsets {
            top: self.padding.top,
            right: self.padding.right + gr,
            bottom: self.padding.bottom,
            left: self.padding.left + gl,
        }
    }
}
