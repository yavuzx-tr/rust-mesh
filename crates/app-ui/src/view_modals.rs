//! Modal dialogs and the full-screen settings view.

use core_guild::{ChannelKind, Permissions, Relationship};
use core_identity::PresenceStatus;
use iced::widget::{
    Column, button, column, container, image, mouse_area, opaque, pick_list, row, scrollable, slider, space, text, text_input, toggler,
};
use iced::{Alignment, Border, Color, Element, Length, Padding, alignment};

use crate::app::{App, FilePurpose, Message, Modal, ROLE_COLORS, SettingsPage, Toggle};
use crate::i18n::{Language, S};
use crate::icons::Icon;
use crate::mascot;
use crate::theme::{self, c};
use crate::ui::{self, BOLD, MONO, SEMIBOLD};

type El<'a> = Element<'a, Message>;

pub fn modal_layer(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let Some(modal) = &m.modal else { return space().into() };
    if let Modal::Settings { .. } = modal {
        return opaque(settings_view(app));
    }
    if let Modal::ChannelSettings { .. } = modal {
        return opaque(channel_settings_view(app));
    }
    if let Modal::Lightbox { handle, .. } = modal {
        let content: El = match handle {
            Some(h) => image(h.clone()).content_fit(iced::ContentFit::Contain).width(Length::Fill).height(Length::Fill).into(),
            None => text(app.t(S::Decrypting)).size(15).into(),
        };
        return opaque(
            mouse_area(
                container(content)
                    .padding(40)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .style(theme::overlay),
            )
            .on_press(Message::CloseModal),
        );
    }
    let body = modal_body(app, modal);
    let dialog = container(body).padding(24).max_width(560).style(theme::card);
    opaque(
        mouse_area(
            container(opaque(dialog))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(theme::overlay),
        )
        .on_press(Message::CloseModal),
    )
}

fn title_row<'a>(title: impl Into<String>) -> El<'a> {
    row![ui::heading(title.into(), 20), ui::spacer(), ui::icon_button(Icon::Close, 18.0, Some(Message::CloseModal), None)]
        .align_y(Alignment::Center)
        .into()
}

fn modal_input<'a>(placeholder: &str, value: &str, field: u8) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value).on_input(move |s| Message::ModalText(field, s)).padding(12).size(15).style(theme::input)
}

fn choice_row<'a>(options: Vec<String>, selected: usize, field: u8) -> El<'a> {
    let mut r = row![].spacing(6);
    for (i, o) in options.into_iter().enumerate() {
        r = r.push(
            button(text(o).size(13))
                .padding([6, 10])
                .style(move |t, s| if i == selected { theme::primary(t, s) } else { theme::secondary(t, s) })
                .on_press(Message::ModalPick(field, i)),
        );
    }
    r.wrap().into()
}

