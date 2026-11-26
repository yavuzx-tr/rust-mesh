//! Discord-style permission bitflags.

use bitflags::bitflags;
use serde::{Deserialize, Serialize};

bitflags! {
    /// Guild permissions. Roles carry a set of these; the owner implicitly has all of them.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct Permissions: u64 {
        const VIEW_CHANNELS     = 1 << 0;
        const SEND_MESSAGES     = 1 << 1;
        const ATTACH_FILES      = 1 << 2;
        const ADD_REACTIONS     = 1 << 3;
        const MENTION_EVERYONE  = 1 << 4;
        const MANAGE_MESSAGES   = 1 << 5;
        const MANAGE_CHANNELS   = 1 << 6;
        const MANAGE_ROLES      = 1 << 7;
        const MANAGE_GUILD      = 1 << 8;
        const CREATE_INVITE     = 1 << 9;
        const KICK_MEMBERS      = 1 << 10;
        const BAN_MEMBERS       = 1 << 11;
        const CONNECT_VOICE     = 1 << 12;
        const SPEAK             = 1 << 13;
        const STREAM            = 1 << 14;
        const MUTE_MEMBERS      = 1 << 15;
        const ADMINISTRATOR     = 1 << 63;
    }
}

impl Permissions {
    /// Default permissions of the implicit `@everyone` role.
    pub fn everyone_default() -> Self {
        Self::VIEW_CHANNELS
            | Self::SEND_MESSAGES
            | Self::ATTACH_FILES
            | Self::ADD_REACTIONS
            | Self::CREATE_INVITE
            | Self::CONNECT_VOICE
            | Self::SPEAK
            | Self::STREAM
    }

    /// Whether this set grants `needed` (administrators have everything).
    pub fn allows(self, needed: Permissions) -> bool {
        self.contains(Permissions::ADMINISTRATOR) || self.contains(needed)
    }

    /// Human-readable flag names for the role editor.
    pub fn named() -> &'static [(Permissions, &'static str)] {
        &[
            (Permissions::VIEW_CHANNELS, "perm.view_channels"),
            (Permissions::SEND_MESSAGES, "perm.send_messages"),
            (Permissions::ATTACH_FILES, "perm.attach_files"),
            (Permissions::ADD_REACTIONS, "perm.add_reactions"),
            (Permissions::MENTION_EVERYONE, "perm.mention_everyone"),
            (Permissions::MANAGE_MESSAGES, "perm.manage_messages"),
            (Permissions::MANAGE_CHANNELS, "perm.manage_channels"),
            (Permissions::MANAGE_ROLES, "perm.manage_roles"),
            (Permissions::MANAGE_GUILD, "perm.manage_guild"),
            (Permissions::CREATE_INVITE, "perm.create_invite"),
            (Permissions::KICK_MEMBERS, "perm.kick_members"),
            (Permissions::BAN_MEMBERS, "perm.ban_members"),
            (Permissions::CONNECT_VOICE, "perm.connect_voice"),
            (Permissions::SPEAK, "perm.speak"),
            (Permissions::STREAM, "perm.stream"),
            (Permissions::MUTE_MEMBERS, "perm.mute_members"),
            (Permissions::ADMINISTRATOR, "perm.administrator"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_allows_everything() {
        assert!(Permissions::ADMINISTRATOR.allows(Permissions::BAN_MEMBERS));
        assert!(!Permissions::everyone_default().allows(Permissions::MANAGE_MESSAGES));
        assert!(Permissions::everyone_default().allows(Permissions::SEND_MESSAGES));
    }
}
