//! Context menus as data.
//!
//! The shell draws menus itself (the toolkit's own context menu is
//! native on macOS and Windows and cannot be restyled), so a menu is
//! a list of [`Entry`]s: a [`Label`] the shell localizes, an
//! [`Action`] it dispatches, and the flags the overlay draws from.
//! The builders here mirror what the server would allow (spec §8:
//! never advertise an action the server would refuse) from facts the
//! shell already has; targets — which roster row, which message —
//! stay with the shell, so an action carries only its own parameter.

use crate::roster::Role;

/// What an entry says. The shell maps each to its localized string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// Voice channel recording (1.5).
    RecordingStart,
    RecordingStop,
    /// A recording's card in the Server conversation: off my list.
    RecordingRemove,
    ChannelConfigOwned,
    ChannelEdit,
    ChannelDelete,
    Volume,
    MuteForMe,
    UnmuteForMe,
    WatchStream,
    Message,
    ShowProfile,
    /// Opens the staff dialog: [`moderation_menu`] and the two pickers.
    Moderate,
    ChannelKick,
    MuteVoice,
    MuteChat,
    UnmuteVoice,
    UnmuteChat,
    Disconnect,
    Kick,
    Ban,
    CopyMessage,
    Copy,
    SelectText,
    ShowFormatting,
    EditMessage,
    DeleteMessage,
    OpenImage,
    SaveImage,
    CopyImage,
    SaveFile,
    OpenFile,
    CancelTransfer,
    /// Open the message's one link, or the one to this address among
    /// several.
    OpenLink,
    OpenLinkTo(String),
    /// A long message: all of it, or its first lines.
    ShowMore,
    ShowLess,
    Cut,
    Paste,
    /// 1.2 (`SAFETY`): stop seeing and hearing someone.
    Block,
    Unblock,
    /// Report a person to the server's moderators.
    Report,
    /// Report one message.
    ReportMessage,
    /// Block whoever wrote this message (a row's menu: they may be
    /// gone from the roster).
    BlockAuthor,
    /// The admin panel's account actions (its Users tab).
    ResetProfile,
    Purge,
}

/// What activating an entry does, against the target the shell
/// remembered when it opened the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Informational: nothing to do.
    None,
    /// Start or stop the channel's recording (1.5).
    RecordingStart(u16),
    RecordingStop(u16),
    /// Take a recording off this user's list.
    RecordingRemove,
    ChannelEdit(u16),
    ChannelDelete(u16),
    /// The volume slider row: drawn inline, adjusted live; never a
    /// pick.
    Volume,
    MuteForMe,
    Watch,
    Message,
    ShowProfile,
    Moderate,
    ChannelKick,
    MuteVoice,
    MuteChat,
    UnmuteVoice,
    UnmuteChat,
    Disconnect,
    Kick,
    Ban,
    CopyText,
    /// Show a styled row as selectable plain text (`true`) or restore
    /// its formatting.
    SelectText(bool),
    EditMessage,
    DeleteMessage,
    OpenImage,
    SaveImage,
    /// Put the picture's pixels on the clipboard.
    CopyImage,
    /// Fetch a file card's blob into the Downloads folder.
    SaveFile,
    /// Open a file card's saved file.
    OpenFile,
    /// Stop a file card's upload or download, or a picture's.
    CancelTransfer,
    /// Open the message's link with this index in
    /// [`crate::markdown::links`].
    OpenLink(usize),
    /// Show all of a long message (`true`) or its first lines.
    Unfold(bool),
    Cut,
    Copy,
    Paste,
    Block,
    Unblock,
    Report,
    ReportMessage,
    BlockAuthor,
    /// The admin panel's account actions: put a person's name, colour
    /// and picture back to the defaults; erase the account.
    ResetProfile,
    Purge,
}

/// One row of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub label: Label,
    pub action: Action,
    pub enabled: bool,
    /// A rule is drawn above this entry.
    pub separator: bool,
    /// Destructive: drawn in the danger color.
    pub danger: bool,
}

