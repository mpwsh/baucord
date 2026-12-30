//! The admin panel (spec §8): a page over the main window like
//! Settings (ANDROID-SPEC.md D71), driven by the admin wire. Each tab
//! asks for its list (`AdminLogic.refresh` →
//! `send_admin(.., PendingAdmin::Panel(tab))`), the outcome fills the
//! tab's model, and every row action is the same `AdminCommand` the
//! slash command sends — after which the tab refreshes itself.

use app_core::menu::Action;
use client::{AdminCommand, AdminOutcome, AdminTarget};
use i18n::t;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use ui::{
    AdminAuditRow, AdminBlobRow, AdminChannelRow, AdminInviteRow, AdminLogic, AdminReportRow,
    AdminRestrictionRow, AdminRoleRow, AdminState, AdminUserRow, MainWindow, ModAction, State,
};

use crate::app::{self, AppState, Confirm, PendingAdmin, Question, Whom};

pub const TAB_USERS: i32 = 0;
pub const TAB_ROLES: i32 = 1;
pub const TAB_RESTRICTIONS: i32 = 2;
pub const TAB_INVITES: i32 = 3;
pub const TAB_CHANNELS: i32 = 4;
pub const TAB_FILES: i32 = 5;
pub const TAB_AUDIT: i32 = 6;
pub const TAB_SERVER: i32 = 7;
/// 1.2: what people reported (`ListReports`).
pub const TAB_REPORTS: i32 = 8;

/// Audit entries per page.
const AUDIT_PAGE: u16 = 50;

/// How full the server's file storage is. The two halves come in two
/// answers: the sum of `ListBlobs`, and `ServerStats`' cap.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Storage {
    used: Option<u64>,
    cap: Option<u64>,
}

impl Storage {
    /// The bytes used, the cap, and how much of it that is; `None`
    /// until both are known.
    fn level(self) -> Option<(u64, u64, f32)> {
        let (used, cap) = (self.used?, self.cap?);
        Some((used, cap, (used as f64 / cap.max(1) as f64) as f32))
    }
}

/// The Fluent keys of `permissions::ROLE_ICONS`, in its order: what a
/// screen reader and the tooltip call each badge.
const ROLE_ICON_KEYS: [&str; client::permissions::ROLE_ICONS.len()] = [
    "role-icon-star",
    "role-icon-crown",
    "role-icon-shield",
    "role-icon-wrench",
    "role-icon-zap",
    "role-icon-flame",
    "role-icon-heart",
    "role-icon-gem",
    "role-icon-trophy",
    "role-icon-sword",
    "role-icon-music",
    "role-icon-gamepad",
    "role-icon-video",
    "role-icon-mic",
    "role-icon-eye",
    "role-icon-bot",
];

/// The page's sections as it lists them, and the permission the server
/// asks for each: any one of the bits.
const SECTIONS: [(i32, u64); 9] = {
    use client::permissions as p;
    [
        (TAB_USERS, p::MANAGE_USERS),
        (TAB_REPORTS, p::RESTRICT),
        (TAB_ROLES, p::MANAGE_ROLES),
        (TAB_RESTRICTIONS, p::RESTRICT | p::MUTE),
        (TAB_INVITES, p::MANAGE_INVITES),
        (TAB_CHANNELS, p::MANAGE_CHANNELS),
        (TAB_FILES, p::RESTRICT),
        (TAB_AUDIT, p::PANEL),
        (TAB_SERVER, p::PANEL),
    ]
};

/// The places in [`SECTIONS`] that `permissions` open. A role made to
/// moderate does its work here without the whole panel.
fn sections(permissions: u64) -> Vec<i32> {
    SECTIONS
        .iter()
        .zip(0..)
        .filter(|((_, needs), _)| client::permissions::has(permissions, *needs))
        .map(|(_, place)| place)
        .collect()
}

/// Whether there is anything in Admin for these permissions.
pub(crate) fn any_section(permissions: u64) -> bool {
    !sections(permissions).is_empty()
}

/// Our permissions changed with the page open: it lists what is left,
/// and closes when nothing is.
pub(crate) fn permissions_changed(app: &mut AppState) {
    if !app.main.global::<State>().get_admin_open() {
        return;
    }
    let open = sections(app.session.permissions);
    let tab = app.main.global::<State>().get_admin_tab();
    let still = |place: &i32| usize::try_from(*place).is_ok_and(|i| SECTIONS[i].0 == tab);
    if open.iter().any(still) {
        app.main
            .global::<AdminState>()
            .set_sections(ModelRc::new(VecModel::from(open)));
    } else {
        close(app);
    }
}

