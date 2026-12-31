// Inspect the scene itself. At icon sizes a whole-page tolerance can
// conceal a missing character or an incorrect tangent.
use super::*;

fn fills(body: &str) -> Vec<(Matrix, Rect)> {
    scene_fills(body, &|family, _, _| Some(font::bundled(family)))
}

fn scene_fills(body: &str, fonts: &font::Resolver<'_>) -> Vec<(Matrix, Rect)> {
    fn visit(nodes: &[Node], base: Matrix, out: &mut Vec<(Matrix, Rect)>) {
        for n in nodes {
            let m = base * n.m;
            match &n.op {
                Kind::Group(g) => visit(&g.children, m, out),
                Kind::Fill(p, ..) => out.push((m, p.bounds().unwrap())),
                _ => (),
            }
        }
    }
    let svg = format!(
        "<svg width='240' height='200' font-family='monospace' font-size='10'>{body}</svg>"
    );
    let scene = parse_with_fonts(&svg, &|_| None, fonts, &|| false).unwrap();
    assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
    let mut out = vec![];
    visit(&scene.nodes, Matrix::ID, &mut out);
    out
}

#[test]
fn kerning_uses_gpos_advances_on_and_off_paths_and_respects_run_boundaries() {
    let bytes = include_bytes!("../../../../tests/data/font/kern.ttf");
    let face = Arc::new(font::Face::parse(bytes.as_slice().into(), 0).unwrap());
    let glyphs = |body: &str| scene_fills(body, &|_, _, _| Some(face.clone()));
    // A advances by 600 units. GPOS gives AB a -55 unit pair, whereas
    // the legacy kern table gives -50. aB has a positive GPOS pair only.
    for (text, second) in [
        ("<text>AB</text>", 5.45),
        ("<text>aB</text>", 7.2),
        ("<text>A<tspan>B</tspan></text>", 5.45),
        ("<text>A<tspan font-size='20'>B</tspan></text>", 6.),
        ("<text font-kerning='none'>AB</text>", 6.),
        ("<text><tspan font-kerning='none'>A</tspan>B</text>", 6.),
        ("<text x='0 30'>AB</text>", 30.),
        ("<text>A<tspan dx='2'>B</tspan></text>", 8.),
        ("<text><textPath path='M0 0H120'>A</textPath>B</text>", 120.),
        ("<text><textPath path='M0 0H120'>AB</textPath></text>", 5.45),
    ] {
        let items = glyphs(text);
        assert_eq!(items.len(), 2);
        let m = items[1].0;
        near(Point::new(m.4, m.5), second, 0.);
    }
    // The first midpoint lands just before the bend when the pair
    // adjusts A's advance, and just after it if we merely move B.
    let items = glyphs("<text><textPath path='M0 10H2.8V70'>AB</textPath></text>");
    let m = items[0].0;
    near(Point::new(m.0, m.1), 10., 0.);
}

fn half() -> f32 {
    let face = font::bundled("monospace");
    face.advance(face.glyph('H').unwrap()) * 0.5
}

fn mid(m: Matrix) -> Point {
    m.map(Point::new(half(), 0.))
}

fn near(p: Point, x: f32, y: f32) {
    assert!(
        (p - Point::new(x, y)).length() < 0.002,
        "{p:?} vs ({x},{y})"
    )
}

#[test]
fn cubic_baselines_follow_arc_distance_and_local_direction() {
    // Independently integrated in f64 with 131,072 chords per cubic.
    // Expected columns give midpoint x, y and derivative angle in degrees.
    for (d, offset, x, y, angle) in [
        (
            "M10 170C60 130 100 210 190 160",
            "26%",
            56.02437,
            160.08011,
            12.19172,
        ),
        (
            "M10 80C80 -90 150 230 210 46",
            "57%",
            127.27454,
            82.25537,
            44.69652,
        ),
        (
            "M10 115C0 114 44 -80 208 94",
            "26%",
            34.10356,
            48.98219,
            -50.75583,
        ),
        (
            "M100 145C80 10 -20 55 120 60",
            "42%",
            72.95913,
            71.17020,
            -126.18387,
        ),
        (
            "M10 90C10 90 81 45 208 120",
            "99.9%",
            207.82046,
            119.89403,
            30.53661,
        ),
        ("M10 110C210 110 210 110 210 110", "94%", 198., 110., 0.),
        (
            "M0 0C300 300 -150 -150 45 45",
            "40%",
            105.05357,
            105.05357,
            -135.,
        ),
        (
            "M18 10C300 310 -40 -44 0 1",
            "45%",
            128.85,
            129.19727,
            49.29100,
        ),
        (
            "M20 5C20 120 0 -120 0 5",
            "23%",
            17.79194,
            37.16831,
            -171.76196,
        ),
    ] {
        let items = fills(&format!(
            "<defs><path id='p' d='{d}'/></defs><text text-anchor='middle'><textPath href='#p' startOffset='{offset}'>H</textPath></text>"
        ));
        assert_eq!(items.len(), 1);
        let m = items[0].0;
        let p = mid(m);
        let distance = (f64::from(p.x) - x).hypot(f64::from(p.y) - y);
        let rotation = f64::from(m.1.atan2(m.0).to_degrees());
        assert!(distance < 0.02, "{d} {offset} error {distance}");
        assert!(
            (rotation - angle).abs() < 0.1,
            "{d} {offset} angle {rotation}"
        );
    }
}

