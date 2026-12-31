/// Operating mode of the platform window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowMode {
    #[default]
    Windowed,
    BorderlessFullscreen,
    ExclusiveFullscreen,
    Minimized,
    Maximized,
}

/// Window frame decoration style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowDecoration {
    /// Standard operating-system titlebar and resize frame.
    #[default]
    NativeOs,
    /// Frameless opaque window with client-rendered titlebar and client-side edge resize.
    ClientSideDecorations,
    /// Frameless transparent RGBA window with client-side edge resize.
    FramelessTransparent,
}

/// Operating system color scheme / theme preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Cursor icon style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CursorIcon {
    #[default]
    Default,
    Pointer,
    Text,
    Crosshair,
    Move,
    NotAllowed,
    Wait,
    Grab,
    Grabbing,
    ResizeN,
    ResizeS,
    ResizeE,
    ResizeW,
    ResizeNe,
    ResizeNw,
    ResizeSe,
    ResizeSw,
    ColResize,
    RowResize,
    Help,
    None,
}

/// Monitor workarea placement and sticky docking anchor for a platform window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

impl WindowAnchor {
    /// Returns true if this anchor pins ("sticks") the window to a monitor workarea corner.
    pub const fn is_sticky_dock(self) -> bool {
        matches!(
            self,
            Self::TopLeft | Self::TopRight | Self::BottomLeft | Self::BottomRight
        )
    }

    /// Computes target `(x, y)` coordinates within a monitor workarea for a window of `(win_w, win_h)`.
    pub const fn compute_position(
        self,
        workarea_x: i32,
        workarea_y: i32,
        workarea_w: i32,
        workarea_h: i32,
        win_w: i32,
        win_h: i32,
    ) -> (i32, i32) {
        match self {
            Self::TopLeft => (workarea_x, workarea_y),
            Self::TopRight => (workarea_x + workarea_w - win_w, workarea_y),
            Self::BottomLeft => (workarea_x, workarea_y + workarea_h - win_h),
            Self::BottomRight => (
                workarea_x + workarea_w - win_w,
                workarea_y + workarea_h - win_h,
            ),
            Self::Center => (
                workarea_x + (workarea_w - win_w) / 2,
                workarea_y + (workarea_h - win_h) / 2,
            ),
        }
    }
}

/// Visual styling and positioning configuration for native hover tooltips
/// (`title` and button/image `alt` attributes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoverTooltipStyle {
    /// Background fill color of the tooltip surface.
    pub background_color: strata_style::types::Color,
    /// Border stroke color of the tooltip surface.
    pub border_color: strata_style::types::Color,
    /// Foreground color of the tooltip text.
    pub text_color: strata_style::types::Color,
    /// Drop shadow color beneath the tooltip surface (alpha `0` disables the shadow).
    pub shadow_color: strata_style::types::Color,
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Line-height multiplier relative to `font_size`.
    pub line_height: f32,
    /// Horizontal inner padding in logical pixels.
    pub padding_x: f32,
    /// Vertical inner padding in logical pixels.
    pub padding_y: f32,
    /// Corner border radius in logical pixels.
    pub corner_radius: f32,
    /// Border thickness in logical pixels (`0.0` disables the border).
    pub border_width: f32,
    /// Maximum text wrapping width in logical pixels.
    pub max_width: f32,
    /// Horizontal offset from the pointer anchor in logical pixels.
    pub cursor_offset_x: f32,
    /// Vertical offset from the pointer anchor in logical pixels.
    pub cursor_offset_y: f32,
}

impl Default for HoverTooltipStyle {
    fn default() -> Self {
        Self {
            background_color: strata_style::types::Color::new(18, 22, 29, 242),
            border_color: strata_style::types::Color::new(255, 255, 255, 34),
            text_color: strata_style::types::Color::new(241, 245, 249, 255),
            shadow_color: strata_style::types::Color::new(0, 0, 0, 110),
            font_size: 12.0,
            line_height: 1.35,
            padding_x: 9.0,
            padding_y: 5.0,
            corner_radius: 6.0,
            border_width: 1.0,
            max_width: 340.0,
            cursor_offset_x: 12.0,
            cursor_offset_y: 18.0,
        }
    }
}

