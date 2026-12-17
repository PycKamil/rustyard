//! Rustyard's visual identity: quiet neutral surfaces in one plane, depth
//! from fills rather than borders, and the logo orange (#FD5501) kept for
//! primary actions and where you are. Green marks relations and success.

use iced::widget::{button, container, text_input};
use iced::{Border, Color, Font, Shadow, Theme, color, font, theme::Palette};

// iced's text engine asks for "Open Sans" and "Noto Sans Mono", which macOS
// does not ship; bold text then fell back to a monospace face. Name fonts
// every Mac has instead ("System Font", SF Pro, is a variable font whose
// bold the text engine does not pick). Other systems keep the generic
// families.
#[cfg(target_os = "macos")]
const SANS: font::Family = font::Family::Name("Helvetica Neue");
#[cfg(not(target_os = "macos"))]
const SANS: font::Family = font::Family::SansSerif;
#[cfg(target_os = "macos")]
const MONO_FAMILY: font::Family = font::Family::Name("Menlo");
#[cfg(not(target_os = "macos"))]
const MONO_FAMILY: font::Family = font::Family::Monospace;

/// The interface font, also the application's default.
pub const UI: Font = Font {
    family: SANS,
    ..Font::DEFAULT
};
pub const MONO: Font = Font {
    family: MONO_FAMILY,
    ..Font::DEFAULT
};
pub const BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..UI
};
/// Helvetica Neue has no semibold face and would show bold, so macOS uses
/// its medium weight to keep the step between labels and headings.
pub const SEMIBOLD: Font = Font {
    weight: if cfg!(target_os = "macos") {
        font::Weight::Medium
    } else {
        font::Weight::Semibold
    },
    ..UI
};
pub const RADIUS: f32 = 6.0;
/// Corner radius of cards, list rows and the search field.
pub const ROUND: f32 = 8.0;

/// Neutral colours the iced palette has no slot for.
pub struct Forge {
    /// Cards, list rows on hover, soft buttons, fields.
    pub surface: Color,
    /// A surface under the pointer, and controls that sit on a surface.
    pub hover: Color,
    /// A control on a surface, under the pointer.
    pub raised: Color,
    /// Hairlines: the sidebar edge, dialog borders.
    pub line: Color,
    /// The accent as text and small marks; darker in light mode to stay
    /// readable on white.
    pub accent: Color,
    pub on_primary: Color,
}

pub fn forge(theme: &Theme) -> Forge {
    if theme.extended_palette().is_dark {
        Forge {
            surface: color!(0x1a1a1d),
            hover: color!(0x242428),
            raised: color!(0x2f2f34),
            line: color!(0x26262b),
            accent: color!(0xff6a1f),
            on_primary: color!(0x111113),
        }
    } else {
        Forge {
            surface: color!(0xf3f3f4),
            hover: color!(0xe9e9eb),
            raised: color!(0xdcdce0),
            line: color!(0xe4e4e7),
            accent: color!(0xc2410c),
            on_primary: color!(0x111113),
        }
    }
}

pub fn theme(dark: bool) -> Theme {
    if dark {
        Theme::custom(
            "Rustyard Dark",
            Palette {
                background: color!(0x111113),
                text: color!(0xf4f4f5),
                primary: color!(0xfd5501),
                success: color!(0x6dbba6),
                warning: color!(0xd9a441),
                danger: color!(0xf07f6c),
            },
        )
    } else {
        Theme::custom(
            "Rustyard Light",
            Palette {
                background: color!(0xffffff),
                text: color!(0x18181b),
                primary: color!(0xfd5501),
                success: color!(0x2b7060),
                warning: color!(0x8f6212),
                danger: color!(0xb0412d),
            },
        )
    }
}

pub fn accent(theme: &Theme) -> Color {
    forge(theme).accent
}

pub fn muted(theme: &Theme) -> Color {
    // Dark text on white blends paler than white text on black.
    let dark = theme.extended_palette().is_dark;
    Color {
        a: if dark { 0.62 } else { 0.72 },
        ..theme.palette().text
    }
}

pub fn faint(theme: &Theme) -> Color {
    let dark = theme.extended_palette().is_dark;
    Color {
        a: if dark { 0.45 } else { 0.55 },
        ..theme.palette().text
    }
}

