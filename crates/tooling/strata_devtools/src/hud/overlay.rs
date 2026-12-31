use strata_layout::Rect;
use strata_primitives::AtomId;
use strata_render::compositor::{DisplayList, DrawCommand};
use strata_style::types::{Color, FontWeight, TextAlign};

use crate::memory::ArenaInspector;
use crate::profiler::FrameTimelineProfiler;
use crate::time_travel::TimeTravelDebugger;

use super::{HudController, HudLiveTelemetry, HudTab};

impl HudController {
    /// Renders the HUD overlay into the frame display list when visible.
    pub fn render_overlay(
        &self,
        profiler: Option<&FrameTimelineProfiler>,
        display_list: &mut DisplayList,
    ) {
        self.render_overlay_with_context(profiler, None, None, None, display_list);
    }

    /// Renders the HUD overlay backed by live profiler, reactivity, memory, arena, and time-travel state.
    pub fn render_overlay_with_context(
        &self,
        profiler: Option<&FrameTimelineProfiler>,
        live: Option<&HudLiveTelemetry>,
        arena_inspector: Option<&ArenaInspector>,
        time_travel: Option<&TimeTravelDebugger>,
        display_list: &mut DisplayList,
    ) {
        if !self.state.is_visible {
            return;
        }

        let x = self.state.x;
        let y = self.state.y;
        let w = self.state.width;
        let h = self.state.height;

        // 1. HUD Background Panel
        display_list.push(DrawCommand::DrawRect {
            bounds: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            color: Color::rgba(18, 22, 28, 242),
        });

        // Top Accent Border Line
        display_list.push(DrawCommand::DrawRect {
            bounds: Rect {
                x,
                y,
                width: w,
                height: 2.0,
            },
            color: Color::rgb(59, 130, 246),
        });

        // 2. Navigation Bar
        let nav_h = 32.0;
        display_list.push(DrawCommand::DrawRect {
            bounds: Rect {
                x,
                y: y + 2.0,
                width: w,
                height: nav_h,
            },
            color: Color::rgba(26, 31, 40, 250),
        });

        // Title text
        display_list.push(DrawCommand::DrawText {
            origin: (x + 12.0, y + 9.0),
            bounds_width: Some(150.0),
            bounds_height: Some(20.0),
            text_align: TextAlign::Left,
            text: "STRATA DEVTOOLS".to_string(),
            font_size: 11.0,
            line_height: 14.0,
            font_weight: FontWeight::Bold,
            color: Color::rgb(96, 165, 250),
            is_monospace: true,
            font_family: AtomId(0),
        });

        // Diagnostic Tabs
        let tabs = [
            (HudTab::Performance, "Performance"),
            (HudTab::Components, "Components"),
            (HudTab::Reactivity, "Reactivity"),
            (HudTab::Memory, "Memory"),
            (HudTab::TimeTravel, "TimeTravel"),
            (HudTab::Settings, "Settings"),
        ];

        let mut tab_x = x + 160.0;
        for (tab, label) in &tabs {
            let is_active = *tab == self.state.active_tab;
            let tab_w = 90.0;

            if is_active {
                display_list.push(DrawCommand::DrawRect {
                    bounds: Rect {
                        x: tab_x,
                        y: y + 4.0,
                        width: tab_w,
                        height: nav_h - 4.0,
                    },
                    color: Color::rgba(59, 130, 246, 64),
                });
                display_list.push(DrawCommand::DrawRect {
                    bounds: Rect {
                        x: tab_x,
                        y: y + nav_h,
                        width: tab_w,
                        height: 2.0,
                    },
                    color: Color::rgb(59, 130, 246),
                });
            }

            display_list.push(DrawCommand::DrawText {
                origin: (tab_x + 8.0, y + 9.0),
                bounds_width: Some(tab_w - 16.0),
                bounds_height: Some(20.0),
                text_align: TextAlign::Center,
                text: label.to_string(),
                font_size: 11.0,
                line_height: 14.0,
                font_weight: if is_active {
                    FontWeight::Bold
                } else {
                    FontWeight::Normal
                },
                color: if is_active {
                    Color::rgb(255, 255, 255)
                } else {
                    Color::rgb(156, 163, 175)
                },
                is_monospace: false,
                font_family: AtomId(0),
            });

            tab_x += tab_w + 4.0;
        }

        // Close shortcut hint on right
        display_list.push(DrawCommand::DrawText {
            origin: (x + w - 120.0, y + 9.0),
            bounds_width: Some(110.0),
            bounds_height: Some(20.0),
            text_align: TextAlign::Right,
            text: "[F12 to close]".to_string(),
            font_size: 11.0,
            line_height: 14.0,
            font_weight: FontWeight::Normal,
            color: Color::rgb(107, 114, 128),
            is_monospace: true,
            font_family: AtomId(0),
        });

        // 3. Tab Contents
        let content_y = y + nav_h + 8.0;
        match self.state.active_tab {
            HudTab::Performance => {
                self.render_performance_tab(profiler, content_y, display_list);
            }
            HudTab::Components => {
                self.render_components_tab(content_y, display_list);
            }
            HudTab::Reactivity => {
                self.render_reactivity_tab(live, content_y, display_list);
            }
            HudTab::Memory => {
                self.render_memory_tab(live, arena_inspector, content_y, display_list);
            }
            HudTab::TimeTravel => {
                self.render_time_travel_tab(time_travel, content_y, display_list);
            }
            HudTab::Settings => {
                self.render_settings_tab(content_y, display_list);
            }
        }
    }

    /// Returns generated overlay draw commands directly.
    pub fn render_overlay_commands(
        &self,
        profiler: Option<&FrameTimelineProfiler>,
    ) -> Vec<DrawCommand> {
        let mut list = DisplayList::new();
        self.render_overlay(profiler, &mut list);
        list.commands
    }

    /// Returns generated overlay draw commands with full live telemetry context.
    pub fn render_overlay_commands_with_context(
        &self,
        profiler: Option<&FrameTimelineProfiler>,
        live: Option<&HudLiveTelemetry>,
        arena_inspector: Option<&ArenaInspector>,
        time_travel: Option<&TimeTravelDebugger>,
    ) -> Vec<DrawCommand> {
        let mut list = DisplayList::new();
        self.render_overlay_with_context(profiler, live, arena_inspector, time_travel, &mut list);
        list.commands
    }

}