/// Open the panel's page on its first section. Settings gives way: one
/// page at a time.
pub fn open(app: &mut AppState) {
    let listed = sections(app.session.permissions);
    let Some(tab) = listed
        .first()
        .and_then(|place| usize::try_from(*place).ok())
        .map(|place| SECTIONS[place].0)
    else {
        return;
    };
    crate::settingsui::close(app);
    let s = app.main.global::<AdminState>();
    s.set_sections(ModelRc::new(VecModel::from(listed)));
    s.set_notice("".into());
    s.set_perm_names(ModelRc::new(VecModel::from(
        app::PERMISSION_LABELS
            .iter()
            .map(|(_, key)| SharedString::from(t!(*key)))
            .collect::<Vec<_>>(),
    )));
    s.set_role_icons(ModelRc::new(VecModel::from(
        client::permissions::ROLE_ICONS
            .iter()
            .map(|n| SharedString::from(*n))
            .collect::<Vec<_>>(),
    )));
    s.set_role_icon_names(ModelRc::new(VecModel::from(
        ROLE_ICON_KEYS
            .iter()
            .map(|key| SharedString::from(t!(*key)))
            .collect::<Vec<_>>(),
    )));
    s.set_role_color_names(crate::settingsui::color_names());
    // Badges may be gold (DECISIONS.md S18): the *name band* is the
    // permission, a badge's colour is whatever the admin says.
    s.set_role_colors(ModelRc::new(VecModel::from(
        badge_palette()
            .map(|c| slint::Color::from_argb_encoded(0xFF00_0000 | c))
            .collect::<Vec<_>>(),
    )));
    let state = app.main.global::<State>();
    state.set_admin_tab(tab);
    // The narrow page opens on its tab list, as Settings does.
    state.set_admin_section_open(false);
    state.set_admin_open(true);
    refresh(app, tab);
}

/// Close the page (Close, the arrow, Escape, Back; Settings opening),
/// with whatever it was about to ask dropped. Nothing when it is shut.
pub(crate) fn close(app: &mut AppState) {
    if !app.main.global::<State>().get_admin_open() {
        return;
    }
    app.drop_panel_question();
    let state = app.main.global::<State>();
    let s = app.main.global::<AdminState>();
    // The role editor is a page in place of the list: the next open
    // starts on the list, not in an edit left halfway.
    s.set_role_edit_open(false);
    s.set_busy(false);
    // What the server listed goes with the page: it was kept for the
    // rest of the run, past the session and the server it came from. The next open asks again.
    s.set_users(ModelRc::default());
    s.set_restrictions(ModelRc::default());
    s.set_invites(ModelRc::default());
    s.set_blobs(ModelRc::default());
    s.set_audit(ModelRc::default());
    s.set_reports(ModelRc::default());
    app.admin_audit_oldest = None;
    app.admin_audit_ids.clear();
    state.set_admin_open(false);
    // The page held the keyboard (see `settingsui::SettingsSurface::hide`).
    app.main.invoke_focus_composer();
}

/// Wire the panel's callbacks — once, at startup (`app::run`).
pub(crate) fn wire_page(main: &MainWindow) {
    wire(main);
}

