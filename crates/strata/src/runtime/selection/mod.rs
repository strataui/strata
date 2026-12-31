//! Text input layout synchronization, caret offset calculation, and caret rendering.

mod caret;
mod focus_sync;
mod layout_lines;

#[derive(Debug, Clone)]
pub(crate) struct VisualTextLine {
    pub start_char: usize,
    pub end_char: usize,
    pub next_start: usize,
    pub y: f32,
    pub ends_hard: bool,
}