impl Entry {
    fn new(label: Label, action: Action) -> Self {
        Self {
            label,
            action,
            enabled: true,
            separator: false,
            danger: false,
        }
    }

    fn disabled(label: Label) -> Self {
        Self {
            enabled: false,
            ..Self::new(label, Action::None)
        }
    }

    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    fn with_separator(mut self) -> Self {
        self.separator = true;
        self
    }
}

/// What this session may do (`Session.permissions` as the bools the
/// sidebar reads) and how high it ranks.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per Slint `perm-*` property; a bitset would be decoded at both ends"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Session {
    /// `MUTE` or `RESTRICT`.
    pub mute: bool,
    pub disconnect: bool,
    pub kick: bool,
    pub ban: bool,
    /// `MANAGE_CHANNELS`: move anyone, manage every user channel.
    pub move_users: bool,
    /// `MANAGE_ROLES`.
    pub roles: bool,
    pub dm: bool,
    pub manage_own_channels: bool,
    pub create_channels: bool,
    /// The server takes blocks and reports (`features::SAFETY`).
    pub safety: bool,
    /// Our highest rank across our roles; the role picker offers
    /// roles up to it.
    pub our_rank: u16,
}

/// A roster user row, as the menu sees it, with the rank rule against
/// us already applied (the host works it out when the menu opens).
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the roster row's flags one to one"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserFacts {
    pub is_us: bool,
    pub role: Role,
    pub sharing: bool,
    pub local_muted: bool,
    /// Rank strictly below ours: mutes apply.
    pub outranked: bool,
    /// Holds the admin role: kick and ban never apply (DECISIONS.md S10).
    pub is_admin: bool,
    /// Rank at or below ours: their role may be changed.
    pub role_editable: bool,
    /// We own their channel (or manage all): send to the default one.
    pub channel_kickable: bool,
    pub channel_id: u16,
    /// We blocked them: nothing of theirs reaches us, so there is
    /// nothing to hear, watch or write to.
    pub blocked: bool,
}

/// A channel header row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelFacts {
    pub id: u16,
    pub owned: bool,
    /// The server's config file owns it: no rename, no delete.
    pub from_config: bool,
}

/// A channel someone can be moved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelChoice {
    pub id: u16,
    pub name: String,
}

/// A role of the server's table, in rank order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleChoice {
    pub id: u32,
    /// The table's name; shown as-is for a custom role.
    pub name: String,
    pub rank: u16,
    /// The built-in this is, for a localized label; `None` for a
    /// custom role.
    pub builtin: Option<Role>,
    pub held: bool,
}

/// The menu for a user row: their volume, then at most five actions.
/// Empty for our own row. What staff may do is behind Moderate, and
/// blocking and reporting are on the profile ([`profile_actions`]).
#[must_use]
pub fn user_menu(session: &Session, user: &UserFacts) -> Vec<Entry> {
    if user.is_us {
        return Vec::new();
    }
    let mut entries = Vec::new();
    if !user.blocked {
        entries.push(Entry::new(Label::Volume, Action::Volume));
        // Direct messages: members to members (spec §6).
        if session.dm && user.role != Role::Guest {
            entries.push(Entry::new(Label::Message, Action::Message));
        }
        if user.sharing {
            entries.push(Entry::new(Label::WatchStream, Action::Watch));
        }
        entries.push(Entry::new(
            if user.local_muted {
                Label::UnmuteForMe
            } else {
                Label::MuteForMe
            },
            Action::MuteForMe,
        ));
    }
    entries.push(Entry::new(Label::ShowProfile, Action::ShowProfile));
    if may_change_role(session, user)
        || session.move_users
        || !moderation_menu(session, user).is_empty()
    {
        entries.push(Entry::new(Label::Moderate, Action::Moderate));
    }
    entries
}

/// Whether the staff dialog offers their role.
#[must_use]
pub fn may_change_role(session: &Session, user: &UserFacts) -> bool {
    session.roles && user.role_editable && !user.is_us
}