fn wire(main: &MainWindow) {
    let logic = main.global::<AdminLogic>();
    logic.on_refresh(|tab| app::with_current(move |app| refresh(app, tab)));
    // A person's Actions button: the app's own menu, at the button.
    logic.on_user_actions(|user_id, online, x, y| {
        app::with_current(move |app| app.open_admin_user_menu(user_id.to_string(), online, x, y));
    });
    logic.on_user_set_role(|user_id, index| {
        app::with_current(move |app| {
            let Some(target) = target_of(&user_id) else {
                return;
            };
            let Some(role) = role_picked(&app.session.admin_role_ids, index) else {
                return;
            };
            app.send_admin(
                AdminCommand::SetRoles {
                    target,
                    roles: vec![role],
                },
                PendingAdmin::Panel(TAB_USERS),
            );
        });
    });
    logic.on_role_select(|id| app::with_current(move |app| role_select(app, id)));
    logic.on_role_new(|| app::with_current(|app| role_select(app, -1)));
    logic.on_role_perm_toggled(|index, on| {
        app::with_current(move |app| {
            if let Some(model) = app
                .main
                .global::<AdminState>()
                .get_perm_on()
                .as_any()
                .downcast_ref::<VecModel<bool>>()
                && let Ok(i) = usize::try_from(index)
                && i < model.row_count()
            {
                model.set_row_data(i, on);
            }
        });
    });
    logic.on_role_save(|| app::with_current(role_save));
    logic.on_role_delete(|id| {
        app::with_current(move |app| {
            if let Ok(role) = u32::try_from(id) {
                let name = app.role_name_of(role);
                app.ask(
                    Confirm::Panel(AdminCommand::DeleteRole { role }, TAB_ROLES),
                    &Question {
                        title: t!("admin-confirm-delete-role", "name" => name.as_str()),
                        body: t!("admin-confirm-delete-role-text"),
                        label: t!("admin-delete"),
                        keep: None,
                        grave: true,
                    },
                );
            }
        });
    });
    logic.on_role_edit_cancel(|| {
        app::with_current(|app| {
            app.main.global::<AdminState>().set_role_edit_open(false);
        });
    });
    // At once: a lifted mute or ban can be set again, and the notice
    // line and the audit say who lifted it. The question guarded
    // nothing (the copy review's dialogs to remove).
    logic.on_restriction_lift(|id| {
        app::with_current(move |app| {
            if let Ok(restriction_id) = u64::try_from(id) {
                app.send_admin(
                    AdminCommand::Lift { restriction_id },
                    PendingAdmin::Panel(TAB_RESTRICTIONS),
                );
            }
        });
    });
    logic.on_invite_revoke(|code| {
        app::with_current(move |app| {
            app.ask(
                Confirm::Panel(
                    AdminCommand::RevokeInvite {
                        code: code.to_string(),
                    },
                    TAB_INVITES,
                ),
                &Question {
                    title: t!("admin-confirm-revoke", "code" => code.as_str()),
                    body: t!("admin-confirm-revoke-text"),
                    label: t!("admin-revoke"),
                    keep: None,
                    grave: false,
                },
            );
        });
    });
    // The main window's dialogs, drawn over the page; closing one hands
    // the keyboard back to it (`focus-composer`).
    logic.on_invite_new(|| app::with_current(AppState::open_invite_dialog));
    logic.on_channel_edit(|id| {
        app::with_current(move |app| {
            if let Ok(id) = u16::try_from(id) {
                app.channel_edit(id);
            }
        });
    });
    logic.on_channel_delete(|id| {
        app::with_current(move |app| {
            if let Ok(id) = u16::try_from(id) {
                app.channel_delete(id);
            }
        });
    });
    logic.on_blob_delete(|hex| {
        app::with_current(move |app| {
            if let Some(blob_id) = app::parse_hex_id(&hex) {
                app.ask(
                    Confirm::Panel(AdminCommand::DeleteBlob { blob_id }, TAB_FILES),
                    &Question {
                        title: t!("admin-confirm-delete-file"),
                        body: t!("admin-confirm-delete-file-text"),
                        label: t!("admin-delete"),
                        keep: None,
                        grave: true,
                    },
                );
            }
        });
    });
    logic.on_report_resolve(|id| {
        app::with_current(move |app| {
            if let Ok(id) = u64::try_from(id) {
                app.send_admin(
                    AdminCommand::ResolveReport { id },
                    PendingAdmin::Panel(TAB_REPORTS),
                );
            }
        });
    });
    logic.on_report_delete_message(|id| {
        app::with_current(move |app| {
            let Some(msg_id) = report_by_id(app, id).and_then(|r| r.msg_id) else {
                return;
            };
            app.ask(
                Confirm::Panel(AdminCommand::DeleteMessage { msg_id }, TAB_REPORTS),
                &Question {
                    title: t!("confirm-delete-message-title"),
                    body: t!("confirm-delete-message-body-admin"),
                    label: t!("confirm-delete-message"),
                    keep: None,
                    grave: false,
                },
            );
        });
    });
    logic.on_report_ban(|id| {
        app::with_current(move |app| {
            let Some(report) = report_by_id(app, id) else {
                return;
            };
            let Some(user) = report.target_user else {
                return;
            };
            let name = report.target_name.clone();
            app.ask_moderation(
                ModAction::Ban,
                &name,
                Whom::Listed {
                    user,
                    tab: TAB_REPORTS,
                },
            );
        });
    });
    logic.on_audit_more(|| {
        app::with_current(|app| {
            let before = app.admin_audit_oldest;
            app.send_admin(
                AdminCommand::AuditLog {
                    before,
                    limit: AUDIT_PAGE,
                },
                PendingAdmin::AuditMore,
            );
        });
    });
    logic.on_close(|| app::with_current(close));
}

/// Ask the server for what `tab` shows. Channels come from what the
/// client already knows; the rest are admin commands.
pub fn refresh(app: &mut AppState, tab: i32) {
    let win = &app.main;
    let s = win.global::<AdminState>();
    s.set_notice("".into());
    match tab {
        TAB_USERS => {
            s.set_busy(true);
            app.send_admin(AdminCommand::ListUsers, PendingAdmin::Panel(tab));
        }
        TAB_ROLES => fill_roles(app),
        TAB_RESTRICTIONS => {
            s.set_busy(true);
            app.send_admin(AdminCommand::ListRestrictions, PendingAdmin::Panel(tab));
        }
        TAB_INVITES => {
            s.set_busy(true);
            app.send_admin(AdminCommand::ListInvites, PendingAdmin::Panel(tab));
        }
        TAB_CHANNELS => fill_channels(app),
        TAB_FILES => {
            s.set_busy(true);
            // Not what the last server had.
            push_storage(app);
            app.send_admin(AdminCommand::ListBlobs, PendingAdmin::Panel(tab));
            // The list does not carry the cap, only the server's stats
            // do: asked for once a session, unless the Server tab was
            // opened first.
            if app.session.storage.cap.is_none()
                && client::permissions::has(app.session.permissions, client::permissions::PANEL)
            {
                app.send_admin(AdminCommand::ServerStats, PendingAdmin::Panel(tab));
            }
        }
        TAB_AUDIT => {
            s.set_busy(true);
            app.admin_audit_oldest = None;
            app.admin_audit_ids.clear();
            app.send_admin(
                AdminCommand::AuditLog {
                    before: None,
                    limit: AUDIT_PAGE,
                },
                PendingAdmin::Panel(tab),
            );
        }
        TAB_SERVER => {
            s.set_busy(true);
            app.send_admin(AdminCommand::ServerStats, PendingAdmin::Panel(tab));
        }
        TAB_REPORTS => {
            s.set_busy(true);
            let resolved = s.get_reports_resolved();
            app.send_admin(
                AdminCommand::ListReports { resolved },
                PendingAdmin::Panel(tab),
            );
        }
        _ => {}
    }
}

