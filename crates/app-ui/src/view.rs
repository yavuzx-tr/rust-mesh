//! Onboarding screens and the four-column main layout.

use core_guild::{ChannelKind, GuildState, Permissions, Relationship};
use core_identity::{PresenceStatus, PublicId};
use iced::widget::{
    Column, button, column, container, image, mouse_area, opaque, pin, rich_text, row, scrollable, slider, space, span, stack, text,
    text_input, tooltip,
};
use iced::{Alignment, Border, Color, Element, Length, Padding, alignment};
use net_p2p::DisplayMessage;
use storage_vault::AttachmentKind;

use crate::app::{App, DeviceMenu, EMOJIS, FriendsTab, MediaState, MenuAction, Message, QUICK_REACTIONS, Screen, View};
use crate::i18n::{Language, S};
use crate::icons::Icon;
use crate::markdown::{self, Block, Inline};
use crate::mascot;
use crate::theme::{self, c};
use crate::ui::{self, BOLD, MONO, SEMIBOLD, clock};

type El<'a> = Element<'a, Message>;

pub fn view(app: &App) -> El<'_> {
    let base: El = match &app.screen {
        Screen::Main(_) => main_layout(app),
        _ => onboarding(app),
    };
    let mut layers: Vec<El> = vec![base];
    if let Screen::Main(m) = &app.screen {
        if m.drag_hover {
            layers.push(drop_overlay(app));
        }
        if m.modal.is_some() {
            layers.push(crate::view_modals::modal_layer(app));
        }
        if let Some((id, at)) = &m.menu {
            layers.push(context_menu(app, id, *at));
        }
        if let Some((kind, at)) = &m.device_menu {
            layers.push(device_menu(app, *kind, *at));
        }
    }
    if app.easter.mascot_until.is_some() {
        layers.push(mascot_popup(app));
    }
    if app.easter.party_until.is_some() {
        layers.push(party_layer(app));
    }
    if !app.toasts.is_empty() {
        layers.push(toasts(app));
    }
    stack(layers).width(Length::Fill).height(Length::Fill).into()
}

// =============================================================================== onboarding

fn lang_switch(app: &App) -> El<'_> {
    let mut r = row![Icon::Globe.view(16.0, c::TEXT_FAINT)].spacing(6).align_y(Alignment::Center);
    for l in Language::ALL {
        let active = app.lang == l;
        r = r.push(
            button(text(l.native_name()).size(13).font(if active { SEMIBOLD } else { iced::Font::with_name("Fira Sans") }))
                .padding([4, 10])
                .style(theme::list_item(active))
                .on_press(Message::SetLanguage(l)),
        );
    }
    r.into()
}

fn onboarding_card<'a>(app: &'a App, content: El<'a>) -> El<'a> {
    let brand =
        row![iced::widget::svg(mascot::logo()).width(52).height(52), ui::heading("RustMesh", 30)].spacing(14).align_y(Alignment::Center);
    let card = container(column![brand, content].spacing(26).width(Length::Fixed(520.0))).padding(36).style(theme::card);
    let top = container(lang_switch(app)).width(Length::Fill).align_x(alignment::Horizontal::Right).padding(16);
    let footer =
        container(text(format!("RustMesh {}  ·  MIT / Apache-2.0  ·  0 servers", env!("CARGO_PKG_VERSION"))).size(12).color(c::TEXT_FAINT))
            .center_x(Length::Fill)
            .padding(20);
    container(column![top, ui::centered(card), footer])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_: &iced::Theme| container::Style {
            background: Some(iced::Background::Gradient(iced::Gradient::Linear(
                iced::gradient::Linear::new(2.4).add_stop(0.0, c::RAIL).add_stop(0.55, c::SIDEBAR).add_stop(1.0, theme::hex(0x1C120E)),
            ))),
            text_color: Some(c::TEXT),
            ..Default::default()
        })
        .into()
}

fn input<'a>(placeholder: &str, value: &str, on: fn(String) -> Message) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value).on_input(on).padding(12).size(15).style(theme::input)
}

fn error_line<'a>(s: impl Into<String>) -> El<'a> {
    text(s.into()).size(13).color(c::RED).into()
}

fn onboarding(app: &App) -> El<'_> {
    let content: El = match &app.screen {
        Screen::Welcome => column![
            ui::heading(app.t(S::Welcome), 24),
            text(app.t(S::Tagline)).size(15).color(c::TEXT_MUTED),
            column![
                button(container(text(app.t(S::CreateIdentity)).size(15).font(SEMIBOLD)).center_x(Length::Fill))
                    .padding(12)
                    .width(Length::Fill)
                    .style(theme::primary)
                    .on_press(Message::StartCreate),
                button(container(text(app.t(S::RestoreIdentity)).size(15).font(SEMIBOLD)).center_x(Length::Fill))
                    .padding(12)
                    .width(Length::Fill)
                    .style(theme::secondary)
                    .on_press(Message::StartRestore),
            ]
            .spacing(10),
        ]
        .spacing(14)
        .into(),
        Screen::ShowPhrase { identity, confirmed } => {
            let words = identity.words();
            let mut grid = Column::new().spacing(8);
            for chunk in words.chunks(3).enumerate() {
                let (ri, ws) = chunk;
                let mut r = row![].spacing(8);
                for (ci, w) in ws.iter().enumerate() {
                    let n = ri * 3 + ci + 1;
                    r = r.push(
                        container(
                            row![text(format!("{n:>2}")).size(12).color(c::TEXT_FAINT).font(MONO), text(w.to_string()).size(15).font(MONO)]
                                .spacing(10)
                                .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .width(Length::Fill)
                        .style(theme::outlined(c::BORDER, 6.0)),
                    );
                }
                grid = grid.push(r);
            }
            column![
                ui::heading(app.t(S::YourPhrase), 22),
                grid,
                row![
                    button(
                        row![Icon::Clipboard.view(16.0, c::TEXT), text(app.t(S::CopyPhrase)).size(14).font(SEMIBOLD)]
                            .spacing(8)
                            .align_y(Alignment::Center)
                    )
                    .padding([8, 14])
                    .style(theme::secondary)
                    .on_press(Message::Copy(identity.phrase().to_string())),
                    text(app.t(S::CopyPhraseHint)).size(12).color(c::TEXT_FAINT),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                warning_box(app.t(S::PhraseWarning)),
                iced::widget::checkbox(*confirmed).label(app.t(S::IWroteItDown)).on_toggle(Message::PhraseConfirmed).text_size(14),
                row![
                    ui::secondary_button(app.t(S::Back), Some(Message::GoWelcome)),
                    ui::spacer(),
                    ui::primary_button(app.t(S::Continue), confirmed.then_some(Message::PhraseNext))
                ],
            ]
            .spacing(16)
            .into()
        }
        Screen::Verify { positions, inputs, error, .. } => {
            let mut col =
                column![ui::heading(app.t(S::VerifyPhrase), 22), text(app.t(S::VerifyHint)).size(14).color(c::TEXT_MUTED)].spacing(14);
            for (i, p) in positions.iter().enumerate() {
                let label = app.f(S::WordN, &[("n", &(p + 1).to_string())]);
                let inp = text_input("", &inputs[i])
                    .on_input(move |s| Message::VerifyInput(i, s))
                    .on_submit(Message::VerifySubmit)
                    .padding(12)
                    .size(15)
                    .style(theme::input);
                col = col.push(ui::field(label, inp, None));
            }
            if *error {
                col = col.push(error_line(app.t(S::VerifyFailed)));
            }
            col.push(row![
                ui::secondary_button(app.t(S::Back), Some(Message::GoWelcome)),
                ui::spacer(),
                ui::primary_button(app.t(S::Continue), Some(Message::VerifySubmit))
            ])
            .into()
        }
        Screen::Restore { phrase, error } => {
            let mut col = column![
                ui::heading(app.t(S::RestoreIdentity), 22),
                ui::field(
                    app.t(S::EnterPhrase),
                    input("abandon ability able …", phrase, Message::RestoreInput).on_submit(Message::RestoreSubmit),
                    None
                ),
                warning_box(app.t(S::DangerBody)),
            ]
            .spacing(14);
            if *error {
                col = col.push(error_line(app.t(S::InvalidPhrase)));
            }
            col.push(row![
                ui::secondary_button(app.t(S::Back), Some(Message::GoWelcome)),
                ui::spacer(),
                ui::primary_button(app.t(S::Continue), Some(Message::RestoreSubmit))
            ])
            .into()
        }
        Screen::Profile { identity, nickname, username, password, confirm, error, working, .. } => {
            let preview = if nickname.trim().is_empty() { "…".to_string() } else { nickname.trim().to_string() };
            let mut col = column![
                ui::heading(app.t(S::SetupProfile), 22),
                row![
                    ui::avatar(&identity.public_id(), nickname, None, 56.0),
                    column![
                        text(preview).size(18).font(BOLD),
                        text(if username.is_empty() { "@…".to_string() } else { format!("@{username}") }).size(13).color(c::TEXT_MUTED)
                    ]
                    .spacing(2)
                ]
                .spacing(14)
                .align_y(Alignment::Center),
                ui::field(
                    app.t(S::Nickname),
                    input(app.t(S::DisplayNamePlaceholder), nickname, Message::ProfileNick).id("profile-nick"),
                    Some(app.t(S::NicknameHint).into())
                ),
                ui::field(
                    app.t(S::Username),
                    input(app.t(S::UsernamePlaceholder), username, Message::ProfileUsername),
                    Some(app.t(S::UsernameHint).into())
                ),
                ui::field(
                    app.t(S::VaultPassword),
                    input("••••••••", password, Message::ProfilePass).secure(true),
                    Some(app.t(S::PasswordHint).into())
                ),
                ui::field(
                    app.t(S::ConfirmPassword),
                    input("••••••••", confirm, Message::ProfileConfirm).secure(true).on_submit(Message::ProfileSubmit),
                    None
                ),
            ]
            .spacing(14);
            if let Some(e) = error {
                col = col.push(error_line(app.t(*e)));
            }
            let label = if *working { app.t(S::Working) } else { app.t(S::CreateAccount) };
            col.push(row![
                ui::secondary_button(app.t(S::Back), (!*working).then_some(Message::GoWelcome)),
                ui::spacer(),
                ui::primary_button(label, (!*working).then_some(Message::ProfileSubmit))
            ])
            .into()
        }
        Screen::Unlock { password, error, working } => {
            let mut col = column![
                ui::heading(app.t(S::UnlockTitle), 24),
                ui::field(
                    app.t(S::VaultPassword),
                    input("••••••••", password, Message::UnlockPass).secure(true).id("unlock-password").on_submit(Message::UnlockSubmit),
                    None
                ),
            ]
            .spacing(14);
            if *error {
                col = col.push(error_line(app.t(S::WrongPassword)));
            }
            let label = if *working { app.t(S::Working) } else { app.t(S::Unlock) };
            col.push(
                button(container(text(label).size(15).font(SEMIBOLD)).center_x(Length::Fill))
                    .padding(12)
                    .width(Length::Fill)
                    .style(theme::primary)
                    .on_press_maybe((!*working).then_some(Message::UnlockSubmit)),
            )
            .push(button(text(app.t(S::ForgotRestore)).size(13)).style(theme::link).padding(0).on_press(Message::StartRestore))
            .into()
        }
        Screen::Starting => column![
            container(iced::widget::svg(mascot::logo()).width(110).height(110)).center_x(Length::Fill),
            container(text(app.t(S::StartingNode)).size(15).color(c::TEXT_MUTED)).center_x(Length::Fill),
        ]
        .spacing(18)
        .into(),
        Screen::StartError(e) => {
            column![error_line(app.f(S::StartFailed, &[("e", e)])), ui::secondary_button(app.t(S::Back), Some(Message::UnlockSubmit)),]
                .spacing(14)
                .into()
        }
        Screen::Main(_) => space().into(),
    };
    onboarding_card(app, content)
}

pub fn warning_box<'a>(s: &str) -> El<'a> {
    container(row![Icon::Shield.view(18.0, c::YELLOW), text(s.to_string()).size(13).color(c::CREAM)].spacing(10))
        .padding(12)
        .width(Length::Fill)
        .style(|_: &iced::Theme| container::Style {
            background: Some(iced::Background::Color(Color { a: 0.12, ..c::YELLOW })),
            border: Border { color: Color { a: 0.5, ..c::YELLOW }, width: 1.0, radius: 8.0.into() },
            ..Default::default()
        })
        .into()
}

// =============================================================================== main layout

fn main_layout(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let mut cols = row![server_rail(app), sidebar(app)].height(Length::Fill);
    cols = cols.push(center(app));
    if let View::Guild { channel: Some(cid), guild_id } = &m.view {
        let is_text = m
            .guilds
            .iter()
            .find(|g| &g.guild_id == guild_id)
            .and_then(|g| g.channels.get(cid))
            .is_some_and(|c| c.kind == ChannelKind::Text);
        if is_text && app.settings.show_member_list {
            cols = cols.push(member_list(app, guild_id));
        }
    }
    let mut layers: Vec<El> = vec![cols.into()];
    if m.status_picker {
        layers.push(status_picker(app));
    }
    if m.guild_menu {
        layers.push(guild_menu(app));
    }
    stack(layers).into()
}

fn rail_item<'a>(content: El<'a>, active: bool, unread: bool, mention: u32, msg: Message, tip: String, accent: bool) -> El<'a> {
    let pill_h = if active {
        40.0
    } else if unread {
        8.0
    } else {
        0.0
    };
    let pill: El = container(space().width(4).height(Length::Fixed(pill_h))).style(theme::rounded(c::TEXT, 2.0)).width(4).into();
    let btn = button(container(content).center_x(Length::Fixed(48.0)).center_y(Length::Fixed(48.0)))
        .padding(0)
        .style(theme::rail_icon(active, accent))
        .on_press(msg);
    let mut item: Vec<El> = vec![ui::with_tip(btn, tip, tooltip::Position::Right)];
    if mention > 0 {
        item.push(
            container(ui::pill(mention.min(99).to_string(), c::RED, c::TEXT))
                .width(Length::Fixed(52.0))
                .height(Length::Fixed(52.0))
                .align_x(alignment::Horizontal::Right)
                .align_y(alignment::Vertical::Bottom)
                .into(),
        );
    }
    row![container(pill).height(Length::Fixed(48.0)).center_y(Length::Fixed(48.0)), space().width(8), stack(item)]
        .align_y(Alignment::Center)
        .into()
}

