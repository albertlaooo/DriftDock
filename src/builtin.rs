//! Icons drawn in code for the dock's own items (Dock Settings, Quit), so
//! DriftDock doesn't need any image files.

use std::f32::consts::PI;

use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, LineCap, Paint, PathBuilder, Pixmap, Point,
    SpreadMode, Stroke, Transform,
};

fn gradient(top: f32, bottom: f32, from: Color, to: Color) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(0.0, top),
        Point::from_xy(0.0, bottom),
        vec![GradientStop::new(0.0, from), GradientStop::new(1.0, to)],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = shader;
    }
    paint
}

/// A silver cog.
pub fn gear(px: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(px, px)?;
    let s = px as f32;
    let c = s / 2.0;
    let (outer, root, hole) = (s * 0.46, s * 0.355, s * 0.15);
    let teeth = 8;
    let half_tooth = PI / teeth as f32 * 0.5;

    let mut pb = PathBuilder::new();
    for i in 0..teeth {
        let a = i as f32 * 2.0 * PI / teeth as f32;
        let points = [
            (root, a - half_tooth * 1.25),
            (outer, a - half_tooth * 0.8),
            (outer, a + half_tooth * 0.8),
            (root, a + half_tooth * 1.25),
        ];
        for (k, (r, ang)) in points.iter().enumerate() {
            let (x, y) = (c + r * ang.cos(), c + r * ang.sin());
            if i == 0 && k == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        // Arc along the root circle to the next tooth.
        let next = a + 2.0 * PI / teeth as f32 - half_tooth * 1.25;
        let steps = 6;
        for k in 1..=steps {
            let ang = a + half_tooth * 1.25 + (next - a - half_tooth * 1.25) * k as f32 / steps as f32;
            pb.line_to(c + root * ang.cos(), c + root * ang.sin());
        }
    }
    pb.close();
    pb.push_circle(c, c, hole);
    let path = pb.finish()?;

    let paint = gradient(
        0.0,
        s,
        Color::from_rgba8(238, 241, 246, 255),
        Color::from_rgba8(118, 126, 142, 255),
    );
    pm.fill_path(&path, &paint, FillRule::EvenOdd, Transform::identity(), None);
    let mut edge = Paint {
        anti_alias: true,
        ..Default::default()
    };
    edge.set_color_rgba8(60, 66, 80, 200);
    let stroke = Stroke {
        width: (s / 48.0).max(1.0),
        ..Default::default()
    };
    pm.stroke_path(&path, &edge, &stroke, Transform::identity(), None);
    Some(pm)
}

/// A round red power button.
pub fn power(px: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(px, px)?;
    let s = px as f32;
    let c = s / 2.0;

    let mut pb = PathBuilder::new();
    pb.push_circle(c, c, s * 0.44);
    let disc = pb.finish()?;
    let paint = gradient(
        s * 0.06,
        s * 0.94,
        Color::from_rgba8(236, 86, 80, 255),
        Color::from_rgba8(140, 22, 26, 255),
    );
    pm.fill_path(&disc, &paint, FillRule::Winding, Transform::identity(), None);

    // Ring with a gap at the top, plus the vertical bar.
    let r = s * 0.22;
    let gap = 0.28 * PI;
    let mut pb = PathBuilder::new();
    let steps = 40;
    for k in 0..=steps {
        let ang = -PI / 2.0 + gap + (2.0 * PI - 2.0 * gap) * k as f32 / steps as f32;
        let (x, y) = (c + r * ang.cos(), c + r * ang.sin());
        if k == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.move_to(c, c - r * 1.2);
    pb.line_to(c, c - r * 0.15);
    let symbol = pb.finish()?;
    let mut white = Paint {
        anti_alias: true,
        ..Default::default()
    };
    white.set_color_rgba8(255, 255, 255, 245);
    let stroke = Stroke {
        width: s * 0.075,
        line_cap: LineCap::Round,
        ..Default::default()
    };
    pm.stroke_path(&symbol, &white, &stroke, Transform::identity(), None);
    Some(pm)
}