/// An outcome the panel asked for.
pub fn take_outcome(app: &mut AppState, tab: i32, outcome: AdminOutcome) {
    let win = &app.main;
    // An answer to a page that closed since is for nobody.
    if !win.global::<State>().get_admin_open() {
        return;
    }
    let s = win.global::<AdminState>();
    // The Files tab's stats come beside its list, which is what it waits
    // for.
    if tab != TAB_FILES || !matches!(outcome, AdminOutcome::Stats(_)) {
        s.set_busy(false);
    }
    match outcome {
        AdminOutcome::Users(users) => {
            // The pickers' options and each person's place in them, from
            // one look at the table.
            let ids = app.role_table_in_rank_order();
            let names: Vec<SharedString> =
                ids.iter().map(|id| app.role_name_of(*id).into()).collect();
            let rows: Vec<AdminUserRow> = users
                .iter()
                .map(|u| AdminUserRow {
                    user_id: app::hex(&u.user_id).into(),
                    name: u.name.as_str().into(),
                    roles: u
                        .roles
                        .iter()
                        .map(|r| app.role_name_of(*r))
                        .collect::<Vec<_>>()
                        .join(", ")
                        .into(),
                    online: u.client_id.is_some(),
                    last_seen: if u.client_id.is_some() {
                        t!("admin-now").into()
                    } else {
                        app::describe_ago(u.last_seen).into()
                    },
                    role_index: top_role_index(&ids, &u.roles),
                    actions_name: t!("admin-actions-for", "name" => u.name.as_str()).into(),
                    role_name: t!("admin-role-of", "name" => u.name.as_str()).into(),
                })
                .collect();
            s.set_role_names(ModelRc::new(VecModel::from(names)));
            s.set_users(ModelRc::new(VecModel::from(rows)));
            app.session.admin_role_ids = ids;
        }
        AdminOutcome::Restrictions(list) => {
            let rows: Vec<AdminRestrictionRow> = list
                .iter()
                .map(|r| AdminRestrictionRow {
                    id: i32::try_from(r.id).unwrap_or(-1),
                    kind: t!(app::restriction_key(r.kind)).into(),
                    who: r
                        .user_name
                        .clone()
                        .or_else(|| r.address.clone())
                        .or_else(|| r.key_hash.map(|k| app::short_id(&k[..8])))
                        .unwrap_or_default()
                        .into(),
                    until: app::describe_until(r.until).into(),
                    note: t!(
                        "admin-restriction-by",
                        "why" => if r.reason.is_empty() { "none" } else { "given" },
                        "reason" => r.reason.as_str(),
                        "by" => r.by.as_str()
                    )
                    .into(),
                    can_lift: client::permissions::has(
                        app.session.permissions,
                        r.kind.permission(),
                    ),
                })
                .collect();
            s.set_restrictions(ModelRc::new(VecModel::from(rows)));
        }
        AdminOutcome::Invites(list) => {
            let rows: Vec<AdminInviteRow> = list
                .iter()
                .map(|i| AdminInviteRow {
                    code: client::invite::display_code(&i.code).into(),
                    role: app.role_name_of(i.grants_role).into(),
                    expiry: app::describe_expiry(i.expires_at).into(),
                    uses: match i.max_uses {
                        Some(n) => format!("{} / {n}", i.uses),
                        None => t!("invite-uses-unlimited"),
                    }
                    .into(),
                    revoked: i.revoked,
                })
                .collect();
            s.set_invites(ModelRc::new(VecModel::from(rows)));
        }
        AdminOutcome::Blobs(list) => {
            let total: u64 = list.iter().map(|b| u64::from(b.size)).sum();
            let rows: Vec<AdminBlobRow> = list
                .iter()
                .map(|b| AdminBlobRow {
                    blob_hex: app::hex(&b.blob_id).into(),
                    name: b.name.as_str().into(),
                    kind: app_core::chat::FileMeta {
                        blob: b.blob_id,
                        name: b.name.clone(),
                        mime: b.mime.clone(),
                        size: b.size,
                    }
                    .kind_text()
                    .into(),
                    size: app_core::chat::human_size(u64::from(b.size)).into(),
                    by: b.created_by.clone().unwrap_or_default().into(),
                    when: app::describe_ago(b.created_at).into(),
                    refs: t!("admin-refs", "count" => b.refs).into(),
                })
                .collect();
            s.set_blobs(ModelRc::new(VecModel::from(rows)));
            app.session.storage.used = Some(total);
            push_storage(app);
        }
        AdminOutcome::Audit(entries) => {
            let more = entries.len() >= usize::from(AUDIT_PAGE);
            let oldest = entries.last().map(|e| e.id);
            let fresh: Vec<AdminAuditRow> = entries
                .iter()
                .map(|e| AdminAuditRow {
                    when: app::format_wall_stamp(e.ts).into(),
                    actor: e
                        .actor
                        .clone()
                        .unwrap_or_else(|| t!("by-the-server"))
                        .into(),
                    action: audit_action_text(&e.action).into(),
                    target: e.target.clone().unwrap_or_default().into(),
                    detail: e.detail.clone().unwrap_or_default().into(),
                })
                .collect();
            if tab == TAB_AUDIT {
                app.admin_audit_ids = entries.iter().map(|e| e.id).collect();
                s.set_audit(ModelRc::new(VecModel::from(fresh)));
            } else {
                app.admin_audit_ids.extend(entries.iter().map(|e| e.id));
                let shown = s.get_audit();
                if let Some(model) = shown.as_any().downcast_ref::<VecModel<AdminAuditRow>>() {
                    for row in fresh {
                        model.push(row);
                    }
                }
            }
            if let Some(id) = oldest {
                app.admin_audit_oldest = Some(id);
            }
            s.set_audit_more(more);
        }
        AdminOutcome::Stats(st) => {
            app.session.storage.cap = Some(st.blob_cap_bytes);
            push_storage(app);
            s.set_stat_version(format!("baucord {}", st.version).into());
            s.set_stat_uptime(app::describe_duration(st.uptime_secs).into());
            s.set_stat_online(st.online.to_string().into());
            s.set_stat_users(st.users.to_string().into());
            s.set_stat_messages(st.messages.to_string().into());
            let used = app_core::chat::human_size(st.blob_bytes);
            let cap_text = app_core::chat::human_size(st.blob_cap_bytes);
            s.set_stat_blobs(
                t!(
                    "admin-blobs-line",
                    "count" => st.blobs,
                    "used" => used.as_str(),
                    "cap" => cap_text.as_str()
                )
                .into(),
            );
            s.set_stat_persistence(
                if st.persistent {
                    t!("admin-persistent-on")
                } else {
                    t!("admin-persistent-off")
                }
                .into(),
            );
            s.set_stat_queue(format!("{} / {}", st.queue_depth, st.queue_capacity).into());
            s.set_stat_dropped(st.dropped_writes.to_string().into());
            s.set_stat_errors(st.write_errors.to_string().into());
        }
        AdminOutcome::Done | AdminOutcome::RoleCreated(_) => {
            // The action landed: the tab shows the new state.
            if tab == TAB_ROLES {
                s.set_role_edit_open(false);
            }
            refresh(app, tab);
        }
        AdminOutcome::Reports(list) => {
            let rows: Vec<AdminReportRow> = list.iter().map(report_row).collect();
            s.set_reports(ModelRc::new(VecModel::from(rows)));
            app.session.safety.admin_reports = list;
        }
        AdminOutcome::Telemetry(_) => {}
    }
}