fn server_rail(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let home_active = matches!(m.view, View::Home(_) | View::Dm(_));
    let dm_unread = m.node.dms().iter().any(|d| m.unread.contains(&d.id));
    let dm_mentions: u32 = m.node.dms().iter().filter_map(|d| m.mentions.get(&d.id)).sum::<u32>()
        + app.friends_with(Relationship::IncomingRequest).len() as u32;
    let logo: El = iced::widget::svg(mascot::logo()).width(38).height(38).into();
    let mut col = column![rail_item(logo, home_active, dm_unread, dm_mentions, Message::RailLogo, app.t(S::Home).into(), true)]
        .spacing(8)
        .align_x(Alignment::Start);
    col = col.push(container(container(space().height(2)).width(32).style(theme::rounded(c::BORDER, 1.0))).padding(Padding::from([0, 24])));
    for g in &m.guilds {
        let active = matches!(&m.view, View::Guild { guild_id, .. } if guild_id == &g.guild_id);
        let unread = g.channels.keys().any(|c| m.unread.contains(c));
        let mentions: u32 = g.channels.keys().filter_map(|c| m.mentions.get(c)).sum();
        let content: El = match app.guild_icon(g) {
            Some(h) => image(h).width(48).height(48).into(),
            None => {
                let initials: String = g.name.split_whitespace().take(3).filter_map(|w| w.chars().next()).collect();
                text(if initials.is_empty() { "?".into() } else { initials }).size(16).font(BOLD).into()
            }
        };
        col = col.push(rail_item(content, active, unread, mentions, Message::OpenGuild(g.guild_id.clone()), g.name.clone(), false));
    }
    col = col.push(rail_item(Icon::Plus.view(22.0, c::GREEN), false, false, 0, Message::ShowAddServer, app.t(S::AddServer).into(), false));
    col = col.push(rail_item(
        Icon::Compass.view(22.0, c::GREEN),
        false,
        false,
        0,
        Message::ShowJoinServer,
        app.t(S::JoinServer).into(),
        false,
    ));
    container(
        scrollable(col.padding(Padding::from([12, 0])))
            .direction(scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(0).scroller_width(0))),
    )
    .width(Length::Fixed(72.0))
    .height(Length::Fill)
    .style(theme::bg(c::RAIL))
    .into()
}

fn sidebar(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let body: El = match &m.view {
        View::Home(_) | View::Dm(_) => dm_sidebar(app),
        View::Guild { guild_id, .. } => match m.guilds.iter().find(|g| &g.guild_id == guild_id) {
            Some(g) => guild_sidebar(app, g),
            None => space().into(),
        },
    };
    let mut col = column![body].height(Length::Fill);
    if let Some(v) = &m.voice {
        col = col.push(voice_panel(app, &v.channel));
    }
    col = col.push(user_dock(app));
    container(col).width(Length::Fixed(240.0)).height(Length::Fill).style(theme::bg(c::SIDEBAR)).into()
}

fn sidebar_header<'a>(content: El<'a>, msg: Option<Message>) -> El<'a> {
    let inner =
        container(content).padding(Padding::from([0, 16])).height(Length::Fixed(48.0)).center_y(Length::Fixed(48.0)).width(Length::Fill);
    let body: El = match msg {
        Some(msg) => button(inner).padding(0).width(Length::Fill).style(theme::ghost).on_press(msg).into(),
        None => inner.into(),
    };
    column![body, ui::divider()].into()
}