/// What anyone may do about anyone but themselves, on their profile.
#[must_use]
pub fn profile_actions(session: &Session, user: &UserFacts) -> Vec<Entry> {
    if user.is_us || !session.safety {
        return Vec::new();
    }
    vec![
        if user.blocked {
            Entry::new(Label::Unblock, Action::Unblock)
        } else {
            Entry::new(Label::Block, Action::Block)
        },
        Entry::new(Label::Report, Action::Report),
    ]
}

/// The staff dialog's actions, permission- and rank-gated (spec §4.1,
/// §8). Moving them and changing their role are pickers above these.
#[must_use]
pub fn moderation_menu(session: &Session, user: &UserFacts) -> Vec<Entry> {
    if user.is_us {
        return Vec::new();
    }
    let mut entries = Vec::new();
    if user.channel_kickable {
        entries.push(Entry::new(Label::ChannelKick, Action::ChannelKick));
    }
    if user.outranked && session.mute {
        entries.extend([
            Entry::new(Label::MuteVoice, Action::MuteVoice),
            Entry::new(Label::MuteChat, Action::MuteChat),
            Entry::new(Label::UnmuteVoice, Action::UnmuteVoice),
            Entry::new(Label::UnmuteChat, Action::UnmuteChat),
        ]);
    }
    // Disconnect reaches anyone; kick and ban spare administrators
    // (DECISIONS.md S10) — the server refuses the same.
    let mut severe = Vec::new();
    if session.disconnect {
        severe.push(Entry::new(Label::Disconnect, Action::Disconnect).danger());
    }
    if !user.is_admin {
        if session.kick {
            severe.push(Entry::new(Label::Kick, Action::Kick).danger());
        }
        if session.ban {
            severe.push(Entry::new(Label::Ban, Action::Ban).danger());
        }
    }
    if let Some(first) = severe.first_mut() {
        first.separator = true;
    }
    entries.extend(severe);
    entries
}

/// The menu for a channel header. Empty when there is nothing to say
/// about it.
#[must_use]
pub fn channel_menu(session: &Session, channel: &ChannelFacts) -> Vec<Entry> {
    if channel.from_config {
        // A one-line explanation for people who could otherwise
        // manage channels; nothing for everyone else.
        return if session.move_users || session.create_channels {
            vec![Entry::disabled(Label::ChannelConfigOwned)]
        } else {
            Vec::new()
        };
    }
    let manageable = (channel.owned && session.manage_own_channels) || session.move_users;
    if !manageable {
        return Vec::new();
    }
    vec![
        Entry::new(Label::ChannelEdit, Action::ChannelEdit(channel.id)),
        Entry::new(Label::ChannelDelete, Action::ChannelDelete(channel.id)).danger(),
    ]
}

/// A recording card's own entry in the Server conversation (1.5):
/// take it off this user's list (the file stays for the others in it).
#[must_use]
pub fn recording_remove_entry() -> Entry {
    Entry::new(Label::RecordingRemove, Action::RecordingRemove)
        .danger()
        .with_separator()
}

/// A channel row's recording entries (1.5), put ahead of the rest of
/// its menu: start where we may and it is not recording, stop where we
/// may and it is.
#[must_use]
pub fn recording_entries(channel_id: u16, can_start: bool, can_stop: bool) -> Vec<Entry> {
    let mut out = Vec::new();
    if can_start {
        out.push(Entry::new(
            Label::RecordingStart,
            Action::RecordingStart(channel_id),
        ));
    }
    if can_stop {
        out.push(Entry::new(Label::RecordingStop, Action::RecordingStop(channel_id)).danger());
    }
    out
}

/// What kind of chat row a menu is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Text,
    Code,
    Image,
    /// A file card (spec §7).
    File,
}