/// The Files tab's storage line and bar; empty until both halves are
/// known.
fn push_storage(app: &AppState) {
    let s = app.main.global::<AdminState>();
    let (line, level) = app.session.storage.level().map_or_else(
        || (String::new(), 0.0),
        |(used, cap, level)| {
            let used = app_core::chat::human_size(used);
            let cap = app_core::chat::human_size(cap);
            let line = t!("admin-storage", "used" => used.as_str(), "cap" => cap.as_str());
            (line, level)
        },
    );
    s.set_storage_line(line.into());
    s.set_storage_frac(level);
}

/// One report as the Reports tab shows it.
fn report_row(r: &client::protocol::ReportSummary) -> AdminReportRow {
    let what = match (r.msg_id, r.in_dm) {
        (Some(_), false) => t!("admin-reports-what-general"),
        (Some(_), true) => t!("admin-reports-what-dm"),
        (None, _) => t!("admin-reports-what-person"),
    };
    AdminReportRow {
        id: i32::try_from(r.id).unwrap_or(-1),
        when: app::format_wall_stamp(r.ts).into(),
        by: match &r.reporter {
            Some(name) => t!("admin-reports-by", "name" => name.as_str()),
            None => t!("admin-reports-by-gone"),
        }
        .into(),
        target: r.target_name.as_str().into(),
        target_id: r
            .target_user
            .map(|u| app::hex(&u))
            .unwrap_or_default()
            .into(),
        what: what.into(),
        reason: crate::app::reason_label(r.reason).into(),
        excerpt: r.excerpt.as_str().into(),
        note: r.note.as_str().into(),
        resolved: r.resolved,
        // A General message can be deleted from here; a DM is the
        // two people's (the server keeps it, the report quotes it).
        msg_deletable: r.msg_id.is_some() && !r.in_dm && !r.resolved,
    }
}

