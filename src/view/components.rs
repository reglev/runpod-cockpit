//! Shared widgets and button styles for the dashboard and dialogs.
use super::Ui;
use crate::{
    Dialog, Msg,
    design::{Colors, INK, MUTED, RED},
};
use iced::{
    Alignment::Center,
    Color, Fill, Shadow, Vector, border,
    widget::{button, container, row, space, text},
};

pub(super) fn panel<'a>(c: Colors, body: impl Into<Ui<'a>>) -> container::Container<'a, Msg> {
    container(body).padding(14).style(move |_| {
        container::Style::default()
            .background(c.panel)
            .border(border::rounded(12).width(1).color(c.edge))
    })
}
pub(super) fn badge(label: &str, ink: Color) -> Ui<'_> {
    container(text(label).color(ink).size(13))
        .padding([4, 9])
        .style(move |_| {
            container::Style::default()
                .background(ink.scale_alpha(0.12))
                .border(border::rounded(6))
        })
        .into()
}
pub(super) fn btn(label: &str, msg: Option<Msg>) -> button::Button<'_, Msg> {
    button(text(label).size(15))
        .padding([8, 13])
        .on_press_maybe(msg)
        .style(secondary)
}

pub(super) fn shortcut_button<'a>(
    label: &'a str,
    hint: String,
    msg: Option<Msg>,
) -> button::Button<'a, Msg> {
    button(
        row![text(label).size(15), text(hint).size(11)]
            .align_y(Center)
            .spacing(9),
    )
    .padding([8, 12])
    .on_press_maybe(msg)
    .style(secondary)
}

/// Keep the hit area and the visual highlight identical, including empty space.
pub(super) fn clickable_panel<'a>(
    colors: Colors,
    content: impl Into<Ui<'a>>,
    msg: Option<Msg>,
) -> button::Button<'a, Msg> {
    button(content)
        .on_press_maybe(msg)
        .width(Fill)
        .padding(14)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let pressed = status == button::Status::Pressed;
            button::Style {
                background: Some(
                    if pressed {
                        colors.edge
                    } else if hovered {
                        colors.field
                    } else {
                        colors.panel
                    }
                    .into(),
                ),
                text_color: INK,
                border: border::rounded(12)
                    .width(if hovered { 2. } else { 1. })
                    .color(if hovered { colors.accent } else { colors.edge }),
                shadow: if hovered {
                    Shadow {
                        color: colors.accent.scale_alpha(0.20),
                        offset: Vector::new(0., 2.),
                        blur_radius: 10.,
                    }
                } else {
                    Shadow::default()
                },
                ..Default::default()
            }
        })
}
fn secondary(theme: &iced::Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let (bg, ink, edge) = match status {
        button::Status::Hovered => (
            palette.background.strong.color,
            INK,
            theme.palette().primary,
        ),
        button::Status::Pressed => (
            theme.palette().primary,
            theme.palette().background,
            theme.palette().primary,
        ),
        button::Status::Disabled => (
            Color::TRANSPARENT,
            MUTED.scale_alpha(0.65),
            MUTED.scale_alpha(0.14),
        ),
        _ => (palette.background.weak.color, INK, MUTED.scale_alpha(0.28)),
    };
    button::Style {
        background: Some(bg.into()),
        text_color: ink,
        border: border::rounded(7).width(1).color(edge),
        ..Default::default()
    }
}
pub(super) fn primary(theme: &iced::Theme, status: button::Status) -> button::Style {
    if status == button::Status::Disabled {
        return secondary(theme, status);
    }
    button::Style {
        border: border::rounded(7),
        ..button::primary(theme, status)
    }
}
pub(super) fn danger(theme: &iced::Theme, status: button::Status) -> button::Style {
    if status == button::Status::Disabled {
        return secondary(theme, status);
    }
    if status == button::Status::Active {
        return button::Style {
            background: Some(RED.scale_alpha(0.1).into()),
            text_color: RED,
            border: border::rounded(7).width(1).color(RED.scale_alpha(0.5)),
            ..Default::default()
        };
    }
    button::Style {
        border: border::rounded(7),
        ..button::danger(theme, status)
    }
}
pub(super) fn gap() -> iced::widget::Space {
    space().width(Fill)
}
pub(super) fn open(d: Dialog) -> Option<Msg> {
    Some(Msg::Open(d))
}
