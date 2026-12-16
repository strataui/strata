use strata_primitives::atom::intern;
use strata_primitives::geom::EdgeInsets;
use strata_style::{
    BorderStyle, BoxShadow, CascadeSolver, Color, ComputedStyle, Dimension, Gradient,
    PseudoState, StyleSheet, TailwindEngine,
};

fn style_with_vars(vars: &[(&str, &str)]) -> ComputedStyle {
    let mut style = ComputedStyle::default();
    for &(k, v) in vars {
        style.set_custom_property(intern(k), intern(v));
    }
    style
}

fn apply_all(style: &mut ComputedStyle, classes: &str) {
    for tok in strata_style::tailwind::tokenize_classes(classes) {
        TailwindEngine::apply_class(style, tok);
    }
}

#[test]
fn test_arbitrary_var_bg_border_ring_outline_text_width_opacity() {
    let mut style = style_with_vars(&[
        ("--surface", "#101828"),
        ("--stroke", "#334155"),
        ("--accent", "#38bdf8"),
        ("--outline-c", "#f59e0b"),
        ("--fg", "#f8fafc"),
        ("--font-sz", "1.25rem"),
        ("--panel-w", "320px"),
        ("--alpha", "50%"),
    ]);
    style.root_font_size = 20.0;

    apply_all(
        &mut style,
        "bg-[var(--surface)] border-[var(--stroke)] border-s-[2px] border-e-[4px] ring-2 ring-[var(--accent)] outline-2 outline-[var(--outline-c)] outline-offset-[3px] text-[var(--fg)] text-[var(--font-sz)] w-[var(--panel-w)] opacity-[var(--alpha)]",
    );

    assert_eq!(style.background_color, Some(Color::new(16, 24, 40, 255)));
    assert_eq!(style.border_color, Some(Color::new(51, 65, 85, 255)));
    assert_eq!(style.border_width, EdgeInsets::new(0.0, 4.0, 0.0, 2.0));
    assert_eq!(style.ring_width, Some(2.0));
    assert_eq!(style.ring_color, Some(Color::new(56, 189, 248, 255)));
    assert_eq!(
        style.box_shadow,
        vec![BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_radius: 2.0,
            color: Color::new(56, 189, 248, 255),
            inset: false,
        }]
    );
    assert_eq!(style.outline_width, 2.0);
    assert_eq!(style.outline_style, BorderStyle::Solid);
    assert_eq!(style.outline_color, Some(Color::new(245, 158, 11, 255)));
    assert_eq!(style.outline_offset, 3.0);
    assert_eq!(style.color, Color::new(248, 250, 252, 255));
    assert_eq!(style.font_size, 25.0);
    assert_eq!(style.width, Dimension::Px(320.0));
    assert!((style.opacity - 0.5).abs() < 1e-4);
}

#[test]
fn test_multi_bracket_var_opacity_and_v4_parenthesized_shorthand() {
    let mut style = style_with_vars(&[
        ("--c", "#ff0000"),
        ("--alpha", "0.5"),
        ("--surface", "#0f172a"),
        ("--accent", "#22c55e"),
    ]);

    apply_all(&mut style, "bg-[var(--c)]/[var(--alpha)] ring-1 ring-(--accent)/50");

    assert_eq!(style.background_color, Some(Color::new(255, 0, 0, 128)));
    assert_eq!(style.ring_color, Some(Color::new(34, 197, 94, 128)));
    assert_eq!(
        style.box_shadow,
        vec![BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_radius: 1.0,
            color: Color::new(34, 197, 94, 128),
            inset: false,
        }]
    );

    let mut style2 = style_with_vars(&[("--surface", "#0f172a")]);
    apply_all(&mut style2, "bg-(--surface)");
    assert_eq!(style2.background_color, Some(Color::new(15, 23, 42, 255)));
}

#[test]
fn test_arbitrary_property_fallbacks_current_color_gradient_clear_and_keywords() {
    let mut style = ComputedStyle::default();
    style.color = Color::new(10, 20, 30, 255);
    style.background_gradient = Some(Gradient::Linear {
        angle_deg: 90.0,
        stops: Vec::new(),
    });

    apply_all(
        &mut style,
        "[--panel_bg:#1e293b] [--kw:min-content] [--cur:currentColor] bg-[var(--panel_bg)] border-[var(--cur)] w-[var(--kw)] ring-[var(--missing,#ef4444)]",
    );

    assert_eq!(style.background_color, Some(Color::new(30, 41, 59, 255)));
    assert!(
        style.background_gradient.is_none(),
        "solid bg-[var(...)] must clear prior background_gradient"
    );
    assert_eq!(style.border_color, Some(Color::new(10, 20, 30, 255)));
    assert_eq!(style.width, Dimension::MinContent);
    assert_eq!(style.ring_color, Some(Color::new(239, 68, 68, 255)));
}

#[test]
fn test_cyclic_var_falls_back_cleanly_and_cascade_applies_vars_first() {
    let mut style = style_with_vars(&[("--a", "var(--b)"), ("--b", "var(--a)")]);
    apply_all(&mut style, "bg-[var(--a,#123456)]");
    assert_eq!(style.background_color, Some(Color::new(18, 52, 86, 255)));

    // Same-element cascade: later `--accent` declaration must be visible to earlier `background-color: var(--accent)`.
    let sheet = StyleSheet::parse(
        ".card { background-color: var(--accent); --accent: #0ea5e9; }",
    )
    .expect("valid stylesheet");
    let classes = vec!["card".to_string()];
    let node = strata_style::selector::ElementRef::new("div", &classes, None, &[]);
    let resolved = CascadeSolver::resolve_with_hierarchy_full(
        &node,
        &[],
        &[],
        Some(false),
        Some(false),
        None,
        &[&sheet],
        None,
        &PseudoState::default(),
    );
    assert_eq!(resolved.background_color, Some(Color::new(14, 165, 233, 255)));
}