/// The report behind a row's id, as last fetched.
fn report_by_id(app: &AppState, id: i32) -> Option<&client::protocol::ReportSummary> {
    let id = u64::try_from(id).ok()?;
    app.session.safety.admin_reports.iter().find(|r| r.id == id)
}

/// A refusal the panel asked for.
pub fn take_error(app: &mut AppState, why: &str) {
    let s = app.main.global::<AdminState>();
    s.set_busy(false);
    s.set_notice(t!("chat-admin-refused", "why" => why).into());
    // The Users tab's pickers show the pick at once: a refused role
    // change stayed shown as if done. The tab is asked again.
    let state = app.main.global::<State>();
    let users_shown = state.get_admin_open() && state.get_admin_tab() == TAB_USERS;
    if users_shown {
        refresh(app, TAB_USERS);
    }
}

/// The roles tab is the client's own table.
fn fill_roles(app: &mut AppState) {
    let win = &app.main;
    let holders = |id: client::RoleId| {
        app.session
            .details
            .values()
            .filter(|(_, roles)| roles.contains(&id))
            .count()
    };
    let rows: Vec<AdminRoleRow> = app
        .role_table_in_rank_order()
        .into_iter()
        .filter_map(|id| app.session.roles.get(&id))
        .map(|r| AdminRoleRow {
            id: i32::try_from(r.id).unwrap_or(-1),
            name: r.name.as_str().into(),
            standing: app::describe_standing(r.rank).into(),
            builtin: r.builtin,
            permissions: permission_words(r.permissions).into(),
            holders: t!("admin-people", "count" => holders(r.id)).into(),
            icon: r.icon.as_str().into(),
            color: slint::Color::from_argb_encoded(0xFF00_0000 | r.color),
            has_color: r.color != 0,
        })
        .collect();
    win.global::<AdminState>()
        .set_roles(ModelRc::new(VecModel::from(rows)));
}