fn modal_body<'a>(app: &'a App, modal: &'a Modal) -> El<'a> {
    let m = app.main().expect("main");
    let me = m.node.me();
    match modal {
        Modal::AddServer => column![
            title_row(app.t(S::AddServer)),
            container(iced::widget::svg(mascot::logo()).width(96).height(96)).center_x(Length::Fill),
            text(app.t(S::CreateServerHint)).size(14).color(c::TEXT_MUTED),
            button(
                row![
                    Icon::PlusCircle.view(22.0, c::ACCENT),
                    text(app.t(S::CreateServer)).size(15).font(SEMIBOLD),
                    ui::spacer(),
                    Icon::ChevronRight.view(16.0, c::TEXT_FAINT)
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            )
            .padding(14)
            .width(Length::Fill)
            .style(theme::secondary)
            .on_press(Message::ShowCreateServer),
            button(
                row![
                    Icon::Compass.view(22.0, c::GREEN),
                    text(app.t(S::JoinServer)).size(15).font(SEMIBOLD),
                    ui::spacer(),
                    Icon::ChevronRight.view(16.0, c::TEXT_FAINT)
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            )
            .padding(14)
            .width(Length::Fill)
            .style(theme::secondary)
            .on_press(Message::ShowJoinServer),
        ]
        .spacing(14)
        .width(Length::Fixed(440.0))
        .into(),
        Modal::CreateServer { name } => column![
            title_row(app.t(S::CreateServer)),
            text(app.t(S::CreateServerHint)).size(14).color(c::TEXT_MUTED),
            ui::field(app.t(S::ServerName), modal_input("", name, 0).id("modal-input").on_submit(Message::CreateServerSubmit), None),
            row![
                ui::spacer(),
                ui::secondary_button(app.t(S::Cancel), Some(Message::CloseModal)),
                ui::primary_button(app.t(S::Create), (!name.trim().is_empty()).then_some(Message::CreateServerSubmit))
            ]
            .spacing(8),
        ]
        .spacing(16)
        .width(Length::Fixed(440.0))
        .into(),
        Modal::JoinServer { code, working, error } => {
            let mut col = column![
                title_row(app.t(S::JoinServer)),
                ui::field(
                    app.t(S::InviteCode),
                    modal_input("RM-8F9A-2K7P", code, 0).id("modal-input").on_submit(Message::JoinServerSubmit).font(MONO),
                    Some(app.t(S::JoinHint).into())
                ),
            ]
            .spacing(16)
            .width(Length::Fixed(440.0));
            if *working {
                col = col.push(text(app.t(S::Joining)).size(13).color(c::TEXT_MUTED));
            }
            if let Some(e) = error {
                col = col.push(text(e.clone()).size(13).color(c::RED));
            }
            col.push(
                row![
                    ui::spacer(),
                    ui::secondary_button(app.t(S::Cancel), Some(Message::CloseModal)),
                    ui::primary_button(app.t(S::Join), (!*working && !code.trim().is_empty()).then_some(Message::JoinServerSubmit))
                ]
                .spacing(8),
            )
            .into()
        }
        Modal::Invite { guild_id, uses, expiry, working, code } => {
            let name = m.guilds.iter().find(|g| &g.guild_id == guild_id).map(|g| g.name.clone()).unwrap_or_default();
            let uses_opts = vec![app.t(S::Unlimited).to_string(), "1".into(), "5".into(), "25".into(), "100".into()];
            let exp_opts = vec![app.t(S::Never).to_string(), app.t(S::Hours1).into(), app.t(S::Hours24).into(), app.t(S::Days7).into()];
            let mut col = column![
                title_row(format!("{} — {name}", app.t(S::CreateInvite))),
                ui::field(app.t(S::MaxUses), choice_row(uses_opts, *uses, 0), None),
                ui::field(app.t(S::ExpireAfter), choice_row(exp_opts, *expiry, 1), None),
            ]
            .spacing(16)
            .width(Length::Fixed(480.0));
            match code {
                Some(code) => {
                    col = col.push(text(app.t(S::InviteReady)).size(14).color(c::TEXT_MUTED)).push(
                        container(
                            row![
                                text(code.clone()).size(26).font(MONO).color(c::ACCENT_HOVER),
                                ui::spacer(),
                                ui::primary_button(app.t(S::Copy), Some(Message::Copy(code.clone()))),
                            ]
                            .align_y(Alignment::Center),
                        )
                        .padding(14)
                        .style(theme::outlined(c::ACCENT, 8.0)),
                    );
                }
                None => {
                    if *working {
                        col = col.push(text(app.t(S::PublishingInvite)).size(13).color(c::TEXT_MUTED));
                    }
                    col = col
                        .push(row![ui::spacer(), ui::primary_button(app.t(S::Generate), (!*working).then_some(Message::InviteGenerate))]);
                }
            }
            col.into()
        }
        Modal::CreateChannel { guild_id, name, voice, category, hidden, role } => {
            let g = m.guilds.iter().find(|g| &g.guild_id == guild_id);
            let roles: Vec<core_guild::Role> =
                g.map(|g| g.roles_sorted().into_iter().filter(|r| r.id != core_guild::EVERYONE_ROLE).collect()).unwrap_or_default();
            let cats: Vec<core_guild::Category> = g.map(|g| g.categories.values().cloned().collect()).unwrap_or_default();
            let kind_btn = |is_voice: bool, icon: Icon, label: &str, desc: &str| -> El<'a> {
                let active = *voice == is_voice;
                button(
                    row![
                        icon.view(22.0, c::TEXT_MUTED),
                        column![text(label.to_string()).size(15).font(SEMIBOLD), text(desc.to_string()).size(12).color(c::TEXT_FAINT)]
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .padding(12)
                .width(Length::Fill)
                .style(theme::list_item(active))
                .on_press(Message::ModalFlag(0, is_voice))
                .into()
            };
            let mut col = column![
                title_row(app.t(S::CreateChannel)),
                kind_btn(false, Icon::Hash, app.t(S::TextChannel), "#general"),
                kind_btn(true, Icon::Speaker, app.t(S::VoiceChannel), "🔊 Lounge"),
                ui::field(
                    app.t(S::ChannelName),
                    modal_input("new-channel", name, 0).id("modal-input").on_submit(Message::CreateChannelSubmit),
                    None
                ),
            ]
            .spacing(12)
            .width(Length::Fixed(480.0));
            let mut cat_row = row![
                button(text(app.t(S::NoCategory)).size(13))
                    .padding([6, 10])
                    .style(theme::list_item(category.is_none()))
                    .on_press(Message::ModalCategory(None))
            ]
            .spacing(6);
            for cat in cats {
                let active = category.as_deref() == Some(cat.id.as_str());
                cat_row = cat_row.push(
                    button(text(cat.name.clone()).size(13))
                        .padding([6, 10])
                        .style(theme::list_item(active))
                        .on_press(Message::ModalCategory(Some(cat.id.clone()))),
                );
            }
            col = col.push(ui::field(app.t(S::Category), cat_row.wrap(), None));
            if !*voice {
                col = col.push(toggler(*hidden).label(app.t(S::PrivateChannel)).on_toggle(|v| Message::ModalFlag(1, v)).text_size(14));
                if *hidden {
                    if roles.is_empty() {
                        col = col.push(text(app.t(S::NoRolesYet)).size(13).color(c::YELLOW));
                    } else {
                        let mut rr = row![].spacing(6);
                        for r in roles {
                            let active = role.as_deref() == Some(r.id.as_str());
                            rr = rr.push(
                                button(
                                    row![
                                        container(space().width(10).height(10)).style(theme::rounded(theme::hex(r.color), 5.0)),
                                        text(r.name.clone()).size(13)
                                    ]
                                    .spacing(6)
                                    .align_y(Alignment::Center),
                                )
                                .padding([6, 10])
                                .style(theme::list_item(active))
                                .on_press(Message::ModalRole(Some(r.id.clone()))),
                            );
                        }
                        col = col.push(ui::field(app.t(S::RequiredRole), rr.wrap(), None));
                    }
                }
            }
            let ok = !name.trim().is_empty() && (!*hidden || *voice || role.is_some());
            col.push(
                row![
                    ui::spacer(),
                    ui::secondary_button(app.t(S::Cancel), Some(Message::CloseModal)),
                    ui::primary_button(app.t(S::Create), ok.then_some(Message::CreateChannelSubmit))
                ]
                .spacing(8),
            )
            .into()
        }
        Modal::CreateCategory { name, .. } => column![
            title_row(app.t(S::CreateCategory)),
            ui::field(app.t(S::CategoryName), modal_input("", name, 0).id("modal-input").on_submit(Message::CreateCategorySubmit), None),
            row![
                ui::spacer(),
                ui::secondary_button(app.t(S::Cancel), Some(Message::CloseModal)),
                ui::primary_button(app.t(S::Create), (!name.trim().is_empty()).then_some(Message::CreateCategorySubmit))
            ]
            .spacing(8),
        ]
        .spacing(16)
        .width(Length::Fixed(420.0))
        .into(),
        Modal::ServerSettings { guild_id, tab, rename, editing, role_name, role_color, perms, hoist } => {
            let Some(g) = m.guilds.iter().find(|g| &g.guild_id == guild_id) else { return space().into() };
            let me = m.node.me();
            let tabs = choice_row(
                vec![
                    app.t(S::Overview).into(),
                    app.t(S::Roles).into(),
                    app.t(S::Members).into(),
                    format!("{} ({})", app.t(S::Bans), g.bans.len()),
                    app.t(S::Invites).into(),
                ],
                *tab,
                0,
            );
            let who = |pk: &core_identity::PublicId| -> (String, String) {
                let p = m.node.known_profile(pk);
                (
                    p.as_ref().map(|p| p.profile.display_name.clone()).unwrap_or_else(|| pk.short()),
                    p.map(|p| p.profile.username.to_string()).unwrap_or_else(|| pk.fingerprint()),
                )
            };
            let content: El = match tab {
                0 => {
                    let icon: El = match app.guild_icon(g) {
                        Some(h) => image(h).width(80).height(80).into(),
                        None => container(text(g.name.chars().next().unwrap_or('?').to_string()).size(32).font(BOLD))
                            .center_x(Length::Fixed(80.0))
                            .center_y(Length::Fixed(80.0))
                            .style(theme::rounded(c::ELEVATED, 40.0))
                            .into(),
                    };
                    column![
                        row![
                            icon,
                            column![
                                ui::section(app.t(S::ServerIcon)),
                                ui::secondary_button(app.t(S::ChangeIcon), Some(Message::OpenFilePicker(FilePurpose::GuildIcon))),
                                text(app.t(S::AvatarPublicNote)).size(11).color(c::TEXT_FAINT)
                            ]
                            .spacing(8)
                        ]
                        .spacing(16)
                        .align_y(Alignment::Center),
                        ui::field(app.t(S::ServerName), modal_input("", rename, 0).on_submit(Message::RenameServer), None),
                        row![ui::spacer(), ui::primary_button(app.t(S::Save), Some(Message::RenameServer))],
                    ]
                    .spacing(16)
                    .into()
                }
                1 => {
                    let can_admin = g.has_permission(&me, Permissions::ADMINISTRATOR);
                    let mut list = Column::new().spacing(2);
                    list = list.push(
                        button(
                            row![Icon::Plus.view(14.0, c::TEXT), text(app.t(S::NewRole)).size(13)].spacing(6).align_y(Alignment::Center),
                        )
                        .padding([6, 8])
                        .width(Length::Fill)
                        .style(theme::list_item(editing.is_none()))
                        .on_press(Message::EditRole(None)),
                    );
                    let sorted = g.roles_sorted();
                    let movable: Vec<&core_guild::Role> = sorted.iter().filter(|r| r.id != core_guild::EVERYONE_ROLE).collect();
                    for r in &sorted {
                        let n = g.members.values().filter(|mm| mm.roles.contains(&r.id)).count();
                        let sel = editing.as_deref() == Some(r.id.as_str());
                        let mut line = row![
                            container(space().width(12).height(12))
                                .style(theme::rounded(if r.color == 0 { c::TEXT_FAINT } else { theme::hex(r.color) }, 6.0)),
                            text(r.name.clone()).size(13),
                            ui::spacer(),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center);
                        if r.id != core_guild::EVERYONE_ROLE {
                            line = line.push(text(n.to_string()).size(11).color(c::TEXT_FAINT));
                            let idx = movable.iter().position(|x| x.id == r.id).unwrap_or(0);
                            if sel {
                                line = line
                                    .push(ui::icon_button(
                                        Icon::ChevronUp,
                                        12.0,
                                        (idx > 0).then(|| Message::MoveRole(r.id.clone(), true)),
                                        Some(app.t(S::MoveUp).into()),
                                    ))
                                    .push(ui::icon_button(
                                        Icon::ChevronDown,
                                        12.0,
                                        (idx + 1 < movable.len()).then(|| Message::MoveRole(r.id.clone(), false)),
                                        Some(app.t(S::MoveDown).into()),
                                    ));
                            }
                        }
                        list = list.push(
                            button(line)
                                .padding([6, 8])
                                .width(Length::Fill)
                                .style(theme::list_item(sel))
                                .on_press(Message::EditRole(Some(r.id.clone()))),
                        );
                    }
                    let left = column![
                        scrollable(list).height(Length::Fill).style(theme::scroller),
                        text(app.t(S::RolesHint)).size(11).color(c::TEXT_FAINT)
                    ]
                    .spacing(8)
                    .width(Length::Fixed(210.0));

                    let mut colors = row![].spacing(6);
                    for col in ROLE_COLORS {
                        let sel = col == *role_color;
                        colors = colors.push(
                            button(space().width(22).height(22))
                                .padding(0)
                                .style(move |_, _| button::Style {
                                    background: Some(iced::Background::Color(theme::hex(col))),
                                    border: Border {
                                        color: if sel { c::TEXT } else { Color::TRANSPARENT },
                                        width: 2.0,
                                        radius: 11.0.into(),
                                    },
                                    ..Default::default()
                                })
                                .on_press(Message::ModalPick(1, ROLE_COLORS.iter().position(|c| *c == col).unwrap_or(0))),
                        );
                    }
                    let is_everyone = editing.as_deref() == Some(core_guild::EVERYONE_ROLE);
                    let mut perm_col = Column::new().spacing(8);
                    for (i, (label, flag)) in crate::app::PERMISSION_TABLE.iter().enumerate() {
                        if *flag == Permissions::ADMINISTRATOR && (is_everyone || !can_admin) {
                            continue;
                        }
                        let field = (i + 1) as u8;
                        perm_col = perm_col.push(
                            toggler(perms.contains(*flag))
                                .label(app.t(*label))
                                .on_toggle(move |v| Message::ModalFlag(field, v))
                                .text_size(13),
                        );
                        if *flag == Permissions::ADMINISTRATOR {
                            perm_col = perm_col.push(text(app.t(S::PermAdminHint)).size(11).color(c::TEXT_FAINT));
                        }
                    }
                    let title = if editing.is_some() { app.t(S::EditRole) } else { app.t(S::CreateRole) };
                    let mut right = column![ui::heading(title, 15)].spacing(10);
                    if is_everyone {
                        right = right.push(text(app.t(S::EveryoneHint)).size(12).color(c::TEXT_FAINT));
                    } else {
                        right = right
                            .push(ui::field(
                                app.t(S::RoleName),
                                modal_input("Moderators", role_name, 1).on_submit(Message::CreateRoleSubmit),
                                None,
                            ))
                            .push(ui::field(app.t(S::RoleColor), colors.wrap(), None))
                            .push(toggler(*hoist).label(app.t(S::Hoist)).on_toggle(|v| Message::ModalFlag(0, v)).text_size(13));
                    }
                    right = right.push(ui::section(app.t(S::Permissions))).push(perm_col);
                    let mut actions = row![ui::spacer()].spacing(8);
                    if let Some(id) = editing.as_ref().filter(|id| id.as_str() != core_guild::EVERYONE_ROLE) {
                        actions = actions.push(ui::danger_button(app.t(S::DeleteRole), Some(Message::DeleteRole(id.clone()))));
                    }
                    let label = if editing.is_some() { app.t(S::SaveRole) } else { app.t(S::CreateRole) };
                    actions = actions.push(ui::primary_button(label, (!role_name.trim().is_empty()).then_some(Message::CreateRoleSubmit)));
                    right = right.push(actions);
                    row![
                        left,
                        container(scrollable(right.padding(Padding { right: 12.0, ..Padding::ZERO })).style(theme::scroller))
                            .width(Length::Fill)
                    ]
                    .spacing(18)
                    .height(Length::Fixed(440.0))
                    .into()
                }
                2 => {
                    let roles: Vec<core_guild::Role> = g.roles_sorted().into_iter().filter(|r| r.id != core_guild::EVERYONE_ROLE).collect();
                    let mut list = Column::new().spacing(8);
                    for (pk, member) in &g.members {
                        let (name, uname) = who(pk);
                        let mut rr = row![].spacing(4);
                        for r in &roles {
                            let has = member.roles.contains(&r.id);
                            let rid = r.id.clone();
                            let pk = *pk;
                            rr = rr.push(
                                button(text(r.name.clone()).size(11))
                                    .padding([3, 8])
                                    .style(move |t, s| if has { theme::primary(t, s) } else { theme::secondary(t, s) })
                                    .on_press(Message::SetMemberRole(pk, rid, !has)),
                            );
                        }
                        let mut line = row![
                            ui::avatar(pk, &name, app.avatar_handle(pk), 28.0),
                            column![text(name.clone()).size(14), text(uname).size(11).color(c::TEXT_FAINT)],
                            ui::spacer(),
                            rr.wrap()
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center);
                        if g.owner == Some(*pk) {
                            line = line.push(Icon::Crown.view(14.0, c::YELLOW));
                        } else if pk != &me && g.has_permission(&me, Permissions::KICK_MEMBERS) {
                            line = line.push(ui::secondary_button(app.t(S::Kick), Some(Message::Kick(*pk))));
                            if g.has_permission(&me, Permissions::BAN_MEMBERS) {
                                line = line.push(ui::danger_button(app.t(S::Ban), Some(Message::Ban(*pk))));
                            }
                        }
                        list = list.push(line);
                    }
                    scrollable(list).height(Length::Fixed(440.0)).style(theme::scroller).into()
                }
                3 => {
                    let can_ban = g.has_permission(&me, Permissions::BAN_MEMBERS);
                    let mut list = Column::new().spacing(8);
                    if g.bans.is_empty() {
                        list = list.push(text(app.t(S::NoBans)).size(14).color(c::TEXT_FAINT));
                    }
                    for pk in &g.bans {
                        let (name, uname) = who(pk);
                        list = list.push(
                            row![
                                ui::avatar(pk, &name, app.avatar_handle(pk), 28.0),
                                column![text(name.clone()).size(14), text(uname).size(11).color(c::TEXT_FAINT)],
                                ui::spacer(),
                                ui::secondary_button(app.t(S::Unban), can_ban.then_some(Message::Unban(*pk)))
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        );
                    }
                    column![
                        text(app.t(S::BansHint)).size(12).color(c::TEXT_FAINT),
                        scrollable(list).height(Length::Fixed(400.0)).style(theme::scroller)
                    ]
                    .spacing(12)
                    .into()
                }
                _ => {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                    let can_manage = g.has_permission(&me, Permissions::MANAGE_GUILD);
                    let mut list = Column::new().spacing(8);
                    let mut invites: Vec<&core_guild::InviteRecord> = g.invites.values().collect();
                    invites.sort_by_key(|i| i.revoked);
                    if invites.is_empty() {
                        list = list.push(text(app.t(S::NoInvites)).size(14).color(c::TEXT_FAINT));
                    }
                    for inv in invites {
                        let expired = inv.expires_at.is_some_and(|e| e <= now);
                        let uses = match inv.max_uses {
                            Some(mx) => app.f(S::InviteUsesMax, &[("n", &inv.uses.to_string()), ("max", &mx.to_string())]),
                            None => app.f(S::InviteUses, &[("n", &inv.uses.to_string())]),
                        };
                        let exp = match inv.expires_at {
                            Some(e) if e > now => {
                                let h = (e - now) / 3_600_000;
                                app.f(S::Expires, &[("t", &if h >= 24 { format!("{}d", h / 24) } else { format!("{}h", h.max(1)) })])
                            }
                            Some(_) => app.t(S::InviteExpired).to_string(),
                            None => app.t(S::NeverExpires).to_string(),
                        };
                        let (cname, _) = who(&inv.creator);
                        let dead = inv.revoked || expired;
                        let action: El = if inv.revoked {
                            text(app.t(S::Revoked)).size(12).color(c::TEXT_FAINT).into()
                        } else if can_manage || inv.creator == me {
                            ui::danger_button(app.t(S::Revoke), Some(Message::RevokeInviteId(inv.invite_id.clone())))
                        } else {
                            space().into()
                        };
                        list = list.push(
                            row![
                                column![
                                    text(inv.invite_id.chars().take(12).collect::<String>()).size(13).font(MONO).color(if dead {
                                        c::TEXT_FAINT
                                    } else {
                                        c::TEXT
                                    }),
                                    text(format!("{uses} · {exp} · {}", app.f(S::CreatedBy, &[("who", &cname)])))
                                        .size(11)
                                        .color(c::TEXT_FAINT)
                                ]
                                .spacing(2),
                                ui::spacer(),
                                action
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        );
                    }
                    scrollable(list).height(Length::Fixed(440.0)).style(theme::scroller).into()
                }
            };
            column![title_row(format!("{} — {}", app.t(S::ServerSettings), g.name)), tabs, ui::divider(), content]
                .spacing(14)
                .width(Length::Fixed(760.0))
                .into()
        }
        Modal::Profile(pk) => {
            let profile = m.node.known_profile(pk);
            let name = m.node.display_name(pk);
            let status = m.node.presence_of(pk);
            let uname = profile.as_ref().map(|p| p.profile.username.to_string()).unwrap_or_default();
            let pronouns = profile.as_ref().and_then(|p| p.profile.pronouns.clone());
            let fp = pk.to_hex();
            let banner = crate::view::profile_banner(app, pk, 120.0);
            let mut col = column![
                banner,
                row![
                    container(ui::avatar_with_status(pk, &name, app.avatar_handle(pk), 80.0, Some(status), c::SIDEBAR, false))
                        .padding(Padding { top: 0.0, ..Padding::ZERO }),
                    column![
                        text(name.clone()).size(20).font(BOLD),
                        text(match pronouns {
                            Some(pr) => format!("{uname} · {pr}"),
                            None => uname,
                        })
                        .size(14)
                        .color(c::TEXT_MUTED),
                        text(crate::view::status_label(app, status)).size(13).color(theme::status_color(status))
                    ]
                    .spacing(4)
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            ]
            .spacing(12)
            .width(Length::Fixed(400.0));
            if let Some(p) = &profile {
                if let Some(s) = &p.profile.custom_status {
                    col = col.push(text(s.clone()).size(14).color(c::TEXT_MUTED));
                }
                if let Some(b) = &p.profile.bio {
                    col = col.push(ui::section(app.t(S::AboutMe))).push(text(b.clone()).size(14));
                }
            }
            col = col.push(ui::section(app.t(S::Fingerprint))).push(
                text(format!("{} {} {} {}", &fp[0..8], &fp[8..16], &fp[16..24], &fp[24..32])).size(12).font(MONO).color(c::TEXT_MUTED),
            );
            col = col.push(text(app.t(S::FingerprintHint)).size(11).color(c::TEXT_FAINT));
            if let crate::app::View::Guild { guild_id, .. } = &m.view
                && let Some(g) = m.guilds.iter().find(|g| &g.guild_id == guild_id)
                && let Some(member) = g.members.get(pk)
            {
                // Discord-style role chips: × removes, + opens a picker of assignable roles.
                let can_manage = g.has_permission(&me, Permissions::MANAGE_ROLES);
                let my_rank = if g.owner == Some(me) {
                    i32::MAX
                } else {
                    g.members
                        .get(&me)
                        .map(|mm| mm.roles.iter().filter_map(|r| g.roles.get(r)).map(|r| r.position).max().unwrap_or(0))
                        .unwrap_or(0)
                };
                let mut rr = row![].spacing(6);
                let mut held: Vec<&core_guild::Role> = member.roles.iter().filter_map(|r| g.roles.get(r)).collect();
                held.sort_by_key(|r| std::cmp::Reverse(r.position));
                for r in held {
                    let color = if r.color == 0 { c::TEXT_FAINT } else { theme::hex(r.color) };
                    let mut chip =
                        row![container(space().width(10).height(10)).style(theme::rounded(color, 5.0)), text(r.name.clone()).size(12)]
                            .spacing(6)
                            .align_y(Alignment::Center);
                    if can_manage && r.position < my_rank {
                        chip = chip.push(
                            button(Icon::Close.view(10.0, c::TEXT_MUTED)).padding(2).style(theme::ghost).on_press(Message::SetMemberRole(
                                *pk,
                                r.id.clone(),
                                false,
                            )),
                        );
                    }
                    rr = rr.push(container(chip).padding([4, 8]).style(theme::outlined(Color { a: 0.6, ..color }, 12.0)));
                }
                let addable: Vec<&core_guild::Role> = g
                    .roles_sorted()
                    .iter()
                    .filter(|r| r.id != core_guild::EVERYONE_ROLE && !member.roles.contains(&r.id) && r.position < my_rank)
                    .filter_map(|r| g.roles.get(&r.id))
                    .collect();
                if can_manage && !addable.is_empty() {
                    rr = rr.push(ui::icon_button(Icon::Plus, 14.0, Some(Message::ToggleRolePicker), Some(app.t(S::AddRole).into())));
                }
                col = col.push(ui::section(app.t(S::Roles))).push(rr.wrap().vertical_spacing(6));
                if m.role_picker && can_manage {
                    let mut picker = Column::new().spacing(1);
                    for r in addable {
                        let color = if r.color == 0 { c::TEXT_FAINT } else { theme::hex(r.color) };
                        picker = picker.push(
                            button(
                                row![
                                    container(space().width(10).height(10)).style(theme::rounded(color, 5.0)),
                                    text(r.name.clone()).size(13)
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                            )
                            .padding([6, 10])
                            .width(Length::Fill)
                            .style(theme::ghost)
                            .on_press(Message::SetMemberRole(*pk, r.id.clone(), true)),
                        );
                    }
                    col = col.push(
                        container(scrollable(picker).height(Length::Shrink))
                            .padding(4)
                            .max_height(200)
                            .width(Length::Fill)
                            .style(theme::popover),
                    );
                }
                if pk != &me && g.has_permission(&me, Permissions::KICK_MEMBERS) && g.owner != Some(*pk) {
                    let mut mod_row = row![ui::secondary_button(app.t(S::Kick), Some(Message::Kick(*pk)))].spacing(8);
                    if g.has_permission(&me, Permissions::BAN_MEMBERS) {
                        mod_row = mod_row.push(ui::danger_button(app.t(S::Ban), Some(Message::Ban(*pk))));
                    }
                    col = col.push(mod_row);
                }
            }
            if m.voice.is_some() && pk != &me {
                let cur = *m.peer_volume.get(pk).unwrap_or(&1.0);
                let pk2 = *pk;
                col = col.push(ui::field(
                    app.t(S::UserVolume),
                    slider(0.0..=2.0f32, cur, move |v| Message::PeerVolume(pk2, v)).step(0.05f32),
                    None,
                ));
            }
            if pk == &me {
                col = col.push(ui::primary_button(app.t(S::EditProfile), Some(Message::EditMyProfile)));
            }
            if pk != &me {
                let rel = m.node.relationship(pk);
                let mut actions = row![].spacing(8);
                if profile.is_some() {
                    actions = actions.push(ui::primary_button(app.t(S::SendDm), Some(Message::DmUser(*pk))));
                }
                match rel {
                    None => {
                        actions = actions
                            .push(ui::secondary_button(app.t(S::AddFriend), profile.is_some().then_some(Message::AddFriendDirect(*pk))))
                    }
                    Some(Relationship::IncomingRequest) => {
                        actions = actions.push(ui::secondary_button(app.t(S::Accept), Some(Message::AcceptFriend(*pk))))
                    }
                    _ => {}
                }
                if rel != Some(Relationship::Blocked) {
                    actions = actions.push(ui::spacer()).push(ui::icon_button(
                        Icon::Close,
                        16.0,
                        Some(Message::BlockUser(*pk)),
                        Some(app.t(S::Block).into()),
                    ));
                }
                col = col.push(actions);
            }
            col.into()
        }
        Modal::Source(meta) => {
            let (host, url) = meta.location.as_ref().map(|l| (l.provider.display_name().to_string(), l.url.clone())).unwrap_or_default();
            let line = |k: &str, v: String, mono: bool| -> El<'a> {
                column![
                    ui::section(k.to_string()),
                    text(v).size(13).font(if mono { MONO } else { iced::Font::with_name("Fira Sans") }).color(c::TEXT)
                ]
                .spacing(4)
                .into()
            };
            column![
                title_row(app.t(S::ViewSource)),
                row![Icon::File.view(26.0, c::ACCENT), text(meta.filename.clone()).size(16).font(SEMIBOLD)]
                    .spacing(10)
                    .align_y(Alignment::Center),
                line(app.t(S::StorageHost), host, false),
                column![
                    ui::section(app.t(S::RawUrl)),
                    row![
                        container(text(url.clone()).size(12).font(MONO))
                            .padding(8)
                            .width(Length::Fill)
                            .style(theme::outlined(c::BORDER, 6.0)),
                        ui::icon_button(Icon::Clipboard, 16.0, Some(Message::Copy(url.clone())), Some(app.t(S::Copy).into())),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                ]
                .spacing(4),
                line(app.t(S::Cipher), meta.cipher_name().to_string(), false),
                row![
                    line(app.t(S::OriginalSize), ui::human_bytes(meta.original_size), false),
                    space().width(40),
                    line(app.t(S::EncryptedSize), ui::human_bytes(meta.encrypted_size), false)
                ],
                line(app.t(S::Checksum), meta.sha256.clone(), true),
                row![
                    ui::spacer(),
                    ui::secondary_button(app.t(S::OpenRawUrl), url.starts_with("http").then_some(Message::OpenUrl(url.clone()))),
                    ui::primary_button(app.t(S::DownloadOriginal), Some(Message::Menu(crate::app::MenuAction::Download(meta.clone()))))
                ]
                .spacing(8),
            ]
            .spacing(14)
            .width(Length::Fixed(520.0))
            .into()
        }
        Modal::ConfirmDelete { .. } => column![
            title_row(app.t(S::ConfirmDeleteTitle)),
            text(app.t(S::ConfirmDeleteBody)).size(14).color(c::TEXT_MUTED),
            row![
                ui::spacer(),
                ui::secondary_button(app.t(S::Cancel), Some(Message::CloseModal)),
                ui::danger_button(app.t(S::Delete), Some(Message::ConfirmDelete))
            ]
            .spacing(8),
        ]
        .spacing(16)
        .width(Length::Fixed(420.0))
        .into(),
        Modal::ConfirmLeave { guild_id } => {
            let name = m.guilds.iter().find(|g| &g.guild_id == guild_id).map(|g| g.name.clone()).unwrap_or_default();
            column![
                title_row(app.t(S::LeaveServer)),
                text(app.f(S::LeaveConfirm, &[("name", &name)])).size(14).color(c::TEXT_MUTED),
                row![
                    ui::spacer(),
                    ui::secondary_button(app.t(S::Cancel), Some(Message::CloseModal)),
                    ui::danger_button(app.t(S::LeaveServer), Some(Message::LeaveConfirmed))
                ]
                .spacing(8),
            ]
            .spacing(16)
            .width(Length::Fixed(420.0))
            .into()
        }
        Modal::FilePicker { dir, entries, .. } => {
            let mut list = Column::new().spacing(1);
            if let Some(parent) = dir.parent() {
                list = list.push(
                    button(row![Icon::ArrowUp.view(16.0, c::TEXT_MUTED), text(app.t(S::Up)).size(14)].spacing(10))
                        .padding([6, 8])
                        .width(Length::Fill)
                        .style(theme::ghost)
                        .on_press(Message::PickerOpen(parent.to_path_buf())),
                );
            }
            for (name, is_dir) in entries.iter().take(400) {
                let path = dir.join(name);
                let (icon, msg) =
                    if *is_dir { (Icon::Folder, Message::PickerOpen(path)) } else { (Icon::File, Message::PickerChoose(path)) };
                list = list.push(
                    button(
                        row![icon.view(16.0, if *is_dir { c::ACCENT } else { c::TEXT_MUTED }), text(name.clone()).size(14)]
                            .spacing(10)
                            .align_y(Alignment::Center),
                    )
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(theme::ghost)
                    .on_press(msg),
                );
            }
            column![
                title_row(app.t(S::SelectFile)),
                text(dir.display().to_string()).size(12).font(MONO).color(c::TEXT_FAINT),
                scrollable(list).height(Length::Fixed(380.0)).style(theme::scroller),
            ]
            .spacing(10)
            .width(Length::Fixed(520.0))
            .into()
        }
        Modal::ScreenPicker { sources, selected, quality, fps, error } => {
            let mut col = column![title_row(app.t(S::ScreenPicker))].spacing(12).width(Length::Fixed(520.0));
            let portal = cfg!(target_os = "linux");
            if portal {
                col = col.push(
                    container(
                        row![Icon::Screen.view(20.0, c::ACCENT), text(app.t(S::PortalHint)).size(14).color(c::TEXT_MUTED)]
                            .spacing(10)
                            .align_y(Alignment::Center),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .style(theme::rounded(c::ELEVATED, 8.0)),
                );
            } else if media_rtc::screen::capture_backend() == media_rtc::screen::CaptureBackend::Unavailable {
                col = col.push(crate::view::warning_box(app.t(S::NoCapture)));
            }
            if let Some(e) = error {
                col = col.push(text(e.clone()).size(12).color(c::RED));
            }
            let mut list = Column::new().spacing(2);
            for (i, s) in sources.iter().enumerate() {
                list = list.push(
                    button(
                        row![
                            (if s.is_window { Icon::File } else { Icon::Screen }).view(16.0, c::TEXT_MUTED),
                            text(s.name.clone()).size(14),
                            ui::spacer(),
                            text(format!("{}×{}", s.width, s.height)).size(12).color(c::TEXT_FAINT)
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(theme::list_item(i == *selected))
                    .on_press(Message::ModalPick(0, i)),
                );
            }
            if !portal {
                col = col.push(scrollable(list).height(Length::Fixed(200.0)).style(theme::scroller));
            }
            let qi = match quality {
                media_rtc::Quality::P720 => 0,
                media_rtc::Quality::P1080 => 1,
                media_rtc::Quality::Native => 2,
            };
            let fi = match fps {
                media_rtc::Fps::F15 => 0,
                media_rtc::Fps::F30 => 1,
                media_rtc::Fps::F60 => 2,
            };
            col.push(ui::field(app.t(S::Resolution), choice_row(vec!["720p".into(), "1080p".into(), "Native".into()], qi, 1), None))
                .push(ui::field(app.t(S::FrameRate), choice_row(vec!["15 FPS".into(), "30 FPS".into(), "60 FPS".into()], fi, 2), None))
                .push(
                    row![
                        ui::spacer(),
                        ui::secondary_button(app.t(S::Cancel), Some(Message::CloseModal)),
                        ui::primary_button(app.t(S::GoLive), (portal || !sources.is_empty()).then_some(Message::GoLive))
                    ]
                    .spacing(8),
                )
                .into()
        }
        Modal::IncomingCall { dm_id, from } => {
            let name = m.node.display_name(from);
            column![
                container(ui::avatar(from, &name, app.avatar_handle(from), 80.0)).center_x(Length::Fill),
                container(ui::heading(app.f(S::IncomingCall, &[("name", &name)]), 18)).center_x(Length::Fill),
                row![
                    ui::spacer(),
                    ui::danger_button(app.t(S::Decline), Some(Message::CloseModal)),
                    ui::primary_button(app.t(S::Accept), Some(Message::OpenDm(dm_id.clone()))),
                    ui::spacer()
                ]
                .spacing(12),
            ]
            .spacing(16)
            .width(Length::Fixed(360.0))
            .into()
        }
        Modal::Settings { .. } | Modal::Lightbox { .. } | Modal::ChannelSettings { .. } => space().into(),
    }
}

// =============================================================================== settings

fn nav_item<'a>(app: &'a App, page: SettingsPage, current: SettingsPage, icon: Icon, label: S) -> El<'a> {
    let active = page == current;
    button(
        row![icon.view(16.0, if active { c::TEXT } else { c::TEXT_FAINT }), text(app.t(label)).size(14)]
            .spacing(10)
            .align_y(Alignment::Center),
    )
    .padding([7, 10])
    .width(Length::Fill)
    .style(theme::list_item(active))
    .on_press(Message::SettingsPage(page))
    .into()
}

fn page_title<'a>(title: &str, sub: Option<&str>) -> El<'a> {
    let mut col = column![ui::heading(title.to_string(), 22)].spacing(6);
    if let Some(s) = sub {
        col = col.push(text(s.to_string()).size(14).color(c::TEXT_MUTED));
    }
    col.into()
}

/// A titled settings section: uppercase label over a card whose rows are split by dividers.
fn group<'a>(title: &str, rows: Vec<El<'a>>) -> El<'a> {
    let mut card = Column::new().spacing(14);
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        card = card.push(r);
        if i + 1 < n {
            card = card.push(ui::divider());
        }
    }
    column![ui::section(title.to_string()), container(card).padding(16).width(Length::Fill).style(theme::rounded(c::SIDEBAR, 10.0))]
        .spacing(10)
        .into()
}

/// One settings row: title + description on the left, a control on the right.
fn srow<'a>(title: &str, desc: &str, control: El<'a>) -> El<'a> {
    let mut left = column![text(title.to_string()).size(15).font(SEMIBOLD)].spacing(4).width(Length::Fill);
    if !desc.is_empty() {
        left = left.push(text(desc.to_string()).size(13).color(c::TEXT_FAINT));
    }
    row![left, control].spacing(24).align_y(Alignment::Center).into()
}

fn stog<'a>(title: &str, desc: &str, value: bool, t: Toggle) -> El<'a> {
    srow(title, desc, toggler(value).on_toggle(move |v| Message::SetToggle(t.clone(), v)).size(22.0).into())
}

fn keycap<'a>(k: &str) -> El<'a> {
    container(text(k.to_string()).size(12).font(MONO)).padding([4, 10]).style(theme::outlined(c::BORDER, 6.0)).into()
}

fn mode_button<'a>(label: &str, active: bool, msg: Message) -> El<'a> {
    button(text(label.to_string()).size(14))
        .padding([8, 16])
        .style(move |t, s| if active { theme::primary(t, s) } else { theme::secondary(t, s) })
        .on_press(msg)
        .into()
}

#[allow(dead_code)]
fn tog<'a>(label: &str, value: bool, t: Toggle) -> El<'a> {
    toggler(value).label(label.to_string()).on_toggle(move |v| Message::SetToggle(t.clone(), v)).text_size(14).spacing(12).into()
}

fn settings_view(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let Some(Modal::Settings { page, nickname, username, pronouns, accent, custom_status, bio, reveal, port_range }) = &m.modal else {
        return space().into();
    };
    let page = *page;
    let me = m.node.me();
    let prof = m.node.profile().profile;
    let q = m.settings_query.trim().to_lowercase();
    let hit = |label: S| q.is_empty() || app.t(label).to_lowercase().contains(&q);
    let header = button(
        row![
            ui::avatar(&me, &prof.display_name, app.avatar_handle(&me), 44.0),
            column![
                text(prof.display_name.clone()).size(15).font(BOLD),
                row![text(app.t(S::EditProfiles)).size(12).color(c::TEXT_MUTED), Icon::Pencil.view(11.0, c::TEXT_MUTED)]
                    .spacing(4)
                    .align_y(Alignment::Center)
            ]
            .spacing(2)
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([6, 8])
    .width(Length::Fill)
    .style(theme::ghost)
    .on_press(Message::SettingsPage(SettingsPage::Profiles));
    let search = text_input(app.t(S::Search), &m.settings_query).on_input(Message::SettingsSearch).padding(10).size(14).style(theme::input);
    let user_items: Vec<(SettingsPage, Icon, S)> = vec![
        (SettingsPage::Account, Icon::Key, S::SettingsMyAccount),
        (SettingsPage::Profiles, Icon::User, S::SettingsProfiles),
        (SettingsPage::Privacy, Icon::Shield, S::SettingsPrivacy),
    ];
    let app_items: Vec<(SettingsPage, Icon, S)> = vec![
        (SettingsPage::Appearance, Icon::Palette, S::SettingsAppearance),
        (SettingsPage::Voice, Icon::Mic, S::SettingsVoice),
        (SettingsPage::Notifications, Icon::Bell, S::SettingsNotifications),
        (SettingsPage::Keybinds, Icon::Keyboard, S::SettingsKeybinds),
        (SettingsPage::Storage, Icon::Database, S::SettingsStorage),
        (SettingsPage::Advanced, Icon::Globe, S::SettingsAdvanced),
        (SettingsPage::About, Icon::Info, S::SettingsAbout),
    ];
    let mut nav = column![header, search, space().height(6)].spacing(2).width(Length::Fixed(240.0));
    let mut any = false;
    for (title, items) in [(S::UserSettings, user_items), (S::AppSettings, app_items)] {
        let shown: Vec<_> = items.into_iter().filter(|(_, _, l)| hit(*l)).collect();
        if shown.is_empty() {
            continue;
        }
        any = true;
        nav = nav.push(container(ui::section(app.t(title))).padding(Padding { top: 10.0, right: 0.0, bottom: 4.0, left: 10.0 }));
        for (p, icon, label) in shown {
            nav = nav.push(nav_item(app, p, page, icon, label));
        }
    }
    if !any {
        nav = nav.push(container(text(app.t(S::NoResults)).size(13).color(c::TEXT_FAINT)).padding(10));
    }
    let nav = nav
        .push(space().height(8))
        .push(ui::divider())
        .push(
            button(row![text(app.t(S::LockAndQuit)).size(14).color(c::RED), ui::spacer(), Icon::Lock.view(14.0, c::RED)])
                .padding([7, 10])
                .width(Length::Fill)
                .style(theme::ghost)
                .on_press(Message::LockAndQuit),
        )
        .push(container(text(format!("RustMesh {}", env!("CARGO_PKG_VERSION"))).size(11).color(c::TEXT_FAINT)).padding([8, 10]));
    let content: El = match page {
        SettingsPage::Account => {
            let p = m.node.profile().profile;
            let header = column![
                crate::view::profile_banner(app, &me, 100.0),
                row![
                    container(ui::avatar(&me, &p.display_name, app.avatar_handle(&me), 80.0))
                        .padding(4)
                        .style(theme::rounded(c::SIDEBAR, 44.0)),
                    column![text(p.display_name.clone()).size(20).font(BOLD), text(p.username.to_string()).size(13).color(c::TEXT_MUTED)]
                        .spacing(2),
                    ui::spacer(),
                    ui::primary_button(app.t(S::EditProfile), Some(Message::SettingsPage(SettingsPage::Profiles))),
                ]
                .spacing(14)
                .align_y(Alignment::Center)
                .padding(Padding { top: 0.0, right: 16.0, bottom: 0.0, left: 16.0 }),
            ]
            .spacing(10);
            let info_row = |label: &str, value: String, action: El<'static>| -> El<'static> {
                row![column![ui::section(label.to_string()), text(value).size(15)].spacing(4), ui::spacer(), action]
                    .align_y(Alignment::Center)
                    .into()
            };
            let edit =
                |s: &str| -> El<'static> { ui::secondary_button(s.to_string(), Some(Message::SettingsPage(SettingsPage::Profiles))) };
            let fields = container(
                column![
                    info_row(app.t(S::Nickname), p.display_name.clone(), edit(app.t(S::Edit))),
                    info_row(app.t(S::Username), p.username.to_string(), edit(app.t(S::Edit))),
                    info_row(
                        app.t(S::Fingerprint),
                        me.fingerprint(),
                        ui::secondary_button(app.t(S::Copy).to_string(), Some(Message::Copy(me.fingerprint())))
                    ),
                ]
                .spacing(18),
            )
            .padding(16)
            .style(theme::rounded(c::ELEVATED, 8.0));
            let account_card = container(
                column![header, container(fields).padding(Padding { top: 4.0, right: 16.0, bottom: 16.0, left: 16.0 })].spacing(12),
            )
            .style(theme::rounded(c::SIDEBAR, 10.0))
            .clip(true);
            let phrase: El = if *reveal {
                let words = m.node.identity().words().iter().enumerate().map(|(i, w)| format!("{:>2}. {w}", i + 1)).collect::<Vec<_>>();
                let mut grid = Column::new().spacing(4);
                for chunk in words.chunks(4) {
                    let mut r = row![].spacing(18);
                    for w in chunk {
                        r = r.push(text(w.clone()).size(14).font(MONO).width(Length::Fixed(140.0)));
                    }
                    grid = grid.push(r);
                }
                column![
                    container(grid).padding(14).style(theme::outlined(c::YELLOW, 8.0)),
                    row![
                        ui::secondary_button(app.t(S::CopyPhrase), Some(Message::Copy(m.node.identity().phrase().to_string()))),
                        ui::secondary_button(app.t(S::HidePhrase), Some(Message::RevealPhrase(false))),
                    ]
                    .spacing(8)
                ]
                .spacing(10)
                .into()
            } else {
                ui::danger_button(app.t(S::RevealPhrase), Some(Message::RevealPhrase(true)))
            };
            column![
                page_title(app.t(S::SettingsMyAccount), None),
                account_card,
                group(
                    app.t(S::PasswordAndAuth),
                    vec![
                        stog(app.t(S::AskPassword), app.t(S::AskPasswordHint), !app.settings.remember_device, Toggle::AskPassword),
                        srow(
                            app.t(S::LockedChats),
                            &app.f(S::LockedChatsCount, &[("n", &app.settings.locked_chats.len().to_string())]),
                            ui::secondary_button(app.t(S::Manage), Some(Message::SettingsPage(SettingsPage::Privacy)))
                        ),
                        srow(app.t(S::SeedAtRest), app.t(S::SeedAtRestHint), Icon::Shield.view(18.0, c::GREEN)),
                    ]
                ),
                group(
                    app.t(S::RecoveryPhrase),
                    vec![column![text(app.t(S::DangerBody)).size(13).color(c::TEXT_MUTED), phrase].spacing(12).into()]
                ),
                group(
                    app.t(S::BackupTitle),
                    vec![srow(
                        app.t(S::BackupNow),
                        app.t(S::BackupHint),
                        ui::secondary_button(app.t(S::BackupNow), Some(Message::BackupNow))
                    )]
                ),
            ]
            .spacing(28)
            .into()
        }
        SettingsPage::Profiles => {
            let p = m.node.profile().profile;
            const ACCENTS: [u32; 10] = [0xD97757, 0xC15F3C, 0xE3A008, 0x3BA55C, 0x2D9C8F, 0x4A90D9, 0x5865F2, 0x9B59B6, 0xD6457A, 0x5C5A55];
            let mut swatches = row![
                button(text(app.t(S::Default)).size(12))
                    .padding([6, 10])
                    .style(move |t, st| if accent.is_none() { theme::primary(t, st) } else { theme::secondary(t, st) })
                    .on_press(Message::SetAccent(None))
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            for col in ACCENTS {
                let sel = *accent == Some(col);
                swatches = swatches.push(
                    button(space().width(24).height(24))
                        .padding(0)
                        .style(move |_, _| button::Style {
                            background: Some(theme::hex(col).into()),
                            border: iced::Border { color: if sel { c::TEXT } else { theme::hex(col) }, width: 2.0, radius: 6.0.into() },
                            ..Default::default()
                        })
                        .on_press(Message::SetAccent(Some(col))),
                );
            }
            let mut banner_row =
                row![ui::secondary_button(app.t(S::ChangeBanner), Some(Message::OpenFilePicker(FilePurpose::Banner)))].spacing(8);
            if p.banner_url.is_some() {
                banner_row = banner_row.push(ui::secondary_button(app.t(S::RemoveBanner), Some(Message::RemoveBanner)));
            }
            let form = column![
                ui::field(app.t(S::Nickname), modal_input("", nickname, 0), Some(app.t(S::NicknameHint).into())),
                ui::field(app.t(S::Username), modal_input(app.t(S::UsernamePlaceholder), username, 4), Some(app.t(S::UsernameHint).into())),
                ui::field(app.t(S::Pronouns), modal_input(app.t(S::PronounsPlaceholder), pronouns, 5), None),
                ui::divider(),
                ui::field(
                    app.t(S::Avatar),
                    ui::secondary_button(app.t(S::ChangeAvatar), Some(Message::OpenFilePicker(FilePurpose::Avatar))),
                    Some(app.t(S::AvatarPublicNote).into())
                ),
                ui::field(app.t(S::ProfileBanner), banner_row, Some(app.t(S::BannerHint).into())),
                ui::field(app.t(S::AccentColor), swatches.wrap(), Some(app.t(S::AccentColorHint).into())),
                ui::divider(),
                ui::field(app.t(S::CustomStatus), modal_input("", custom_status, 1), None),
                ui::field(app.t(S::AboutMe), modal_input("", bio, 2), Some(app.t(S::AboutMeHint).into())),
                row![ui::spacer(), ui::primary_button(app.t(S::Save), Some(Message::SaveProfile))],
            ]
            .spacing(18)
            .width(Length::FillPortion(3));
            // Live preview of the profile card, built from the unsaved form values.
            let banner_color = accent.map(theme::hex).unwrap_or_else(|| theme::avatar_color(&me));
            let banner: El = match app.banner_handle(&me) {
                Some(h) => image(h).width(Length::Fill).height(Length::Fixed(96.0)).content_fit(iced::ContentFit::Cover).into(),
                None => container(space().height(96)).width(Length::Fill).style(theme::bg(banner_color)).into(),
            };
            let shown = if nickname.trim().is_empty() { p.display_name.clone() } else { nickname.trim().to_string() };
            let mut card = column![
                row![container(ui::avatar(&me, &shown, app.avatar_handle(&me), 72.0)).padding(4).style(theme::rounded(c::RAIL, 40.0)),],
                text(shown).size(19).font(BOLD),
                text(if pronouns.trim().is_empty() { format!("@{username}") } else { format!("@{username} · {}", pronouns.trim()) })
                    .size(13)
                    .color(c::TEXT_MUTED),
            ]
            .spacing(6);
            if !custom_status.trim().is_empty() {
                card = card.push(
                    container(text(custom_status.trim().to_string()).size(13)).padding([6, 10]).style(theme::rounded(c::ELEVATED, 8.0)),
                );
            }
            if !bio.trim().is_empty() {
                card = card.push(ui::section(app.t(S::AboutMe))).push(text(bio.trim().to_string()).size(13));
            }
            let preview = column![
                ui::section(app.t(S::Preview)),
                container(column![banner, container(card).padding(Padding { top: 0.0, right: 14.0, bottom: 16.0, left: 14.0 })].spacing(0))
                    .width(Length::Fixed(300.0))
                    .style(theme::rounded(c::RAIL, 10.0))
                    .clip(true)
            ]
            .spacing(10);
            column![page_title(app.t(S::SettingsProfiles), Some(app.t(S::ProfilesHint))), row![form, preview].spacing(32)]
                .spacing(24)
                .into()
        }
        SettingsPage::Privacy => {
            let chat_name = |scope: &str| -> String {
                if let Some(d) = m.node.dms().into_iter().find(|d| d.id == scope) {
                    return d.name.clone().unwrap_or_else(|| {
                        d.peers.iter().filter(|p| **p != me).map(|p| m.node.display_name(p)).collect::<Vec<_>>().join(", ")
                    });
                }
                m.guilds
                    .iter()
                    .find_map(|g| g.channels.get(scope).map(|ch| format!("#{} — {}", ch.name, g.name)))
                    .unwrap_or_else(|| scope.chars().take(12).collect())
            };
            let mut locked: Vec<El> = Vec::new();
            for scope in &app.settings.locked_chats {
                let open = m.unlocked_chats.contains(scope);
                let action: El = if open {
                    row![
                        ui::secondary_button(app.t(S::LockNow), Some(Message::RelockChat(scope.clone()))),
                        ui::danger_button(app.t(S::RemoveChatLock), Some(Message::RemoveChatLock(scope.clone())))
                    ]
                    .spacing(8)
                    .into()
                } else {
                    text(app.t(S::LockedState)).size(12).color(c::TEXT_FAINT).into()
                };
                locked.push(
                    row![
                        Icon::Lock.view(16.0, if open { c::TEXT_FAINT } else { c::ACCENT }),
                        text(chat_name(scope)).size(14),
                        ui::spacer(),
                        action
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .into(),
                );
            }
            if locked.is_empty() {
                locked.push(text(app.t(S::NoLockedChats)).size(13).color(c::TEXT_FAINT).into());
            }
            column![
                page_title(app.t(S::SettingsPrivacy), None),
                group(app.t(S::LockedChats), locked),
                group(
                    app.t(S::NetworkPrivacy),
                    vec![
                        stog(app.t(S::HideLocalIp), app.t(S::HideLocalIpHint), app.settings.hide_local_ip, Toggle::HideLocalIp),
                        stog(app.t(S::UseRelays), app.t(S::UseRelaysHint), app.settings.use_relays, Toggle::UseRelays),
                    ]
                ),
                group(
                    app.t(S::Encryption),
                    vec![
                        srow(app.t(S::E2eMessages), app.t(S::E2eMessagesHint), Icon::Shield.view(18.0, c::GREEN)),
                        srow(
                            app.t(S::Fingerprint),
                            &me.fingerprint(),
                            ui::secondary_button(app.t(S::Copy), Some(Message::Copy(me.fingerprint())))
                        ),
                    ]
                ),
            ]
            .spacing(28)
            .into()
        }
        SettingsPage::Appearance => {
            let mut langs = row![].spacing(10);
            for l in Language::ALL {
                langs = langs.push(
                    button(
                        column![
                            text(l.native_name()).size(16).font(SEMIBOLD),
                            text(if l == Language::En { "Hello, world" } else { "Merhaba, dünya" }).size(12).color(c::TEXT_FAINT)
                        ]
                        .spacing(4),
                    )
                    .padding(16)
                    .width(Length::Fixed(200.0))
                    .style(theme::list_item(app.lang == l))
                    .on_press(Message::SetLanguage(l)),
                );
            }
            let swatch = |col: Color, name: &str| -> El<'static> {
                column![
                    container(space().width(56).height(36)).style(theme::rounded(col, 6.0)),
                    text(name.to_string()).size(11).color(c::TEXT_FAINT)
                ]
                .spacing(4)
                .align_x(Alignment::Center)
                .into()
            };
            let theme_card = container(
                row![
                    swatch(c::RAIL, "Rail"),
                    swatch(c::SIDEBAR, "Sidebar"),
                    swatch(c::CHAT, "Chat"),
                    swatch(c::ELEVATED, "Elevated"),
                    swatch(c::ACCENT, "Accent"),
                    swatch(c::TEXT, "Text"),
                ]
                .spacing(12),
            )
            .padding(16)
            .style(theme::outlined(c::ACCENT, 10.0));
            column![
                page_title(app.t(S::SettingsAppearance), None),
                group(
                    app.t(S::Theme),
                    vec![column![text(app.t(S::ThemeHint)).size(13).color(c::TEXT_MUTED), theme_card].spacing(12).into()]
                ),
                group(app.t(S::Language), vec![langs.wrap().into()]),
                group(
                    app.t(S::Layout),
                    vec![stog(app.t(S::ShowMemberList), app.t(S::ShowMemberListHint), app.settings.show_member_list, Toggle::MemberList)]
                ),
            ]
            .spacing(28)
            .into()
        }
        SettingsPage::Notifications => {
            let s = &app.settings;
            let mut col = column![page_title(app.t(S::SettingsNotifications), None)].spacing(28);
            if s.status == PresenceStatus::DoNotDisturb {
                col = col.push(crate::view::warning_box(app.t(S::DndActive)));
            }
            col.push(group(
                app.t(S::Desktop),
                vec![
                    stog(app.t(S::NotifyDesktop), app.t(S::NotifyDesktopHint), s.notify_desktop, Toggle::NotifyDesktop),
                    srow(
                        app.t(S::TestNotification),
                        app.t(S::TestNotificationHint),
                        ui::secondary_button(app.t(S::Test), Some(Message::TestNotification)),
                    ),
                ],
            ))
            .push(group(
                app.t(S::NotifyWhat),
                vec![
                    stog(app.t(S::NotifyDm), app.t(S::NotifyDmHint), s.notify_dm, Toggle::NotifyDm),
                    stog(app.t(S::NotifyMentions), app.t(S::NotifyMentionsHint), s.notify_mentions, Toggle::NotifyMentions),
                    stog(app.t(S::NotifyFriendRequests), app.t(S::NotifyFriendsHint), s.notify_friend_requests, Toggle::NotifyFriends),
                    stog(app.t(S::NotifyCalls), app.t(S::NotifyCallsHint), s.notify_calls, Toggle::NotifyCalls),
                ],
            ))
            .push(group(
                app.t(S::Sounds),
                vec![
                    stog(app.t(S::NotifySounds), app.t(S::NotifySoundsHint), s.notify_sounds, Toggle::NotifySounds),
                    stog(app.t(S::NotifyIdleSounds), app.t(S::NotifyIdleHint), s.notify_idle_sounds, Toggle::NotifyIdleSounds),
                    stog(app.t(S::VoiceSounds), app.t(S::VoiceSoundsHint), s.voice_sounds, Toggle::VoiceSounds),
                    srow(
                        &app.f(S::SfxVolume, &[("v", &format!("{:.0}", s.sfx_volume * 100.0))]),
                        app.t(S::SfxVolumeHint),
                        slider(0.0..=2.0f32, s.sfx_volume, Message::SetSfxVolume).step(0.05f32).width(Length::Fixed(220.0)).into(),
                    ),
                ],
            ))
            .into()
        }
        SettingsPage::Voice => {
            let (inputs, outputs) = media_rtc::audio_devices();
            let vs = &app.settings.voice;
            let level = m.voice.as_ref().map(|v| v.input_level_db()).unwrap_or(-120.0);
            let meter_w = ((level + 80.0) / 80.0).clamp(0.0, 1.0) * 400.0;
            let thr_x = ((vs.vad_threshold_db + 80.0) / 80.0).clamp(0.0, 1.0) * 400.0;
            let default = app.t(S::DefaultDevice).to_string();
            let mut ins = vec![default.clone()];
            ins.extend(inputs);
            let mut outs = vec![default.clone()];
            outs.extend(outputs);
            let cams: Vec<String> = media_rtc::webcam::list_cameras().into_iter().map(|c| c.name).collect();
            let meter = column![
                slider(-80.0..=0.0f32, vs.vad_threshold_db, Message::SetVad).step(1.0f32).width(Length::Fixed(400.0)),
                iced::widget::stack![
                    container(space()).width(Length::Fixed(400.0)).height(8).style(theme::rounded(c::ELEVATED, 4.0)),
                    container(space())
                        .width(Length::Fixed(meter_w))
                        .height(8)
                        .style(theme::rounded(if level > vs.vad_threshold_db { c::GREEN } else { c::YELLOW }, 4.0)),
                    iced::widget::pin(container(space()).width(2).height(8).style(theme::bg(c::TEXT))).x(thr_x),
                ],
                text(if m.voice.is_some() { app.t(S::MeterLive) } else { app.t(S::MeterJoinHint) }).size(12).color(c::TEXT_FAINT),
            ]
            .spacing(8);
            column![
                page_title(app.t(S::SettingsVoice), None),
                group(
                    app.t(S::VoiceSettings),
                    vec![
                        row![
                            ui::field(
                                app.t(S::InputDevice),
                                pick_list(ins, Some(vs.input_device.clone().unwrap_or_else(|| default.clone())), {
                                    let d = default.clone();
                                    move |x: String| Message::SetInputDevice((x != d).then_some(x))
                                })
                                .width(Length::Fill),
                                None
                            ),
                            ui::field(
                                app.t(S::OutputDevice),
                                pick_list(outs, Some(vs.output_device.clone().unwrap_or_else(|| default.clone())), {
                                    let d = default.clone();
                                    move |x: String| Message::SetOutputDevice((x != d).then_some(x))
                                })
                                .width(Length::Fill),
                                None
                            ),
                        ]
                        .spacing(20)
                        .into(),
                        row![
                            ui::field(
                                app.f(S::InputGainPct, &[("v", &format!("{:.0}", vs.input_gain * 100.0))]),
                                slider(0.0..=2.0f32, vs.input_gain, Message::SetGain).step(0.05f32),
                                None
                            ),
                            ui::field(
                                app.f(S::OutputVolume, &[("v", &format!("{:.0}", app.settings.output_volume * 100.0))]),
                                slider(0.0..=2.0f32, app.settings.output_volume, Message::SetOutputVolume).step(0.05f32),
                                None
                            ),
                        ]
                        .spacing(20)
                        .into(),
                    ]
                ),
                group(
                    app.t(S::InputMode),
                    vec![
                        row![
                            mode_button(app.t(S::VoiceActivity), !vs.push_to_talk, Message::SetToggle(Toggle::PushToTalk, false)),
                            mode_button(app.t(S::PushToTalk), vs.push_to_talk, Message::SetToggle(Toggle::PushToTalk, true)),
                        ]
                        .spacing(8)
                        .into(),
                        if vs.push_to_talk {
                            srow(app.t(S::PttKey), app.t(S::PttKeyHint), keycap("F9"))
                        } else {
                            ui::field(app.f(S::VadThreshold, &[("db", &format!("{:.0}", vs.vad_threshold_db))]), meter, None)
                        },
                    ]
                ),
                group(
                    app.t(S::VoiceProcessing),
                    vec![
                        stog(app.t(S::NoiseSuppression), app.t(S::NoiseSuppressionHint), vs.noise_suppression, Toggle::NoiseSuppression),
                        srow(
                            &app.f(S::VoiceBitrate, &[("k", &(vs.bitrate / 1000).to_string())]),
                            app.t(S::VoiceBitrateHint),
                            slider(16.0..=128.0f32, (vs.bitrate / 1000) as f32, Message::SetBitrate)
                                .step(8.0f32)
                                .width(Length::Fixed(220.0))
                                .into(),
                        ),
                    ]
                ),
                group(
                    app.t(S::VideoSettings),
                    vec![
                        srow(
                            app.t(S::Camera),
                            &if cams.is_empty() { app.t(S::NoCamera).to_string() } else { cams.join(", ") },
                            Icon::Camera.view(18.0, c::TEXT_MUTED)
                        ),
                        srow(app.t(S::ScreenShare), app.t(S::ScreenShareHint), Icon::Monitor.view(18.0, c::TEXT_MUTED)),
                    ]
                ),
            ]
            .spacing(28)
            .into()
        }
        SettingsPage::Keybinds => {
            let bind = |keys: &str, what: &str| -> El<'static> {
                row![text(what.to_string()).size(14), ui::spacer(), keycap(keys)].align_y(Alignment::Center).into()
            };
            column![
                page_title(app.t(S::SettingsKeybinds), Some(app.t(S::KeybindsHint))),
                group(
                    app.t(S::Keybinds),
                    vec![
                        bind("F9", app.t(S::PushToTalk)),
                        bind("Enter", app.t(S::KbSend)),
                        bind("Esc", app.t(S::KbClose)),
                        bind(app.t(S::RightClick), app.t(S::KbMenu)),
                    ]
                ),
            ]
            .spacing(28)
            .into()
        }
        SettingsPage::Storage => {
            let usage = m.node.db().disk_usage().unwrap_or(0);
            let cap = app.settings.disk_cap_gb;
            let frac = (usage as f64 / (cap as f64 * 1024.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0) as f32;
            let bar = iced::widget::stack![
                container(space()).width(Length::Fixed(400.0)).height(10).style(theme::rounded(c::ELEVATED, 5.0)),
                container(space()).width(Length::Fixed((400.0 * frac).max(4.0))).height(10).style(theme::rounded(c::ACCENT, 5.0)),
            ];
            column![
                page_title(app.t(S::SettingsStorage), None),
                group(
                    app.t(S::LocalStorage),
                    vec![
                        column![
                            text(format!("{} / {} GB", ui::human_bytes(usage), cap)).size(15).font(SEMIBOLD),
                            bar,
                            text(app.t(S::StorageHint)).size(12).color(c::TEXT_FAINT)
                        ]
                        .spacing(8)
                        .into(),
                        srow(
                            &format!("{} — {cap} GB", app.t(S::DiskCap)),
                            app.t(S::RestartRequired),
                            slider(1..=64u32, cap, Message::SetDiskCap).width(Length::Fixed(220.0)).into(),
                        ),
                    ]
                ),
                group(
                    app.t(S::OfflineDelivery),
                    vec![
                        srow(app.t(S::Outbox), &app.f(S::OutboxHint, &[("n", &m.node.outbox_len().to_string())]), space().into()),
                        row![
                            ui::secondary_button(app.t(S::FlushNow), Some(Message::FlushDeadDrops)),
                            ui::secondary_button(app.t(S::PollNow), Some(Message::PollDeadDrops))
                        ]
                        .spacing(10)
                        .into(),
                    ]
                ),
                group(
                    app.t(S::BackupTitle),
                    vec![srow(
                        app.t(S::BackupNow),
                        app.t(S::BackupHint),
                        ui::secondary_button(app.t(S::BackupNow), Some(Message::BackupNow))
                    )]
                ),
            ]
            .spacing(28)
            .into()
        }
        SettingsPage::Advanced => {
            let info = m.node.net_info();
            let src = match info.port_source {
                net_p2p::PortSource::Ephemeral => app.t(S::PortEphemeral),
                net_p2p::PortSource::Preferred => app.t(S::PortPreferred),
                net_p2p::PortSource::FallbackEphemeral => app.t(S::PortFallback),
            };
            let bound = info.bound.iter().map(|b| b.to_string()).collect::<Vec<_>>().join("   ");
            column![
                page_title(app.t(S::SettingsAdvanced), None),
                group(
                    app.t(S::Network),
                    vec![ui::field(
                        app.t(S::PortRange),
                        row![
                            modal_input("42000-42100", port_range, 3).width(Length::Fixed(220.0)),
                            ui::secondary_button(app.t(S::Save), Some(Message::SavePortRange))
                        ]
                        .spacing(8),
                        Some(format!("{} {}", app.t(S::PortRangeHint), app.t(S::RestartRequired)))
                    ),]
                ),
                group(
                    app.t(S::Diagnostics),
                    vec![
                        srow(
                            app.t(S::NodeId),
                            &info.node_id.to_hex(),
                            ui::secondary_button(app.t(S::Copy), Some(Message::Copy(info.node_id.to_hex())))
                        ),
                        srow(app.t(S::BoundSockets), &bound, space().into()),
                        srow(app.t(S::PortSourceLabel), src, space().into()),
                        srow(app.t(S::Peers), &info.connected.to_string(), space().into()),
                    ]
                ),
            ]
            .spacing(28)
            .into()
        }
        SettingsPage::About => {
            // Hidden: click the logo three times to meet Clawd; further clicks change his outfit.
            let outfits = [mascot::CLAWD, mascot::CLAWD_COOL, mascot::CLAWD_PARTY, mascot::CLAWD_WAVE];
            let revealed = app.easter.outfit >= 3;
            let art = outfits[app.easter.outfit.saturating_sub(3) % outfits.len()];
            let blink = if app.easter.frame % 60 < 3 && art == mascot::CLAWD { mascot::CLAWD_BLINK } else { art };
            let mut about = column![
                row![
                    button(iced::widget::svg(mascot::logo()).width(72).height(72))
                        .padding(0)
                        .style(theme::ghost)
                        .on_press(Message::MascotClick),
                    column![
                        ui::heading("RustMesh", 24),
                        text(format!("{} {}", app.t(S::Version), env!("CARGO_PKG_VERSION"))).size(13).color(c::TEXT_FAINT)
                    ]
                    .spacing(4)
                ]
                .spacing(16)
                .align_y(Alignment::Center),
                text(app.t(S::AboutBody)).size(14).color(c::TEXT_MUTED),
                ui::field(app.t(S::License), text("MIT OR Apache-2.0").size(14), None),
            ]
            .spacing(16);
            if revealed {
                about = about.push(
                    container(
                        row![
                            button(image(mascot::handle(blink, 6)).width(72).height(if blink.len() == 10 { 60 } else { 48 }))
                                .padding(0)
                                .style(theme::ghost)
                                .on_press(Message::MascotClick),
                            column![
                                text("Clawd").size(15).font(BOLD).color(c::ACCENT),
                                text(app.t(S::MascotAbout)).size(12).color(c::TEXT_FAINT)
                            ]
                            .spacing(2)
                        ]
                        .spacing(16)
                        .align_y(Alignment::Center),
                    )
                    .padding(16)
                    .style(theme::rounded(c::SIDEBAR, 10.0)),
                );
            }
            about.into()
        }
    };
    let close = column![
        button(container(Icon::Close.view(18.0, c::TEXT_MUTED)).center_x(Length::Fixed(36.0)).center_y(Length::Fixed(36.0)))
            .padding(0)
            .style(|_, s| button::Style {
                background: None,
                border: Border {
                    color: if matches!(s, button::Status::Hovered) { c::TEXT } else { c::TEXT_FAINT },
                    width: 2.0,
                    radius: 18.0.into()
                },
                text_color: c::TEXT,
                ..Default::default()
            })
            .on_press(Message::CloseModal),
        text("ESC").size(11).color(c::TEXT_FAINT)
    ]
    .spacing(4)
    .align_x(Alignment::Center);
    row![
        container(scrollable(nav.padding(Padding { top: 60.0, right: 8.0, bottom: 20.0, left: 8.0 })).style(theme::scroller))
            .width(Length::FillPortion(2))
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Right)
            .style(theme::bg(c::SIDEBAR)),
        container(row![
            scrollable(container(content).padding(Padding { top: 60.0, right: 40.0, bottom: 40.0, left: 40.0 }).max_width(760))
                .style(theme::scroller)
                .width(Length::Fill),
            container(close).padding(Padding { top: 60.0, right: 20.0, ..Padding::ZERO })
        ])
        .width(Length::FillPortion(5))
        .height(Length::Fill)
        .style(theme::bg(c::CHAT)),
    ]
    .into()
}

#[allow(dead_code)]
fn _kinds(_: ChannelKind) {}

// =============================================================================== channel settings

const SLOW_MODES: [u32; 14] = [0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600];

#[derive(Clone, Debug, PartialEq, Eq)]
struct SlowOpt(u32, String);

impl std::fmt::Display for SlowOpt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

fn slow_label(app: &App, secs: u32) -> String {
    match secs {
        0 => app.t(S::Off).to_string(),
        s if s < 60 => app.f(S::Seconds, &[("n", &s.to_string())]),
        s if s < 3600 => app.f(S::Minutes, &[("n", &(s / 60).to_string())]),
        s => app.f(S::Hours, &[("n", &(s / 3600).to_string())]),
    }
}

fn radio_row<'a>(selected: bool, title: &str, desc: &str, msg: Message) -> El<'a> {
    let dot: El = container(if selected {
        container(space().width(10).height(10)).style(theme::rounded(c::TEXT, 5.0)).into()
    } else {
        El::from(space())
    })
    .center_x(Length::Fixed(20.0))
    .center_y(Length::Fixed(20.0))
    .style(move |_: &iced::Theme| container::Style {
        background: Some(iced::Background::Color(if selected { c::ACCENT } else { Color::TRANSPARENT })),
        border: Border { color: if selected { c::ACCENT } else { c::TEXT_FAINT }, width: 2.0, radius: 10.0.into() },
        ..Default::default()
    })
    .into();
    let mut text_col = column![text(title.to_string()).size(15).font(SEMIBOLD)].spacing(3);
    if !desc.is_empty() {
        text_col = text_col.push(text(desc.to_string()).size(13).color(c::TEXT_FAINT));
    }
    button(row![dot, text_col].spacing(12).align_y(Alignment::Start))
        .padding([6, 0])
        .width(Length::Fill)
        .style(theme::ghost)
        .on_press(msg)
        .into()
}

fn labeled_slider<'a>(left: &str, mid: Option<&str>, right: &str, s: El<'a>) -> El<'a> {
    let mut labels = row![text(left.to_string()).size(11).color(c::TEXT_FAINT), ui::spacer()];
    if let Some(mid) = mid {
        labels = labels.push(text(mid.to_string()).size(11).color(c::TEXT_FAINT)).push(ui::spacer());
    }
    column![labels.push(text(right.to_string()).size(11).color(c::TEXT_FAINT)), s].spacing(6).into()
}

fn channel_settings_view(app: &App) -> El<'_> {
    let m = app.main().expect("main");
    let Some(Modal::ChannelSettings {
        guild_id,
        channel_id,
        tab,
        name,
        topic,
        slow_mode,
        content,
        bitrate_kbps,
        video_720,
        user_limit,
        confirm_delete,
    }) = &m.modal
    else {
        return space().into();
    };
    let Some(g) = m.guilds.iter().find(|g| &g.guild_id == guild_id) else { return space().into() };
    let Some(ch) = g.channels.get(channel_id) else { return space().into() };
    let voice = ch.kind == ChannelKind::Voice;
    let cat = ch.category_id.as_ref().and_then(|c| g.categories.get(c)).map(|c| c.name.to_uppercase()).unwrap_or_default();
    let tab_item = |i: usize, icon: Icon, label: &str, color: Color| -> El<'_> {
        let active = *tab == i;
        button(row![icon.view(16.0, color), text(label.to_string()).size(14).color(color)].spacing(10).align_y(Alignment::Center))
            .padding([7, 10])
            .width(Length::Fill)
            .style(theme::list_item(active))
            .on_press(Message::ChannelTab(i))
            .into()
    };
    let nav = column![
        container(
            row![
                (if voice { Icon::Speaker } else { Icon::Hash }).view(13.0, c::TEXT_FAINT),
                text(if cat.is_empty() { ch.name.clone() } else { format!("{} — {cat}", ch.name) })
                    .size(12)
                    .font(BOLD)
                    .color(c::TEXT_FAINT)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .padding([6, 10]),
        tab_item(0, Icon::Info, app.t(S::Overview), c::TEXT),
        tab_item(1, Icon::Shield, app.t(S::Permissions), c::TEXT),
        tab_item(2, Icon::Link, app.t(S::Invites), c::TEXT),
        ui::divider(),
        tab_item(3, Icon::Trash, app.t(S::DeleteChannel), c::RED),
    ]
    .spacing(2)
    .width(Length::Fixed(220.0));

    let dirty = ch.name != name.trim()
        || ch.topic.as_deref().unwrap_or("") != topic.text().trim()
        || ch.slow_mode_secs != *slow_mode
        || ch.content != *content
        || ch.bitrate.map(|b| b / 1000).unwrap_or(64) != *bitrate_kbps
        || ch.video_720 != *video_720
        || ch.user_limit.unwrap_or(0) != *user_limit;

    let body: El = match tab {
        0 => {
            let mut col = column![
                ui::heading(app.t(S::Overview), 20),
                ui::field(app.t(S::ChannelName), modal_input("", name, 0).id("modal-input"), None),
            ]
            .spacing(24);
            if !voice {
                let count = topic.text().trim_end().chars().count();
                col = col.push(ui::field(
                    app.t(S::ChannelTopic),
                    iced::widget::stack![
                        iced::widget::text_editor(topic)
                            .placeholder(app.t(S::TopicPlaceholder))
                            .on_action(Message::ChannelTopicEdit)
                            .height(Length::Fixed(160.0))
                            .padding(12)
                            .size(15),
                        container(text(format!("{}", 1024usize.saturating_sub(count))).size(12).font(BOLD).color(c::TEXT_FAINT))
                            .width(Length::Fill)
                            .height(Length::Fixed(160.0))
                            .align_x(alignment::Horizontal::Right)
                            .align_y(alignment::Vertical::Bottom)
                            .padding(10),
                    ],
                    None,
                ));
                let opts: Vec<SlowOpt> = SLOW_MODES.iter().map(|s| SlowOpt(*s, slow_label(app, *s))).collect();
                let cur = SlowOpt(*slow_mode, slow_label(app, *slow_mode));
                col = col.push(ui::field(
                    app.t(S::SlowMode),
                    pick_list(opts, Some(cur), |o: SlowOpt| Message::ChannelSlowMode(o.0)).width(Length::Fill).padding(10),
                    Some(app.t(S::SlowModeHint).into()),
                ));
                col = col.push(
                    column![
                        text(app.t(S::ContentVisibility)).size(15).font(BOLD),
                        radio_row(
                            *content == core_guild::ChannelContent::Default,
                            app.t(S::Default),
                            app.t(S::ContentDefaultHint),
                            Message::ChannelContentSet(core_guild::ChannelContent::Default)
                        ),
                        radio_row(
                            *content == core_guild::ChannelContent::Spoiler,
                            app.t(S::SpoilerChannel),
                            app.t(S::SpoilerChannelHint),
                            Message::ChannelContentSet(core_guild::ChannelContent::Spoiler)
                        ),
                        radio_row(
                            *content == core_guild::ChannelContent::AgeRestricted,
                            app.t(S::AgeRestricted),
                            app.t(S::AgeRestrictedHint),
                            Message::ChannelContentSet(core_guild::ChannelContent::AgeRestricted)
                        ),
                    ]
                    .spacing(8),
                );
            } else {
                let br = *bitrate_kbps;
                col = col.push(ui::divider());
                col = col.push(ui::field(
                    app.f(S::ChannelBitrateValue, &[("k", &br.to_string())]),
                    labeled_slider(
                        "8kbps",
                        Some("64kbps"),
                        "128kbps",
                        slider(8.0..=128.0f32, br as f32, |v| Message::ModalPick(0, v.round() as usize)).step(1.0f32).into(),
                    ),
                    Some(app.t(S::ChannelBitrateHint).into()),
                ));
                col = col.push(
                    column![
                        text(app.t(S::VideoQuality)).size(15).font(BOLD),
                        radio_row(!*video_720, app.t(S::Auto), "", Message::ChannelVideo720(false)),
                        radio_row(*video_720, "720p", "", Message::ChannelVideo720(true)),
                        text(app.t(S::VideoQualityHint)).size(12).color(c::TEXT_FAINT),
                    ]
                    .spacing(6),
                );
                let lim = *user_limit;
                col = col.push(ui::field(
                    format!("{} — {}", app.t(S::UserLimit), if lim == 0 { app.t(S::Unlimited).to_string() } else { lim.to_string() }),
                    labeled_slider(
                        "∞",
                        None,
                        "99",
                        slider(0.0..=99.0f32, lim as f32, |v| Message::ModalPick(1, v as usize)).step(1.0f32).into(),
                    ),
                    Some(app.t(S::UserLimitHint).into()),
                ));
            }
            col.into()
        }
        1 => {
            let who: El = match ch.required_role.as_ref().and_then(|r| g.roles.get(r)) {
                Some(r) => column![
                    row![
                        Icon::Lock.view(18.0, c::ACCENT),
                        text(app.f(S::PrivateChannelRole, &[("role", &r.name)])).size(15).font(SEMIBOLD)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    text(app.t(S::PrivateChannelHint)).size(13).color(c::TEXT_FAINT)
                ]
                .spacing(6)
                .into(),
                None => column![
                    row![Icon::Globe.view(18.0, c::TEXT_MUTED), text(app.t(S::PublicChannel)).size(15).font(SEMIBOLD)]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    text(app.t(S::PublicChannelHint)).size(13).color(c::TEXT_FAINT)
                ]
                .spacing(6)
                .into(),
            };
            let me = m.node.me();
            let mut roles = Column::new().spacing(8);
            for r in g.roles_sorted() {
                let can_see =
                    ch.required_role.as_ref().is_none_or(|req| req == &r.id) || r.permissions.contains(Permissions::ADMINISTRATOR);
                let can_send = r.permissions.contains(Permissions::SEND_MESSAGES) || r.permissions.contains(Permissions::ADMINISTRATOR);
                roles = roles.push(
                    row![
                        container(space().width(10).height(10))
                            .style(theme::rounded(if r.color == 0 { c::TEXT_FAINT } else { theme::hex(r.color) }, 5.0)),
                        text(r.name.clone()).size(14),
                        ui::spacer(),
                        text(if can_see { app.t(S::CanView) } else { app.t(S::CannotView) }).size(12).color(if can_see {
                            c::GREEN
                        } else {
                            c::TEXT_FAINT
                        }),
                        text(if can_send && can_see { app.t(S::CanSend) } else { "" }).size(12).color(c::TEXT_FAINT),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            }
            let mut col = column![
                ui::heading(app.t(S::Permissions), 20),
                container(who).padding(16).width(Length::Fill).style(theme::rounded(c::SIDEBAR, 10.0))
            ]
            .spacing(20);
            col = col.push(
                column![
                    ui::section(app.t(S::Roles)),
                    container(roles).padding(16).width(Length::Fill).style(theme::rounded(c::SIDEBAR, 10.0))
                ]
                .spacing(10),
            );
            if g.has_permission(&me, Permissions::MANAGE_ROLES) {
                col = col.push(row![ui::secondary_button(app.t(S::ManageRoles), Some(Message::ShowServerSettings))]);
            }
            col.into()
        }
        2 => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
            let mut list = Column::new().spacing(10);
            let live: Vec<&core_guild::InviteRecord> =
                g.invites.values().filter(|i| !i.revoked && i.expires_at.is_none_or(|e| e > now)).collect();
            if live.is_empty() {
                list = list.push(text(app.t(S::NoInvites)).size(14).color(c::TEXT_FAINT));
            }
            for inv in live {
                let who = m.node.display_name(&inv.creator);
                let uses = match inv.max_uses {
                    Some(mx) => app.f(S::InviteUsesMax, &[("n", &inv.uses.to_string()), ("max", &mx.to_string())]),
                    None => app.f(S::InviteUses, &[("n", &inv.uses.to_string())]),
                };
                list = list.push(
                    row![
                        ui::avatar(&inv.creator, &who, app.avatar_handle(&inv.creator), 28.0),
                        column![
                            text(inv.invite_id.chars().take(12).collect::<String>()).size(13).font(MONO),
                            text(format!("{uses} · {}", app.f(S::CreatedBy, &[("who", &who)]))).size(11).color(c::TEXT_FAINT)
                        ]
                        .spacing(2),
                        ui::spacer(),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            }
            column![
                ui::heading(app.t(S::Invites), 20),
                text(app.t(S::ChannelInvitesHint)).size(13).color(c::TEXT_FAINT),
                row![ui::primary_button(app.t(S::CreateInvite), Some(Message::ShowInvite))],
                container(list).padding(16).width(Length::Fill).style(theme::rounded(c::SIDEBAR, 10.0)),
            ]
            .spacing(16)
            .into()
        }
        _ => column![
            ui::heading(app.t(S::DeleteChannel), 20),
            crate::view::warning_box(&app.f(S::DeleteChannelWarn, &[("name", &ch.name)])),
            toggler(*confirm_delete).label(app.t(S::DeleteChannelConfirm)).on_toggle(|v| Message::ModalFlag(0, v)).text_size(14),
            row![ui::danger_button(app.t(S::DeleteChannel), confirm_delete.then_some(Message::DeleteChannelNow))],
        ]
        .spacing(18)
        .into(),
    };
    let close = column![
        button(container(Icon::Close.view(18.0, c::TEXT_MUTED)).center_x(Length::Fixed(36.0)).center_y(Length::Fixed(36.0)))
            .padding(0)
            .style(|_, s| button::Style {
                background: None,
                border: Border {
                    color: if matches!(s, button::Status::Hovered) { c::TEXT } else { c::TEXT_FAINT },
                    width: 2.0,
                    radius: 18.0.into()
                },
                text_color: c::TEXT,
                ..Default::default()
            })
            .on_press(Message::CloseModal),
        text("ESC").size(11).color(c::TEXT_FAINT)
    ]
    .spacing(4)
    .align_x(Alignment::Center);
    let mut right = column![
        scrollable(container(body).padding(Padding { top: 60.0, right: 40.0, bottom: 40.0, left: 40.0 }).max_width(740))
            .style(theme::scroller)
            .height(Length::Fill)
    ];
    if dirty && *tab == 0 {
        // Discord-style unsaved changes bar.
        right = right.push(
            container(
                container(
                    row![
                        text(app.t(S::UnsavedChanges)).size(14),
                        ui::spacer(),
                        button(text(app.t(S::Reset)).size(14)).style(theme::link).on_press(Message::ResetChannelSettings),
                        ui::primary_button(app.t(S::SaveChanges), Some(Message::SaveChannel)),
                    ]
                    .spacing(14)
                    .align_y(Alignment::Center),
                )
                .padding([10, 16])
                .max_width(700)
                .style(theme::rounded(c::RAIL, 8.0)),
            )
            .padding(Padding { top: 0.0, right: 40.0, bottom: 20.0, left: 40.0 }),
        );
    }
    row![
        container(scrollable(nav.padding(Padding { top: 60.0, right: 8.0, bottom: 20.0, left: 8.0 })).style(theme::scroller))
            .width(Length::FillPortion(2))
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Right)
            .style(theme::bg(c::SIDEBAR)),
        container(row![
            container(right).width(Length::Fill),
            container(close).padding(Padding { top: 60.0, right: 20.0, ..Padding::ZERO })
        ])
        .width(Length::FillPortion(5))
        .height(Length::Fill)
        .style(theme::bg(c::CHAT)),
    ]
    .into()
}
