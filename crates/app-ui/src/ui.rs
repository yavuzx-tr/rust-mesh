//! Reusable widgets: avatars with presence badges, labels, buttons, section headers.

use iced::widget::{button, column, container, image, space, stack, text, tooltip};
use iced::{Color, Element, Font, Length, Padding, alignment};

use core_identity::{PresenceStatus, PublicId};

use crate::icons::Icon;
use crate::theme::{self, c};

pub const BOLD: Font = Font { weight: iced::font::Weight::Bold, ..Font::with_name("Fira Sans") };
pub const SEMIBOLD: Font = Font { weight: iced::font::Weight::Semibold, ..Font::with_name("Fira Sans") };
pub const MONO: Font = Font::MONOSPACE;

pub fn heading<'a, M: 'a>(s: impl Into<String>, size: u16) -> Element<'a, M> {
    text(s.into()).size(size as f32).font(BOLD).color(c::TEXT).into()
}

/// Uppercase small section header (e.g. "ONLINE — 3").
pub fn section<'a, M: 'a>(s: impl Into<String>) -> Element<'a, M> {
    text(s.into().to_uppercase()).size(11).font(BOLD).color(c::TEXT_FAINT).into()
}

pub fn icon_button<'a, M: Clone + 'a>(icon: Icon, size: f32, msg: Option<M>, tip: Option<String>) -> Element<'a, M> {
    let b = button(container(icon.view(size, c::TEXT_MUTED)).center_x(Length::Fixed(size + 12.0)).center_y(Length::Fixed(size + 12.0)))
        .padding(0)
        .style(theme::ghost)
        .on_press_maybe(msg);
    match tip {
        Some(t) => with_tip(b, t, tooltip::Position::Top),
        None => b.into(),
    }
}

pub fn with_tip<'a, M: 'a>(content: impl Into<Element<'a, M>>, tip: String, pos: tooltip::Position) -> Element<'a, M> {
    tooltip(content, container(text(tip).size(13).color(c::TEXT)).padding([6, 10]).style(theme::popover), pos).gap(6).into()
}

pub fn primary_button<'a, M: Clone + 'a>(s: impl Into<String>, msg: Option<M>) -> Element<'a, M> {
    button(container(text(s.into()).size(14).font(SEMIBOLD)).center_x(Length::Shrink))
        .padding([9, 18])
        .style(theme::primary)
        .on_press_maybe(msg)
        .into()
}

pub fn secondary_button<'a, M: Clone + 'a>(s: impl Into<String>, msg: Option<M>) -> Element<'a, M> {
    button(text(s.into()).size(14).font(SEMIBOLD)).padding([9, 18]).style(theme::secondary).on_press_maybe(msg).into()
}

pub fn danger_button<'a, M: Clone + 'a>(s: impl Into<String>, msg: Option<M>) -> Element<'a, M> {
    button(text(s.into()).size(14).font(SEMIBOLD)).padding([9, 18]).style(theme::danger).on_press_maybe(msg).into()
}

pub fn divider<'a, M: 'a>() -> Element<'a, M> {
    container(space().height(1)).width(Length::Fill).height(1).style(theme::bg(c::BORDER)).into()
}

/// Circular avatar: image if available, otherwise colored initial.
pub fn avatar<'a, M: 'a>(pk: &PublicId, name: &str, handle: Option<image::Handle>, size: f32) -> Element<'a, M> {
    match handle {
        Some(h) => image(h).width(Length::Fixed(size)).height(Length::Fixed(size)).into(),
        None => {
            let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
            container(text(initial).size(size * 0.45).font(BOLD).color(c::RAIL))
                .center_x(Length::Fixed(size))
                .center_y(Length::Fixed(size))
                .style(theme::rounded(theme::avatar_color(pk), size / 2.0))
                .into()
        }
    }
}

/// Small presence badge drawn over the avatar's bottom-right corner.
pub fn status_dot<'a, M: 'a>(status: PresenceStatus, size: f32, ring: Color) -> Element<'a, M> {
    let inner: Element<'a, M> = match status {
        PresenceStatus::Offline | PresenceStatus::Invisible => container(
            container(space()).width(Length::Fixed(size * 0.4)).height(Length::Fixed(size * 0.4)).style(theme::rounded(ring, size)),
        )
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(theme::rounded(theme::status_color(status), size))
        .into(),
        PresenceStatus::DoNotDisturb => container(
            container(space()).width(Length::Fixed(size * 0.55)).height(Length::Fixed(size * 0.18)).style(theme::rounded(ring, 2.0)),
        )
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(theme::rounded(theme::status_color(status), size))
        .into(),
        PresenceStatus::Idle => stack![
            container(space())
                .width(Length::Fixed(size))
                .height(Length::Fixed(size))
                .style(theme::rounded(theme::status_color(status), size)),
            container(space()).width(Length::Fixed(size * 0.6)).height(Length::Fixed(size * 0.6)).style(theme::rounded(ring, size)),
        ]
        .into(),
        PresenceStatus::Online => container(space())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .style(theme::rounded(theme::status_color(status), size))
            .into(),
    };
    container(inner).padding(2).style(theme::rounded(ring, size)).into()
}