/// A chat row, as the menu sees it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the chat row's flags one to one"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageFacts {
    pub kind: MessageKind,
    /// Authored by this session: it may edit and delete.
    pub own: bool,
    pub deleted: bool,
    /// The body carries inline formatting (bold, italic, links).
    pub styled: bool,
    /// The styled body is currently shown as selectable plain text.
    pub selecting: bool,
    /// A direct message conversation: immutable in 1.1.1.
    pub in_dm: bool,
    /// `RESTRICT`: the session deletes anyone's message.
    pub delete_any: bool,
    /// Someone else's stored message on a server that takes reports
    /// (`features::SAFETY`): it may be reported, and its author
    /// blocked.
    pub reportable: bool,
    /// The host has a clipboard that takes pictures (the desktop; not
    /// the phones, where "Copy image" did nothing — review P3-31).
    pub copy_image: bool,
}

/// The menu for a chat row. Empty for a deleted message.
#[must_use]
pub fn message_menu(m: &MessageFacts) -> Vec<Entry> {
    if m.deleted {
        return Vec::new();
    }
    // A picture is a message with a blob (DECISIONS.md S17): its own
    // entries first, then the same delete rule as text below.
    let mut entries = match m.kind {
        MessageKind::Image => {
            let mut image = vec![
                Entry::new(Label::OpenImage, Action::OpenImage),
                Entry::new(Label::SaveImage, Action::SaveImage),
            ];
            if m.copy_image {
                image.push(Entry::new(Label::CopyImage, Action::CopyImage));
            }
            image
        }
        MessageKind::File => vec![Entry::new(Label::SaveFile, Action::SaveFile)],
        MessageKind::Code => vec![Entry::new(Label::Copy, Action::CopyText)],
        MessageKind::Text => vec![Entry::new(Label::CopyMessage, Action::CopyText)],
    };
    if m.kind == MessageKind::Text && m.styled {
        entries.push(if m.selecting {
            Entry::new(Label::ShowFormatting, Action::SelectText(false))
        } else {
            Entry::new(Label::SelectText, Action::SelectText(true))
        });
    }
    // Only the author edits; the author or a moderator deletes (the
    // server checks both; this mirrors it).
    if !m.in_dm {
        let mut editing = Vec::new();
        if m.own && !matches!(m.kind, MessageKind::File | MessageKind::Image) {
            editing.push(Entry::new(Label::EditMessage, Action::EditMessage));
        }
        if m.own || m.delete_any {
            editing.push(Entry::new(Label::DeleteMessage, Action::DeleteMessage).danger());
        }
        if let Some(first) = editing.first_mut() {
            first.separator = true;
        }
        entries.extend(editing);
    }
    if m.reportable {
        entries.push(Entry::new(Label::ReportMessage, Action::ReportMessage).with_separator());
        entries.push(Entry::new(Label::BlockAuthor, Action::BlockAuthor));
    }
    entries
}

/// Where a file card's or a picture's bytes are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardState {
    /// Nothing on this device, or not a card at all.
    Idle,
    /// On their way, either way.
    Moving,
    /// In the Downloads folder.
    Saved,
}

/// Whether a message is longer than the pane shows at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Short,
    /// Only its first lines show.
    Folded,
    Open,
}

/// What a focused message offers first, since the keyboard cannot reach
/// inside its text: stopping its transfer, opening its links (three at
/// most, a menu is short) or its saved file, and the rest of a long
/// message.
#[must_use]
pub fn message_opens(links: &[String], card: CardState, fold: Fold) -> Vec<Entry> {
    let mut entries = Vec::new();
    if card == CardState::Moving {
        entries.push(Entry::new(Label::CancelTransfer, Action::CancelTransfer));
    }
    if let [_] = links {
        entries.push(Entry::new(Label::OpenLink, Action::OpenLink(0)));
    } else {
        entries.extend(links.iter().take(3).enumerate().map(|(i, link)| {
            Entry::new(
                Label::OpenLinkTo(crate::markdown::short_link(link)),
                Action::OpenLink(i),
            )
        }));
    }
    if card == CardState::Saved {
        entries.push(Entry::new(Label::OpenFile, Action::OpenFile));
    }
    match fold {
        Fold::Short => {}
        Fold::Folded => entries.push(Entry::new(Label::ShowMore, Action::Unfold(true))),
        Fold::Open => entries.push(Entry::new(Label::ShowLess, Action::Unfold(false))),
    }
    entries
}