/// What a role may do, in words. An admin may do everything, and is said
/// to by the one word.
fn permission_words(bits: u64) -> String {
    if client::permissions::has(bits, client::permissions::ADMIN) {
        return t!("perm-all");
    }
    app::PERMISSION_LABELS
        .iter()
        .filter(|(bit, _)| client::permissions::has(bits, *bit))
        .map(|(_, key)| t!(*key))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The role-badge palette: the name colours plus gold
/// (DECISIONS.md S18). One source for the swatches, the edit form's selection and
/// the value saved — an index into one that isn't an index into the
/// others is how gold came out grey.
fn badge_palette() -> impl Iterator<Item = u32> {
    crate::settingsui::NAME_COLORS
        .iter()
        .copied()
        .chain(std::iter::once(crate::settingsui::GOLD))
}

/// The channels tab is the client's own list.
fn fill_channels(app: &mut AppState) {
    let win = &app.main;
    let rows: Vec<AdminChannelRow> = app
        .session
        .channels
        .iter()
        .filter(|c| Some(c.name.as_str()) != app.lobby_name.as_deref())
        .map(|c| AdminChannelRow {
            id: i32::from(c.id),
            name: c.name.as_str().into(),
            members: t!(
                "admin-people",
                "count" => app
                    .session
                    .users
                    .values()
                    .filter(|u| u.channel_id == c.id)
                    .count()
            )
            .into(),
            owner: if c.owned {
                t!("admin-yours").into()
            } else {
                "".into()
            },
            config_owned: c.from_config,
        })
        .collect();
    win.global::<AdminState>()
        .set_channels(ModelRc::new(VecModel::from(rows)));
}

/// Open the editor on role `id` (-1: a new one).
fn role_select(app: &mut AppState, id: i32) {
    let win = &app.main;
    let s = win.global::<AdminState>();
    let current = u32::try_from(id)
        .ok()
        .and_then(|id| app.session.roles.get(&id));
    let bits = current.map_or(client::permissions::GUEST_PERMISSIONS, |r| r.permissions);
    let on: Vec<bool> = app::PERMISSION_LABELS
        .iter()
        .map(|(bit, _)| client::permissions::has(bits, *bit))
        .collect();
    s.set_role_edit_id(id);
    s.set_role_edit_name(current.map_or("", |r| r.name.as_str()).into());
    s.set_role_edit_icon(current.map_or("", |r| r.icon.as_str()).into());
    let color = current.map_or(0, |r| r.color);
    s.set_role_edit_color(
        badge_palette()
            .position(|c| c == color)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
    );
    s.set_perm_on(ModelRc::new(VecModel::from(on)));
    s.set_role_edit_open(true);
}

fn role_save(app: &mut AppState) {
    let win = &app.main;
    let s = win.global::<AdminState>();
    let name = s.get_role_edit_name().trim().to_string();
    let on = s.get_perm_on();
    let permissions: u64 = app::PERMISSION_LABELS
        .iter()
        .enumerate()
        .filter(|(i, _)| on.row_data(*i).unwrap_or(false))
        .map(|(_, (bit, _))| *bit)
        .fold(0, |acc, bit| acc | bit);
    let icon = s.get_role_edit_icon().to_string();
    let color = usize::try_from(s.get_role_edit_color())
        .ok()
        .and_then(|i| badge_palette().nth(i))
        .unwrap_or(0);
    let id = s.get_role_edit_id();
    let command = match u32::try_from(id) {
        Ok(role) => AdminCommand::EditRole {
            role,
            name: Some(name),
            permissions: Some(permissions),
            icon: Some(icon),
            color: Some(color),
        },
        Err(_) => AdminCommand::CreateRole {
            name,
            permissions,
            icon,
            color,
        },
    };
    app.send_admin(command, PendingAdmin::Panel(TAB_ROLES));
}

/// A pick from a person's Actions menu on the Users tab
/// (`menu::admin_user_menu`): every one of them asks first, in the
/// dialogs the roster's menu asks in.
pub(crate) fn user_action(app: &mut AppState, user_id: &str, action: Action) {
    let Some(user) = app::parse_hex_id(user_id) else {
        return;
    };
    let users = app.main.global::<AdminState>().get_users();
    let name = (0..users.row_count())
        .filter_map(|i| users.row_data(i))
        .find(|u| u.user_id.as_str() == user_id)
        .map(|u| u.name.to_string())
        .unwrap_or_default();
    let n = name.as_str();
    let whom = Whom::Listed {
        user,
        tab: TAB_USERS,
    };
    let target = AdminTarget::User(user);
    match action {
        Action::Disconnect => app.ask_moderation(ModAction::Disconnect, n, whom),
        Action::Kick => app.ask_moderation(ModAction::Kick, n, whom),
        Action::Ban => app.ask_moderation(ModAction::Ban, n, whom),
        Action::Purge => app.ask(
            Confirm::Panel(AdminCommand::PurgeUser { target }, TAB_USERS),
            &Question {
                title: t!("admin-confirm-purge", "name" => n),
                body: t!("admin-confirm-purge-text"),
                label: t!("admin-purge"),
                keep: None,
                grave: true,
            },
        ),
        Action::ResetProfile => app.ask(
            Confirm::Panel(
                AdminCommand::ResetProfile {
                    target,
                    lock: false,
                },
                TAB_USERS,
            ),
            &Question {
                title: t!("admin-confirm-reset-profile", "name" => n),
                body: t!("admin-confirm-reset-profile-text"),
                label: t!("admin-reset-profile"),
                keep: None,
                grave: false,
            },
        ),
        _ => {}
    }
}

/// An audit action as a verb phrase; unknown ones read as stored.
pub(crate) fn audit_action_text(action: &str) -> String {
    let key = match action {
        "user.join" => "admin-act-join",
        "user.kick" => "admin-act-kick",
        "user.disconnect" => "admin-act-disconnect",
        "user.move" => "admin-act-move",
        "user.roles" => "admin-act-roles",
        "user.purge" => "admin-act-purge",
        "restrict" => "admin-act-restrict",
        "restriction.lift" => "admin-act-lift",
        "message.delete" => "admin-act-message-delete",
        "invite.create" => "admin-act-invite-create",
        "invite.revoke" => "admin-act-invite-revoke",
        "key.link" => "admin-act-key-link",
        "key.unlink" => "admin-act-key-unlink",
        "profile.reset" => "admin-act-profile-reset",
        "role.create" => "admin-act-role-create",
        "role.edit" => "admin-act-role-edit",
        "role.delete" => "admin-act-role-delete",
        "channel.create" => "admin-act-channel-create",
        "channel.edit" => "admin-act-channel-edit",
        "channel.delete" => "admin-act-channel-delete",
        "blob.delete" => "admin-act-blob-delete",
        "report.message" => "admin-act-report-message",
        "report.user" => "admin-act-report-user",
        "report.resolve" => "admin-act-report-resolve",
        "user.delete" => "admin-act-user-delete",
        "recording.start" => "admin-act-recording-start",
        "recording.stop" => "admin-act-recording-stop",
        "recording.fail" => "admin-act-recording-fail",
        _ => return action.to_string(),
    };
    t!(key)
}

/// The server's channel list changed (`ChannelListUpdated`). Channel
/// ids are places in that list, so the Channels tab's rows and a
/// delete waiting for its confirmation may now name other channels:
/// the question closes, and the tab is filled again. The rows stayed
/// as they were, a deleted channel's too, and a second Delete or Edit
/// acted on whichever channel had taken the id (the roster's menu
/// closes for the same reason, review 2026-10 P1-8).
pub(crate) fn channels_changed(app: &mut AppState) {
    app.drop_question(|c| matches!(c, Confirm::DeleteChannel { .. }));
    let s = app.main.global::<State>();
    if s.get_admin_open() && s.get_admin_tab() == TAB_CHANNELS {
        fill_channels(app);
    }
}

/// One audit line as it happens (`AuditLine`, 1.5): at the top of the
/// Audit tab when it is open. The "Admin logs" conversation it went
/// to is gone; the tab is the one place for the log.
pub(crate) fn audit_line(app: &mut AppState, entry: &client::protocol::AuditEntry) {
    let s = app.main.global::<State>();
    if !s.get_admin_open() {
        return;
    }
    let a = app.main.global::<AdminState>();
    if s.get_admin_tab() != TAB_AUDIT {
        return;
    }
    let row = AdminAuditRow {
        when: app::format_wall_stamp(entry.ts).into(),
        actor: entry
            .actor
            .clone()
            .unwrap_or_else(|| t!("by-the-server"))
            .into(),
        action: audit_action_text(&entry.action).into(),
        target: entry.target.clone().unwrap_or_default().into(),
        detail: entry.detail.clone().unwrap_or_default().into(),
    };
    let shown = a.get_audit();
    if let Some(model) = shown.as_any().downcast_ref::<VecModel<AdminAuditRow>>() {
        model.insert(0, row);
        app.admin_audit_ids.push_front(entry.id);
        // A tab left open on a busy server grew a row per line for as
        // long as it stayed open: the oldest go, and "load
        // more" brings them back from the new oldest.
        while model.row_count() > AUDIT_LIVE_CAP {
            model.remove(model.row_count() - 1);
            app.admin_audit_ids.pop_back();
            app.admin_audit_oldest = app.admin_audit_ids.back().copied();
            a.set_audit_more(true);
        }
    }
}

/// Rows the Audit tab keeps while lines arrive live.
const AUDIT_LIVE_CAP: usize = 1000;

/// The server's role table changed (`RoleList`): the tab that shows it
/// is filled again. Until the new list of people is here the pickers
/// keep the roles they show, and a pick still means those
/// (`role_picked`).
pub(crate) fn roles_changed(app: &mut AppState) {
    let s = app.main.global::<State>();
    if !s.get_admin_open() {
        return;
    }
    match s.get_admin_tab() {
        TAB_USERS => app.send_admin(AdminCommand::ListUsers, PendingAdmin::Panel(TAB_USERS)),
        TAB_ROLES => fill_roles(app),
        _ => {}
    }
}

/// The role a pick in the Users tab means: `index` into the ones on
/// screen (`shown`), not into the table as it is by now.
fn role_picked(shown: &[client::RoleId], index: i32) -> Option<client::RoleId> {
    usize::try_from(index)
        .ok()
        .and_then(|i| shown.get(i).copied())
}

/// The index, in the rank-ordered table `ids`, of the highest role a
/// user holds; -1 with none (the dropdown's placeholder).
fn top_role_index(ids: &[client::RoleId], roles: &[client::RoleId]) -> i32 {
    ids.iter()
        .rposition(|id| roles.contains(id))
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(-1)
}

fn target_of(user_id: &str) -> Option<AdminTarget> {
    app::parse_hex_id(user_id).map(AdminTarget::User)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moderators_role_opens_what_it_may_use_and_no_more() {
        use client::permissions as p;
        assert_eq!(sections(0), [0; 0]);
        assert_eq!(sections(p::KICK | p::BAN), [0; 0], "nothing to list");
        // Reports, restrictions and files.
        assert_eq!(sections(p::RESTRICT), [1, 3, 6]);
        assert_eq!(sections(p::PANEL), [7, 8]);
        assert_eq!(sections(u64::MAX).len(), SECTIONS.len());
    }

    #[test]
    fn a_role_pick_means_the_roles_on_screen() {
        // Guest, member, admin on screen; meanwhile the member role was
        // deleted, so the table's second is admin.
        let shown = [1, 2, 4];
        assert_eq!(role_picked(&shown, 1), Some(2));
        assert_eq!(role_picked(&shown, 3), None);
        assert_eq!(role_picked(&shown, -1), None);
    }

    #[test]
    fn a_person_shows_as_the_highest_role_they_hold() {
        assert_eq!(top_role_index(&[1, 2, 4], &[1, 2]), 1);
        assert_eq!(top_role_index(&[1, 2, 4], &[]), -1);
    }

    #[test]
    fn the_storage_line_waits_for_the_cap() {
        let mut storage = Storage {
            used: Some(3 << 20),
            cap: None,
        };
        assert!(storage.level().is_none());
        storage.cap = Some(12 << 20);
        assert_eq!(storage.level(), Some((3 << 20, 12 << 20, 0.25)));
    }

    /// The names are matched to the glyphs by place alone.
    #[test]
    fn every_badge_has_its_own_name() {
        for (icon, key) in client::permissions::ROLE_ICONS.iter().zip(ROLE_ICON_KEYS) {
            assert_eq!(key, format!("role-icon-{icon}"));
        }
    }

    /// The panel says what a role may do in words, never by the names the
    /// commands use.
    #[test]
    fn a_role_is_described_in_words() {
        use client::permissions as p;
        i18n::set_locale(Some("en"));
        assert_eq!(
            permission_words(p::JOIN_CHANNELS | p::GOLD_NAME),
            "Join channels, Gold name"
        );
        assert_eq!(permission_words(p::ADMIN_PERMISSIONS), "Everything");
        for (_, key) in app::PERMISSION_LABELS {
            assert_ne!(t!(key), key, "{key} has no words");
        }
    }
}