fn hovered(status: button::Status) -> bool {
    matches!(status, button::Status::Hovered | button::Status::Pressed)
}

/// The sidebar shares the page background; a hairline separates them.
pub fn sidebar(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.palette().background.into()),
        ..container::Style::default()
    }
}

pub fn divider(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(forge(theme).line.into()),
        ..container::Style::default()
    }
}

/// A block on the page: a hairline outline on the page colour, no fill
/// and no shadow, so lists read as one plane.
pub fn card(theme: &Theme) -> container::Style {
    container::Style {
        border: Border {
            color: forge(theme).line,
            width: 1.0,
            radius: ROUND.into(),
        },
        ..container::Style::default()
    }
}

pub fn panel(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.palette().background.into()),
        border: Border {
            color: forge(theme).line,
            width: 1.0,
            radius: 12.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.28),
            offset: iced::Vector::new(0.0, 12.0),
            blur_radius: 40.0,
        },
        ..container::Style::default()
    }
}

pub fn backdrop(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Color::from_rgba(0.0, 0.0, 0.0, 0.5).into()),
        ..container::Style::default()
    }
}

pub fn code(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(forge(theme).surface.into()),
        border: Border {
            radius: RADIUS.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

#[derive(Clone, Copy)]
pub enum Tone {
    Patina,
    Warn,
    Danger,
    Neutral,
}

fn tone_color(theme: &Theme, tone: Tone) -> Color {
    let p = theme.palette();
    match tone {
        Tone::Patina => p.success,
        Tone::Warn => p.warning,
        Tone::Danger => p.danger,
        Tone::Neutral => muted(theme),
    }
}

/// The colour of a status word, as "Installed" in green.
pub fn tone(theme: &Theme, tone: Tone) -> Color {
    tone_color(theme, tone)
}

/// How closely an alternative matches: green for direct, amber for partial.
pub fn relation(theme: &Theme, direct: bool) -> Color {
    if direct {
        theme.palette().success
    } else {
        theme.palette().warning
    }
}

/// The relation mark: a filled dot for direct, a ring for partial, so the
/// two differ in shape as well as colour.
pub fn relation_dot(direct: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let c = relation(theme, direct);
        container::Style {
            background: direct.then(|| c.into()),
            border: Border {
                color: c,
                width: if direct { 0.0 } else { 1.5 },
                radius: 4.0.into(),
            },
            ..container::Style::default()
        }
    }
}

/// A tinted band behind a message, as the toast.
pub fn tint(tone: Tone) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let c = tone_color(theme, tone);
        container::Style {
            text_color: Some(c),
            background: Some(match tone {
                Tone::Neutral => forge(theme).surface.into(),
                _ => Color { a: 0.12, ..c }.into(),
            }),
            border: Border {
                radius: 10.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        }
    }
}

