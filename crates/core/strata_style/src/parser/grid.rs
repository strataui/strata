//! CSS Grid track list and `grid-template-areas` parsing.

use crate::types::{GridAutoRepeatMode, GridTrack, GridTrackBreadth};

/// Maximum number of tracks expanded from a single template list.
const MAX_GRID_TRACKS: usize = 4096;

/// Parses a CSS `grid-template-columns` or `grid-template-rows` track list.
///
/// Accepted track forms are `auto`, `min-content`, `max-content`,
/// `fit-content(<length>)`, unitless `0`, `<n>px`, `<n>%`, and `<n>fr`.
/// Square-bracket line names such as `[content-start]` are stripped from the
/// token stream.
///
/// `repeat(<count>, <track list>)` expands the inner list `<count>` times.
/// `repeat(auto-fill, ...)` and `repeat(auto-fit, ...)` expand the inner list
/// exactly once because intrinsic repetition needs a layout pass; the tracks are
/// not duplicated to fill the container.
///
/// `minmax(<min>, <max>)` is reduced to a single track: a `1fr` maximum or a
/// `0`/`auto` minimum becomes `1fr`, a fixed minimum paired with an `auto`
/// maximum keeps the minimum, and every other combination keeps the maximum
/// track. Full minimum and maximum track sizing is deferred to the grid solver.
pub fn parse_grid_tracks(value: &str) -> Vec<GridTrack> {
    let mut tracks = Vec::new();
    for token in tokenize_grid_track_tokens(value) {
        expand_grid_track_token(&token, &mut tracks);
        if tracks.len() >= MAX_GRID_TRACKS {
            tracks.truncate(MAX_GRID_TRACKS);
            break;
        }
    }
    tracks
}

fn tokenize_grid_track_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut paren_depth = 0usize;
    let mut in_line_names = false;

    for ch in value.chars() {
        if in_line_names {
            if ch == ']' {
                in_line_names = false;
            }
            continue;
        }

        match ch {
            '[' if paren_depth == 0 => {
                in_line_names = true;
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            '(' => {
                paren_depth += 1;
                current.push(ch);
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                current.push(ch);
            }
            c if c.is_whitespace() && paren_depth == 0 => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }

    if !current.is_empty() {
        tokens.push(current);
    }

    tokens
}

fn expand_grid_track_token(token: &str, out: &mut Vec<GridTrack>) {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return;
    }

    if let Some((name, inner)) = split_grid_function(trimmed) {
        if name.eq_ignore_ascii_case("repeat") {
            if let Some((count_part, list_part)) = split_top_level_comma(inner) {
                let count_trimmed = count_part.trim();
                let inner_tokens = tokenize_grid_track_tokens(list_part);
                if count_trimmed.eq_ignore_ascii_case("auto-fill")
                    || count_trimmed.eq_ignore_ascii_case("auto-fit")
                {
                    let mode = if count_trimmed.eq_ignore_ascii_case("auto-fit") {
                        GridAutoRepeatMode::AutoFit
                    } else {
                        GridAutoRepeatMode::AutoFill
                    };
                    let mut pattern = Vec::new();
                    for inner_token in &inner_tokens {
                        expand_grid_track_token(inner_token, &mut pattern);
                        if pattern.len() >= MAX_GRID_TRACKS {
                            break;
                        }
                    }
                    if !pattern.is_empty() {
                        out.push(GridTrack::AutoRepeat(mode, pattern));
                    }
                } else if let Ok(count) = count_trimmed.parse::<u32>() {
                    if count > 0 {
                        for _ in 0..count {
                            for inner_token in &inner_tokens {
                                expand_grid_track_token(inner_token, out);
                                if out.len() >= MAX_GRID_TRACKS {
                                    return;
                                }
                            }
                        }
                    }
                } else {
                    // Invalid counts expand once.
                    for inner_token in &inner_tokens {
                        expand_grid_track_token(inner_token, out);
                        if out.len() >= MAX_GRID_TRACKS {
                            return;
                        }
                    }
                }
            }
            return;
        }

        if name.eq_ignore_ascii_case("minmax") {
            if let Some((min_part, max_part)) = split_top_level_comma(inner) {
                out.push(resolve_minmax_track(min_part.trim(), max_part.trim()));
            }
            return;
        }
    }

    if let Some(track) = parse_single_grid_track(trimmed) {
        out.push(track);
    }
}