fn dm_sidebar(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let friends_active = matches!(m.view, View::Home(_));
    let pending = app.friends_with(Relationship::IncomingRequest).len();
    let mut friends_row =
        row![Icon::Users.view(20.0, c::TEXT_MUTED), text(app.t(S::Friends)).size(15).font(SEMIBOLD)].spacing(12).align_y(Alignment::Center);
    if pending > 0 {
        friends_row = friends_row.push(ui::spacer()).push(ui::pill(pending.to_string(), c::RED, c::TEXT));
    }
    let mut col = column![
        button(friends_row)
            .padding([10, 10])
            .width(Length::Fill)
            .style(theme::list_item(friends_active))
            .on_press(Message::OpenHome(crate::app::FriendsTab::Online)),
        container(
            row![
                ui::section(app.t(S::DirectMessages)),
                ui::spacer(),
                ui::icon_button(Icon::Plus, 14.0, Some(Message::OpenHome(FriendsTab::Add)), Some(app.t(S::AddFriend).into()))
            ]
            .align_y(Alignment::Center)
        )
        .padding(Padding { top: 14.0, right: 4.0, bottom: 4.0, left: 8.0 }),
    ]
    .spacing(2);
    let dms = m.node.dms();
    if dms.is_empty() {
        col = col.push(container(text(app.t(S::NoDms)).size(13).color(c::TEXT_FAINT)).padding(10));
    }
    for d in dms {
        let me = m.node.me();
        let Some(peer) = d.peers.iter().find(|p| **p != me).copied() else { continue };
        let name = m.node.display_name(&peer);
        let active = matches!(&m.view, View::Dm(x) if x == &d.id);
        let unread = m.unread.contains(&d.id);
        let status = m.node.presence_of(&peer);
        let mut r = row![
            ui::avatar_with_status(
                &peer,
                &name,
                app.avatar_handle(&peer),
                32.0,
                Some(status),
                if active { c::ACTIVE } else { c::SIDEBAR },
                false
            ),
            text(name).size(15).font(if unread { SEMIBOLD } else { iced::Font::with_name("Fira Sans") }).color(if unread || active {
                c::TEXT
            } else {
                c::TEXT_MUTED
            }),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        if app.settings.locked_chats.contains(&d.id) || m.mentions.contains_key(&d.id) {
            r = r.push(ui::spacer());
        }
        if app.settings.locked_chats.contains(&d.id) {
            r = r.push(Icon::Lock.view(13.0, c::TEXT_FAINT));
        }
        if let Some(n) = m.mentions.get(&d.id) {
            r = r.push(ui::pill(n.to_string(), c::RED, c::TEXT));
        }
        col = col.push(
            mouse_area(
                button(r).padding([6, 8]).width(Length::Fill).style(theme::list_item(active)).on_press(Message::OpenDm(d.id.clone())),
            )
            .on_right_press(Message::OpenMenu(format!("chat:{}", d.id))),
        );
    }
    column![
        sidebar_header(text(app.t(S::DirectMessages)).size(15).font(BOLD).into(), None),
        scrollable(col.padding(8)).height(Length::Fill).style(theme::scroller),
    ]
    .into()
}

fn guild_sidebar<'a>(app: &'a App, g: &'a GuildState) -> El<'a> {
    let m = app.main().expect("main");
    let me = m.node.me();
    let header = row![
        text(g.name.clone()).size(15).font(BOLD),
        ui::spacer(),
        (if m.guild_menu { Icon::Close } else { Icon::ChevronDown }).view(16.0, c::TEXT_MUTED)
    ]
    .align_y(Alignment::Center);
    let can_manage = g.has_permission(&me, Permissions::MANAGE_CHANNELS);
    let mut col = Column::new().spacing(2);
    for (cat, chans) in g.channel_tree() {
        if let Some(cat) = &cat {
            let collapsed = m.collapsed.contains(&cat.id);
            let mut r = row![
                (if collapsed { Icon::ChevronRight } else { Icon::ChevronDown }).view(11.0, c::TEXT_FAINT),
                ui::section(cat.name.clone()),
                ui::spacer()
            ]
            .spacing(4)
            .align_y(Alignment::Center);
            if can_manage {
                r = r.push(ui::icon_button(
                    Icon::Plus,
                    14.0,
                    Some(Message::ShowCreateChannel(Some(cat.id.clone()))),
                    Some(app.t(S::CreateChannel).into()),
                ));
            }
            col = col.push(
                button(r)
                    .padding(Padding { top: 16.0, right: 2.0, bottom: 4.0, left: 2.0 })
                    .width(Length::Fill)
                    .style(theme::ghost)
                    .on_press(Message::ToggleCategory(cat.id.clone())),
            );
            if collapsed {
                continue;
            }
        }
        for ch in chans {
            if !g.can_view_channel(&me, &ch.id) {
                continue;
            }
            let active = matches!(&m.view, View::Guild { channel: Some(cid), .. } if cid == &ch.id);
            let unread = m.unread.contains(&ch.id);
            let icon = match (ch.kind, ch.is_hidden()) {
                (ChannelKind::Voice, _) => Icon::Speaker,
                (ChannelKind::Text, true) => Icon::Lock,
                (ChannelKind::Text, false) => Icon::Hash,
            };
            let color = if active || unread { c::TEXT } else { c::TEXT_FAINT };
            let mut r = row![
                icon.view(18.0, color),
                text(ch.name.clone()).size(15).font(if unread { SEMIBOLD } else { iced::Font::with_name("Fira Sans") }).color(color)
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let locked = app.settings.locked_chats.contains(&ch.id);
            if locked || m.mentions.contains_key(&ch.id) {
                r = r.push(ui::spacer());
            }
            if locked {
                r = r.push(Icon::Lock.view(12.0, c::TEXT_FAINT));
            }
            if let Some(n) = m.mentions.get(&ch.id) {
                r = r.push(ui::pill(n.to_string(), c::RED, c::TEXT));
            }
            let msg = if ch.kind == ChannelKind::Voice { Message::JoinVoice(ch.id.clone()) } else { Message::OpenChannel(ch.id.clone()) };
            let btn = button(r).padding([6, 8]).width(Length::Fill).style(theme::list_item(active)).on_press(msg);
            let base: El = if ch.kind == ChannelKind::Text {
                mouse_area(btn).on_right_press(Message::OpenMenu(format!("chat:{}", ch.id))).into()
            } else {
                btn.into()
            };
            if can_manage {
                let gear = container(row![
                    ui::spacer(),
                    ui::icon_button(
                        Icon::Gear,
                        14.0,
                        Some(Message::ShowChannelSettings(ch.id.clone())),
                        Some(app.t(S::ChannelSettings).into())
                    )
                ])
                .padding(Padding { top: 3.0, right: 4.0, bottom: 0.0, left: 0.0 })
                .width(Length::Fill);
                col = col.push(iced::widget::hover(base, gear));
            } else {
                col = col.push(base);
            }
            if ch.kind == ChannelKind::Voice {
                for pk in m.node.voice_members(&ch.id) {
                    let name = m.node.display_name(&pk);
                    let speaking = m.voice.as_ref().is_some_and(|v| v.is_speaking(&pk, &me));
                    let mut vr = row![
                        ui::avatar_with_status(&pk, &name, app.avatar_handle(&pk), 22.0, None, c::SIDEBAR, speaking),
                        text(name).size(13).color(c::TEXT_MUTED)
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center);
                    let (cam_on, live) = if pk == me {
                        m.voice.as_ref().map(|v| (v.camera_on(), v.screen_on())).unwrap_or_default()
                    } else {
                        m.node.voice_media(&pk)
                    };
                    if cam_on || live {
                        vr = vr.push(ui::spacer());
                    }
                    if cam_on {
                        vr = vr.push(Icon::Camera.view(14.0, c::TEXT_FAINT));
                    }
                    if live {
                        vr = vr.push(ui::pill(app.t(S::Live), c::RED, c::TEXT));
                    }
                    col = col.push(
                        mouse_area(
                            button(vr)
                                .padding(Padding { top: 2.0, right: 8.0, bottom: 2.0, left: 34.0 })
                                .width(Length::Fill)
                                .style(theme::ghost)
                                .on_press(Message::ShowProfile(pk)),
                        )
                        .on_right_press(Message::ShowProfile(pk)),
                    );
                }
            }
        }
    }
    column![
        sidebar_header(header.into(), Some(Message::ToggleGuildMenu)),
        scrollable(col.padding(8)).height(Length::Fill).style(theme::scroller)
    ]
    .into()
}

fn voice_panel<'a>(app: &'a App, channel: &'a str) -> El<'a> {
    let m = app.main().expect("main");
    let name = m.guilds.iter().find_map(|g| g.channels.get(channel).map(|c| format!("{} / {}", c.name, g.name))).unwrap_or_default();
    let v = m.voice.as_ref().expect("voice");
    let cam_on = v.camera_on();
    let screen_on = v.screen_on();
    container(
        column![
            row![
                column![
                    row![Icon::Speaker.view(14.0, c::GREEN), text(app.t(S::VoiceConnected)).size(13).font(BOLD).color(c::GREEN)]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    text(name).size(12).color(c::TEXT_FAINT)
                ]
                .spacing(2),
                ui::spacer(),
                ui::icon_button(Icon::PhoneOff, 18.0, Some(Message::LeaveVoice), Some(app.t(S::Disconnect).into())),
            ]
            .align_y(Alignment::Center),
            row![
                button(
                    container(
                        row![(if cam_on { Icon::Camera } else { Icon::CameraOff }).view(16.0, c::TEXT), text(app.t(S::Camera)).size(12)]
                            .spacing(6)
                    )
                    .center_x(Length::Fill)
                )
                .padding(6)
                .width(Length::Fill)
                .style(if cam_on { theme::primary } else { theme::secondary })
                .on_press(Message::ToggleCamera),
                button(
                    container(
                        row![
                            Icon::Screen.view(16.0, c::TEXT),
                            text(if screen_on { app.t(S::StopSharing) } else { app.t(S::ShareScreen) }).size(12)
                        ]
                        .spacing(6)
                    )
                    .center_x(Length::Fill)
                )
                .padding(6)
                .width(Length::Fill)
                .style(if screen_on { theme::primary } else { theme::secondary })
                .on_press(Message::OpenScreenPicker),
            ]
            .spacing(6)
        ]
        .spacing(8),
    )
    .padding(10)
    .style(theme::bg(c::DOCK))
    .into()
}

fn user_dock(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let p = m.node.profile().profile;
    let me = m.node.me();
    let status = m.node.status();
    let handle = p.username.to_string();
    let sub = p.custom_status.clone().unwrap_or_else(|| status_label(app, status).to_string());
    let avatar = button(ui::avatar_with_status(
        &me,
        &p.display_name,
        app.avatar_handle(&me),
        32.0,
        Some(status),
        c::DOCK,
        m.voice.as_ref().is_some_and(|v| v.is_speaking(&me, &me)),
    ))
    .padding(0)
    .style(theme::ghost)
    .on_press(Message::ToggleStatusPicker);
    let name = button(
        column![text(p.display_name.clone()).size(14).font(SEMIBOLD).color(c::TEXT), text(sub).size(11).color(c::TEXT_FAINT)].spacing(0),
    )
    .padding([2, 4])
    .style(theme::ghost)
    .on_press(Message::Copy(handle.clone()));
    let mic = button((if m.muted { Icon::MicOff } else { Icon::Mic }).view(18.0, if m.muted { c::RED } else { c::TEXT_MUTED }))
        .padding(6)
        .style(theme::dock_icon(m.muted))
        .on_press(Message::ToggleMute);
    let deaf = button(
        (if m.deafened { Icon::HeadphonesOff } else { Icon::Headphones }).view(18.0, if m.deafened { c::RED } else { c::TEXT_MUTED }),
    )
    .padding(6)
    .style(theme::dock_icon(m.deafened))
    .on_press(Message::ToggleDeafen);
    let gear = button(Icon::Gear.view(18.0, c::TEXT_MUTED)).padding(6).style(theme::dock_icon(false)).on_press(Message::OpenSettings);
    container(
        row![
            avatar,
            ui::with_tip(name, format!("{handle} · {}", app.t(S::ClickToCopy)), tooltip::Position::Top),
            ui::spacer(),
            ui::with_tip(mic, app.t(S::Mute).into(), tooltip::Position::Top),
            ui::with_tip(deaf, app.t(S::Deafen).into(), tooltip::Position::Top),
            ui::with_tip(gear, app.t(S::UserSettings).into(), tooltip::Position::Top),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding([8, 8])
    .height(Length::Fixed(56.0))
    .style(theme::bg(c::DOCK))
    .into()
}

pub fn status_label(app: &App, s: PresenceStatus) -> &'static str {
    match s {
        PresenceStatus::Online => app.t(S::StatusOnline),
        PresenceStatus::Idle => app.t(S::StatusIdle),
        PresenceStatus::DoNotDisturb => app.t(S::StatusDnd),
        PresenceStatus::Invisible => app.t(S::StatusInvisible),
        PresenceStatus::Offline => app.t(S::StatusOffline),
    }
}

fn status_picker(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let mut col = Column::new().spacing(2);
    for s in PresenceStatus::SELECTABLE {
        let hint = match s {
            PresenceStatus::DoNotDisturb => Some(app.t(S::StatusDndHint)),
            PresenceStatus::Invisible => Some(app.t(S::StatusInvisibleHint)),
            _ => None,
        };
        let mut c2 = column![text(status_label(app, s)).size(14).font(SEMIBOLD)];
        if let Some(h) = hint {
            c2 = c2.push(text(h).size(11).color(c::TEXT_FAINT));
        }
        let active = m.node.status() == s;
        col = col.push(
            button(row![ui::status_dot(s, 12.0, c::DOCK), c2].spacing(12).align_y(Alignment::Center))
                .padding([8, 10])
                .width(Length::Fill)
                .style(theme::list_item(active))
                .on_press(Message::SetStatus(s)),
        );
    }
    let panel = container(col).padding(8).width(Length::Fixed(260.0)).style(theme::popover);
    stack![
        mouse_area(container(space()).width(Length::Fill).height(Length::Fill)).on_press(Message::CloseMenu),
        container(pin(panel).x(80.0))
            .height(Length::Fill)
            .align_y(alignment::Vertical::Bottom)
            .padding(Padding { bottom: 64.0, ..Padding::ZERO }),
    ]
    .into()
}

fn guild_menu(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let me = m.node.me();
    let g = match &m.view {
        View::Guild { guild_id, .. } => m.guilds.iter().find(|g| &g.guild_id == guild_id),
        _ => None,
    };
    let Some(g) = g else { return space().into() };
    let item = |icon: Icon, label: &str, msg: Message, color: Color| -> El<'_> {
        button(row![text(label.to_string()).size(14).color(color), ui::spacer(), icon.view(16.0, color)].align_y(Alignment::Center))
            .padding([8, 10])
            .width(Length::Fill)
            .style(theme::ghost)
            .on_press(msg)
            .into()
    };
    let mut col = Column::new().spacing(2);
    if g.has_permission(&me, Permissions::CREATE_INVITE) {
        col = col.push(item(Icon::UserPlus, app.t(S::CreateInvite), Message::ShowInvite, c::ACCENT));
    }
    if g.has_permission(&me, Permissions::MANAGE_GUILD) || g.has_permission(&me, Permissions::MANAGE_ROLES) {
        col = col.push(item(Icon::Gear, app.t(S::ServerSettings), Message::ShowServerSettings, c::TEXT));
    }
    if g.has_permission(&me, Permissions::MANAGE_CHANNELS) {
        col = col.push(item(Icon::PlusCircle, app.t(S::CreateChannel), Message::ShowCreateChannel(None), c::TEXT));
        col = col.push(item(Icon::Folder, app.t(S::CreateCategory), Message::ShowCreateCategory, c::TEXT));
    }
    if g.owner != Some(me) {
        col = col.push(ui::divider());
        col = col.push(item(Icon::Close, app.t(S::LeaveServer), Message::ShowLeave, c::RED));
    }
    let panel = container(col).padding(6).width(Length::Fixed(224.0)).style(theme::popover);
    stack![mouse_area(container(space()).width(Length::Fill).height(Length::Fill)).on_press(Message::CloseMenu), pin(panel).x(80.0).y(52.0)]
        .into()
}

// =============================================================================== center

fn center(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let content: El = match &m.view {
        View::Home(tab) => friends_view(app, *tab),
        View::Dm(id) => {
            let me = m.node.me();
            let peer = m.node.dms().into_iter().find(|d| &d.id == id).and_then(|d| d.peers.into_iter().find(|p| *p != me));
            let name = peer.map(|p| m.node.display_name(&p)).unwrap_or_default();
            let status = peer.map(|p| m.node.presence_of(&p)).unwrap_or(PresenceStatus::Offline);
            let mut head = row![
                text("@").size(20).color(c::TEXT_FAINT),
                text(name.clone()).size(16).font(BOLD),
                ui::status_dot(status, 10.0, c::CHAT)
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            head = head.push(ui::spacer()).push(ui::icon_button(
                Icon::Phone,
                18.0,
                Some(Message::StartCall(id.clone())),
                Some(app.t(S::StartCall).into()),
            ));
            chat_view(app, head.into(), id, &name, app.f(S::DmStart, &[("name", &name)]), true)
        }
        View::Guild { guild_id, channel: Some(cid) } => {
            let g = m.guilds.iter().find(|g| &g.guild_id == guild_id);
            match g.and_then(|g| g.channels.get(cid)) {
                Some(ch) if ch.kind == ChannelKind::Voice => voice_stage(app, &ch.name, cid),
                Some(ch) => {
                    let icon = if ch.is_hidden() { Icon::Lock } else { Icon::Hash };
                    let mut head = row![icon.view(20.0, c::TEXT_FAINT), text(ch.name.clone()).size(16).font(BOLD)]
                        .spacing(8)
                        .align_y(Alignment::Center);
                    if let Some(t) = &ch.topic {
                        head = head.push(text(format!("·  {t}")).size(13).color(c::TEXT_FAINT));
                    }
                    head = head.push(ui::spacer()).push(ui::icon_button(
                        Icon::Users,
                        18.0,
                        Some(Message::ToggleMembers),
                        Some(app.t(S::Members).into()),
                    ));
                    let welcome = app.f(S::WelcomeChannelBody, &[("name", &ch.name)]);
                    chat_view(app, head.into(), cid, &format!("#{}", ch.name), welcome, false)
                }
                None => ui::centered(text(app.t(S::NoTextYet)).size(15).color(c::TEXT_FAINT)),
            }
        }
        View::Guild { channel: None, .. } => ui::centered(text(app.t(S::NoTextYet)).size(15).color(c::TEXT_FAINT)),
    };
    container(content).width(Length::Fill).height(Length::Fill).style(theme::bg(c::CHAT)).into()
}

fn top_bar<'a>(content: El<'a>) -> El<'a> {
    column![
        container(content).padding(Padding::from([0, 16])).height(Length::Fixed(48.0)).center_y(Length::Fixed(48.0)).width(Length::Fill),
        ui::divider()
    ]
    .into()
}

fn friends_view(app: &App, tab: FriendsTab) -> El<'_> {
    let m = app.main().expect("main");
    let tab_btn = |t: FriendsTab, label: &str| -> El<'_> {
        let active = tab == t;
        if t == FriendsTab::Add {
            return button(text(label.to_string()).size(14).font(SEMIBOLD))
                .padding([4, 10])
                .style(move |th, s| if active { theme::list_item(true)(th, s) } else { theme::primary(th, s) })
                .on_press(Message::OpenHome(t))
                .into();
        }
        button(text(label.to_string()).size(14)).padding([4, 10]).style(theme::list_item(active)).on_press(Message::OpenHome(t)).into()
    };
    let head = row![
        Icon::Users.view(20.0, c::TEXT_FAINT),
        text(app.t(S::Friends)).size(16).font(BOLD),
        container(space().width(1).height(20)).style(theme::bg(c::BORDER)),
        tab_btn(FriendsTab::Online, app.t(S::Online)),
        tab_btn(FriendsTab::All, app.t(S::All)),
        tab_btn(FriendsTab::Pending, app.t(S::Pending)),
        tab_btn(FriendsTab::Blocked, app.t(S::Blocked)),
        tab_btn(FriendsTab::Add, app.t(S::AddFriend)),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    let body: El = if tab == FriendsTab::Add {
        let mut col = column![
            ui::heading(app.t(S::AddFriend).to_uppercase(), 15),
            text(app.t(S::AddFriendHint)).size(14).color(c::TEXT_MUTED),
            container(
                row![
                    text_input("@username", &m.add_friend)
                        .on_input(Message::AddFriendInput)
                        .on_submit(Message::AddFriendSubmit)
                        .padding(12)
                        .size(15)
                        .style(theme::composer_input),
                    ui::primary_button(app.t(S::SendRequest), (!m.add_friend.trim().is_empty()).then_some(Message::AddFriendSubmit)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
            )
            .padding(4)
            .style(theme::outlined(c::BORDER, 8.0)),
        ]
        .spacing(10);
        if let Some((ok, s)) = &m.add_friend_result {
            col = col.push(text(s.clone()).size(13).color(if *ok { c::GREEN } else { c::RED }));
        }
        let fp = m.node.me().to_hex();
        col = col.push(space().height(16)).push(ui::section(app.t(S::YourTag))).push(
            row![
                text(m.node.username().to_string()).size(18).font(BOLD),
                ui::icon_button(Icon::Clipboard, 16.0, Some(Message::Copy(m.node.username().to_string())), Some(app.t(S::Copy).into()))
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        col = col.push(text(format!("{}: {}…{}", app.t(S::Fingerprint), &fp[..16], &fp[48..])).size(12).font(MONO).color(c::TEXT_FAINT));
        container(col).padding(24).into()
    } else {
        let entries: Vec<(PublicId, core_identity::SignedProfile, Relationship)> = m
            .node
            .friends()
            .entries
            .into_iter()
            .map(|(pk, e)| (pk, e.profile, e.relationship))
            .filter(|(pk, _, r)| match tab {
                FriendsTab::Online => *r == Relationship::Friend && m.node.presence_of(pk) != PresenceStatus::Offline,
                FriendsTab::All => *r == Relationship::Friend,
                FriendsTab::Pending => matches!(r, Relationship::IncomingRequest | Relationship::OutgoingRequest),
                FriendsTab::Blocked => *r == Relationship::Blocked,
                FriendsTab::Add => false,
            })
            .collect();
        let label = match tab {
            FriendsTab::Online => app.t(S::Online),
            FriendsTab::All => app.t(S::All),
            FriendsTab::Pending => app.t(S::Pending),
            _ => app.t(S::Blocked),
        };
        let mut col =
            column![container(ui::section(format!("{label} — {}", entries.len()))).padding(Padding { bottom: 8.0, ..Padding::ZERO })]
                .spacing(2);
        if entries.is_empty() {
            col = col.push(
                container(
                    column![Icon::Users.view(64.0, c::BORDER), text(app.t(S::NoFriendsHere)).size(15).color(c::TEXT_FAINT)]
                        .spacing(16)
                        .align_x(Alignment::Center),
                )
                .center_x(Length::Fill)
                .padding(60),
            );
        }
        for (pk, profile, rel) in entries {
            let name = profile.profile.display_name.clone();
            let status = m.node.presence_of(&pk);
            let sub = match rel {
                Relationship::IncomingRequest => app.t(S::IncomingRequest).to_string(),
                Relationship::OutgoingRequest => app.t(S::OutgoingRequest).to_string(),
                Relationship::Blocked => app.t(S::Blocked).to_string(),
                Relationship::Friend => profile.profile.custom_status.clone().unwrap_or_else(|| status_label(app, status).to_string()),
            };
            let mut actions = row![].spacing(6);
            match rel {
                Relationship::Friend => {
                    actions = actions.push(round_action(Icon::Reply, Message::DmUser(pk), app.t(S::Message)));
                    actions = actions.push(round_action(Icon::Close, Message::RemoveFriend(pk), app.t(S::Remove)));
                }
                Relationship::IncomingRequest => {
                    actions = actions.push(round_action(Icon::Check, Message::AcceptFriend(pk), app.t(S::Accept)));
                    actions = actions.push(round_action(Icon::Close, Message::RemoveFriend(pk), app.t(S::Decline)));
                }
                Relationship::OutgoingRequest => {
                    actions = actions.push(round_action(Icon::Close, Message::RemoveFriend(pk), app.t(S::Cancel)))
                }
                Relationship::Blocked => actions = actions.push(round_action(Icon::Close, Message::UnblockUser(pk), app.t(S::Unblock))),
            }
            col = col.push(ui::divider()).push(
                button(
                    row![
                        ui::avatar_with_status(
                            &pk,
                            &name,
                            app.avatar_handle(&pk),
                            36.0,
                            (rel == Relationship::Friend).then_some(status),
                            c::CHAT,
                            false
                        ),
                        column![
                            row![
                                text(name).size(15).font(SEMIBOLD),
                                text(profile.profile.username.to_string()).size(13).color(c::TEXT_FAINT)
                            ]
                            .spacing(2),
                            text(sub).size(12).color(c::TEXT_FAINT)
                        ],
                        ui::spacer(),
                        actions
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .padding([10, 10])
                .width(Length::Fill)
                .style(theme::ghost)
                .on_press(Message::ShowProfile(pk)),
            );
        }
        scrollable(container(col).padding(Padding::from([20, 24]))).height(Length::Fill).style(theme::scroller).into()
    };
    column![top_bar(head.into()), body].into()
}

fn round_action<'a>(icon: Icon, msg: Message, tip: &str) -> El<'a> {
    ui::with_tip(
        button(container(icon.view(18.0, c::TEXT_MUTED)).center_x(Length::Fixed(36.0)).center_y(Length::Fixed(36.0)))
            .padding(0)
            .style(theme::media_button(theme::MediaBtn::Off))
            .on_press(msg),
        tip.to_string(),
        tooltip::Position::Top,
    )
}

fn render_inlines<'a>(app: &'a App, inl: Vec<Inline>, base: Color) -> El<'a> {
    let me_name = app.main().map(|m| m.node.profile().profile.display_name.to_lowercase()).unwrap_or_default();
    let spans: Vec<iced::widget::text::Span<'a, String, iced::Font>> = inl
        .into_iter()
        .map(|i| match i {
            Inline::Text(t) => span(t).color(base),
            Inline::Bold(t) => span(t).font(BOLD).color(base),
            Inline::Italic(t) => {
                span(t).font(iced::Font { style: iced::font::Style::Italic, ..iced::Font::with_name("Fira Sans") }).color(base)
            }
            Inline::Underline(t) => span(t).underline(true).color(base),
            Inline::Strike(t) => span(t).strikethrough(true).color(c::TEXT_MUTED),
            Inline::Code(t) => span(t).font(MONO).color(c::CREAM).background(c::CODE_BG).padding(Padding::from([0, 3])),
            Inline::Link(u) => span(u.clone()).color(c::LINK).underline(true).link(u),
            Inline::Mention(n) => {
                let lower = n.trim_start_matches('@').to_lowercase();
                let hot = lower == me_name || lower == "everyone" || lower == "here";
                span(n)
                    .color(if hot { c::ACCENT_HOVER } else { c::LINK })
                    .background(Color { a: 0.18, ..if hot { c::ACCENT } else { c::LINK } })
            }
        })
        .collect();
    rich_text(spans).size(15).on_link_click(Message::Link).into()
}

fn message_body<'a>(app: &'a App, txt: &str) -> El<'a> {
    let mut col = Column::new().spacing(4);
    for b in markdown::parse(txt) {
        col = col.push(match b {
            Block::Paragraph(inl) => render_inlines(app, inl, c::TEXT),
            Block::Quote(inl) => row![
                container(space().width(4).height(Length::Fill)).style(theme::rounded(c::BORDER, 2.0)),
                render_inlines(app, inl, c::TEXT_MUTED)
            ]
            .spacing(10)
            .height(Length::Shrink)
            .into(),
            Block::Code(code) => container(text(code).font(MONO).size(13).color(c::CREAM))
                .padding(10)
                .width(Length::Fill)
                .style(theme::outlined(c::BORDER, 6.0))
                .into(),
        });
    }
    col.into()
}

fn attachment_view<'a>(app: &'a App, a: &'a storage_vault::AttachmentMeta, msg_id: &'a str) -> El<'a> {
    let m = app.main().expect("main");
    let _ = msg_id;
    let card = |inner: El<'a>| -> El<'a> {
        container(inner).padding(12).width(Length::Fixed(420.0)).style(theme::outlined(c::BORDER, 8.0)).into()
    };
    let file_card = || -> El<'a> {
        card(
            row![
                Icon::File.view(30.0, c::ACCENT),
                column![
                    text(a.filename.clone()).size(14).color(c::LINK),
                    text(ui::human_bytes(a.original_size)).size(12).color(c::TEXT_FAINT)
                ]
                .spacing(2),
                ui::spacer(),
                ui::icon_button(
                    Icon::Download,
                    20.0,
                    Some(Message::Menu(MenuAction::Download(a.clone()))),
                    Some(app.t(S::DownloadOriginal).into())
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into(),
        )
    };
    let placeholder = |w: f32, h: f32, label: String| -> El<'a> {
        container(text(label).size(13).color(c::TEXT_FAINT))
            .center_x(Length::Fixed(w))
            .center_y(Length::Fixed(h))
            .style(theme::rounded(c::ELEVATED, 8.0))
            .into()
    };
    let body: El = match (a.kind, m.media.get(&a.id)) {
        (AttachmentKind::Image, Some(MediaState::Image { thumb, w, h, .. })) => {
            button(image(thumb.clone()).width(Length::Fixed(*w as f32)).height(Length::Fixed(*h as f32)))
                .padding(0)
                .style(theme::ghost)
                .on_press(Message::OpenLightbox(a.id.clone()))
                .into()
        }
        (AttachmentKind::Image | AttachmentKind::Video, Some(MediaState::Loading) | None) => {
            let (w, h) = match (a.width, a.height) {
                (Some(w), Some(h)) if w > 0 => {
                    let s = (400.0 / w as f32).min(320.0 / h.max(1) as f32).min(1.0);
                    (w as f32 * s, h as f32 * s)
                }
                _ => (400.0, 225.0),
            };
            placeholder(w, h, app.t(S::Decrypting).into())
        }
        (AttachmentKind::Video, Some(MediaState::Video { poster, .. })) => video_player(app, a, poster.clone()),
        (_, Some(MediaState::TooLarge)) => card(
            row![
                Icon::Download.view(24.0, c::ACCENT),
                column![text(a.filename.clone()).size(14), text(ui::human_bytes(a.original_size)).size(12).color(c::TEXT_FAINT)],
                ui::spacer(),
                ui::secondary_button(app.t(S::Decrypting).trim_end_matches('…').to_string(), Some(Message::LoadAttachment(a.clone())))
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into(),
        ),
        (AttachmentKind::Video, Some(MediaState::Ready { .. })) => {
            column![file_card(), text(app.t(S::NotInlinePlayable)).size(12).color(c::TEXT_FAINT)].spacing(4).into()
        }
        (_, Some(MediaState::Failed(e))) => column![file_card(), text(e.clone()).size(12).color(c::RED)].spacing(4).into(),
        _ => file_card(),
    };
    mouse_area(body).on_right_press(Message::OpenMenu(format!("att:{}:{}", msg_id, a.id))).into()
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn video_player<'a>(app: &'a App, a: &'a storage_vault::AttachmentMeta, poster: Option<iced::widget::image::Handle>) -> El<'a> {
    let m = app.main().expect("main");
    let theater = m.theater.as_deref() == Some(a.id.as_str());
    let (w, h) = if theater { (880.0, 495.0) } else { (420.0, 236.0) };
    let p = m.players.get(&a.id);
    let frame = p.and_then(|p| p.frame.clone()).or(poster);
    let screen: El = match frame {
        Some(f) => image(f).width(Length::Fixed(w)).height(Length::Fixed(h)).content_fit(iced::ContentFit::Contain).into(),
        None => container(space()).width(Length::Fixed(w)).height(Length::Fixed(h)).into(),
    };
    let playing = p.is_some_and(|p| p.player.is_playing());
    let (pos, dur) = p.map(|p| (p.player.position(), p.player.duration())).unwrap_or((0.0, 0.0));
    let muted = p.is_some_and(|p| p.muted);
    let vol = p.map(|p| p.volume).unwrap_or(1.0);
    let id = a.id.clone();
    let id2 = a.id.clone();
    let id3 = a.id.clone();
    let controls = container(
        row![
            button((if playing { Icon::Pause } else { Icon::Play }).view(16.0, c::TEXT))
                .padding(6)
                .style(theme::ghost)
                .on_press(Message::PlayerToggle(a.id.clone())),
            text(format!("{} / {}", fmt_time(pos), fmt_time(dur))).size(12).font(MONO).color(c::TEXT_MUTED),
            slider(0.0..=(dur.max(0.01) as f32), pos as f32, move |v| Message::PlayerSeek(id.clone(), v)).step(0.1f32).width(Length::Fill),
            button((if muted { Icon::VolumeOff } else { Icon::Speaker }).view(16.0, c::TEXT))
                .padding(6)
                .style(theme::ghost)
                .on_press(Message::PlayerMute(a.id.clone())),
            slider(0.0..=1.0f32, vol, move |v| Message::PlayerVolume(id2.clone(), v)).step(0.01f32).width(Length::Fixed(60.0)),
            ui::with_tip(
                button(Icon::Maximize.view(16.0, c::TEXT)).padding(6).style(theme::ghost).on_press(Message::Theater(if theater {
                    None
                } else {
                    Some(id3.clone())
                })),
                app.t(S::TheaterMode).into(),
                tooltip::Position::Top
            ),
            ui::with_tip(
                button(Icon::Download.view(16.0, c::TEXT))
                    .padding(6)
                    .style(theme::ghost)
                    .on_press(Message::Menu(MenuAction::Download(a.clone()))),
                app.t(S::DownloadOriginal).into(),
                tooltip::Position::Top
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([4, 8])
    .width(Length::Fixed(w))
    .style(theme::bg(Color { a: 0.85, ..c::DOCK }));
    let big_play: El = if !playing {
        container(
            button(container(Icon::Play.view(26.0, c::RAIL)).center_x(Length::Fixed(56.0)).center_y(Length::Fixed(56.0)))
                .padding(0)
                .style(theme::media_button(theme::MediaBtn::On))
                .on_press(Message::PlayerToggle(a.id.clone())),
        )
        .center_x(Length::Fixed(w))
        .center_y(Length::Fixed(h))
        .into()
    } else {
        space().into()
    };
    container(column![stack![container(screen).style(theme::bg(theme::hex(0x0E0E0D))), big_play], controls])
        .style(|_: &iced::Theme| container::Style {
            border: Border { color: c::BORDER, width: 1.0, radius: 8.0.into() },
            ..Default::default()
        })
        .into()
}

fn message_row<'a>(app: &'a App, msg: &'a DisplayMessage, grouped: bool, scope_name: &str) -> El<'a> {
    let m = app.main().expect("main");
    let me = m.node.me();
    let name = m.node.display_name(&msg.author);
    let color = match &m.view {
        View::Guild { guild_id, .. } => {
            m.guilds.iter().find(|g| &g.guild_id == guild_id).and_then(|g| g.color_of(&msg.author)).map(theme::hex)
        }
        _ => None,
    }
    .unwrap_or(c::TEXT);
    let hovered = m.hovered.as_deref() == Some(msg.id.as_str());
    let mentioned = msg.body.as_ref().is_some_and(|b| b.mentions_user(&me));
    let mut content = Column::new().spacing(4);
    if let Some(reply) = msg.body.as_ref().and_then(|b| b.reply_to.as_ref()) {
        let target = m.messages.iter().find(|x| &x.id == reply);
        let snippet = target
            .map(|t| {
                format!(
                    "{}: {}",
                    m.node.display_name(&t.author),
                    t.body.as_ref().map(|b| b.text.chars().take(80).collect::<String>()).unwrap_or_default()
                )
            })
            .unwrap_or_else(|| "…".into());
        content = content.push(
            row![Icon::Reply.view(12.0, c::TEXT_FAINT), text(snippet).size(12).color(c::TEXT_FAINT)].spacing(6).align_y(Alignment::Center),
        );
    }
    if !grouped {
        let name_btn = button(text(name.clone()).size(15).font(SEMIBOLD).color(color))
            .padding(0)
            .style(theme::ghost)
            .on_press(Message::ShowProfile(msg.author));
        content = content
            .push(row![name_btn, text(clock::full(msg.created_at)).size(11).color(c::TEXT_FAINT)].spacing(8).align_y(Alignment::Center));
    }
    let editing = m.editing.as_ref().filter(|(id, _)| id == &msg.id);
    match (&msg.body, editing) {
        (_, Some((_, t))) => {
            content = content.push(
                column![
                    container(
                        text_input("", t)
                            .id("edit-input")
                            .on_input(Message::EditInput)
                            .on_submit(Message::EditSubmit)
                            .padding(10)
                            .size(15)
                            .style(theme::input)
                    ),
                    row![
                        button(text(app.t(S::Cancel)).size(12)).style(theme::link).padding(0).on_press(Message::EditCancel),
                        button(text(app.t(S::Save)).size(12)).style(theme::link).padding(0).on_press(Message::EditSubmit)
                    ]
                    .spacing(10)
                ]
                .spacing(4),
            )
        }
        (Some(body), None) => {
            if !body.text.is_empty() {
                let mut line = row![message_body(app, &body.text)].spacing(6).align_y(Alignment::End);
                if msg.edited_at.is_some() {
                    line = line.push(text(app.t(S::Edited)).size(11).color(c::TEXT_FAINT));
                }
                content = content.push(line);
            }
            for a in &body.attachments {
                content = content.push(attachment_view(app, a, &msg.id));
            }
        }
        (None, None) => content = content.push(text(app.t(S::Locked)).size(14).color(c::TEXT_FAINT)),
    }
    if !msg.reactions.is_empty() {
        let mut rr = row![].spacing(4);
        for (emoji, who) in &msg.reactions {
            let mine = who.contains(&me.to_hex());
            rr = rr.push(
                button(
                    row![
                        ui::emoji(emoji, 16.0),
                        text(who.len().to_string()).size(12).color(if mine { c::ACCENT_HOVER } else { c::TEXT_MUTED })
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([2, 8])
                .style(move |_, s| button::Style {
                    background: Some(iced::Background::Color(if mine {
                        Color { a: 0.2, ..c::ACCENT }
                    } else if matches!(s, button::Status::Hovered) {
                        c::ACTIVE
                    } else {
                        c::ELEVATED
                    })),
                    border: Border { color: if mine { c::ACCENT } else { Color::TRANSPARENT }, width: 1.0, radius: 8.0.into() },
                    text_color: c::TEXT,
                    ..Default::default()
                })
                .on_press(Message::React(msg.id.clone(), emoji.clone())),
            );
        }
        content = content.push(rr);
    }
    let gutter: El = if grouped {
        container(if hovered { text(clock::hm(msg.created_at)).size(10).color(c::TEXT_FAINT) } else { text("") })
            .width(Length::Fixed(40.0))
            .align_x(alignment::Horizontal::Center)
            .into()
    } else {
        button(ui::avatar(&msg.author, &name, app.avatar_handle(&msg.author), 40.0))
            .padding(0)
            .style(theme::ghost)
            .on_press(Message::ShowProfile(msg.author))
            .into()
    };
    let mut line = row![gutter, container(content).width(Length::Fill)].spacing(16);
    if hovered && m.editing.is_none() {
        let mut bar = row![].spacing(0);
        for e in QUICK_REACTIONS.iter().take(3) {
            bar = bar.push(
                button(ui::emoji(e, 16.0)).padding([4, 6]).style(theme::ghost).on_press(Message::React(msg.id.clone(), e.to_string())),
            );
        }
        bar = bar.push(ui::icon_button(Icon::Reply, 16.0, Some(Message::ReplyTo(msg.id.clone())), Some(app.t(S::Reply).into())));
        let _ = scope_name;
        bar = bar.push(ui::icon_button(Icon::Smile, 16.0, Some(Message::OpenMenu(msg.id.clone())), Some(app.t(S::AddReaction).into())));
        line = line.push(container(bar).padding(2).style(theme::popover));
    }
    let bg = if mentioned {
        c::MENTION
    } else if hovered {
        Color { a: 0.35, ..c::HOVER }
    } else {
        Color::TRANSPARENT
    };
    let pad = if grouped {
        Padding { top: 1.0, right: 16.0, bottom: 1.0, left: 16.0 }
    } else {
        Padding { top: 12.0, right: 16.0, bottom: 2.0, left: 16.0 }
    };
    let id = msg.id.clone();
    let id2 = msg.id.clone();
    mouse_area(container(line).padding(pad).width(Length::Fill).style(move |_: &iced::Theme| container::Style {
        background: Some(iced::Background::Color(bg)),
        border: Border::default(),
        ..Default::default()
    }))
    .on_enter(Message::Hover(Some(id)))
    .on_right_press(Message::OpenMenu(id2))
    .into()
}

fn chat_view<'a>(app: &'a App, header: El<'a>, scope: &'a str, display: &str, welcome: String, is_dm: bool) -> El<'a> {
    let m = app.main().expect("main");
    if app.is_chat_locked(scope) {
        return column![top_bar(header), locked_chat(app, scope, display)].into();
    }
    if !is_dm
        && let Some(ch) = m.guilds.iter().find_map(|g| g.channels.get(scope))
        && ch.content != core_guild::ChannelContent::Default
        && !m.revealed_channels.contains(scope)
        && !(ch.content == core_guild::ChannelContent::AgeRestricted && app.settings.age_confirmed.contains(scope))
    {
        let age = ch.content == core_guild::ChannelContent::AgeRestricted;
        let gate = container(
            column![
                container((if age { Icon::Shield } else { Icon::Eye }).view(40.0, c::YELLOW))
                    .center_x(Length::Fixed(84.0))
                    .center_y(Length::Fixed(84.0))
                    .style(theme::rounded(c::ELEVATED, 42.0)),
                ui::heading(app.t(if age { S::AgeGateTitle } else { S::SpoilerGateTitle }), 22),
                text(app.t(if age { S::AgeGateBody } else { S::SpoilerGateBody })).size(14).color(c::TEXT_MUTED),
                ui::primary_button(
                    app.t(if age { S::AgeGateContinue } else { S::ShowChannel }),
                    Some(Message::RevealChannel(scope.to_string()))
                ),
            ]
            .spacing(14)
            .max_width(460)
            .align_x(Alignment::Center),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill);
        return column![top_bar(header), gate].into();
    }
    let mut col = Column::new();
    // Hover-action reply needs a target: the hovered message becomes the menu target.
    let title = if is_dm { display.to_string() } else { app.f(S::WelcomeChannel, &[("name", display.trim_start_matches('#'))]) };
    let intro = column![
        container(if is_dm { Icon::At.view(34.0, c::TEXT) } else { Icon::Hash.view(34.0, c::TEXT) })
            .center_x(Length::Fixed(68.0))
            .center_y(Length::Fixed(68.0))
            .style(theme::rounded(c::ELEVATED, 34.0)),
        ui::heading(title, 28),
        text(welcome).size(14).color(c::TEXT_MUTED),
    ]
    .spacing(8)
    .padding(Padding { top: 40.0, right: 16.0, bottom: 16.0, left: 16.0 });
    if m.messages.len() >= m.visible {
        col = col.push(
            container(button(text(app.t(S::LoadOlder)).size(13)).style(theme::link).on_press(Message::LoadOlder))
                .center_x(Length::Fill)
                .padding(8),
        );
    } else {
        col = col.push(intro);
    }
    let mut prev: Option<&DisplayMessage> = None;
    for msg in &m.messages {
        let grouped = prev.is_some_and(|p| p.author == msg.author && clock::same_group(p.created_at, msg.created_at))
            && msg.body.as_ref().is_none_or(|b| b.reply_to.is_none());
        col = col.push(message_row(app, msg, grouped, display));
        prev = Some(msg);
    }
    for (at, note) in &m.local_notes {
        col = col.push(
            container(
                row![
                    image(mascot::handle(mascot::CLAWD_WAVE, 4)).width(48).height(32),
                    column![
                        row![
                            text("Clawd").size(15).font(SEMIBOLD).color(c::ACCENT),
                            ui::pill("BOT", c::ACCENT, c::RAIL),
                            text(clock::hm(*at)).size(11).color(c::TEXT_FAINT)
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        text(note.clone()).size(15),
                        text(app.t(S::OnlyYou)).size(11).color(c::TEXT_FAINT),
                    ]
                    .spacing(2)
                ]
                .spacing(16),
            )
            .padding(Padding { top: 12.0, right: 16.0, bottom: 4.0, left: 12.0 })
            .style(theme::bg(Color { a: 0.08, ..c::ACCENT })),
        );
    }
    col = col.push(space().height(12));
    let timeline = mouse_area(
        scrollable(col)
            .id("chat")
            .anchor_bottom()
            .on_scroll(|vp| Message::Scrolled(vp.relative_offset().y))
            .height(Length::Fill)
            .style(theme::scroller),
    )
    .on_exit(Message::Hover(None));
    column![top_bar(header), timeline, composer(app, scope, display)].into()
}

fn locked_chat<'a>(app: &'a App, scope: &'a str, display: &str) -> El<'a> {
    let m = app.main().expect("main");
    let mut col = column![
        container(Icon::Lock.view(40.0, c::ACCENT))
            .center_x(Length::Fixed(84.0))
            .center_y(Length::Fixed(84.0))
            .style(theme::rounded(c::ELEVATED, 42.0)),
        ui::heading(app.f(S::ChatLockedTitle, &[("name", display)]), 22),
        text(app.t(S::ChatLockedBody)).size(14).color(c::TEXT_MUTED),
        text_input(app.t(S::VaultPassword), &m.chat_pw)
            .id("chat-unlock")
            .secure(true)
            .on_input(Message::ChatUnlockInput)
            .on_submit(Message::ChatUnlockSubmit(scope.to_string()))
            .padding(12)
            .size(15)
            .width(Length::Fixed(320.0))
            .style(theme::input),
    ]
    .spacing(14)
    .align_x(Alignment::Center);
    if m.chat_pw_error {
        col = col.push(error_line(app.t(S::WrongPassword)));
    }
    let label = if m.chat_pw_working { app.t(S::Working) } else { app.t(S::Unlock) };
    col = col.push(ui::primary_button(label, (!m.chat_pw_working).then(|| Message::ChatUnlockSubmit(scope.to_string()))));
    container(col).center_x(Length::Fill).center_y(Length::Fill).style(theme::bg(c::CHAT)).into()
}

fn chat_menu<'a>(app: &'a App, scope: &'a str, at: iced::Point) -> El<'a> {
    let item = |icon: Icon, label: &str, msg: Message, color: Color| -> El<'a> {
        button(row![text(label.to_string()).size(14).color(color), ui::spacer(), icon.view(16.0, color)].align_y(Alignment::Center))
            .padding([7, 10])
            .width(Length::Fill)
            .style(theme::ghost)
            .on_press(msg)
            .into()
    };
    let locked = app.settings.locked_chats.contains(scope);
    let unlocked_now = app.main().is_some_and(|m| m.unlocked_chats.contains(scope));
    let mut col = column![].spacing(2);
    if app.main().is_some_and(|m| m.mentions.contains_key(scope) || m.unread.contains(scope)) {
        col = col.push(item(Icon::Check, app.t(S::MarkAsRead), Message::MarkRead(scope.to_string()), c::TEXT));
    }
    if !locked {
        col = col.push(item(Icon::Lock, app.t(S::LockChat), Message::LockChat(scope.to_string()), c::TEXT));
    } else if unlocked_now {
        col = col.push(item(Icon::Lock, app.t(S::LockNow), Message::RelockChat(scope.to_string()), c::TEXT));
        col = col.push(item(Icon::Unlock, app.t(S::RemoveChatLock), Message::RemoveChatLock(scope.to_string()), c::RED));
    } else {
        col = col.push(text(app.t(S::ChatLockedMenuHint)).size(12).color(c::TEXT_FAINT));
    }
    col = col.push(ui::divider());
    col = col.push(item(Icon::Clipboard, app.t(S::CopyId), Message::Copy(scope.to_string()), c::TEXT));
    let panel = container(col).padding(6).width(Length::Fixed(230.0)).style(theme::popover);
    stack![
        mouse_area(container(space()).width(Length::Fill).height(Length::Fill))
            .on_press(Message::CloseMenu)
            .on_right_press(Message::CloseMenu),
        pin(panel).x((at.x - 4.0).max(4.0)).y((at.y - 8.0).max(4.0))
    ]
    .into()
}

fn composer<'a>(app: &'a App, scope: &'a str, display: &str) -> El<'a> {
    let m = app.main().expect("main");
    let me = m.node.me();
    let mut col = Column::new();
    if let Some((_, thumb)) = &m.pending_paste {
        col = col.push(
            container(
                row![
                    container(image(thumb.clone()).height(Length::Fixed(110.0))).padding(6).style(theme::rounded(c::RAIL, 8.0)),
                    column![
                        text(app.t(S::PastedImage)).size(14).font(SEMIBOLD),
                        text(app.t(S::PastedImageHint)).size(12).color(c::TEXT_FAINT)
                    ]
                    .spacing(4),
                    ui::spacer(),
                    ui::icon_button(Icon::Trash, 16.0, Some(Message::ClearPaste), Some(app.t(S::Remove).into()))
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .padding([10, 14])
            .style(theme::bg(c::ELEVATED)),
        );
    }
    if let Some(r) = &m.reply_to {
        let who = m.messages.iter().find(|x| &x.id == r).map(|x| m.node.display_name(&x.author)).unwrap_or_default();
        col = col.push(
            container(
                row![
                    text(app.f(S::ReplyingTo, &[("name", &who)])).size(13).color(c::TEXT_MUTED),
                    ui::spacer(),
                    ui::icon_button(Icon::Close, 14.0, Some(Message::CancelReply), None)
                ]
                .align_y(Alignment::Center),
            )
            .padding([6, 14])
            .style(theme::bg(c::ELEVATED)),
        );
    }
    if m.emoji_open {
        let mut grid = Column::new().spacing(2);
        for chunk in EMOJIS.chunks(12) {
            let mut r = row![].spacing(2);
            for e in chunk {
                r = r.push(button(ui::emoji(e, 24.0)).padding(6).style(theme::ghost).on_press(Message::InsertEmoji(e.to_string())));
            }
            grid = grid.push(r);
        }
        col = col.push(container(grid).padding(8).style(theme::popover));
    }
    let placeholder = app.f(S::MessagePlaceholder, &[("name", display)]);
    let input_row = row![
        ui::with_tip(
            button(Icon::PlusCircle.view(22.0, c::TEXT_MUTED))
                .padding(6)
                .style(theme::ghost)
                .on_press(Message::OpenFilePicker(crate::app::FilePurpose::Attach)),
            app.t(S::AttachFile).into(),
            tooltip::Position::Top
        ),
        text_input(&placeholder, &m.composer)
            .id("composer")
            .on_input(Message::ComposerInput)
            .on_submit(Message::ComposerSubmit)
            .padding(10)
            .size(15)
            .style(theme::composer_input),
        ui::with_tip(
            button(Icon::Smile.view(22.0, if m.emoji_open { c::ACCENT } else { c::TEXT_MUTED }))
                .padding(6)
                .style(theme::ghost)
                .on_press(Message::ToggleEmoji),
            app.t(S::Emoji).into(),
            tooltip::Position::Top
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    col = col.push(container(input_row).padding([2, 8]).style(theme::rounded(c::INPUT, 10.0)));
    // Typing indicator.
    let typers: Vec<String> = match &m.view {
        View::Guild { guild_id, .. } => {
            m.guilds.iter().find(|g| &g.guild_id == guild_id).map(|g| g.members.keys().copied().collect::<Vec<_>>()).unwrap_or_default()
        }
        View::Dm(id) => m.node.dms().into_iter().find(|d| &d.id == id).map(|d| d.peers).unwrap_or_default(),
        _ => vec![],
    }
    .into_iter()
    .filter(|p| *p != me && m.node.is_typing(p, scope))
    .map(|p| m.node.display_name(&p))
    .collect();
    let typing: El = if typers.is_empty() {
        text(" ").size(12).into()
    } else {
        let dots = ["·", "··", "···"][(app.easter.frame / 8 % 3) as usize];
        text(format!("{dots} {}", app.f(S::Typing, &[("name", &typers.join(", "))]))).size(12).color(c::TEXT_MUTED).into()
    };
    col = col.push(container(typing).padding(Padding { top: 4.0, right: 0.0, bottom: 0.0, left: 6.0 }));
    container(col.spacing(6)).padding(Padding { top: 0.0, right: 16.0, bottom: 6.0, left: 16.0 }).into()
}

// =============================================================================== voice stage

fn voice_stage<'a>(app: &'a App, name: &'a str, cid: &'a str) -> El<'a> {
    let m = app.main().expect("main");
    let me = m.node.me();
    let header =
        row![Icon::Speaker.view(20.0, c::TEXT_FAINT), text(name.to_string()).size(16).font(BOLD)].spacing(8).align_y(Alignment::Center);
    let in_this = m.voice.as_ref().is_some_and(|v| v.channel == cid);
    if !in_this {
        let body = ui::centered(
            column![
                Icon::Speaker.view(72.0, c::TEXT_FAINT),
                ui::heading(name.to_string(), 22),
                ui::primary_button(format!("{} {}", app.t(S::Join), name), Some(Message::JoinVoice(cid.to_string()))),
            ]
            .spacing(16)
            .align_x(Alignment::Center),
        );
        return column![top_bar(header.into()), body].into();
    }
    let v = m.voice.as_ref().expect("voice");
    let members = m.node.voice_members(cid);
    let tile_style = move |speaking: bool, live: bool| {
        move |_: &iced::Theme| container::Style {
            background: Some(iced::Background::Color(if live { c::RAIL } else { c::SIDEBAR })),
            border: Border {
                color: if speaking { c::GREEN } else { c::BORDER },
                width: if speaking { 3.0 } else { 1.0 },
                radius: 10.0.into(),
            },
            ..Default::default()
        }
    };
    let overlay = |label: El<'a>, right: El<'a>| -> El<'a> {
        container(
            row![container(label).padding([3, 8]).style(theme::rounded(Color { a: 0.7, ..c::RAIL }, 6.0)), ui::spacer(), right]
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(alignment::Vertical::Bottom)
        .padding(8)
        .into()
    };
    // Screen shares: one extra tile each, separate from the person's camera/avatar tile.
    let mut screen_tiles: Vec<(PublicId, El)> = Vec::new();
    for pk in &members {
        let Some(h) = m.screen_frames.get(pk) else { continue };
        let name = m.node.display_name(pk);
        let label: El = row![
            Icon::Monitor.view(13.0, c::TEXT),
            text(app.f(S::ScreenOf, &[("name", &name)])).size(13).font(SEMIBOLD),
            ui::pill(app.t(S::Live), c::RED, c::TEXT)
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into();
        let focused = m.focused_stream == Some(*pk);
        let tip: El = ui::icon_button(
            if focused { Icon::Minimize } else { Icon::Maximize },
            14.0,
            Some(Message::FocusStream(if focused { None } else { Some(*pk) })),
            Some(app.t(if focused { S::ExitFocus } else { S::FocusStream }).into()),
        );
        let body =
            stack![image(h.clone()).width(Length::Fill).height(Length::Fill).content_fit(iced::ContentFit::Contain), overlay(label, tip)];
        let tile = button(body).padding(0).style(theme::ghost).on_press(Message::FocusStream(if focused { None } else { Some(*pk) }));
        screen_tiles.push((*pk, container(tile).style(tile_style(false, true)).clip(true).into()));
    }
    let mut person_tiles: Vec<El> = Vec::new();
    for pk in members {
        let name = m.node.display_name(&pk);
        let speaking = v.is_speaking(&pk, &me);
        let inner: El = match m.cam_frames.get(&pk) {
            Some(h) => image(h.clone()).width(Length::Fill).height(Length::Fill).content_fit(iced::ContentFit::Cover).into(),
            None => ui::centered(ui::avatar(&pk, &name, app.avatar_handle(&pk), 80.0)),
        };
        let mut label = row![text(name.clone()).size(13).font(SEMIBOLD)].spacing(6).align_y(Alignment::Center);
        if m.screen_frames.contains_key(&pk) {
            label = label.push(ui::pill(app.t(S::Live), c::RED, c::TEXT));
        }
        if pk == me && m.muted {
            label = label.push(Icon::MicOff.view(13.0, c::RED));
        }
        let mut vol_row: El = space().into();
        if pk != me {
            let cur = *m.peer_volume.get(&pk).unwrap_or(&1.0);
            vol_row = slider(0.0..=2.0f32, cur, move |x| Message::PeerVolume(pk, x)).step(0.05f32).width(Length::Fixed(90.0)).into();
        }
        person_tiles.push(
            mouse_area(container(stack![inner, overlay(label.into(), vol_row)]).style(tile_style(speaking, false)).clip(true))
                .on_press(Message::ShowProfile(pk))
                .interaction(iced::mouse::Interaction::Pointer)
                .into(),
        );
    }
    let sized = |e: El<'a>, w: f32, h: f32| -> El<'a> { container(e).width(Length::Fixed(w)).height(Length::Fixed(h)).into() };
    let grid_of = |tiles: Vec<El<'a>>, per_row: usize| -> El<'a> {
        let mut grid = Column::new().spacing(12).align_x(Alignment::Center);
        let mut it = tiles.into_iter().peekable();
        while it.peek().is_some() {
            let mut r = row![].spacing(12);
            for _ in 0..per_row {
                if let Some(t) = it.next() {
                    r = r.push(t);
                }
            }
            grid = grid.push(r);
        }
        grid.into()
    };
    let focused = m.focused_stream.and_then(|f| screen_tiles.iter().position(|(pk, _)| *pk == f));
    let grid: El = if let Some(i) = focused {
        // Focus mode: the chosen screen fills the stage, everything else in a strip below.
        let mut rest: Vec<El> = Vec::new();
        let mut big: Option<El> = None;
        for (k, (_, t)) in screen_tiles.into_iter().enumerate() {
            if k == i {
                big = Some(t);
            } else {
                rest.push(sized(t, 200.0, 112.0));
            }
        }
        rest.extend(person_tiles.into_iter().map(|t| sized(t, 200.0, 112.0)));
        column![
            container(big.unwrap_or_else(|| space().into())).width(Length::Fill).height(Length::Fill),
            scrollable(row(rest).spacing(10)).direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::default())),
        ]
        .spacing(12)
        .height(Length::Fill)
        .into()
    } else {
        let mut tiles: Vec<El> = screen_tiles.into_iter().map(|(_, t)| sized(t, 480.0, 270.0)).collect();
        let screens = tiles.len();
        tiles.extend(person_tiles.into_iter().map(|t| sized(t, 320.0, 180.0)));
        let per_row = if screens > 0 { 2 } else { 3 };
        grid_of(tiles, per_row)
    };
    let dock = container(
        row![
            media_group(
                ui::with_tip(
                    button(
                        container((if m.muted { Icon::MicOff } else { Icon::Mic }).view(22.0, if m.muted { c::RED } else { c::TEXT }))
                            .center_x(Length::Fixed(52.0))
                            .center_y(Length::Fixed(52.0))
                    )
                    .padding(0)
                    .style(theme::media_button(if m.muted { theme::MediaBtn::Alert } else { theme::MediaBtn::Off }))
                    .on_press(Message::ToggleMute),
                    app.t(S::Mute).into(),
                    tooltip::Position::Top
                ),
                DeviceMenu::Mic,
                m.device_menu.as_ref().is_some_and(|(k, _)| *k == DeviceMenu::Mic),
                app.t(S::AudioDevices),
            ),
            ui::with_tip(
                button(
                    container(
                        (if m.deafened { Icon::HeadphonesOff } else { Icon::Headphones })
                            .view(22.0, if m.deafened { c::RED } else { c::TEXT })
                    )
                    .center_x(Length::Fixed(52.0))
                    .center_y(Length::Fixed(52.0))
                )
                .padding(0)
                .style(theme::media_button(if m.deafened { theme::MediaBtn::Alert } else { theme::MediaBtn::Off }))
                .on_press(Message::ToggleDeafen),
                app.t(S::Deafen).into(),
                tooltip::Position::Top
            ),
            media_group(
                ui::with_tip(
                    button(
                        container(
                            (if v.camera_on() { Icon::Camera } else { Icon::CameraOff })
                                .view(22.0, if v.camera_on() { c::RAIL } else { c::TEXT })
                        )
                        .center_x(Length::Fixed(52.0))
                        .center_y(Length::Fixed(52.0))
                    )
                    .padding(0)
                    .style(theme::media_button(if v.camera_on() { theme::MediaBtn::On } else { theme::MediaBtn::Off }))
                    .on_press(Message::ToggleCamera),
                    app.t(S::Camera).into(),
                    tooltip::Position::Top
                ),
                DeviceMenu::Camera,
                m.device_menu.as_ref().is_some_and(|(k, _)| *k == DeviceMenu::Camera),
                app.t(S::CameraDevices),
            ),
            media_group(
                ui::with_tip(
                    button(
                        container(Icon::Screen.view(22.0, if v.screen_on() { c::RAIL } else { c::TEXT }))
                            .center_x(Length::Fixed(52.0))
                            .center_y(Length::Fixed(52.0))
                    )
                    .padding(0)
                    .style(theme::media_button(if v.screen_on() { theme::MediaBtn::On } else { theme::MediaBtn::Off }))
                    .on_press(Message::OpenScreenPicker),
                    (if v.screen_on() { app.t(S::StopSharing) } else { app.t(S::ShareScreen) }).into(),
                    tooltip::Position::Top
                ),
                DeviceMenu::Screen,
                m.device_menu.as_ref().is_some_and(|(k, _)| *k == DeviceMenu::Screen),
                app.t(S::StreamOptions),
            ),
            ui::with_tip(
                button(container(Icon::PhoneOff.view(24.0, c::TEXT)).center_x(Length::Fixed(64.0)).center_y(Length::Fixed(52.0)))
                    .padding(0)
                    .style(theme::media_button(theme::MediaBtn::Hangup))
                    .on_press(Message::LeaveVoice),
                app.t(S::Disconnect).into(),
                tooltip::Position::Top
            ),
        ]
        .spacing(14),
    )
    .padding(12)
    .style(theme::popover);
    let stage: El = if m.focused_stream.is_some() {
        container(grid).padding(16).height(Length::Fill).into()
    } else {
        scrollable(container(grid).center_x(Length::Fill).padding(20)).height(Length::Fill).style(theme::scroller).into()
    };
    let mut body = column![stage];
    if !v.mic_available {
        body = body.push(container(text(app.t(S::NoMicrophone)).size(13).color(c::YELLOW)).center_x(Length::Fill));
    }
    body = body.push(container(dock).center_x(Length::Fill).padding(16));
    column![top_bar(header.into()), container(body).style(theme::bg(theme::hex(0x0D0C0B))).height(Length::Fill)].into()
}

// =============================================================================== members

fn member_list<'a>(app: &'a App, guild_id: &'a str) -> El<'a> {
    let m = app.main().expect("main");
    let Some(g) = m.guilds.iter().find(|g| g.guild_id == guild_id) else { return space().into() };
    let mut groups: Vec<(String, u32, Vec<PublicId>)> = Vec::new();
    let mut online: Vec<PublicId> = Vec::new();
    let mut offline: Vec<PublicId> = Vec::new();
    let roles = g.roles_sorted();
    for pk in g.members.keys() {
        let status = m.node.presence_of(pk);
        if status == PresenceStatus::Offline || status == PresenceStatus::Invisible && *pk != m.node.me() {
            offline.push(*pk);
            continue;
        }
        match g.hoisted_role_of(pk) {
            Some(r) => match groups.iter_mut().find(|(n, _, _)| *n == r.name) {
                Some(gr) => gr.2.push(*pk),
                None => groups.push((r.name.clone(), r.position as u32, vec![*pk])),
            },
            None => online.push(*pk),
        }
    }
    groups.sort_by_key(|(_, p, _)| std::cmp::Reverse(*p));
    let _ = roles;
    let mut col = Column::new().spacing(2);
    let push_group = |col: Column<'a, Message>, title: String, list: Vec<PublicId>, dim: bool| -> Column<'a, Message> {
        if list.is_empty() {
            return col;
        }
        let mut col = col.push(container(ui::section(format!("{title} — {}", list.len()))).padding(Padding {
            top: 16.0,
            right: 8.0,
            bottom: 4.0,
            left: 8.0,
        }));
        let mut sorted = list;
        sorted.sort_by_key(|p| m.node.display_name(p).to_lowercase());
        for pk in sorted {
            let name = m.node.display_name(&pk);
            let status = m.node.presence_of(&pk);
            let color = g.color_of(&pk).map(theme::hex).unwrap_or(if dim { c::TEXT_FAINT } else { c::TEXT_MUTED });
            let mut nm = row![text(name.clone()).size(14).font(SEMIBOLD).color(color)].spacing(4).align_y(Alignment::Center);
            if g.owner == Some(pk) {
                nm = nm.push(Icon::Crown.view(13.0, c::YELLOW));
            }
            let sub = m.node.known_profile(&pk).and_then(|p| p.profile.custom_status);
            let mut info = column![nm];
            if let Some(s) = sub {
                info = info.push(text(s).size(11).color(c::TEXT_FAINT));
            }
            col = col.push(
                button(
                    row![
                        ui::avatar_with_status(&pk, &name, app.avatar_handle(&pk), 32.0, (!dim).then_some(status), c::SIDEBAR, false),
                        info
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .padding([4, 8])
                .width(Length::Fill)
                .style(theme::list_item(false))
                .on_press(Message::ShowProfile(pk)),
            );
        }
        col
    };
    for (title, _, list) in groups {
        col = push_group(col, title, list, false);
    }
    col = push_group(col, app.t(S::OnlineGroup).into(), online, false);
    col = push_group(col, app.t(S::OfflineGroup).into(), offline, true);
    container(scrollable(col.padding(8)).height(Length::Fill).style(theme::scroller))
        .width(Length::Fixed(240.0))
        .height(Length::Fill)
        .style(theme::bg(c::SIDEBAR))
        .into()
}

// =============================================================================== overlays

fn context_menu<'a>(app: &'a App, id: &'a str, at: iced::Point) -> El<'a> {
    if let Some(scope) = id.strip_prefix("chat:") {
        return chat_menu(app, scope, at);
    }
    let m = app.main().expect("main");
    let me = m.node.me();
    let (msg_id, att_id) = match id.strip_prefix("att:") {
        Some(rest) => match rest.split_once(':') {
            Some((mid, aid)) => (mid, Some(aid)),
            None => (rest, None),
        },
        None => (id, None),
    };
    let Some(msg) = m.messages.iter().find(|x| x.id == msg_id) else { return space().into() };
    let can_moderate = match &m.view {
        View::Guild { guild_id, .. } => {
            m.guilds.iter().find(|g| &g.guild_id == guild_id).is_some_and(|g| g.has_permission(&me, Permissions::MANAGE_MESSAGES))
        }
        _ => false,
    };
    let item = |icon: Icon, label: &str, action: MenuAction, color: Color| -> El<'a> {
        button(row![text(label.to_string()).size(14).color(color), ui::spacer(), icon.view(16.0, color)].align_y(Alignment::Center))
            .padding([7, 10])
            .width(Length::Fill)
            .style(theme::ghost)
            .on_press(Message::Menu(action))
            .into()
    };
    let mut reacts = row![].spacing(2);
    for e in QUICK_REACTIONS {
        reacts = reacts
            .push(button(ui::emoji(e, 24.0)).padding(4).style(theme::ghost).on_press(Message::Menu(MenuAction::React(e.to_string()))));
    }
    let mut col = column![container(reacts).padding(4), ui::divider()].spacing(2);
    col = col.push(item(Icon::Reply, app.t(S::Reply), MenuAction::Reply, c::TEXT));
    if msg.author == me && msg.body.is_some() {
        col = col.push(item(Icon::Pencil, app.t(S::EditMessage), MenuAction::Edit, c::TEXT));
    }
    if msg.body.as_ref().is_some_and(|b| !b.text.is_empty()) {
        col = col.push(item(Icon::Clipboard, app.t(S::CopyText), MenuAction::CopyText, c::TEXT));
    }
    let atts: Vec<&storage_vault::AttachmentMeta> =
        msg.body.as_ref().map(|b| b.attachments.iter().filter(|a| att_id.is_none_or(|x| x == a.id)).collect()).unwrap_or_default();
    for a in atts {
        col = col.push(ui::divider());
        col = col.push(item(Icon::Download, app.t(S::DownloadOriginal), MenuAction::Download(a.clone()), c::TEXT));
        col = col.push(item(Icon::Eye, app.t(S::ViewSource), MenuAction::Source(a.clone()), c::TEXT));
        if let Some(loc) = &a.location {
            col = col.push(item(Icon::Link, app.t(S::CopyRawUrl), MenuAction::CopyUrl(loc.url.clone()), c::TEXT));
            if loc.url.starts_with("http") {
                col = col.push(item(Icon::Globe, app.t(S::OpenRawUrl), MenuAction::OpenUrl(loc.url.clone()), c::TEXT));
            }
        }
    }
    col = col.push(ui::divider());
    if msg.author == me || can_moderate {
        col = col.push(item(Icon::Trash, app.t(S::DeleteForEveryone), MenuAction::DeleteEveryone, c::RED));
    }
    col = col.push(item(Icon::Trash, app.t(S::DeleteForMe), MenuAction::DeleteMe, c::RED));
    let panel = container(col).padding(6).width(Length::Fixed(260.0)).style(theme::popover);
    let x = (at.x - 4.0).max(4.0);
    let y = (at.y - 8.0).max(4.0);
    stack![
        mouse_area(container(space()).width(Length::Fill).height(Length::Fill))
            .on_press(Message::CloseMenu)
            .on_right_press(Message::CloseMenu),
        pin(panel).x(x).y(y)
    ]
    .into()
}

fn drop_overlay(app: &App) -> El<'_> {
    container(
        container(
            column![Icon::Download.view(48.0, c::ACCENT), ui::heading(app.t(S::DropToUpload), 18)].spacing(14).align_x(Alignment::Center),
        )
        .padding(40)
        .style(|_: &iced::Theme| container::Style {
            background: Some(iced::Background::Color(c::SIDEBAR)),
            border: Border { color: c::ACCENT, width: 2.0, radius: 16.0.into() },
            ..Default::default()
        }),
    )
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .style(theme::overlay)
    .into()
}

fn toasts(app: &App) -> El<'_> {
    let mut col = Column::new().spacing(8).align_x(Alignment::End);
    for (_, msg, _) in &app.toasts {
        col = col.push(container(text(msg.clone()).size(13)).padding([10, 14]).max_width(420).style(theme::popover));
    }
    container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Right)
        .align_y(alignment::Vertical::Bottom)
        .padding(Padding { bottom: 76.0, right: 20.0, ..Padding::ZERO })
        .into()
}

fn mascot_popup(app: &App) -> El<'_> {
    let frames = [mascot::CLAWD, mascot::CLAWD_WAVE, mascot::CLAWD, mascot::CLAWD_BLINK];
    let art = frames[(app.easter.frame / 6 % 4) as usize];
    let bubble = container(text(app.t(S::MascotHello)).size(14)).padding(14).max_width(300).style(theme::card);
    let content = row![bubble, image(mascot::handle(art, 8)).width(96).height(64)].spacing(10).align_y(Alignment::End);
    opaque(
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Right)
            .align_y(alignment::Vertical::Bottom)
            .padding(Padding { right: 24.0, bottom: 140.0, ..Padding::ZERO }),
    )
}

fn party_layer(app: &App) -> El<'_> {
    // Confetti: deterministic pseudo-random pixels animated by the frame counter, plus a dancing Clawd.
    let f = app.easter.frame;
    let colors = [c::ACCENT, c::YELLOW, c::GREEN, c::LINK, theme::hex(0xC97FC2)];
    let mut layers: Vec<El> = Vec::new();
    for i in 0..36u64 {
        let seed = i.wrapping_mul(2654435761) ^ 0x9E37;
        let x = (seed % 1200) as f32 + 20.0;
        let speed = 3.0 + (seed % 5) as f32;
        let y = ((f as f32 * speed) + (seed % 700) as f32) % 760.0;
        let size = 6.0 + (seed % 3) as f32 * 2.0;
        let color = colors[(seed % colors.len() as u64) as usize];
        layers.push(
            pin(container(space()).width(Length::Fixed(size)).height(Length::Fixed(size)).style(theme::rounded(color, 1.0)))
                .x(x)
                .y(y)
                .into(),
        );
    }
    let dance = if (f / 5).is_multiple_of(2) { mascot::CLAWD_PARTY } else { mascot::CLAWD_WAVE };
    layers.push(
        container(image(mascot::handle(dance, 8)).width(96).height(if dance.len() == 10 { 80 } else { 64 }))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Bottom)
            .padding(Padding { bottom: 90.0, ..Padding::ZERO })
            .into(),
    );
    stack(layers).width(Length::Fill).height(Length::Fill).into()
}