/// A small filled orange count, as on the Updates entry.
pub fn count(theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(forge(theme).on_primary),
        background: Some(theme.palette().primary.into()),
        border: Border {
            radius: 10.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// Monogram tiles are neutral, so real logos and the accent carry colour.
pub fn tile(theme: &Theme) -> container::Style {
    let f = forge(theme);
    container::Style {
        text_color: Some(muted(theme)),
        background: Some(f.hover.into()),
        border: Border {
            radius: RADIUS.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// The 3 px orange mark beside the current page in the sidebar.
pub fn marker(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.palette().primary.into()),
        border: Border {
            radius: 2.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

pub fn primary(theme: &Theme, status: button::Status) -> button::Style {
    let p = theme.extended_palette();
    let base = p.primary.base.color;
    let bg = match status {
        button::Status::Hovered => Color {
            r: (base.r * 1.06).min(1.0),
            g: (base.g * 1.12).min(1.0),
            b: (base.b * 1.12).min(1.0),
            ..base
        },
        button::Status::Pressed => p.primary.strong.color,
        button::Status::Disabled => Color { a: 0.35, ..base },
        button::Status::Active => base,
    };
    button::Style {
        background: Some(bg.into()),
        text_color: forge(theme).on_primary,
        border: Border {
            radius: RADIUS.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Every action that is not the page's main one: a soft neutral fill, one
/// step above the cards it often sits on.
pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let f = forge(theme);
    let disabled = status == button::Status::Disabled;
    button::Style {
        background: Some(if hovered(status) { f.raised } else { f.hover }.into()),
        text_color: if disabled { faint(theme) } else { theme.palette().text },
        border: Border {
            radius: RADIUS.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Destructive actions read as red text and fill only on hover.
pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    let c = theme.palette().danger;
    button::Style {
        background: hovered(status).then(|| Color { a: 0.12, ..c }.into()),
        text_color: c,
        border: Border {
            radius: RADIUS.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub fn link(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: None,
        text_color: if status == button::Status::Hovered {
            theme.palette().text
        } else {
            accent(theme)
        },
        ..button::Style::default()
    }
}

/// An outlined card that is also a button: it fills under the pointer.
pub fn swap(theme: &Theme, status: button::Status) -> button::Style {
    let f = forge(theme);
    button::Style {
        background: hovered(status).then(|| f.surface.into()),
        text_color: theme.palette().text,
        border: Border {
            color: f.line,
            width: 1.0,
            radius: ROUND.into(),
        },
        ..button::Style::default()
    }
}

/// A list row: invisible until the pointer is over it.
pub fn row(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: hovered(status).then(|| forge(theme).surface.into()),
        text_color: theme.palette().text,
        border: Border {
            radius: ROUND.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// A row that can be picked: it fills under the pointer. The checkbox
/// alone shows whether it is picked.
pub fn pick_row(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: hovered(status).then(|| forge(theme).surface.into()),
        text_color: theme.palette().text,
        border: Border {
            radius: RADIUS.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// A text-only button in muted ink, as "Details" on Oxidize.
pub fn quiet(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: hovered(status).then(|| forge(theme).raised.into()),
        text_color: if hovered(status) {
            theme.palette().text
        } else {
            muted(theme)
        },
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// The "Oxidize your app?" card at the foot of the sidebar.
pub fn promo(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let f = forge(theme);
        button::Style {
            background: (active || hovered(status)).then(|| f.surface.into()),
            text_color: theme.palette().text,
            border: Border {
                color: f.line,
                width: 1.0,
                radius: RADIUS.into(),
            },
            ..button::Style::default()
        }
    }
}

/// A floating bar pinned to the bottom of the page.
pub fn bar(theme: &Theme) -> container::Style {
    let f = forge(theme);
    container::Style {
        background: Some(theme.palette().background.into()),
        border: Border {
            color: f.line,
            width: 1.0,
            radius: 10.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.25),
            offset: iced::Vector::new(0.0, 8.0),
            blur_radius: 28.0,
        },
        ..container::Style::default()
    }
}

/// The track of a segmented control.
pub fn segments(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(forge(theme).surface.into()),
        border: Border {
            radius: RADIUS.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// One option of a segmented control; the chosen one is raised.
pub fn segment(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let f = forge(theme);
        button::Style {
            background: if active {
                Some(theme.palette().background.into())
            } else if hovered(status) {
                Some(f.hover.into())
            } else {
                None
            },
            text_color: if active { theme.palette().text } else { muted(theme) },
            border: Border {
                color: if active { f.line } else { Color::TRANSPARENT },
                width: 1.0,
                radius: 6.0.into(),
            },
            ..button::Style::default()
        }
    }
}

pub fn nav(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let f = forge(theme);
        button::Style {
            background: if active || hovered(status) {
                Some(f.surface.into())
            } else {
                None
            },
            text_color: if active { theme.palette().text } else { muted(theme) },
            border: Border {
                radius: RADIUS.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

pub fn search(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let f = forge(theme);
    let p = theme.palette();
    let focused = matches!(status, text_input::Status::Focused { .. });
    let hover = matches!(status, text_input::Status::Hovered);
    text_input::Style {
        background: if hover && !focused { f.hover } else { f.surface }.into(),
        border: Border {
            color: if focused {
                Color { a: 0.7, ..p.primary }
            } else {
                Color::TRANSPARENT
            },
            width: 1.0,
            radius: ROUND.into(),
        },
        icon: muted(theme),
        placeholder: faint(theme),
        value: p.text,
        selection: Color { a: 0.3, ..p.primary },
    }
}
