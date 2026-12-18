use crate::PdfCraftApp;
use crate::reading_chat::markdown;
use egui_kittest::Harness;

fn visible_glyphs(source: &str, width: f32, zoom: f32) -> Vec<(char, egui::Pos2)> {
    let mut measurements = markdown::Measurements::default();
    let mut harness =
        Harness::builder().with_size(egui::vec2(width, 420.0)).with_pixels_per_point(2.0).with_context_setup(PdfCraftApp::install_runtime).build_ui(
            |ui| {
                craft::ui::runtime::env::with_env(
                    ui,
                    |settings| settings.text_zoom = Some(zoom),
                    |ui| markdown::show(ui, source, &mut measurements, None),
                );
            },
        );
    harness.run_steps(4);
    painted_glyphs(harness.output())
}

fn painted_glyphs(output: &egui::FullOutput) -> Vec<(char, egui::Pos2)> {
    let mut ink = Vec::new();
    for clipped in &output.shapes {
        let egui::Shape::Text(text) = &clipped.shape else { continue };
        for row in &text.galley.rows {
            for glyph in &row.glyphs {
                // Each selectable formula also has an invisible, linear text layer. Only
                // ink reaching the frame's glyph mesh should count as a visible base.
                let Some(vertex) = row.visuals.mesh.vertices.get(glyph.first_vertex as usize) else { continue };
                if glyph.uv_rect.is_nothing() || vertex.color == egui::Color32::TRANSPARENT {
                    continue;
                }
                let baseline = text.pos + row.pos.to_vec2() + glyph.pos.to_vec2();
                if clipped.clip_rect.contains(baseline) {
                    ink.push((glyph.chr, baseline));
                }
            }
        }
    }
    ink
}

#[test]
fn inline_math_shares_the_painted_prose_baseline_across_zoom_and_wrapping() {
    for (width, zoom) in [(620.0, 1.0), (620.0, 1.6), (150.0, 1.0), (180.0, 1.6)] {
        for (source, prose, bases, count) in [
            (r"用 $y_i$ 表示观测值，$\hat{y}_i$ 表示模型预测。", "用表示观测值模型预测", "y𝑦", 2),
            ("误差是 $1/2$。", "误差是。", "1/2", 3),
            ("Use $y_i$ 表示观测值。", "Use表示观测值。", "y𝑦", 1),
        ] {
            let ink = visible_glyphs(source, width, zoom);
            let body: Vec<_> = ink.iter().filter(|(ch, _)| prose.contains(*ch)).collect();
            let math: Vec<_> = ink.iter().filter(|(ch, _)| bases.contains(*ch)).collect();
            assert_eq!(math.len(), count, "missing or duplicated painted base in {source:?}: {ink:?}");
            if source.starts_with('用') {
                let first = body.iter().find(|(ch, _)| *ch == '用').unwrap().1.y;
                let last = body.iter().find(|(ch, _)| *ch == '预').unwrap().1.y;
                assert_eq!(last - first > 9.0 * zoom, width < 200.0, "exercise both single-line and wrapped layouts: {ink:?}");
            }
            for (ch, pos) in math {
                let furthest_baseline = body
                    .iter()
                    .filter(|(_, other)| (other.y - pos.y).abs() < 9.0 * zoom)
                    .max_by(|(_, a), (_, b)| (a.y - pos.y).abs().total_cmp(&(b.y - pos.y).abs()))
                    .unwrap_or_else(|| panic!("no prose on the line containing {ch:?} at {pos:?} in {source:?}: {ink:?}"));
                assert!(
                    (furthest_baseline.1.y - pos.y).abs() <= 0.5,
                    "{ch:?} at {pos:?}, prose {furthest_baseline:?}, width={width}, zoom={zoom}, source={source:?}"
                );
            }
        }
    }
}

#[test]
fn subscript_ink_straddles_the_base_line_in_prose_emphasis_and_table_cells() {
    let source = "矩阵 $M_U$。\n\n**记录 $X_i$。**\n\n| 算符 | 索引 |\n| --- | --- |\n| 量子位 | $Z_j$ |";
    for (width, zoom) in [(640., 1.), (260., 1.6)] {
        let mut measured = markdown::Measurements::default();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(width, 420.))
            .with_pixels_per_point(2.)
            .with_context_setup(PdfCraftApp::install_runtime)
            .build_ui(|ui| {
                craft::ui::runtime::env::with_env(ui, |env| env.text_zoom = Some(zoom), |ui| markdown::show(ui, source, &mut measured, None))
            });
        harness.run_steps(4);
        let drawn = |expected: &[&str]| {
            harness
                .output()
                .shapes
                .iter()
                .find_map(|entry| {
                    let egui::Shape::Text(t) = &entry.shape else { return None };
                    if !expected.contains(&t.galley.text()) || t.galley.job.sections[0].format.color.a() == 0 {
                        return None;
                    }
                    let row = &t.galley.rows[0];
                    let baseline = t.pos.y + row.pos.y + row.glyphs[0].pos.y;
                    let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                    entry.clip_rect.intersects(ink).then_some((ink, baseline))
                })
                .unwrap_or_else(|| panic!("missing visible formula glyph {expected:?}"))
        };
        for (base, index) in [(["M", "𝑀"], ["U", "𝑈"]), (["X", "𝑋"], ["i", "𝑖"]), (["Z", "𝑍"], ["j", "𝑗"])] {
            let (body, baseline) = drawn(&base);
            let (script, lower) = drawn(&index);
            assert!(
                lower > baseline && script.top() < baseline && script.bottom() > baseline,
                "the {index:?} in {base:?} should tuck against the base: base {body:?} at {baseline}, index {script:?} at {lower}"
            );
            assert!(script.center().x > body.center().x && script.left() - body.right() < script.width());
        }
    }
}

#[test]
fn selecting_formula_text_preserves_its_typeset_ink() {
    let mut measurements = markdown::Measurements::default();
    let mut h = Harness::builder().with_size(egui::vec2(640., 240.)).with_context_setup(PdfCraftApp::install_runtime).build_ui(|ui| {
        markdown::show(ui, "前 $I,X,Y,Z$ 再把 $X$ 变成 $Z$ 后。", &mut measurements, None);
    });
    h.run_steps(4);
    let unselected = painted_glyphs(h.output());
    let glyph_pos = |needle| unselected.iter().find(|(ch, _)| *ch == needle).unwrap().1 - egui::vec2(0., 4.);
    let (from, to) = (glyph_pos('前'), glyph_pos('后'));
    h.hover_at(from);
    h.step();
    h.drag_at(from);
    h.step();
    h.hover_at(to);
    h.step();
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.step();
    h.event(egui::Event::Copy);
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if text.contains("I,X,Y,Z"))));
    assert!(
        h.output().shapes.iter().any(|entry| {
            let egui::Shape::Text(text) = &entry.shape else { return false };
            text.galley.text() == "I,X,Y,Z"
                && text.galley.rows.iter().any(|row| row.visuals.mesh.vertices.iter().any(|v| v.uv == egui::epaint::WHITE_UV && v.color.a() > 0))
        }),
        "the selected formula still needs its highlight"
    );
    assert_eq!(painted_glyphs(h.output()), unselected, "selecting a formula should paint only the selection background under its existing glyphs");
}