/// Profile banner: the uploaded image if loaded, else the accent (or avatar) color.
pub fn profile_banner<'a>(app: &'a App, pk: &PublicId, height: f32) -> El<'a> {
    let accent = app
        .main()
        .and_then(|m| m.node.known_profile(pk))
        .and_then(|p| p.profile.accent_color)
        .map(theme::hex)
        .unwrap_or_else(|| theme::avatar_color(pk));
    match app.banner_handle(pk) {
        Some(h) => container(iced::widget::image(h).width(Length::Fill).height(Length::Fixed(height)).content_fit(iced::ContentFit::Cover))
            .width(Length::Fill)
            .clip(true)
            .style(theme::rounded(accent, 10.0))
            .into(),
        None => container(space().height(height)).width(Length::Fill).style(theme::rounded(accent, 10.0)).into(),
    }
}

/// A call button with a small chevron that opens its device / options menu.
fn media_group<'a>(main: El<'a>, kind: DeviceMenu, open: bool, tip: &str) -> El<'a> {
    let chevron = ui::with_tip(
        button(
            container((if open { Icon::ChevronUp } else { Icon::ChevronDown }).view(14.0, c::TEXT_MUTED))
                .center_x(Length::Fixed(22.0))
                .center_y(Length::Fixed(52.0)),
        )
        .padding(0)
        .style(move |t, s| theme::media_button(if open { theme::MediaBtn::On } else { theme::MediaBtn::Off })(t, s))
        .on_press(Message::OpenDeviceMenu(kind)),
        tip.to_string(),
        tooltip::Position::Top,
    );
    container(row![main, chevron].spacing(2).align_y(Alignment::Center)).padding(2).style(theme::rounded(c::RAIL, 12.0)).into()
}