impl HoverTooltipStyle {
    /// Overrides the tooltip background fill color.
    pub const fn with_background_color(mut self, color: strata_style::types::Color) -> Self {
        self.background_color = color;
        self
    }

    /// Overrides the tooltip border stroke color.
    pub const fn with_border_color(mut self, color: strata_style::types::Color) -> Self {
        self.border_color = color;
        self
    }

    /// Overrides the tooltip text foreground color.
    pub const fn with_text_color(mut self, color: strata_style::types::Color) -> Self {
        self.text_color = color;
        self
    }

    /// Overrides the tooltip drop-shadow color (use alpha `0` to disable shadow).
    pub const fn with_shadow_color(mut self, color: strata_style::types::Color) -> Self {
        self.shadow_color = color;
        self
    }

    /// Overrides the tooltip font size in logical pixels.
    pub const fn with_font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    /// Overrides the horizontal and vertical inner padding in logical pixels.
    pub const fn with_padding(mut self, padding_x: f32, padding_y: f32) -> Self {
        self.padding_x = padding_x;
        self.padding_y = padding_y;
        self
    }

    /// Overrides the tooltip corner radius in logical pixels.
    pub const fn with_corner_radius(mut self, corner_radius: f32) -> Self {
        self.corner_radius = corner_radius;
        self
    }

    /// Overrides the tooltip border width in logical pixels (`0.0` disables border).
    pub const fn with_border_width(mut self, border_width: f32) -> Self {
        self.border_width = border_width;
        self
    }

    /// Overrides the maximum wrapping width in logical pixels.
    pub const fn with_max_width(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    /// Overrides the cursor anchor offset `(x, y)` in logical pixels.
    pub const fn with_cursor_offset(mut self, x: f32, y: f32) -> Self {
        self.cursor_offset_x = x;
        self.cursor_offset_y = y;
        self
    }
}

/// Configuration used when creating or reconfiguring a platform window.
#[derive(Debug, Clone)]
pub struct WindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub min_width: Option<u32>,
    pub min_height: Option<u32>,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub resizable: bool,
    pub mode: WindowMode,
    pub decoration: WindowDecoration,
    pub theme: ThemeMode,
    pub transparent: bool,
    pub always_on_top: bool,
    pub anchor: Option<WindowAnchor>,
    pub dock_bottom_right: bool,
    pub single_instance_id: Option<String>,
    pub vibrancy: crate::vibrancy::VibrancyEffect,
    /// Swapchain presentation mode (`Immediate` / `Mailbox` for uncapped 3D viewports, `Fifo` default).
    pub present_mode: crate::surface::PresentMode,
    /// Optional swapchain presentation mode applied while a text input or code editor is focused
    /// (e.g. `Some(PresentMode::Mailbox)` to avoid FIFO VSync stalls during typing).
    pub text_input_present_mode: Option<crate::surface::PresentMode>,
    /// Configurable 3D MSAA sample count (`1` default, `4` for 4x hardware MSAA when supported).
    pub msaa_samples: u32,
    /// GPU `backdrop-filter` blur strategy (`ExactPerPanel` default, or `SharedQuarterRes` for
    /// 1/4-resolution Dual-Kawase cached glassmorphism across docked panels).
    pub backdrop_blur_mode: strata_render::BackdropBlurMode,
    /// Optional explicit toggle for direct GPU 2D+3D single-pass swapchain presentation
    /// (`Wgpu2DRenderer` + `SharedQuarterRes` blur). `None` follows `STRATA_GPU_2D` / platform default.
    pub gpu_2d: Option<bool>,
    /// Pointer dwell delay before native hover tooltips (`title` / `alt`) become visible.
    pub tooltip_delay: std::time::Duration,
    /// Visual styling and offset configuration for native hover tooltips.
    pub tooltip_style: HoverTooltipStyle,
    /// Maximum pointer travel distance (in logical pixels) between `MouseDown` and `MouseUp`
    /// that still qualifies as a `Click` (default `6.0` px).
    ///
    /// When `click_slop_px > 0.0` and travel is `<= click_slop_px`, `Click` still targets the
    /// original `MouseDown` element even if micro-jitter moved the cursor past its edge.
    /// Pointer travel exceeding `click_slop_px` suppresses `Click` as a drag. Setting `0.0`
    /// enforces strict lowest-common-ancestor hit-testing with zero edge slop.
    pub click_slop_px: f32,
}