/// Avatar with an optional status badge and optional "speaking" ring.
pub fn avatar_with_status<'a, M: 'a>(
    pk: &PublicId,
    name: &str,
    handle: Option<image::Handle>,
    size: f32,
    status: Option<PresenceStatus>,
    ring: Color,
    speaking: bool,
) -> Element<'a, M> {
    let base: Element<'a, M> = if speaking {
        container(avatar(pk, name, handle, size - 4.0))
            .padding(2)
            .style(move |_: &iced::Theme| container::Style {
                border: iced::Border { color: c::GREEN, width: 2.0, radius: (size / 2.0).into() },
                ..Default::default()
            })
            .into()
    } else {
        avatar(pk, name, handle, size)
    };
    match status {
        None => base,
        Some(s) => {
            let dot = (size * 0.32).max(10.0);
            stack![
                container(base).width(Length::Fixed(size + 3.0)).height(Length::Fixed(size + 3.0)),
                container(status_dot(s, dot, ring))
                    .width(Length::Fixed(size + 3.0))
                    .height(Length::Fixed(size + 3.0))
                    .align_x(alignment::Horizontal::Right)
                    .align_y(alignment::Vertical::Bottom),
            ]
            .into()
        }
    }
}

/// A labeled form field.
pub fn field<'a, M: 'a>(label_text: impl Into<String>, input: impl Into<Element<'a, M>>, hint: Option<String>) -> Element<'a, M> {
    let mut col = column![section(label_text), input.into()].spacing(8);
    if let Some(h) = hint {
        col = col.push(text(h).size(12).color(c::TEXT_FAINT));
    }
    col.into()
}

/// Rounded pill badge.
pub fn pill<'a, M: 'a>(s: impl Into<String>, bg: Color, fg: Color) -> Element<'a, M> {
    container(text(s.into()).size(10).font(BOLD).color(fg)).padding(Padding::from([2, 6])).style(theme::rounded(bg, 8.0)).into()
}

/// Render an emoji as a pixel sprite when known, otherwise as text.
pub fn emoji<'a, M: 'a>(e: &str, size: f32) -> Element<'a, M> {
    match crate::mascot::emoji_art(e) {
        Some(art) => {
            let scale = ((size / 8.0).round() as u32).max(1);
            image(crate::mascot::handle(art, scale)).width(Length::Fixed(size)).height(Length::Fixed(size)).into()
        }
        None => text(e.to_string()).size(size).into(),
    }
}

pub fn spacer<'a, M: 'a>() -> Element<'a, M> {
    space::horizontal().into()
}

pub fn centered<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content).center_x(Length::Fill).center_y(Length::Fill).into()
}

/// Human-readable byte size.
pub fn human_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", U[i]) }
}

/// Local-time formatting helpers (offset captured at startup).
pub mod clock {
    use std::sync::OnceLock;
    use time::{OffsetDateTime, UtcOffset};

    static OFFSET: OnceLock<UtcOffset> = OnceLock::new();

    /// Must be called while the process is still single-threaded.
    pub fn init() {
        let _ = OFFSET.set(UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC));
    }

    fn local(ms: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp_nanos(ms as i128 * 1_000_000)
            .unwrap_or(OffsetDateTime::UNIX_EPOCH)
            .to_offset(*OFFSET.get().unwrap_or(&UtcOffset::UTC))
    }

    pub fn hm(ms: i64) -> String {
        let t = local(ms);
        format!("{:02}:{:02}", t.hour(), t.minute())
    }

    pub fn full(ms: i64) -> String {
        let t = local(ms);
        let now = local(core_identity::now_ms());
        if t.date() == now.date() {
            hm(ms)
        } else {
            format!("{:02}.{:02}.{} {:02}:{:02}", t.day(), u8::from(t.month()), t.year(), t.hour(), t.minute())
        }
    }

    pub fn same_group(a: i64, b: i64) -> bool {
        (b - a).abs() < 7 * 60 * 1000
    }
}
