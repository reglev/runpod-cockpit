use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, color, mouse, theme::Palette};
use std::{fs, path::PathBuf};

pub const INK: Color = color!(0xf1f5ff);
pub const MUTED: Color = color!(0xb2bfd2);
pub const RED: Color = color!(0xff8997);
pub const GOLD: Color = color!(0xffc373);
pub const GREEN: Color = color!(0x82e8ae);

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Design {
    #[default]
    Aurora,
    Darkmode,
    Papier,
}

impl std::fmt::Display for Design {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub bg: Color,
    pub panel: Color,
    pub field: Color,
    pub edge: Color,
    pub accent: Color,
    pub secondary: Color,
}

impl Design {
    pub const ALL: [Self; 3] = [Self::Aurora, Self::Darkmode, Self::Papier];
    fn file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("runpod-cockpit/theme"))
    }
    pub fn load() -> Self {
        let name = Self::file()
            .and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default();
        Self::ALL
            .into_iter()
            .find(|d| d.to_string() == name.trim())
            .unwrap_or_default()
    }
    pub fn save(self) -> std::io::Result<()> {
        let path = Self::file().ok_or_else(|| std::io::Error::other("Kein Konfigurationspfad"))?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, self.to_string())
    }
    pub fn colors(self) -> Colors {
        let [bg, panel, field, edge, accent, secondary] = match self {
            Self::Aurora => [
                color!(0x080e19),
                color!(0x111c2d),
                color!(0x1b2b41),
                color!(0x2a3b54),
                color!(0x56f2d0),
                color!(0x839fff),
            ],
            Self::Darkmode => [
                color!(0x050505),
                color!(0x141414),
                color!(0x242424),
                color!(0x393939),
                color!(0xb4f797),
                color!(0xdedede),
            ],
            Self::Papier => [
                color!(0x202932),
                color!(0x303d49),
                color!(0x415263),
                color!(0x526578),
                color!(0xa3d9ff),
                color!(0xd8eaff),
            ],
        };
        Colors {
            bg,
            panel,
            field,
            edge,
            accent,
            secondary,
        }
    }
    pub fn theme(self) -> Theme {
        let c = self.colors();
        Theme::custom(
            self.to_string(),
            Palette {
                background: c.bg,
                text: INK,
                primary: c.accent,
                success: GREEN,
                warning: GOLD,
                danger: RED,
            },
        )
    }
}

pub enum Art {
    Banner(Design, f32, Color),
    Metric(usize, Colors),
}

impl<M> canvas::Program<M> for Art {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let p = Point::new;
        match *self {
            Self::Banner(Design::Papier, _, signal) => {
                for x in (4..w as usize).step_by(12) {
                    for y in [-12., 0., 12.] {
                        frame.fill(&Path::circle(p(x as f32, h / 2. + y), 1.7), signal);
                    }
                }
            }
            Self::Banner(d, phase, signal) => {
                let c = d.colors();
                let dark = d == Design::Darkmode;
                let n = if dark { 10 } else { 16 };
                for i in (0..=n).rev() {
                    let t = i as f32 / n as f32;
                    let mix = |a: f32, b: f32| a + (b - a) * t;
                    let (a, b) = (c.accent, c.secondary);
                    let ink = if dark {
                        signal.scale_alpha(0.18 + 0.82 * (1. - t).powi(2))
                    } else {
                        Color::from_rgba(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), 0.85)
                    };
                    // Aurora folds in place like a curtain instead of travelling like a pulse.
                    let fold = 1.15 * (phase + 1.6 * t).sin();
                    let drift = 1.4 * (0.63 * phase - 2. * t).cos();
                    let path = Path::new(|line| {
                        for j in 0..=120 {
                            let x = j as f32 / 120.;
                            let env = (std::f32::consts::PI * x).sin();
                            let y = if dark {
                                0.5 + env
                                    * 0.39
                                    * (0.68 * (15. * x - phase + t * 2.1).sin()
                                        + 0.32 * (23. * x - 1.7 * phase - t * 1.6).sin())
                            } else {
                                0.5 + env
                                    * env
                                    * (0.32 * (10. * x + 2. * t + fold).sin()
                                        + 0.14 * (5. * x - 4. * t + drift).cos())
                            };
                            let at = p(x * w, y * h);
                            if j == 0 {
                                line.move_to(at)
                            } else {
                                line.line_to(at)
                            }
                        }
                    });
                    frame.stroke(&path, Stroke::default().with_color(ink));
                }
            }
            Self::Metric(i, c) => {
                let ink = if i == 0 { c.accent } else { c.secondary };
                frame.fill(&Path::circle(p(20., 20.), 20.), c.field);
                let stroke = Stroke::default().with_color(ink).with_width(1.8);
                let path = Path::new(|b| match i {
                    0 => {
                        b.rectangle(p(10., 13.), Size::new(20., 14.));
                        b.move_to(p(10., 18.));
                        b.line_to(p(30., 18.));
                        b.move_to(p(14., 23.));
                        b.line_to(p(19., 23.));
                    }
                    1 => {
                        for y in [11., 22.] {
                            b.rectangle(p(10., y), Size::new(20., 7.));
                            b.move_to(p(14., y + 3.5));
                            b.line_to(p(17., y + 3.5));
                        }
                    }
                    2 => {
                        b.move_to(p(8., 21.));
                        for (x, y) in [(14., 21.), (18., 11.), (22., 29.), (26., 21.), (32., 21.)] {
                            b.line_to(p(x, y));
                        }
                    }
                    _ => {
                        b.move_to(p(10., 25.));
                        b.bezier_curve_to(p(6., 7.), p(34., 7.), p(30., 25.));
                        b.move_to(p(20., 23.));
                        b.line_to(p(25., 17.));
                    }
                });
                frame.stroke(&path, stroke);
            }
        }
        vec![frame.into_geometry()]
    }
}