impl WindowConfig {
    /// Sets swapchain present mode (e.g. `PresentMode::Immediate` for uncapped framerate).
    pub fn with_present_mode(mut self, present_mode: crate::surface::PresentMode) -> Self {
        self.present_mode = present_mode;
        self
    }

    /// Sets an optional swapchain present mode used while a text input or code editor is focused.
    pub fn with_text_input_present_mode(
        mut self,
        mode: Option<crate::surface::PresentMode>,
    ) -> Self {
        self.text_input_present_mode = mode;
        self
    }

    /// Enables low-latency (`PresentMode::Mailbox`) presentation while a text input or editor
    /// widget holds keyboard focus, restoring `present_mode` on blur.
    pub fn with_low_latency_text_input(mut self, enabled: bool) -> Self {
        self.text_input_present_mode = if enabled {
            Some(crate::surface::PresentMode::Mailbox)
        } else {
            None
        };
        self
    }

    /// Configures 3D MSAA sample count (`1` = disabled, `4` = 4x MSAA when supported by adapter).
    pub fn with_msaa_samples(mut self, samples: u32) -> Self {
        self.msaa_samples = if samples >= 4 { 4 } else { 1 };
        self
    }

    /// Configures GPU `backdrop-filter` blur mode (`SharedQuarterRes` default vs `ExactPerPanel`).
    pub fn with_backdrop_blur_mode(mut self, mode: strata_render::BackdropBlurMode) -> Self {
        self.backdrop_blur_mode = mode;
        self
    }

    /// Explicitly enables or disables direct GPU 2D swapchain presentation (`Wgpu2DRenderer` +
    /// single-pass 2D+3D compositing + `SharedQuarterRes` blur) on supported platforms (R6).
    pub fn with_gpu_2d(mut self, enabled: bool) -> Self {
        self.gpu_2d = Some(enabled);
        self
    }

    /// Configures the dwell delay before native hover tooltips become visible.
    pub fn with_tooltip_delay(mut self, delay: std::time::Duration) -> Self {
        self.tooltip_delay = delay;
        self
    }

    /// Configures the dwell delay in milliseconds before native hover tooltips become visible.
    pub fn with_tooltip_delay_ms(mut self, delay_ms: u64) -> Self {
        self.tooltip_delay = std::time::Duration::from_millis(delay_ms);
        self
    }

    /// Configures visual styling and offset for native hover tooltips.
    pub fn with_tooltip_style(mut self, style: HoverTooltipStyle) -> Self {
        self.tooltip_style = style;
        self
    }

