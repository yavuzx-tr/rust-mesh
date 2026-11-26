//! Visual design: a warm, low-glare dark palette (near-black surfaces, cream text, a
//! terracotta accent) on Discord's familiar four-column layout.

use iced::widget::{button, container, scrollable, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector, border};

const fn rgb(hex: u32) -> Color {
    Color::from_rgb(((hex >> 16) & 0xff) as f32 / 255.0, ((hex >> 8) & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0)
}

/// Color tokens.
pub mod c {
    use super::rgb;
    use iced::Color;

    pub const RAIL: Color = rgb(0x0C0C0B);
    pub const SIDEBAR: Color = rgb(0x131211);
    pub const CHAT: Color = rgb(0x181715);
    pub const DOCK: Color = rgb(0x0F0F0E);
    pub const ELEVATED: Color = rgb(0x22211E);
    pub const INPUT: Color = rgb(0x222120);
    pub const HOVER: Color = rgb(0x1F1E1B);
    pub const ACTIVE: Color = rgb(0x2C2B27);
    pub const BORDER: Color = rgb(0x2E2C28);
    pub const TEXT: Color = rgb(0xF5F4EE);
    pub const TEXT_MUTED: Color = rgb(0xB7B4AA);
    pub const TEXT_FAINT: Color = rgb(0x7D7A72);
    pub const ACCENT: Color = rgb(0xD97757);
    pub const ACCENT_HOVER: Color = rgb(0xE68B6C);
    pub const ACCENT_DEEP: Color = rgb(0xB85F42);
    pub const CREAM: Color = rgb(0xF0E6DA);
    pub const GREEN: Color = rgb(0x23A55A);
    pub const YELLOW: Color = rgb(0xF0B232);
    pub const RED: Color = rgb(0xF23F43);
    pub const LINK: Color = rgb(0x7FB2E5);
    pub const CODE_BG: Color = rgb(0x0F0E0D);
    pub const MENTION: Color = Color { r: 0.85, g: 0.47, b: 0.34, a: 0.14 };
    pub const OVERLAY: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.62 };
}

/// Hex `0xRRGGBB` → color.
pub fn hex(v: u32) -> Color {
    rgb(v)
}

/// The application theme.
pub fn theme() -> Theme {
    Theme::custom(
        "RustMesh".to_string(),
        iced::theme::Palette {
            background: c::CHAT,
            text: c::TEXT,
            primary: c::ACCENT,
            success: c::GREEN,
            warning: c::YELLOW,
            danger: c::RED,
        },
    )
}

pub fn bg(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style { background: Some(Background::Color(color)), text_color: Some(c::TEXT), ..Default::default() }
}

pub fn card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(c::SIDEBAR)),
        text_color: Some(c::TEXT),
        border: Border { color: c::BORDER, width: 1.0, radius: 12.0.into() },
        shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.45), offset: Vector::new(0.0, 8.0), blur_radius: 28.0 },
        snap: true,
    }
}

pub fn popover(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(c::DOCK)),
        text_color: Some(c::TEXT),
        border: Border { color: c::BORDER, width: 1.0, radius: 8.0.into() },
        shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.5), offset: Vector::new(0.0, 6.0), blur_radius: 20.0 },
        snap: true,
    }
}

pub fn rounded(color: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color)),
        text_color: Some(c::TEXT),
        border: border::rounded(radius),
        ..Default::default()
    }
}

pub fn outlined(color: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c::CODE_BG)),
        text_color: Some(c::TEXT),
        border: Border { color, width: 1.0, radius: radius.into() },
        ..Default::default()
    }
}

pub fn overlay(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(c::OVERLAY)), ..Default::default() }
}

