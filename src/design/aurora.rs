//! Aurora banner. The only inputs are the canvas, elapsed animation seconds and UI state.
use super::{Activity, Design, GOLD, RED};
use iced::{
    Color, Point,
    widget::canvas::{Frame, Path, Stroke},
};

pub(super) fn draw(frame: &mut Frame, seconds: f32, activity: Activity) {
    let (w, h) = (frame.width(), frame.height());
    if w < 32. || h < 16. {
        return;
    }
    let palette = Design::Aurora.colors();
    let (speed, density, brightness) = match activity {
        Activity::Idle => (0., 2, 0.42),
        Activity::Starting => (3.8, 4, 1.),
        Activity::Ready => (1.65, 3, 1.),
        Activity::Other => (0.85, 3, 0.7),
        Activity::Warning => (1.1, 3, 0.75),
        Activity::Error => (0., 3, 0.65),
    };
    let layers = ((w / 54.).round() as usize).clamp(3, 24);
    let step = (w - 24.) / (layers - 1) as f32;
    let count = |i: usize| {
        if i == 0 || i + 1 == layers {
            2
        } else {
            density + i % 2
        }
    };
    let node = |i: usize, j: usize| {
        let seed = i as f32 * 3.71 + j as f32 * 2.39;
        let x = 12. + step * (i as f32 + 0.13 * (seconds * 0.54 + seed).sin());
        let y = h * (j as f32 + 0.5 + 0.22 * (seconds * 0.8 + seed).cos()) / count(i) as f32;
        Point::new(x, y)
    };
    let tint = |i: usize| match activity {
        Activity::Error => RED,
        Activity::Other => palette.secondary,
        _ if i % 3 == 1 => palette.secondary,
        _ => palette.accent,
    };

    // Connect neighbouring layers. Long diagonals fade as the nodes drift apart.
    for i in 0..layers - 1 {
        for j in 0..count(i) {
            let a = node(i, j);
            for k in 0..count(i + 1) {
                let b = node(i + 1, k);
                let opacity = (0.44 - (a.y - b.y).abs() / h * 0.65).max(0.09);
                frame.stroke(
                    &Path::line(a, b),
                    Stroke::default().with_color(tint(i).scale_alpha(opacity * brightness)),
                );
            }
        }
    }
    for i in 0..layers {
        for j in 0..count(i) {
            let beat = (seconds * 3. + i as f32 * 0.6 + j as f32).sin();
            let radius = if activity == Activity::Error {
                2.5 + beat
            } else {
                2.1 + 0.35 * beat
            };
            glow(frame, node(i, j), tint(i).scale_alpha(brightness), radius);
        }
    }
    if speed == 0. {
        return;
    }
    // Each packet follows a continuous route between the moving nodes.
    let spacing = match activity {
        Activity::Starting => 1.25,
        Activity::Ready => 2.3,
        _ => 4.,
    };
    let distance = seconds * speed;
    for n in 0..=((layers - 1) as f32 / spacing).ceil() as usize {
        let position = distance.rem_euclid(spacing) + n as f32 * spacing;
        let i = position as usize;
        if i + 1 >= layers {
            break;
        }
        let route = (distance / spacing).floor() as isize - n as isize;
        let point = |layer: usize| {
            let lane = (route + layer as isize).rem_euclid(3) as f32;
            node(
                layer,
                (lane * 0.5 * (count(layer) - 1) as f32).round() as usize,
            )
        };
        let a = point(i);
        let delta = point(i + 1) - a;
        let head = a + delta * position.fract();
        let tail = a + delta * (position.fract() - 0.24).max(0.);
        let ink = if activity == Activity::Warning {
            GOLD
        } else {
            tint(i + 1)
        };
        frame.stroke(
            &Path::line(tail, head),
            Stroke::default().with_width(1.6).with_color(ink),
        );
        glow(frame, head, ink, 2.6);
        frame.fill(&Path::circle(head, 1.35), Color::WHITE);
    }
}

fn glow(frame: &mut Frame, center: Point, ink: Color, radius: f32) {
    for (scale, alpha) in [(2.9, 0.07), (1.75, 0.19), (1., 1.)] {
        frame.fill(
            &Path::circle(center, radius * scale),
            ink.scale_alpha(alpha),
        );
    }
}