fn split_grid_function(token: &str) -> Option<(&str, &str)> {
    let open = token.find('(')?;
    if !token.ends_with(')') {
        return None;
    }
    Some((&token[..open], &token[open + 1..token.len() - 1]))
}

fn split_top_level_comma(value: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    for (index, ch) in value.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return Some((&value[..index], &value[index + 1..])),
            _ => {}
        }
    }
    None
}

fn parse_single_grid_track(token: &str) -> Option<GridTrack> {
    let lower = token.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    match lower.as_str() {
        "auto" => return Some(GridTrack::Auto),
        "min-content" => return Some(GridTrack::MinContent),
        "max-content" => return Some(GridTrack::MaxContent),
        "subgrid" => return Some(GridTrack::Subgrid),
        _ => {}
    }

    if lower.starts_with("fit-content(") && lower.ends_with(')') {
        return Some(GridTrack::MaxContent);
    }

    if lower == "0" || lower == "0.0" {
        return Some(GridTrack::Px(0.0));
    }

    if let Some(px) = lower.strip_suffix("px") {
        return px.trim().parse::<f32>().ok().map(GridTrack::Px);
    }
    if let Some(pct) = lower.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().map(GridTrack::Percent);
    }
    if let Some(fr) = lower.strip_suffix("fr") {
        return fr.trim().parse::<f32>().ok().map(GridTrack::Fr);
    }

    None
}

fn parse_grid_breadth(token: &str) -> Option<GridTrackBreadth> {
    let lower = token.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    match lower.as_str() {
        "auto" => return Some(GridTrackBreadth::Auto),
        "min-content" => return Some(GridTrackBreadth::MinContent),
        "max-content" => return Some(GridTrackBreadth::MaxContent),
        "0" | "0.0" => return Some(GridTrackBreadth::Px(0.0)),
        _ => {}
    }

    if let Some(px) = lower.strip_suffix("px") {
        return px.trim().parse::<f32>().ok().map(GridTrackBreadth::Px);
    }
    if let Some(pct) = lower.strip_suffix('%') {
        return pct
            .trim()
            .parse::<f32>()
            .ok()
            .map(GridTrackBreadth::Percent);
    }
    if let Some(fr) = lower.strip_suffix("fr") {
        return fr.trim().parse::<f32>().ok().map(GridTrackBreadth::Fr);
    }

    None
}

fn resolve_minmax_track(min: &str, max: &str) -> GridTrack {
    let min_b = parse_grid_breadth(min).unwrap_or(GridTrackBreadth::Auto);
    let max_b = parse_grid_breadth(max).unwrap_or(GridTrackBreadth::Auto);
    GridTrack::MinMax(min_b, max_b)
}

/// Parses `grid-template-areas` value into a 2D matrix of area name tokens per W3C CSS Grid Level 2 §7.3.
/// Quotes delineate rows; whitespace separates columns within rows.
/// Unnamed empty cell tokens (`.`) are preserved as `"."`.
pub fn parse_grid_template_areas(input: &str) -> Vec<Vec<String>> {
    let trimmed = input.trim();
    if trimmed.eq_ignore_ascii_case("none") || trimmed.is_empty() {
        return Vec::new();
    }

    let mut rows = Vec::new();
    if trimmed.contains('"') || trimmed.contains('\'') {
        let mut in_quote = false;
        let mut quote_char = '"';
        let mut current_row = String::new();

        for ch in trimmed.chars() {
            if !in_quote && (ch == '"' || ch == '\'') {
                in_quote = true;
                quote_char = ch;
                current_row.clear();
            } else if in_quote && ch == quote_char {
                in_quote = false;
                let cells: Vec<String> = current_row
                    .split_whitespace()
                    .map(|s| s.to_string())
                    .collect();
                if !cells.is_empty() {
                    rows.push(cells);
                }
                current_row.clear();
            } else if in_quote {
                current_row.push(ch);
            }
        }
    } else {
        for line in trimmed.lines() {
            let cells: Vec<String> = line.split_whitespace().map(|s| s.to_string()).collect();
            if !cells.is_empty() {
                rows.push(cells);
            }
        }
    }

    rows
}