fn btn(bg: Option<Color>, fg: Color, radius: f32) -> button::Style {
    button::Style {
        background: bg.map(Background::Color),
        text_color: fg,
        border: border::rounded(radius),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn primary(_: &Theme, s: button::Status) -> button::Style {
    match s {
        button::Status::Hovered | button::Status::Pressed => btn(Some(c::ACCENT_HOVER), c::RAIL, 6.0),
        button::Status::Disabled => btn(Some(c::ACCENT_DEEP), c::TEXT_FAINT, 6.0),
        _ => btn(Some(c::ACCENT), c::RAIL, 6.0),
    }
}

pub fn secondary(_: &Theme, s: button::Status) -> button::Style {
    match s {
        button::Status::Hovered | button::Status::Pressed => btn(Some(c::ACTIVE), c::TEXT, 6.0),
        button::Status::Disabled => btn(Some(c::ELEVATED), c::TEXT_FAINT, 6.0),
        _ => btn(Some(c::ELEVATED), c::TEXT, 6.0),
    }
}

pub fn danger(_: &Theme, s: button::Status) -> button::Style {
    match s {
        button::Status::Hovered | button::Status::Pressed => btn(Some(hex(0xD8363A)), c::TEXT, 6.0),
        _ => btn(Some(c::RED), c::TEXT, 6.0),
    }
}

pub fn ghost(_: &Theme, s: button::Status) -> button::Style {
    match s {
        button::Status::Hovered | button::Status::Pressed => btn(Some(c::HOVER), c::TEXT, 6.0),
        _ => btn(None, c::TEXT_MUTED, 6.0),
    }
}

pub fn link(_: &Theme, s: button::Status) -> button::Style {
    match s {
        button::Status::Hovered => btn(None, c::ACCENT_HOVER, 4.0),
        _ => btn(None, c::LINK, 4.0),
    }
}

/// Sidebar list item (channel, DM, friend tab).
pub fn list_item(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| match (active, s) {
        (true, _) => btn(Some(c::ACTIVE), c::TEXT, 6.0),
        (false, button::Status::Hovered | button::Status::Pressed) => btn(Some(c::HOVER), c::TEXT, 6.0),
        _ => btn(None, c::TEXT_MUTED, 6.0),
    }
}

/// Circular server-rail icon that morphs into a rounded square when active/hovered.
pub fn rail_icon(active: bool, accent: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let hovered = matches!(s, button::Status::Hovered | button::Status::Pressed);
        let radius = if active || hovered { 16.0 } else { 24.0 };
        // The accent (logo) tile stays dark so the terracotta crab keeps its contrast.
        let bg = match (accent, active || hovered) {
            (true, true) => c::ACTIVE,
            (true, false) => c::ELEVATED,
            (false, true) => c::ACCENT_DEEP,
            (false, false) => c::ELEVATED,
        };
        let fg = if accent { c::ACCENT } else { c::TEXT };
        btn(Some(bg), fg, radius)
    }
}

pub fn dock_icon(on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| match (on, s) {
        (true, _) => btn(Some(hex(0x4A2620)), c::RED, 6.0),
        (false, button::Status::Hovered | button::Status::Pressed) => btn(Some(c::HOVER), c::TEXT, 6.0),
        _ => btn(None, c::TEXT_MUTED, 6.0),
    }
}

pub fn media_button(kind: MediaBtn) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        let hovered = matches!(s, button::Status::Hovered | button::Status::Pressed);
        let (bg, fg) = match kind {
            MediaBtn::Hangup => (if hovered { hex(0xD8363A) } else { c::RED }, c::TEXT),
            MediaBtn::On => (if hovered { c::ACCENT_HOVER } else { c::ACCENT }, c::RAIL),
            MediaBtn::Off => (if hovered { c::ACTIVE } else { c::ELEVATED }, c::TEXT),
            MediaBtn::Alert => (if hovered { hex(0x5A2A25) } else { hex(0x4A2620) }, c::RED),
        };
        btn(Some(bg), fg, 24.0)
    }
}

#[derive(Clone, Copy)]
pub enum MediaBtn {
    On,
    Off,
    Alert,
    Hangup,
}

pub fn input(_: &Theme, s: text_input::Status) -> text_input::Style {
    let focused = matches!(s, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(c::INPUT),
        border: Border { color: if focused { c::ACCENT } else { c::BORDER }, width: 1.0, radius: 8.0.into() },
        icon: c::TEXT_MUTED,
        placeholder: c::TEXT_FAINT,
        value: c::TEXT,
        selection: Color { a: 0.35, ..c::ACCENT },
    }
}

pub fn composer_input(_: &Theme, _s: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 0.0.into() },
        icon: c::TEXT_MUTED,
        placeholder: c::TEXT_FAINT,
        value: c::TEXT,
        selection: Color { a: 0.35, ..c::ACCENT },
    }
}

pub fn scroller(_: &Theme, s: scrollable::Status) -> scrollable::Style {
    let hovered = matches!(s, scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. });
    let rail = scrollable::Rail {
        background: None,
        border: border::rounded(4),
        scroller: scrollable::Scroller {
            background: Background::Color(if hovered { c::BORDER } else { Color { a: 0.0, ..c::BORDER } }),
            border: border::rounded(4),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(c::ELEVATED),
            border: border::rounded(6),
            shadow: Shadow::default(),
            icon: c::TEXT,
        },
    }
}

/// Presence status color.
pub fn status_color(s: core_identity::PresenceStatus) -> Color {
    hex(s.color())
}

/// Deterministic avatar fallback color from a public key.
pub fn avatar_color(pk: &core_identity::PublicId) -> Color {
    const PALETTE: [u32; 8] = [0xD97757, 0x6A9BD1, 0x7FB069, 0xC97FC2, 0xE0B04F, 0x56B6B0, 0xD9655B, 0x8E8BD6];
    hex(PALETTE[(pk.as_bytes()[0] as usize) % PALETTE.len()])
}
