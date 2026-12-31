//! Box layout, positioning, flexbox, grid, and table style types.

/// Box layout display model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display {
    #[default]
    Block,
    Inline,
    InlineBlock,
    ListItem,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    InlineTable,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableRow,
    TableCell,
    TableCaption,
    TableColumnGroup,
    TableColumn,
    None,
}

/// CSS table layout algorithm mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TableLayout {
    #[default]
    Auto,
    Fixed,
}

/// CSS border collapse model for tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BorderCollapse {
    #[default]
    Separate,
    Collapse,
}

/// CSS table caption placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptionSide {
    #[default]
    Top,
    Bottom,
}

/// Positioning scheme in CSS box layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

/// CSS float property defining element lateral drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
    InlineStart,
    InlineEnd,
}

/// CSS clear property defining clearance below floating boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clear {
    #[default]
    None,
    Left,
    Right,
    Both,
    InlineStart,
    InlineEnd,
}

/// CSS Length and Dimension units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Dimension {
    #[default]
    Auto,
    Px(f32),
    Percent(f32),
    Vw(f32),
    Vh(f32),
    Rem(f32),
    Em(f32),
    Calc(crate::calc::CalcId),
    MinContent,
    MaxContent,
    FitContent(f32),
}

impl Dimension {
    /// Creates a Dimension variant from an AST calc expression.
    pub fn calc(expr: crate::calc::CalcExpr) -> Self {
        Self::Calc(crate::calc::intern_calc(expr))
    }

    /// Resolves the dimension into concrete pixels given a context.
    pub fn resolve_px(
        &self,
        parent_size: f32,
        root_font_size: f32,
        current_font_size: f32,
    ) -> Option<f32> {
        match *self {
            Self::Auto => None,
            Self::Px(px) => Some(px),
            Self::Percent(pct) => Some(parent_size * (pct / 100.0)),
            Self::Vw(vw) => Some(vw), // Handled by viewport context in layout
            Self::Vh(vh) => Some(vh),
            Self::Rem(rem) => Some(rem * root_font_size),
            Self::Em(em) => Some(em * current_font_size),
            Self::Calc(id) => crate::calc::get_calc(id).map(|expr| {
                let ctx = crate::calc::CalcContext {
                    parent_size,
                    root_font_size,
                    current_font_size,
                    viewport_width: 1920.0,
                    viewport_height: 1080.0,
                };
                expr.eval(&ctx)
            }),
            Self::MinContent | Self::MaxContent | Self::FitContent(_) => None,
        }
    }
}

/// Box sizing model (CSS box-sizing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoxSizing {
    #[default]
    BorderBox,
    ContentBox,
}

/// Flex container main axis direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexDirection {
    #[default]
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

/// Flex line wrapping behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

/// Main-axis alignment within flex containers and grid tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JustifyContent {
    #[default]
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Cross-axis alignment for items in flex/grid containers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignItems {
    #[default]
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
    Baseline,
}

/// Self-alignment on the cross-axis overriding container `align-items`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignSelf {
    #[default]
    Auto,
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
    Baseline,
}

/// Individual track sizing breadth used in CSS minmax() functions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridTrackBreadth {
    Auto,
    Px(f32),
    Percent(f32),
    Fr(f32),
    MinContent,
    MaxContent,
}

/// Repetition mode for responsive CSS Grid `repeat(auto-fill | auto-fit, ...)` tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridAutoRepeatMode {
    /// Fills the container with as many tracks as fit; empty trailing tracks retain their size.
    AutoFill,
    /// Fills the container with as many tracks as fit; empty auto-repeated tracks collapse to `0px`.
    AutoFit,
}

/// CSS Grid track sizing definition (W3C CSS Grid Layout Level 2).
#[derive(Debug, Clone, PartialEq)]
pub enum GridTrack {
    Auto,
    Px(f32),
    Percent(f32),
    Fr(f32),
    MinContent,
    MaxContent,
    Subgrid,
    MinMax(GridTrackBreadth, GridTrackBreadth),
    AutoRepeat(GridAutoRepeatMode, Vec<GridTrack>),
}

/// CSS grid-auto-flow property (W3C CSS Grid Level 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridAutoFlow {
    #[default]
    Row,
    Column,
    RowDense,
    ColumnDense,
}

impl GridAutoFlow {
    pub fn is_row(&self) -> bool {
        matches!(self, Self::Row | Self::RowDense)
    }

    pub fn is_dense(&self) -> bool {
        matches!(self, Self::RowDense | Self::ColumnDense)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        let tokens: Vec<&str> = s.split_whitespace().collect();
        match tokens.as_slice() {
            ["row"] => Some(Self::Row),
            ["column"] => Some(Self::Column),
            ["dense"] => Some(Self::RowDense),
            ["row", "dense"] | ["dense", "row"] => Some(Self::RowDense),
            ["column", "dense"] | ["dense", "column"] => Some(Self::ColumnDense),
            _ => None,
        }
    }
}