    /// Configures the pointer-movement tolerance (in logical pixels) for `Click` synthesis.
    pub fn with_click_slop_px(mut self, slop_px: f32) -> Self {
        self.click_slop_px = if slop_px.is_finite() {
            slop_px.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Configures the window to enforce a single-instance mutex and focus existing instance on launch.
    pub fn with_single_instance(mut self, app_id: impl Into<String>) -> Self {
        self.single_instance_id = Some(app_id.into());
        self
    }

    /// Configures window backdrop blur and vibrancy (Mica, Acrylic, NSVisualEffectView).
    pub fn with_vibrancy(mut self, vibrancy: crate::vibrancy::VibrancyEffect) -> Self {
        self.vibrancy = vibrancy;
        self
    }

    /// Configures monitor workarea placement or corner docking for this window.
    pub fn with_anchor(mut self, anchor: WindowAnchor) -> Self {
        self.anchor = Some(anchor);
        if anchor == WindowAnchor::BottomRight {
            self.dock_bottom_right = true;
        }
        self
    }

    /// Pins the window to the bottom-right corner of the primary monitor's workarea ("stuck" mode).
    pub fn with_dock_bottom_right(mut self, dock_bottom_right: bool) -> Self {
        self.dock_bottom_right = dock_bottom_right;
        if dock_bottom_right && self.anchor.is_none() {
            self.anchor = Some(WindowAnchor::BottomRight);
        } else if !dock_bottom_right && self.anchor == Some(WindowAnchor::BottomRight) {
            self.anchor = None;
        }
        self
    }

    /// Resolves the effective window anchor, honoring both `anchor` and `dock_bottom_right`.
    pub const fn effective_anchor(&self) -> Option<WindowAnchor> {
        if let Some(anchor) = self.anchor {
            Some(anchor)
        } else if self.dock_bottom_right {
            Some(WindowAnchor::BottomRight)
        } else {
            None
        }
    }

    /// Returns true when the window is docked ("stuck") to a monitor workarea corner.
    pub const fn is_docked(&self) -> bool {
        match self.effective_anchor() {
            Some(anchor) => anchor.is_sticky_dock(),
            None => false,
        }
    }

    /// Computes target `(x, y)` coordinates in the given monitor workarea if an anchor is configured.
    pub const fn compute_anchored_position(
        &self,
        workarea_x: i32,
        workarea_y: i32,
        workarea_w: i32,
        workarea_h: i32,
    ) -> Option<(i32, i32)> {
        match self.effective_anchor() {
            Some(anchor) => Some(anchor.compute_position(
                workarea_x,
                workarea_y,
                workarea_w,
                workarea_h,
                self.width as i32,
                self.height as i32,
            )),
            None => None,
        }
    }

    /// Returns `true` when this window requires a transparent RGBA backing visual and
    /// alpha-composited swapchain (`transparent == true` or [`WindowDecoration::FramelessTransparent`]).
    ///
    /// [`WindowDecoration::ClientSideDecorations`] remains opaque unless `transparent` is
    /// explicitly enabled, avoiding transparent background flicker on desktop apps.
    pub fn uses_transparent_surface(&self) -> bool {
        self.transparent || self.decoration == WindowDecoration::FramelessTransparent
    }

    /// Returns `true` when the platform layer should provide client-side frameless edge/corner
    /// resizing and directional resize cursors.
    ///
    /// Enabled for both opaque [`WindowDecoration::ClientSideDecorations`] and transparent
    /// [`WindowDecoration::FramelessTransparent`] windows whenever resizable and undocked.
    pub fn supports_frameless_resize(&self) -> bool {
        self.resizable
            && !self.is_docked()
            && matches!(
                self.decoration,
                WindowDecoration::ClientSideDecorations | WindowDecoration::FramelessTransparent
            )
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Strata Application".to_string(),
            width: 1280,
            height: 800,
            min_width: Some(320),
            min_height: Some(240),
            max_width: None,
            max_height: None,
            resizable: true,
            mode: WindowMode::Windowed,
            decoration: WindowDecoration::NativeOs,
            theme: ThemeMode::System,
            transparent: false,
            always_on_top: false,
            anchor: None,
            dock_bottom_right: false,
            single_instance_id: None,
            vibrancy: crate::vibrancy::VibrancyEffect::None,
            present_mode: crate::surface::PresentMode::Fifo,
            text_input_present_mode: None,
            msaa_samples: 1,
            backdrop_blur_mode: strata_render::BackdropBlurMode::SharedQuarterRes,
            gpu_2d: None,
            tooltip_delay: std::time::Duration::from_millis(450),
            tooltip_style: HoverTooltipStyle::default(),
            click_slop_px: 6.0,
        }
    }
}

/// Physical display monitor descriptor.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub id: u64,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub refresh_rate: u32,
    pub is_primary: bool,
}

impl MonitorInfo {
    /// Creates a new monitor descriptor.
    pub fn new(
        id: u64,
        name: impl Into<String>,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        scale_factor: f32,
        refresh_rate: u32,
        is_primary: bool,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            x,
            y,
            width,
            height,
            scale_factor,
            refresh_rate,
            is_primary,
        }
    }

    /// Default standard 1080p 1.0x display.
    pub fn standard_1080p() -> Self {
        Self::new(1, "Primary Display", 0, 0, 1920, 1080, 1.0, 60, true)
    }

    /// High-DPI 4K 2.0x display.
    pub fn hidpi_4k() -> Self {
        Self::new(2, "4K UHD Display", 1920, 0, 3840, 2160, 2.0, 120, false)
    }
}