/// A person's actions in the admin panel's Users tab: the session ones
/// (Disconnect needs one to end: only while they are `online`), then
/// the account ones. Every one asks for confirmation in the panel, so
/// each label ends in an ellipsis; the ones that take something away
/// are in the danger color. Who may do what is the panel's door
/// (`PANEL`) and the server's answer, as in the panel's buttons before.
#[must_use]
pub fn admin_user_menu(online: bool) -> Vec<Entry> {
    let disconnect = if online {
        Entry::new(Label::Disconnect, Action::Disconnect)
    } else {
        Entry::disabled(Label::Disconnect)
    };
    vec![
        disconnect,
        Entry::new(Label::Kick, Action::Kick).danger(),
        Entry::new(Label::Ban, Action::Ban).danger(),
        Entry::new(Label::ResetProfile, Action::ResetProfile).with_separator(),
        Entry::new(Label::Purge, Action::Purge).danger(),
    ]
}

/// The composer's menu. Cut and Copy need a `selection` to work on.
#[must_use]
pub fn composer_menu(selection: bool) -> Vec<Entry> {
    let on_selection = |label: Label, action: Action| {
        if selection {
            Entry::new(label, action)
        } else {
            Entry::disabled(label)
        }
    };
    vec![
        on_selection(Label::Cut, Action::Cut),
        on_selection(Label::Copy, Action::Copy),
        Entry::new(Label::Paste, Action::Paste),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_offers_its_links_its_file_and_its_rest() {
        let one = ["https://youtu.be/x".to_string()];
        assert_eq!(
            labels(&message_opens(&one, CardState::Idle, Fold::Short)),
            [Label::OpenLink]
        );
        let many: Vec<String> = (1..=5).map(|i| format!("https://site{i}.org/a")).collect();
        let entries = message_opens(&many, CardState::Idle, Fold::Folded);
        assert_eq!(
            labels(&entries),
            [
                Label::OpenLinkTo("site1.org/a".into()),
                Label::OpenLinkTo("site2.org/a".into()),
                Label::OpenLinkTo("site3.org/a".into()),
                Label::ShowMore,
            ]
        );
        assert_eq!(entries[2].action, Action::OpenLink(2));
        assert_eq!(
            labels(&message_opens(&[], CardState::Saved, Fold::Open)),
            [Label::OpenFile, Label::ShowLess]
        );
        assert_eq!(
            labels(&message_opens(&[], CardState::Moving, Fold::Short)),
            [Label::CancelTransfer]
        );
        assert_eq!(message_opens(&[], CardState::Idle, Fold::Short), []);
    }

    fn labels(entries: &[Entry]) -> Vec<Label> {
        entries.iter().map(|e| e.label.clone()).collect()
    }

    #[test]
    fn recording_entries_follow_what_may_be_done() {
        assert!(recording_entries(3, false, false).is_empty());
        let start = recording_entries(3, true, false);
        assert_eq!(start.len(), 1);
        assert_eq!(start[0].action, Action::RecordingStart(3));
        let stop = recording_entries(3, false, true);
        assert_eq!(stop[0].action, Action::RecordingStop(3));
    }

    #[test]
    fn the_admin_user_menu_lists_the_session_actions_then_the_account_ones() {
        assert_eq!(
            labels(&admin_user_menu(true)),
            vec![
                Label::Disconnect,
                Label::Kick,
                Label::Ban,
                Label::ResetProfile,
                Label::Purge
            ]
        );
    }

    #[test]
    fn the_admin_user_menu_offers_disconnect_only_while_online() {
        let disconnect = |online| admin_user_menu(online)[0].clone();
        assert!(disconnect(true).enabled && disconnect(true).action == Action::Disconnect);
        assert!(!disconnect(false).enabled && disconnect(false).action == Action::None);
    }

    #[test]
    fn the_admin_user_menu_marks_what_takes_something_away() {
        let danger: Vec<bool> = admin_user_menu(true).iter().map(|e| e.danger).collect();
        assert_eq!(danger, vec![false, true, true, false, true]);
        assert!(admin_user_menu(true)[3].separator);
    }

    #[test]
    fn the_composer_offers_cut_and_copy_only_on_a_selection() {
        let enabled = |selection| {
            composer_menu(selection)
                .iter()
                .map(|e| e.enabled)
                .collect::<Vec<_>>()
        };
        assert_eq!(enabled(true), [true, true, true]);
        assert_eq!(enabled(false), [false, false, true]);
    }

    fn member() -> UserFacts {
        UserFacts {
            is_us: false,
            role: Role::Member,
            sharing: false,
            local_muted: false,
            outranked: false,
            is_admin: false,
            role_editable: false,
            channel_kickable: false,
            channel_id: 1,
            blocked: false,
        }
    }

    #[test]
    fn block_and_report_are_on_the_profile_and_need_a_server_that_takes_them() {
        assert!(profile_actions(&Session::default(), &member()).is_empty());
        let safe = Session {
            safety: true,
            ..Session::default()
        };
        assert_eq!(
            labels(&profile_actions(&safe, &member())),
            [Label::Block, Label::Report]
        );
        let blocked = UserFacts {
            blocked: true,
            ..member()
        };
        let actions = profile_actions(&safe, &blocked);
        assert_eq!(labels(&actions), [Label::Unblock, Label::Report]);
        assert_eq!(actions[0].action, Action::Unblock);
    }

    #[test]
    fn a_blocked_person_offers_nothing_to_hear_watch_or_write() {
        let staff = Session {
            safety: true,
            dm: true,
            disconnect: true,
            ..Session::default()
        };
        let blocked = UserFacts {
            blocked: true,
            sharing: true,
            ..member()
        };
        // Moderation still applies: a block is personal, not a power.
        assert_eq!(
            labels(&user_menu(&staff, &blocked)),
            [Label::ShowProfile, Label::Moderate]
        );
    }

    #[test]
    fn own_row_has_no_menu() {
        let me = UserFacts {
            is_us: true,
            ..member()
        };
        assert!(user_menu(&everything(), &me).is_empty());
        assert!(profile_actions(&everything(), &me).is_empty());
        assert!(moderation_menu(&everything(), &me).is_empty());
    }

    #[test]
    fn a_plain_member_has_volume_mute_and_profile() {
        assert_eq!(
            labels(&user_menu(&Session::default(), &member())),
            [Label::Volume, Label::MuteForMe, Label::ShowProfile]
        );
    }

    /// Every permission, over everyone.
    fn everything() -> Session {
        Session {
            mute: true,
            disconnect: true,
            kick: true,
            ban: true,
            move_users: true,
            roles: true,
            dm: true,
            manage_own_channels: true,
            create_channels: true,
            safety: true,
            our_rank: 30,
        }
    }

    #[test]
    fn the_menu_never_has_more_than_the_volume_and_five_actions() {
        let busiest = UserFacts {
            sharing: true,
            outranked: true,
            role_editable: true,
            channel_kickable: true,
            ..member()
        };
        let entries = user_menu(&everything(), &busiest);
        assert_eq!(
            labels(&entries),
            [
                Label::Volume,
                Label::Message,
                Label::WatchStream,
                Label::MuteForMe,
                Label::ShowProfile,
                Label::Moderate
            ]
        );
    }

    #[test]
    fn local_mute_flips_the_label() {
        let muted = UserFacts {
            local_muted: true,
            ..member()
        };
        assert_eq!(
            user_menu(&Session::default(), &muted)[1].label,
            Label::UnmuteForMe
        );
    }

    #[test]
    fn message_needs_dm_on_both_ends() {
        let dm = Session {
            dm: true,
            ..Session::default()
        };
        let guest = UserFacts {
            role: Role::Guest,
            ..member()
        };
        assert!(!labels(&user_menu(&Session::default(), &member())).contains(&Label::Message));
        assert!(!labels(&user_menu(&dm, &guest)).contains(&Label::Message));
        assert!(labels(&user_menu(&dm, &member())).contains(&Label::Message));
    }

    #[test]
    fn moderation_needs_permission_and_the_right_target() {
        let staff = Session {
            mute: true,
            disconnect: true,
            kick: true,
            ban: true,
            ..Session::default()
        };
        let outranked = UserFacts {
            outranked: true,
            ..member()
        };
        // Rank without permission: nothing, and no way in.
        assert!(moderation_menu(&Session::default(), &outranked).is_empty());
        assert!(!labels(&user_menu(&Session::default(), &outranked)).contains(&Label::Moderate));
        // Permission on an equal: mutes need rank; disconnect, kick and
        // ban do not.
        let equal = moderation_menu(&staff, &member());
        assert_eq!(labels(&equal), [Label::Disconnect, Label::Kick, Label::Ban]);
        assert!(equal[0].separator && !equal[1].separator);
        assert!(equal.iter().all(|e| e.danger));
        assert_eq!(
            labels(&moderation_menu(&staff, &outranked)[..4]),
            [
                Label::MuteVoice,
                Label::MuteChat,
                Label::UnmuteVoice,
                Label::UnmuteChat
            ]
        );
        let admin = UserFacts {
            is_admin: true,
            ..member()
        };
        assert_eq!(
            labels(&moderation_menu(&staff, &admin)),
            [Label::Disconnect]
        );
    }

    #[test]
    fn moderate_opens_for_someone_who_may_only_move_or_change_roles() {
        let mover = Session {
            move_users: true,
            ..Session::default()
        };
        assert!(labels(&user_menu(&mover, &member())).contains(&Label::Moderate));
        let roles = Session {
            roles: true,
            ..Session::default()
        };
        assert!(!labels(&user_menu(&roles, &member())).contains(&Label::Moderate));
        let editable = UserFacts {
            role_editable: true,
            ..member()
        };
        assert!(may_change_role(&roles, &editable));
        assert!(labels(&user_menu(&roles, &editable)).contains(&Label::Moderate));
    }

    #[test]
    fn config_channel_explains_itself_only_to_managers() {
        let config = ChannelFacts {
            id: 0,
            owned: false,
            from_config: true,
        };
        assert!(channel_menu(&Session::default(), &config).is_empty());
        let creator = Session {
            create_channels: true,
            ..Session::default()
        };
        let entries = channel_menu(&creator, &config);
        assert_eq!(entries.len(), 1);
        assert!(!entries[0].enabled);
    }

    #[test]
    fn user_channel_edits_for_its_owner_or_a_manager() {
        let mine = ChannelFacts {
            id: 3,
            owned: true,
            from_config: false,
        };
        let theirs = ChannelFacts {
            owned: false,
            ..mine
        };
        let owner = Session {
            manage_own_channels: true,
            ..Session::default()
        };
        let manager = Session {
            move_users: true,
            ..Session::default()
        };
        assert!(channel_menu(&Session::default(), &mine).is_empty());
        assert!(channel_menu(&owner, &theirs).is_empty());
        let entries = channel_menu(&owner, &mine);
        assert_eq!(entries[0].action, Action::ChannelEdit(3));
        assert_eq!(entries[1].action, Action::ChannelDelete(3));
        assert!(entries[1].danger);
        assert_eq!(channel_menu(&manager, &theirs).len(), 2);
    }

    fn text_row() -> MessageFacts {
        MessageFacts {
            kind: MessageKind::Text,
            own: false,
            deleted: false,
            styled: false,
            selecting: false,
            in_dm: false,
            delete_any: false,
            reportable: false,
            copy_image: true,
        }
    }

    #[test]
    fn a_host_without_a_picture_clipboard_offers_no_copy_image() {
        let image = MessageFacts {
            kind: MessageKind::Image,
            copy_image: false,
            ..text_row()
        };
        assert_eq!(
            labels(&message_menu(&image)),
            [Label::OpenImage, Label::SaveImage]
        );
    }

    #[test]
    fn someone_elses_message_is_reported_and_its_author_blocked_in_dms_too() {
        let theirs = MessageFacts {
            reportable: true,
            in_dm: true,
            ..text_row()
        };
        let entries = message_menu(&theirs);
        assert_eq!(
            labels(&entries),
            [Label::CopyMessage, Label::ReportMessage, Label::BlockAuthor]
        );
        assert!(entries[1].separator);
        assert_eq!(entries[1].action, Action::ReportMessage);
        assert_eq!(entries[2].action, Action::BlockAuthor);
    }

    #[test]
    fn deleted_message_has_no_menu() {
        let gone = MessageFacts {
            deleted: true,
            ..text_row()
        };
        assert!(message_menu(&gone).is_empty());
    }

    #[test]
    fn someone_elses_plain_message_only_copies() {
        assert_eq!(labels(&message_menu(&text_row())), [Label::CopyMessage]);
    }

    #[test]
    fn styled_message_toggles_its_plain_view() {
        let styled = MessageFacts {
            styled: true,
            ..text_row()
        };
        let entries = message_menu(&styled);
        assert_eq!(entries[1].action, Action::SelectText(true));
        let selecting = MessageFacts {
            selecting: true,
            ..styled
        };
        assert_eq!(message_menu(&selecting)[1].label, Label::ShowFormatting);
    }

    #[test]
    fn own_message_edits_and_deletes_outside_dms() {
        let own = MessageFacts {
            own: true,
            ..text_row()
        };
        let entries = message_menu(&own);
        assert_eq!(
            labels(&entries),
            [Label::CopyMessage, Label::EditMessage, Label::DeleteMessage]
        );
        assert!(entries[1].separator && entries[2].danger);
        let in_dm = MessageFacts { in_dm: true, ..own };
        assert_eq!(message_menu(&in_dm).len(), 1);
    }

    #[test]
    fn moderator_deletes_but_does_not_edit() {
        let mod_view = MessageFacts {
            delete_any: true,
            ..text_row()
        };
        assert_eq!(
            labels(&message_menu(&mod_view)),
            [Label::CopyMessage, Label::DeleteMessage]
        );
    }

    #[test]
    fn a_file_card_saves_and_deletes() {
        let own = MessageFacts {
            kind: MessageKind::File,
            own: true,
            ..text_row()
        };
        assert_eq!(
            labels(&message_menu(&own)),
            [Label::SaveFile, Label::DeleteMessage]
        );
        assert_eq!(message_menu(&own)[0].action, Action::SaveFile);
    }

    #[test]
    fn code_and_image_rows() {
        let code = MessageFacts {
            kind: MessageKind::Code,
            ..text_row()
        };
        assert_eq!(message_menu(&code)[0].label, Label::Copy);
        let image = MessageFacts {
            kind: MessageKind::Image,
            ..text_row()
        };
        assert_eq!(
            labels(&message_menu(&image)),
            [Label::OpenImage, Label::SaveImage, Label::CopyImage]
        );
    }

    #[test]
    fn own_picture_deletes_but_never_edits() {
        let own = MessageFacts {
            kind: MessageKind::Image,
            own: true,
            ..text_row()
        };
        assert_eq!(
            labels(&message_menu(&own)),
            [
                Label::OpenImage,
                Label::SaveImage,
                Label::CopyImage,
                Label::DeleteMessage
            ]
        );
        assert!(message_menu(&own)[3].danger);
        let moderated = MessageFacts {
            kind: MessageKind::Image,
            delete_any: true,
            ..text_row()
        };
        assert_eq!(labels(&message_menu(&moderated))[3], Label::DeleteMessage);
        let in_dm = MessageFacts {
            kind: MessageKind::Image,
            own: true,
            in_dm: true,
            ..text_row()
        };
        assert_eq!(message_menu(&in_dm).len(), 3);
    }
}