fn device_menu(app: &App, kind: DeviceMenu, at: iced::Point) -> El<'_> {
    let m = app.main().expect("main");
    let check = |on: bool| -> El<'static> { if on { Icon::Check.view(14.0, c::ACCENT) } else { space().width(14).into() } };
    let item = |label: String, on: bool, msg: Message| -> El<'static> {
        button(row![text(label).size(13).width(Length::Fill), check(on)].spacing(8).align_y(Alignment::Center))
            .padding([7, 10])
            .width(Length::Fill)
            .style(theme::ghost)
            .on_press(msg)
            .into()
    };
    let header = |s: &str| -> El<'static> {
        container(ui::section(s.to_string())).padding(Padding { top: 8.0, right: 10.0, bottom: 2.0, left: 10.0 }).into()
    };
    let mut col = Column::new().spacing(1);
    let mut rows = 0usize;
    match kind {
        DeviceMenu::Mic => {
            let (ins, outs) = media_rtc::audio_devices();
            let vs = &app.settings.voice;
            col = col.push(header(app.t(S::InputDevice)));
            col = col.push(item(app.t(S::DefaultDevice).into(), vs.input_device.is_none(), Message::SetInputDevice(None)));
            rows += 2;
            for d in ins {
                let on = vs.input_device.as_deref() == Some(d.as_str());
                col = col.push(item(d.clone(), on, Message::SetInputDevice(Some(d))));
                rows += 1;
            }
            col = col.push(ui::divider()).push(header(app.t(S::OutputDevice)));
            col = col.push(item(app.t(S::DefaultDevice).into(), vs.output_device.is_none(), Message::SetOutputDevice(None)));
            rows += 2;
            for d in outs {
                let on = vs.output_device.as_deref() == Some(d.as_str());
                col = col.push(item(d.clone(), on, Message::SetOutputDevice(Some(d))));
                rows += 1;
            }
            col = col.push(ui::divider()).push(
                container(
                    column![
                        text(app.f(S::InputGainPct, &[("v", &format!("{:.0}", vs.input_gain * 100.0))])).size(12).color(c::TEXT_FAINT),
                        slider(0.0..=2.0f32, vs.input_gain, Message::SetGain).step(0.05f32),
                        text(app.f(S::OutputVolume, &[("v", &format!("{:.0}", app.settings.output_volume * 100.0))]))
                            .size(12)
                            .color(c::TEXT_FAINT),
                        slider(0.0..=2.0f32, app.settings.output_volume, Message::SetOutputVolume).step(0.05f32),
                    ]
                    .spacing(6),
                )
                .padding([6, 10]),
            );
            rows += 4;
        }
        DeviceMenu::Camera => {
            let cams = media_rtc::webcam::list_cameras();
            col = col.push(header(app.t(S::Camera)));
            rows += 1;
            if cams.is_empty() {
                col = col.push(container(text(app.t(S::NoCamera)).size(13).color(c::TEXT_FAINT)).padding([7, 10]));
                rows += 1;
            }
            let chosen = app.settings.camera_device.clone().or_else(|| cams.first().map(|c| c.path.clone()));
            for cam in cams {
                let on = chosen.as_deref() == Some(cam.path.as_str());
                col = col.push(item(cam.name.clone(), on, Message::SetCamera(cam.path.clone())));
                rows += 1;
            }
        }
        DeviceMenu::Screen => {
            let q = app.settings.stream_quality;
            let f = app.settings.stream_fps;
            col = col.push(header(app.t(S::Resolution)));
            for (i, l) in ["720p", "1080p", "Native (≤1440p)"].iter().enumerate() {
                col = col.push(item(l.to_string(), q as usize == i, Message::SetStreamQuality(i as u8)));
            }
            col = col.push(ui::divider()).push(header(app.t(S::FrameRate)));
            for (i, l) in ["15 FPS", "30 FPS", "60 FPS"].iter().enumerate() {
                col = col.push(item(l.to_string(), f as usize == i, Message::SetStreamFps(i as u8)));
            }
            col = col.push(container(text(app.t(S::StreamOptionsHint)).size(11).color(c::TEXT_FAINT)).padding([6, 10]));
            rows += 10;
        }
    }
    let _ = m;
    let h = (rows as f32 * 33.0 + 24.0).min(560.0);
    let panel =
        container(scrollable(col).height(Length::Shrink)).padding(6).width(Length::Fixed(280.0)).max_height(h).style(theme::popover);
    stack![
        mouse_area(container(space()).width(Length::Fill).height(Length::Fill))
            .on_press(Message::CloseMenu)
            .on_right_press(Message::CloseMenu),
        pin(panel).x((at.x - 140.0).max(8.0)).y((at.y - h - 16.0).max(8.0))
    ]
    .into()
}