#[test]
fn stationary_points_use_the_visible_side_of_the_tangent() {
    for side in ["left", "right"] {
        let items = fills(&format!(
            "<text text-anchor='middle'><textPath path='M20 40C100 40 100 40 20 40' side='{side}' startOffset='50%'>H</textPath></text>"
        ));
        near(mid(items[0].0), 80., 40.);
        near(Point::new(items[0].0.0, items[0].0.1), -10., 0.);
    }
    let items = fills("<text text-anchor='middle'>
        <textPath path='M5 20 C5 20 5 90 80 90'>H</textPath><textPath path='M5 20 C80 20 80 90 80 90' startOffset='100%'>H</textPath></text>");
    assert_eq!(items.len(), 2);
    near(mid(items[0].0), 5., 20.);
    near(mid(items[1].0), 80., 90.);
    for (m, _) in items {
        near(Point::new(m.0, m.1), 0., 10.);
    }
    // A cusp at t=1/16, and a pair of very close reversals at t=.072
    // and .117. Each glyph lies on the backwards portion of its curve.
    for (path, offset, x) in [
        ("M0 0C2 0 -12 0 -42 0", "0.5%", 0.163125),
        ("M0 0C8.424 0 -77.652 0 741.772 0", "0.1%", 0.704473),
    ] {
        let items = fills(&format!(
            "<text text-anchor='middle'><textPath path='{path}' startOffset='{offset}'>H</textPath></text>"
        ));
        near(mid(items[0].0), x, 0.);
        near(Point::new(items[0].0.0, items[0].0.1), -10., 0.);
    }
}

#[test]
fn only_absolute_start_offsets_use_the_author_path_length() {
    for (len, offset, expected) in [
        ("80", "20", 60.),
        ("80", "2em", 60.),
        ("80", "20%", 50.),
        ("0", "50%", 110.),
        ("-2", "20", 30.),
        ("0", "0", 10.),
    ] {
        let items = fills(&format!(
            "<defs><path id='p' d='M5 15 h100' transform='scale(2)' pathLength='{len}'/></defs>
             <text text-anchor='middle'><textPath href='#p' startOffset='{offset}'>H</textPath></text>"
        ));
        near(mid(items[0].0), expected, 30.);
    }
    let hidden = fills(
        "<defs><path id='p' d='M10 20h90' pathLength='0'/></defs>
       <text><textPath href='#p' startOffset='1'>H</textPath></text>",
    );
    assert!(hidden.is_empty());
}

#[test]
fn path_chunks_keep_span_offsets_and_release_the_following_anchor() {
    let items = fills(
        "<defs><path id='p' d='M10 60H180'/></defs><text x='120' y='77'>
         <textPath href='#p' startOffset='20'>H<tspan x='15' dx='2' dy='3' y='99'>H</tspan></textPath>H</text>",
    );
    assert_eq!(items.len(), 3);
    for ((m, _), (x, y)) in items.iter().zip([(30., 60.), (47., 63.), (180., 60.)]) {
        near(Point::new(m.4, m.5), x, y);
    }
    let centered = fills(
        "<text text-anchor='middle'><textPath path='M10 65H190' startOffset='25%'>H</textPath>H</text>",
    );
    assert_eq!(centered.len(), 2);
    near(mid(centered[0].0), 55., 65.);
    near(mid(centered[1].0), 190., 65.);
}

#[test]
fn hidden_glyphs_still_advance_and_inherited_dy_follows_the_path_normal() {
    let width = 20. * half();
    let items = fills(&format!(
        "<text dy='3'><textPath path='M20 10V100' startOffset='-{width}'>HH</textPath>H</text>"
    ));
    assert_eq!(items.len(), 2);
    near(Point::new(items[0].0.4, items[0].0.5), 17., 10.);
    near(Point::new(items[1].0.4, items[1].0.5), 20., 100.);
}

#[test]
fn path_anchors_include_both_ends_of_negative_advances() {
    // A two-unit backwards step, so the full chunk spans [-4, 0].
    let spacing = -2. - 20. * half();
    for (anchor, first) in [("start", 54.), ("middle", 52.), ("end", 50.)] {
        let items = fills(&format!(
            "<text text-anchor='{anchor}' letter-spacing='{spacing}'><textPath path='M0 60H100' startOffset='50%'>HH</textPath></text>"
        ));
        assert_eq!(items.len(), 2);
        near(Point::new(items[0].0.4, items[0].0.5), first, 60.);
        near(Point::new(items[1].0.4, items[1].0.5), first - 2., 60.);
    }
}

#[test]
fn single_closed_path_wraps_across_its_join_for_one_circuit() {
    let items =
        fills("<text text-anchor='middle'><textPath path='M20 20h20v20h-20z'>HH</textPath></text>");
    assert_eq!(items.len(), 2);
    near(mid(items[0].0), 20., 20. + half() * 10.);
    near(mid(items[1].0), 20. + half() * 10., 20.);
    let letters = 20. - 2. * half() * 10.;
    for offset in ["75%", "-25%", "175%"] {
        let items = fills(&format!(
            "<text letter-spacing='{letters}'><textPath path='M20 20h20v20h-20z' startOffset='{offset}'>HHHHHHHH</textPath></text>"
        ));
        assert_eq!(items.len(), 4);
        near(mid(items[0].0), 20., 40. - half() * 10.);
        near(mid(items[1].0), 20. + half() * 10., 20.);
    }
    let items =
        fills("<text><textPath path='M20 20h20v20h-20z' startOffset='75%'>H</textPath>H</text>");
    near(Point::new(items[1].0.4, items[1].0.5), 20., 40.);
}

#[test]
fn inline_path_precedes_href_and_right_side_reverses_travel() {
    let items = fills(
        "<defs><path id='p' d='M10 20H170'/></defs><text text-anchor='middle'>
         <textPath path='M20 60H180 bad' href='#p' side='right' startOffset='25%'>H</textPath><textPath path='M2 3' href='#p' startOffset='25%'>H</textPath></text>",
    );
    assert_eq!(items.len(), 2);
    near(mid(items[0].0), 140., 60.);
    near(Point::new(items[0].0.0, items[0].0.1), -10., 0.);
    near(mid(items[1].0), 50., 20.);
}

#[test]
fn text_paths_have_a_hard_interval_cap_and_remain_cancellable() {
    let data = "c0 0 0 0 1 0".repeat(32_769);
    let doc = format!("<svg><text><textPath path='M0 0{data}'>H</textPath></text></svg>");
    let scene = parse(doc.as_bytes()).unwrap();
    assert!(
        scene
            .warnings
            .iter()
            .any(|note| note == "SVG text path limit reached")
    );
    assert!(scene.nodes.is_empty());
    let ticks = std::cell::Cell::new(0);
    let stop = || {
        ticks.set(ticks.get() + 1);
        ticks.get() > 200
    };
    assert!(matches!(
        parse_with(&doc, &|_| None, &stop),
        Err("Cancelled")
    ));
}

#[test]
fn strike_uses_the_fonts_y_up_metric_on_a_y_down_baseline() {
    let items = fills("<text x='10' y='20' text-decoration='line-through'>H</text>");
    let r = items.last().unwrap().1;
    let (center, thickness) = font::bundled("monospace").metrics.strike;
    near(
        Point::new(r.y + r.h * 0.5, r.h),
        20. - center * 10.,
        thickness * 10.,
    );
    assert!(r.y + r.h < 20.);
}

#[test]
fn author_length_adjusts_gaps_before_anchoring_and_scales_the_path_tangent() {
    let items = fills("<text x='100' y='10' text-anchor='middle' textLength='25%'>HHH</text>");
    assert_eq!(items.len(), 3);
    let half = half() * 10.;
    for ((m, _), center) in items.iter().zip([70. + half, 100., 130. - half]) {
        near(mid(*m), center, 10.);
        near(Point::new(m.0, m.3), 10., 10.);
    }
    let items = fills(
        "<text text-anchor='middle' textLength='60' lengthAdjust='spacingAndGlyphs'><textPath path='M30 10V190' startOffset='50%'>HHH</textPath></text>",
    );
    assert_eq!(items.len(), 3);
    for ((m, _), y) in items.iter().zip([80., 100., 120.]) {
        near(mid(*m), 30., y);
        near(Point::new(m.2, m.3), -10., 0.);
    }
}

#[test]
fn a_fitted_child_keeps_its_own_width_and_moves_the_following_text() {
    let child = "<tspan textLength='20' lengthAdjust='spacingAndGlyphs'>HH</tspan>";
    let items = fills(&format!("<text x='10' y='20'>{child}H</text>"));
    near(mid(items[0].0), 15., 20.);
    near(mid(items[1].0), 25., 20.);
    near(mid(items[2].0), 30. + half() * 10., 20.);
    for mode in ["spacing", "spacingAndGlyphs"] {
        let items = fills(&format!(
            "<text x='10' y='20' textLength='60' lengthAdjust='{mode}'>H{child}H</text>"
        ));
        near(mid(items[1].0), 35., 20.);
        near(mid(items[2].0), 45., 20.);
        assert!((items[3].0.4 + 2. * half() * items[3].0.0 - 70.).abs() < 0.002);
    }
}

#[test]
fn author_length_counts_offsets_and_spacing_without_stretching_a_single_gapless_letter() {
    let items =
        fills("<text x='5' y='18' dx='3 2 4' letter-spacing='2' textLength='50'>HHH </text>");
    near(mid(items[0].0), 8. + half() * 10., 18.);
    near(mid(items[2].0), 58. - half() * 10., 18.);
    for length in ["-20", "bad", "30"] {
        let items = fills(&format!("<text textLength='{length}'>H</text>"));
        near(mid(items[0].0), half() * 10., 0.);
    }
    // Adding length adjustments must not enlarge the per-character
    // allocation on the common 64-bit path.
    assert!(size_of::<Character>() <= 64);
}

#[test]
fn small_underlines_snap_only_when_upright_and_hinting_is_enabled() {
    // A preserved space has a decoration but no glyph ink, so the two
    // adjacent rows are an unambiguous check of clearance and coverage.
    let label = |mode: &str, transform| {
        let source = format!(
            "<svg width='60' height='50'><text font-size='10' font-family='monospace'
            x='4' y='10' xml:space='preserve' text-decoration='underline'
            text-rendering='{mode}'>    </text></svg>"
        );
        let scene = parse(source.as_bytes()).unwrap();
        let out = render(&scene, 120, 100, transform, [0; 4], &|| false).unwrap();
        assert!(out.warning().is_none());
        out.image.pixels
    };
    let auto = label("auto", Matrix::ID);
    let geometric = label("geometricPrecision", Matrix::ID);
    assert_eq!(auto[10 * 120 + 6][3], 0);
    assert_eq!(auto[11 * 120 + 6][3], 255);
    assert_eq!(auto[12 * 120 + 6][3], 0);
    assert!((1..255).contains(&geometric[11 * 120 + 6][3]));
    for m in [Matrix::scale(2., 2.), Matrix(0., 1., -1., 0., 50., 0.)] {
        let exact = label("geometricPrecision", m);
        assert!(exact.iter().any(|p| p[3] != 0));
        assert_eq!(label("auto", m), exact);
    }
}

#[test]
fn path_rules_follow_the_baseline_include_spaces_and_stay_on_the_guide() {
    let items = fills(
        "<text text-decoration='underline' text-anchor='middle'>
        <textPath path='M30 0V100' startOffset='50%'>H H</textPath></text>",
    );
    assert_eq!(items.len(), 3);
    let line = items[2].1.map(items[2].0);
    assert!(line.right() < 30.);
    near(
        Point::new(line.y, line.bottom()),
        50. - 30. * half(),
        50. + 30. * half(),
    );
    let reversed = fills(
        "<text text-decoration='underline' text-anchor='middle'>
        <textPath path='M30 0V100' side='right' startOffset='50%'>H H</textPath></text>",
    );
    assert!(reversed[2].1.map(reversed[2].0).x > 30.);
    let clipped = fills(
        "<text text-decoration='underline'>
        <textPath path='M0 0H11'>HHHHHHHHH</textPath></text>",
    );
    assert!(clipped.last().unwrap().1.right() <= 11.);
    assert!(
        fills(
            "<text text-decoration='underline'>
        <textPath path='M0 0H11' startOffset='200%'>HH</textPath></text>"
        )
        .is_empty()
    );
}

#[test]
fn a_curved_rule_follows_the_measured_path_and_limits_extreme_spacing() {
    let body = "<text text-decoration='line-through' text-anchor='middle' textLength='100'>
        <textPath path='M0 100Q50 0 100 100' startOffset='50%'>HHHH</textPath></text>";
    let items = fills(body);
    assert_eq!(items.len(), 5);
    let b = items.last().unwrap().1;
    assert!(b.h > 20. && b.y < 50. && b.x > 0. && b.right() < 100.);
    let scene = parse(
        b"<svg><text text-decoration='overline' letter-spacing='1000000'>
        <textPath path='M0 1 Q1000000 1 2000000 2'>AB</textPath></text></svg>",
    )
    .unwrap();
    assert!(
        scene
            .warnings
            .iter()
            .any(|w| w.contains("decoration limit"))
    );
}
