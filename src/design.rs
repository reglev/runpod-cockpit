use crate::settings;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Theme, color, mouse, theme::Palette};

pub(crate) const INK: Color = color!(0xf1f5ff);
pub(crate) const MUTED: Color = color!(0xb2bfd2);
pub(crate) const RED: Color = color!(0xff8997);
pub(crate) const GOLD: Color = color!(0xffc373);
pub(crate) const GREEN: Color = color!(0x82e8ae);

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Design {
    #[default]
    Aurora,
    Darkmode,
    Paper,
}

impl std::fmt::Display for Design {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Colors {
    pub bg: Color,
    pub panel: Color,
    pub field: Color,
    pub edge: Color,
    pub accent: Color,
    pub secondary: Color,
}

impl Design {
    pub(crate) const ALL: [Self; 3] = [Self::Aurora, Self::Darkmode, Self::Paper];
    pub(crate) fn load() -> Self {
        match settings::load(settings::Key::Theme)
            .as_deref()
            .map(str::trim)
        {
            Some("Papier" | "Paper") => Self::Paper,
            Some("Darkmode") => Self::Darkmode,
            _ => Self::Aurora,
        }
    }
    /// Keep the theme for the next start. A failure is reported on stderr.
    pub(crate) fn save(self) {
        settings::remember(
            settings::Key::Theme,
            match self {
                Self::Aurora => "Aurora",
                Self::Darkmode => "Darkmode",
                Self::Paper => "Papier",
            },
        );
    }
    pub(crate) fn colors(self) -> Colors {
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
            Self::Paper => [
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
    pub(crate) fn theme(self) -> Theme {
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

mod aurora;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Activity {
    Idle,
    Starting,
    Ready,
    Other,
    Warning,
    Error,
}

impl Activity {
    pub(crate) fn color(self, design: Design) -> Color {
        match self {
            Self::Idle => MUTED,
            Self::Starting if design == Design::Paper => color!(0x64d9ff),
            Self::Other if design == Design::Paper => color!(0xd6acff),
            Self::Starting | Self::Other => design.colors().secondary,
            Self::Ready => GREEN,
            Self::Warning => GOLD,
            Self::Error => RED,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Art {
    Banner(Design, f32, Activity),
}

impl<M> canvas::Program<M> for Art {
    type State = ();
    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let p = Point::new;
        // Tiny Skia tracks the path bounds, excluding the stroke's antialiased
        // fringe. Invalidate the whole banner so moving lines leave no trails.
        let Self::Banner(design, phase, activity) = *self;
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), design.colors().bg);
        match design {
            Design::Aurora => aurora::draw(&mut frame, phase, activity),
            Design::Paper => {
                let signal = activity.color(Design::Paper);
                for x in (4..w as usize).step_by(12) {
                    for y in [-12., 0., 12.] {
                        frame.fill(&Path::circle(p(x as f32, h / 2. + y), 1.7), signal);
                    }
                }
            }
            Design::Darkmode => {
                let signal = activity.color(Design::Darkmode);
                let n = 10;
                for i in (0..=n).rev() {
                    let t = i as f32 / n as f32;
                    let ink = signal.scale_alpha(0.18 + 0.82 * (1. - t).powi(2));
                    let path = Path::new(|line| {
                        for j in 0..=120 {
                            let x = j as f32 / 120.;
                            let env = (std::f32::consts::PI * x).sin();
                            let y = 0.5
                                + env
                                    * 0.39
                                    * (0.68 * (15. * x - phase + t * 2.1).sin()
                                        + 0.32 * (23. * x - 1.7 * phase - t * 1.6).sin());
                            let at = p(x * w, y * h);
                            if j == 0 {
                                line.move_to(at);
                            } else {
                                line.line_to(at);
                            }
                        }
                    });
                    frame.stroke(&path, Stroke::default().with_color(ink));
                }
            }
        }
        vec![frame.into_geometry()]
    }
}
