//! Pushing rows (system, message, file, command output), pictures and files in and out, edit/delete, GIFs and the preview.
//!
//! A child of `app`: everything private to `AppState` is in reach
//! through `super::*`, so these are the same methods, only filed.

// A child module of `app`: its parent's private items and imports are
// its own, which is the whole point of the file split.
#[allow(clippy::wildcard_imports)]
use super::*;

/// How many chat GIFs play by themselves at once (`cap_gif_autoplay`).
const AUTOPLAY_GIFS: usize = 2;

/// How a picture leaves the send preview ([`picture_route`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PictureRoute {
    /// It does not: we are muted in General's text chat.
    Muted(TextMute),
    /// As a file with a picture inside (spec §7), uploaded on the blob
    /// path and shown as a picture on both ends once it lands.
    File,
    /// The live relay, General's on a memory-mode server, which keeps
    /// no files.
    Relay,
}

/// The way for a picture picked for `conv` (`None` = General). The text
/// mute is General's: it does not reach a direct message.
fn picture_route(
    conv: Option<client::UserId>,
    text_muted: Option<TextMute>,
    server_persistent: bool,
) -> PictureRoute {
    match (conv, text_muted) {
        (None, Some(mute)) => PictureRoute::Muted(mute),
        (Some(_), _) => PictureRoute::File,
        (None, None) if server_persistent => PictureRoute::File,
        (None, None) => PictureRoute::Relay,
    }
}

impl AppState {
    /// Ctrl/Cmd+C over messages picked by dragging across them
    /// (`ChatSelect`, desktop): their text, one message a line, oldest
    /// first; no names, times, file cards or day markers.
    #[cfg(feature = "desktop")]
    pub(super) fn copy_picked_messages(&mut self) {
        let pick = self.main.global::<ChatSelect>();
        let (a, b) = (pick.get_anchor(), pick.get_focus());
        let (Ok(from), Ok(to)) = (usize::try_from(a.min(b)), usize::try_from(a.max(b))) else {
            return;
        };
        // The rows on screen: the conversation's, or General's activity.
        let shown = self.main.global::<State>().get_chat();
        let text: Vec<String> = (from..=to)
            .filter_map(|i| shown.row_data(i))
            .filter(|row| (row.kind == 0 || row.kind == 3) && !row.deleted)
            .map(|row| row.body.to_string())
            .collect();
        if !text.is_empty() {
            crate::clipboard::set_clipboard_text(&text.join("\n"));
        }
    }

    /// Unpick the picked messages (Escape, another conversation).
    pub(super) fn drop_picked_messages(&mut self) {
        let pick = self.main.global::<ChatSelect>();
        pick.set_active(false);
        pick.set_anchor(-1);
        pick.set_focus(-1);
    }

    /// A system line into General, whichever conversation is open,
    /// stamped with the local time: what this session needs to see
    /// where the messages are (a disconnect, a restriction, a refusal).
    /// Who came, went, moved or shared goes to the activity view
    /// instead (`push_activity`).
    pub fn push_chat_system(&mut self, text: &str) {
        let now = u64::try_from(chrono::Local::now().timestamp_millis()).unwrap_or(0);
        let line = format!("{}  {text}", format_wall_time(now));
        self.with_conversation(None, |app| app.push_system_here(&line));
    }

    /// A message into the general chat, whichever conversation is
    /// open: a DM being read must not swallow the room's traffic.
    pub fn push_chat_message(&mut self, meta: &Meta, body: &str, edited: bool) {
        self.with_conversation(None, |app| app.push_message_here(meta, body, edited));
        if !meta.own && !meta.pending {
            self.count_general_unread();
        }
    }

    /// One more line in the server's chat from someone else: unread
    /// unless the chat is on screen — not while a DM holds the pane,
    /// nor while the chat is hidden (1.5: the rail's Chat, Messages).
    fn count_general_unread(&mut self) {
        if self.general_on_screen() {
            return;
        }
        self.session.chat.general_unread += 1;
        self.main.global::<State>().set_general_unread(
            i32::try_from(self.session.chat.general_unread).unwrap_or(i32::MAX),
        );
    }

    /// Into whatever conversation the active fields hold right now —
    /// the DM paths, and pages already routed by `with_conversation`.
    pub(super) fn push_system_here(&mut self, text: &str) {
        let delta = self.history.push_system(text);
        self.sync_history_tail(&delta);
    }

    pub(super) fn push_message_here(&mut self, meta: &Meta, body: &str, edited: bool) {
        self.mark_day(meta.day);
        let delta = self.history.push_message(meta, body, edited);
        self.sync_history_tail(&delta);
    }

    /// A file card into the shown conversation (spec §7).
    pub(super) fn push_file_here(&mut self, meta: &Meta, file: app_core::chat::FileMeta) {
        self.mark_day(meta.day);
        let delta = self.history.push_file(meta, file);
        self.sync_history_tail(&delta);
    }

    /// A command's output, into the conversation it was typed in.
    pub(super) fn push_command_output(&mut self, text: &str) {
        let conv = self.session.command_conv;
        self.with_conversation(conv, |app| app.push_system_here(text));
    }

    /// A file card into General, whichever conversation is shown.
    pub(super) fn push_chat_file(&mut self, meta: &Meta, file: app_core::chat::FileMeta) {
        self.with_conversation(None, |app| app.push_file_here(meta, file));
        if !meta.own {
            self.count_general_unread();
        }
    }

    /// A card that is a picture fetches its bytes on arrival (spec §7:
    /// pictures in DMs ride the blob path) — when it is small enough
    /// to show inline; bigger ones stay a card with Save.
    pub(super) fn want_picture(
        &mut self,
        file: &app_core::chat::FileMeta,
        conv: Option<client::UserId>,
        msg_id: u64,
    ) {
        let inline = file.mime.starts_with("image/")
            && usize::try_from(file.size).is_ok_and(|s| s <= client::MAX_CHAT_IMAGE_BYTES);
        if !inline {
            return;
        }
        let fresh = !self
            .session
            .transfers
            .pending_pictures
            .contains_key(&file.blob);
        self.session
            .transfers
            .pending_pictures
            .entry(file.blob)
            .or_default()
            .push((conv, msg_id));
        if fresh {
            self.network
                .tx
                .send(NetworkControl::FetchBlob { blob_id: file.blob })
                .ok();
        }
    }

    /// Send an image into General with a card that shows it going:
    /// the picture itself, muted, with the ring and a ✕ (the same
    /// look as a file on its way). The server relays `ImageMessage`
    /// back; our own echo replaces the card.
    pub(super) fn send_image_with_card(&mut self, png: Vec<u8>) {
        if self.activity_shown() {
            self.set_general_view(false);
        }
        let client_ref = self.next_client_ref;
        self.next_client_ref = self.next_client_ref.wrapping_add(1).max(1);
        let placeholder = u64::MAX - u64::from(client_ref);
        let now = u64::try_from(chrono::Local::now().timestamp_millis()).unwrap_or(0);
        let meta = Meta {
            id: placeholder,
            ts: format_wall_time(now),
            ts_ms: now,
            day: local_day(now),
            user: self.settings.user.nickname.clone(),
            author: self.session.our_user_id,
            own: true,
            pending: true,
        };
        self.session
            .transfers
            .shown
            .insert((None, placeholder), (1, 0));
        let shown =
            self.with_conversation(None, |app| media::push_image_row(app, &meta, png.clone()));
        if !shown {
            self.session.transfers.shown.remove(&(None, placeholder));
            return;
        }
        self.session.transfers.image_uploads.push_back(placeholder);
        self.network
            .tx
            .send(NetworkControl::SendImage {
                token: placeholder,
                data: png,
            })
            .ok();
    }

    /// Our oldest image on its way came back from the server: its card
    /// goes before the real row is pushed.
    pub(super) fn drop_oldest_image_card(&mut self) {
        if let Some(placeholder) = self.session.transfers.image_uploads.pop_front() {
            self.drop_image_card(placeholder);
        }
    }

    /// The card of our image `placeholder` goes (its picture and player
    /// with it): it came back, or it was cancelled.
    pub(super) fn drop_image_card(&mut self, placeholder: u64) {
        self.session
            .transfers
            .image_uploads
            .retain(|p| *p != placeholder);
        self.session.transfers.shown.remove(&(None, placeholder));
        self.with_conversation(None, |app| {
            let at = app
                .history
                .rows()
                .iter()
                .position(|r| r.message_id() == Some(placeholder));
            if let Some(i) = at
                && let Some(row) = app.chat_model.row_data(i)
            {
                crate::pictures::remove(row.row_id);
                app.gifs.remove(&row.row_id);
            }
            if let Some(delta) = app.history.discard_message(placeholder) {
                app.sync_range(&delta);
            }
        });
    }

    // ── Files (spec §7) ─────────────────────────────────────────────

    /// Announce a file picked for `conv` to the server; the answer
    /// arrives as `UploadDone` (→ `file_uploaded`) or `UploadRejected`.
    pub fn begin_file_upload(
        &mut self,
        conv: Option<client::UserId>,
        name: String,
        mime: String,
        bytes: Vec<u8>,
    ) {
        if conv.is_none() && self.activity_shown() {
            self.set_general_view(false);
        }
        let upload_id = self.next_file_upload_id;
        self.next_file_upload_id = self
            .next_file_upload_id
            .wrapping_add(1)
            .max(FILE_UPLOAD_BASE);
        let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        // The card shows at once, at 0 %, and fills as the bytes go;
        // the same placeholder is confirmed by the post's ack later.
        let client_ref = self.next_client_ref;
        self.next_client_ref = self.next_client_ref.wrapping_add(1).max(1);
        let placeholder = u64::MAX - u64::from(client_ref);
        let now = u64::try_from(chrono::Local::now().timestamp_millis()).unwrap_or(0);
        let meta = Meta {
            id: placeholder,
            ts: format_wall_time(now),
            ts_ms: now,
            day: local_day(now),
            user: self.settings.user.nickname.clone(),
            author: self.session.our_user_id,
            own: true,
            pending: true,
        };
        let file = app_core::chat::FileMeta {
            blob: [0u8; 32],
            name: name.clone(),
            mime: mime.clone(),
            size,
        };
        self.session
            .transfers
            .shown
            .insert((conv, placeholder), (1, 0));
        self.with_conversation(conv, |app| app.push_file_here(&meta, file));
        self.session.transfers.pending_uploads.insert(
            upload_id,
            PendingUpload {
                conv,
                name: name.clone(),
                placeholder,
            },
        );
        self.network
            .tx
            .send(NetworkControl::UploadBlob {
                upload_id,
                name,
                mime,
                data: bytes,
            })
            .ok();
    }

    /// The server has the bytes: post them into the conversation the
    /// file was picked for, under a placeholder row until the ack.
    pub(super) fn file_uploaded(
        &mut self,
        upload_id: u32,
        upload: PendingUpload,
        blob_id: client::protocol::BlobId,
    ) {
        let placeholder = upload.placeholder;
        let client_ref = (u64::MAX - placeholder) as u32;
        // Uploaded: the card knows its blob now (Save works once acked)
        // and the ring goes; the muted look stays until the ack.
        self.session
            .transfers
            .shown
            .remove(&(upload.conv, placeholder));
        self.with_conversation(upload.conv, |app| {
            let at = app
                .history
                .rows()
                .iter()
                .position(|r| r.message_id() == Some(placeholder));
            if let Some(i) = at
                && let Some(existing) = app.history.file_at(i).cloned()
            {
                let file = app_core::chat::FileMeta {
                    blob: blob_id,
                    ..existing
                };
                app.history.set_file(i, file);
                let row = app.chat_row_at(i);
                app.chat_model.set_row_data(i, row);
            }
        });
        self.session
            .transfers
            .pending_files
            .insert(client_ref, (upload.conv, placeholder));
        // A picture: once acked, our own card shows it (no echo comes
        // back on a DM).
        if let Some(png) = self
            .session
            .transfers
            .pending_picture_uploads
            .remove(&upload_id)
        {
            self.session.transfers.picture_acks.insert(client_ref, png);
        }
        if let Some(user) = upload.conv {
            self.note_dm_line(user, &upload.name, true);
            self.rebuild_dms_model();
        }
        let conv = match upload.conv {
            None => client::ConvRef::General,
            Some(user) => client::ConvRef::Dm(user),
        };
        self.network
            .tx
            .send(NetworkControl::Send(ClientMessage::SendFile {
                conv,
                blob_id,
                client_ref,
            }))
            .ok();
    }

    /// A fetched file goes into Downloads, on a thread of its own: the
    /// write of a large one took the UI with it for as long as the
    /// disk did, and on Android it also crossed into Java. [`Self::download_saved`] takes the result back on the
    /// UI thread.
    pub(super) fn save_download(
        &mut self,
        blob_id: [u8; 32],
        name: String,
        conv: Option<client::UserId>,
        msg_id: u64,
        data: Vec<u8>,
    ) {
        let shown_name = name.clone();
        let spawned = std::thread::Builder::new()
            .name("save-download".into())
            .spawn(move || {
                let result = media::save_to_downloads(&name, &data);
                // Gone with the app (it is shutting down): nothing to tell.
                let _ = slint::invoke_from_event_loop(move || {
                    with_current(|app| app.download_saved(blob_id, &name, conv, msg_id, result));
                });
            });
        if let Err(e) = spawned {
            log::warn!("saving {shown_name}: no thread: {e}");
            self.show_error(&t!("file-save-error", "name" => shown_name.as_str()));
        }
    }

    /// The file is in Downloads, or could not be written.
    pub(super) fn download_saved(
        &mut self,
        blob_id: [u8; 32],
        name: &str,
        conv: Option<client::UserId>,
        msg_id: u64,
        result: Result<crate::host::Saved, String>,
    ) {
        match result {
            Ok(saved) => {
                // The card turns into Open (a check, a re-download
                // beside it); a toast says where.
                let line = t!("file-saved", "path" => saved.shown.as_str());
                self.downloaded.insert(blob_id, saved.target);
                self.set_transfer(conv, msg_id, None);
                self.show_toast(ToastKind::Success, &line);
            }
            Err(e) => {
                log::warn!("saving {name}: {e}");
                self.show_error(&t!("file-save-error", "name" => name));
            }
        }
    }

    /// Show, move or clear a card's transfer ring: the state lives in
    /// `transfers` (rows are rebuilt at will) and the row is rebuilt
    /// from it.
    pub(super) fn set_transfer(
        &mut self,
        conv: Option<client::UserId>,
        msg_id: u64,
        state: Option<(i32, i32)>,
    ) {
        match state {
            Some(state) => {
                self.session.transfers.shown.insert((conv, msg_id), state);
            }
            None => {
                self.session.transfers.shown.remove(&(conv, msg_id));
            }
        }
        self.with_conversation(conv, |app| {
            if let Some(i) = app
                .history
                .rows()
                .iter()
                .position(|r| r.message_id() == Some(msg_id))
            {
                let row = app.chat_row_at(i);
                app.chat_model.set_row_data(i, row);
            }
        });
    }

    /// A saved card's Open: the file, with what the system uses for it.
    /// Gone from disk since → the card goes back to Save.
    pub(super) fn file_open(&mut self, row_id: i32) {
        let Some(index) = (0..self.chat_model.row_count()).find(|&i| {
            self.chat_model
                .row_data(i)
                .is_some_and(|r| r.row_id == row_id)
        }) else {
            return;
        };
        let Some(blob) = self.history.file_at(index).map(|f| f.blob) else {
            return;
        };
        let Some(path) = self.downloaded.get(&blob).cloned() else {
            return;
        };
        if !crate::host::target_exists(&path) {
            self.downloaded.remove(&blob);
            let row = self.chat_row_at(index);
            self.chat_model.set_row_data(index, row);
            self.show_toast(ToastKind::Warning, &t!("file-gone"));
            return;
        }
        // A program, a script or a shortcut is shown in its folder, not
        // run on one click: what to do with it is
        // then the person's own act, with the system's warning.
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let target = if cfg!(feature = "desktop") && app_core::files::is_runnable_name(&name) {
            self.show_toast(
                ToastKind::Info,
                &t!("file-shown-in-folder", "name" => name.as_str()),
            );
            path.parent()
                .map_or_else(|| path.clone(), std::path::Path::to_path_buf)
        } else {
            path
        };
        if let Err(e) = crate::host::open_target(&target) {
            log::warn!("opening {name}: {e}");
            self.show_error(&t!("file-open-error"));
        }
    }

    /// Stop a card's transfer: an upload's stream is reset and the
    /// pending card goes; a download's partial is dropped and the ring
    /// clears.
    pub(super) fn file_cancel(&mut self, row_id: i32) {
        let Some(index) = (0..self.chat_model.row_count()).find(|&i| {
            self.chat_model
                .row_data(i)
                .is_some_and(|r| r.row_id == row_id)
        }) else {
            return;
        };
        let Some(msg_id) = self.history.rows()[index].message_id() else {
            return;
        };
        let conv = self.session.chat.active_dm;
        match self
            .session
            .transfers
            .shown
            .get(&(conv, msg_id))
            .map(|t| t.0)
        {
            Some(1) if self.session.transfers.image_uploads.contains(&msg_id) => {
                self.network
                    .tx
                    .send(NetworkControl::CancelImage { token: msg_id })
                    .ok();
                self.drop_image_card(msg_id);
            }
            Some(1) => {
                if let Some((upload_id, _)) = self
                    .session
                    .transfers
                    .pending_uploads
                    .iter()
                    .find(|(_, u)| u.placeholder == msg_id)
                    .map(|(id, u)| (*id, u.conv))
                {
                    self.session.transfers.pending_uploads.remove(&upload_id);
                    self.session.transfers.shown.remove(&(conv, msg_id));
                    self.network
                        .tx
                        .send(NetworkControl::CancelUpload { upload_id })
                        .ok();
                    if let Some(delta) = self.history.discard_message(msg_id) {
                        self.sync_range(&delta);
                    }
                }
            }
            Some(2) => {
                let blob = self
                    .session
                    .transfers
                    .pending_downloads
                    .iter()
                    .find(|(_, d)| d.msg_id == msg_id && d.conv == conv)
                    .map(|(b, _)| *b);
                if let Some(blob) = blob {
                    self.session.transfers.pending_downloads.remove(&blob);
                    // A recording comes down streamed, to a file: its
                    // own cancel, which also frees Save. Clearing
                    // the ring alone let it run to the end.
                    let control = if self.session.live.downloads.remove(&blob).is_some() {
                        NetworkControl::CancelDownload { blob_id: blob }
                    } else {
                        NetworkControl::CancelFetch { blob_id: blob }
                    };
                    self.network.tx.send(control).ok();
                }
                self.set_transfer(conv, msg_id, None);
            }
            _ => {}
        }
    }

    /// A card's Save: fetch the blob; `Blob` writes it to Downloads.
    pub(super) fn file_save(&mut self, row_id: i32) {
        let Some(index) = (0..self.chat_model.row_count()).find(|&i| {
            self.chat_model
                .row_data(i)
                .is_some_and(|r| r.row_id == row_id)
        }) else {
            return;
        };
        let Some(file) = self.history.file_at(index).cloned() else {
            return;
        };
        let Some(msg_id) = self.history.rows()[index].message_id() else {
            return;
        };
        if self
            .session
            .transfers
            .pending_downloads
            .contains_key(&file.blob)
        {
            return;
        }
        let conv = self.session.chat.active_dm;
        // A recording goes to disk as it comes (1.5).
        if self.is_recording(&file.blob) {
            self.save_recording(file.blob, conv, msg_id);
            return;
        }
        self.session.transfers.pending_downloads.insert(
            file.blob,
            PendingDownload {
                name: file.name.clone(),
                conv,
                msg_id,
            },
        );
        self.set_transfer(conv, msg_id, Some((2, 0)));
        self.network
            .tx
            .send(NetworkControl::FetchBlob { blob_id: file.blob })
            .ok();
    }

    /// A divider before the next message when its day differs from
    /// the last one shown.
    pub fn mark_day(&mut self, day: i64) {
        if self.history.last_day() != Some(day) {
            let delta = self.history.push_day_marker(&day_label(day), day);
            self.sync_history_tail(&delta);
        }
    }

    /// Mirror `inserted` rows put at the front of the history.
    pub(super) fn sync_prepend(&mut self, inserted: usize) {
        for i in 0..inserted {
            let row = self.chat_row_at(i);
            self.chat_model.insert(i, row);
        }
        self.move_ring(&app_core::chat::RangeDelta {
            start: 0,
            removed: 0,
            inserted,
        });
        self.refresh_grouping(inserted);
    }

    /// Ask the server for the page before the oldest message shown.
    pub(super) fn load_earlier(&mut self, limit: u16) {
        // Recordings, in a list of their own: not the DM store's.
        if self.session.chat.active_dm == Some(SERVER_CONV_KEY) {
            self.load_older_recordings();
            return;
        }
        if self.session.chat.history_page_pending.is_some() {
            return;
        }
        // As far back as the list keeps.
        if !self.history.room_for_page(limit) {
            self.push_system_here(&t!("chat-earlier-limit"));
            return;
        }
        self.session.chat.history_page_pending = Some(self.session.chat.active_dm);
        self.main.global::<State>().set_history_loading(true);
        self.network
            .tx
            .send(NetworkControl::Send(ClientMessage::FetchHistory {
                conv: self
                    .session
                    .chat
                    .active_dm
                    .map_or(client::ConvRef::General, client::ConvRef::Dm),
                before: self.session.oldest_history_id,
                limit,
            }))
            .ok();
    }

    /// "Edit message" on one of ours: the composer starts from its
    /// full text; the draft that was there comes back on cancel.
    pub(super) fn row_edit(&mut self, msg_id: u64) {
        let Some(text) = self.session.chat.own_texts.get(&msg_id).cloned() else {
            return;
        };
        let s = self.main.global::<State>();
        let previous_draft = if self.session.chat.editing.is_some() {
            // Switching from one edit to another keeps the first
            // draft, not the half-edited text.
            self.session
                .chat
                .editing
                .take()
                .map(|e| e.previous_draft)
                .unwrap_or_default()
        } else {
            s.get_draft().to_string()
        };
        self.session.chat.editing = Some(Editing {
            msg_id,
            previous_draft,
        });
        s.set_draft(text.into());
        s.set_editing(true);
        self.main.invoke_focus_composer();
    }

    /// Up in an empty composer: our newest message in the conversation
    /// shown, if it can be edited. A direct message cannot, nor what is
    /// not acknowledged yet, nor a picture or a file.
    pub(super) fn edit_last(&mut self) {
        if self.session.chat.active_dm.is_some() || self.activity_shown() {
            return;
        }
        let texts = &self.session.chat.own_texts;
        if let Some(id) = self
            .history
            .newest_own_text()
            .filter(|id| texts.contains_key(id))
        {
            self.row_edit(id);
        }
    }

    pub(super) fn edit_cancel(&mut self) {
        let s = self.main.global::<State>();
        if let Some(edit) = self.session.chat.editing.take() {
            s.set_draft(edit.previous_draft.into());
        }
        s.set_editing(false);
        self.main.invoke_focus_composer();
    }

    /// "Delete message": ours through the author path, anyone's
    /// through the admin path when we hold `RESTRICT`; both confirm
    /// first.
    pub(super) fn row_delete(&mut self, msg_id: u64) {
        // Anything with a `meta` is ours to delete when we wrote it:
        // text, code, a picture, a file. Only someone else's needs
        // the permission.
        let own = self.history.rows().iter().any(|r| match r {
            app_core::chat::ChatItem::Message { meta, .. }
            | app_core::chat::ChatItem::Code { meta, .. }
            | app_core::chat::ChatItem::Image { meta, .. }
            | app_core::chat::ChatItem::File { meta, .. } => meta.id == msg_id && meta.own,
            _ => false,
        });
        let by_admin = !own;
        if by_admin
            && !client::permissions::has(
                self.session.permissions,
                client::permissions::DELETE_MESSAGES,
            )
        {
            return;
        }
        self.ask(
            Confirm::DeleteMessage { msg_id, by_admin },
            &Question {
                title: t!("confirm-delete-message-title"),
                body: t!(if by_admin {
                    "confirm-delete-message-body-admin"
                } else {
                    "confirm-delete-message-body"
                }),
                label: t!("confirm-delete-message"),
                keep: None,
                grave: false,
            },
        );
    }

    /// Clear chat: at once with a pointer, which aims; after a question
    /// on a touch host.
    pub(super) fn ask_clear_chat(&mut self) {
        if !self.main.global::<State>().get_touch_host() {
            self.clear_chat();
            return;
        }
        self.ask(
            Confirm::ClearChat,
            &Question {
                title: t!("confirm-clear-chat-title"),
                body: t!("confirm-clear-chat-body"),
                label: t!("chat-clear"),
                keep: None,
                grave: false,
            },
        );
    }

    /// Ask before `then` is done: the one opener of the one question
    /// dialog, for the chat, the roster, Settings and the admin panel.
    pub(crate) fn ask(&mut self, then: Confirm, question: &Question) {
        self.session.chat.pending_confirm = Some(then);
        let s = self.main.global::<State>();
        s.set_confirm_title(question.title.as_str().into());
        s.set_confirm_body(question.body.as_str().into());
        s.set_confirm_label(question.label.as_str().into());
        // Always set: an empty one is "Cancel", not the last question's.
        s.set_confirm_cancel(question.keep.as_deref().unwrap_or_default().into());
        s.set_confirm_grave(question.grave);
        s.set_confirm_open(true);
    }

    /// The admin panel is closing: what it asked goes with it.
    pub(crate) fn drop_panel_question(&mut self) {
        self.drop_question(|c| matches!(c, Confirm::Panel(..)));
        let listed = |m: &Moderation| matches!(m.whom, Whom::Listed { .. });
        if self.session.moderation.as_ref().is_some_and(listed) {
            self.cancel_moderation();
        }
    }

    /// The question open now is about something `stale` says is gone:
    /// it closes, unanswered.
    pub(crate) fn drop_question(&mut self, stale: impl FnOnce(&Confirm) -> bool) {
        if self
            .session
            .chat
            .pending_confirm
            .as_ref()
            .is_some_and(stale)
        {
            self.confirm_cancel();
        }
    }

    pub(super) fn confirm_accept(&mut self) {
        let s = self.main.global::<State>();
        s.set_confirm_open(false);
        match self.session.chat.pending_confirm.take() {
            Some(Confirm::ClearChat) => self.clear_chat(),
            Some(Confirm::ResetSettings) => crate::settingsui::reset(self),
            Some(Confirm::Panel(command, tab)) => {
                self.send_admin(command, PendingAdmin::Panel(tab));
            }
            Some(Confirm::StopRecording { channel_id }) => self.stop_recording(channel_id),
            Some(Confirm::RemoveRecording { blob }) => self.remove_recording(blob),
            Some(Confirm::DeleteMessage { msg_id, by_admin }) => {
                if by_admin {
                    self.send_admin(AdminCommand::DeleteMessage { msg_id }, PendingAdmin::Show);
                } else {
                    self.network
                        .tx
                        .send(NetworkControl::Send(ClientMessage::DeleteMessage {
                            msg_id,
                        }))
                        .ok();
                    self.session.chat.pending_delete = Some(msg_id);
                    Self::arm_apply_timeout(msg_id, true);
                }
            }
            Some(Confirm::DeleteChannel { channel_id }) => {
                self.network
                    .tx
                    .send(NetworkControl::Send(ClientMessage::DeleteChannel {
                        channel_id,
                    }))
                    .ok();
            }
            None => {}
        }
        self.main.invoke_focus_composer();
    }

    pub(super) fn confirm_cancel(&mut self) {
        self.session.chat.pending_confirm = None;
        self.main.global::<State>().set_confirm_open(false);
        self.main.invoke_focus_composer();
    }

    /// The server answers an edit or a deletion only by echoing it;
    /// when it refuses (the message left its ring) it says nothing.
    /// After three seconds without the echo, say so here.
    pub(super) fn arm_apply_timeout(msg_id: u64, delete: bool) {
        slint::Timer::single_shot(Duration::from_secs(3), move || {
            with_current(|app| {
                let still = if delete {
                    app.session
                        .chat
                        .pending_delete
                        .take_if(|id| *id == msg_id)
                        .is_some()
                } else {
                    app.session
                        .chat
                        .pending_edit
                        .take_if(|id| *id == msg_id)
                        .is_some()
                };
                if still {
                    app.show_toast(
                        ToastKind::Warning,
                        &t!(if delete {
                            "chat-delete-not-applied"
                        } else {
                            "chat-edit-not-applied"
                        }),
                    );
                }
            });
        });
    }

    /// Forget every in-flight chat interaction (a fresh session, or
    /// none): edits, confirms, paging.
    pub(super) fn reset_chat_flow(&mut self) {
        // The activity belongs to one session: nothing of it survives
        // a connect or a disconnect.
        self.clear_activity();
        self.session.chat = ChatFlow::default();
        self.dms_model.set_vec(Vec::new());
        let s = self.main.global::<State>();
        s.set_general_unread(0);
        s.set_chat_new_count(0);
        s.set_active_dm(-1);
        s.set_conv_name("".into());
        s.set_chat_ring(-1);
        s.set_dm_unread_total(0);
        let s = self.main.global::<State>();
        s.set_editing(false);
        s.set_confirm_open(false);
        s.set_channel_dialog_open(false);
        s.set_history_more(false);
        s.set_history_loading(false);
    }

    /// Media-row plumbing lives in `media.rs`; these expose the model
    /// internals it needs.
    pub fn chat_model(&self) -> &Rc<VecModel<ChatRow>> {
        &self.chat_model
    }

    pub fn history_mut(&mut self) -> &mut ChatHistory {
        &mut self.history
    }

    pub fn gifs_mut(&mut self) -> &mut HashMap<i32, GifPlayer> {
        &mut self.gifs
    }

    pub fn set_pending_preview(&mut self, conv: Option<client::UserId>, bytes: Vec<u8>) {
        self.pending_preview = Some(PendingPreview { conv, bytes });
    }

    /// The preview's Send: the picture goes to the conversation it was
    /// picked for.
    pub(super) fn preview_send(&mut self) {
        let pending = self.pending_preview.take();
        self.preview_cancel();
        let Some(PendingPreview { conv, bytes }) = pending else {
            return;
        };
        match picture_route(
            conv,
            self.session.text_muted,
            self.session.server_persistent,
        ) {
            PictureRoute::Muted(TextMute { until }) => {
                // The server would drop it; say so here instead.
                let kind = client::RestrictionKind::GeneralText;
                self.show_toast(ToastKind::Warning, &restricted_line(kind, until, ""));
            }
            PictureRoute::File => {
                // What is sent shows where it went: after a connection
                // lost while the picture was being picked, General is
                // open instead.
                if let Some(user) = conv
                    && conv != self.session.chat.active_dm
                {
                    let name = self.dm_name(&user);
                    self.open_dm(user, &name);
                }
                self.session
                    .transfers
                    .pending_picture_uploads
                    .insert(self.next_file_upload_id, bytes.clone());
                // Named and typed for what it is: a GIF went as
                // `picture.png`, and was refused as the wrong type.
                let name = format!("picture.{}", app_core::images::extension_for(&bytes));
                let mime = app_core::images::mime_for(&bytes).to_string();
                self.begin_file_upload(conv, name, mime, bytes);
            }
            PictureRoute::Relay => self.send_image_with_card(bytes),
        }
    }

    /// The preview's way out, and the keyboard back to where it was.
    pub(super) fn preview_cancel(&mut self) {
        self.close_preview();
        self.main.invoke_focus_composer();
    }

    /// Close the send preview, sending nothing, and let go of its
    /// full-resolution texture: a property keeps its last image, and a
    /// 4K screenshot previewed once is 32 MB that would otherwise stay
    /// until the next one.
    pub fn close_preview(&mut self) {
        self.pending_preview = None;
        self.preview_gif = None;
        let s = self.main.global::<State>();
        s.set_preview_open(false);
        s.set_preview_image(slint::Image::default());
    }

    /// A picture the pane asked for is decoded (`pictures.rs`): its
    /// row asks again. Only the conversation shown asks for pictures;
    /// one decoded for a conversation since parked waits in the store
    /// until that conversation is shown, and its rows are built anew.
    pub(crate) fn picture_ready(&mut self, row_id: i32) {
        let model = &self.chat_model;
        // Pictures on screen are mostly the newest rows.
        for i in (0..model.row_count()).rev() {
            if let Some(mut row) = model.row_data(i)
                && row.row_id == row_id
            {
                row.image_rev = row.image_rev.wrapping_add(1);
                model.set_row_data(i, row);
                return;
            }
        }
    }

    pub(super) fn gif_hover(&mut self, row_id: i32, entering: bool) {
        let needs_ticker = self
            .gifs
            .get_mut(&row_id)
            .is_some_and(|player| player.hover(entering));
        if needs_ticker {
            self.ensure_gif_ticker();
        }
    }

    /// Stop every chat-row GIF and the in-window preview overlay,
    /// restoring row previews and releasing frame streams. Called when
    /// the main window hides to the tray (there is nothing to animate)
    /// and from the hidden-window guard in
    /// [`gif_tick`](Self::gif_tick).
    pub fn freeze_chat_gifs(&mut self) {
        let mut restores: Vec<(i32, slint::Image)> = Vec::new();
        for (&row_id, player) in &mut self.gifs {
            if let Some(first) = player.force_freeze() {
                restores.push((row_id, first));
            }
        }
        for (row_id, image) in restores {
            for i in 0..self.chat_model.row_count() {
                if let Some(mut row) = self.chat_model.row_data(i)
                    && row.row_id == row_id
                {
                    row.image = image;
                    self.chat_model.set_row_data(i, row);
                    break;
                }
            }
        }
        self.preview_gif = None;
    }

    /// Wipe the local chat: history, rows, image bytes, GIF players,
    /// textures. Purely local — everyone clears their own scrollback
    /// (people were reconnecting just to get an empty chat). Also the
    /// bluntest memory-release lever the user has.
    pub fn clear_chat(&mut self) {
        // The view shown is the one cleared: General's activity too.
        if self.activity_shown() {
            self.activity_model.set_vec(Vec::new());
            return;
        }
        // This conversation's pictures and players: the parked ones
        // keep theirs (all of them went before, and a DM's pictures
        // could no longer be opened or saved after General was
        // cleared).
        let pictures: Vec<i32> = self
            .chat_model
            .iter()
            .filter(|row| row.kind == 2)
            .map(|row| row.row_id)
            .collect();
        self.history_mut().clear();
        self.chat_model.set_vec(Vec::new());
        for row_id in pictures {
            crate::pictures::remove(row_id);
            self.gifs.remove(&row_id);
        }
        self.gif_ticker.stop();
        self.resume_gifs();
    }

    /// At most [`AUTOPLAY_GIFS`] chat GIFs autoplay at once, the newest
    /// in chat order; older ones go back to their first frame (a hover
    /// still plays them). A history page used to start every GIF in it
    /// at the same moment, each one a decode per tick on the UI thread. Call after a player started autoplaying.
    pub fn cap_gif_autoplay(&mut self) {
        let autoplaying = self.gifs.values().filter(|p| p.autoplaying()).count();
        let mut excess = autoplaying.saturating_sub(AUTOPLAY_GIFS);
        for i in 0..self.chat_model.row_count() {
            if excess == 0 {
                break;
            }
            let Some(mut row) = self.chat_model.row_data(i) else {
                continue;
            };
            let Some(player) = self.gifs.get_mut(&row.row_id) else {
                continue;
            };
            if !player.autoplaying() {
                continue;
            }
            if let Some(first) = player.force_freeze() {
                row.image = first;
                self.chat_model.set_row_data(i, row);
            }
            excess -= 1;
        }
    }

    /// The window is back on screen: restart the ticker `gif_tick`
    /// stopped, if anything was playing.
    pub(super) fn resume_gifs(&mut self) {
        let animating = self.gallery_gif.is_some()
            || self.preview_gif.is_some()
            || self.gifs.values().any(GifPlayer::playing);
        if animating {
            self.ensure_gif_ticker();
        }
    }

    /// Start the animation ticker if it isn't already running: a
    /// single shot, set again by each tick for the next frame due.
    pub fn ensure_gif_ticker(&mut self) {
        if self.gif_ticker.running() {
            return;
        }
        self.gif_last_tick = None;
        self.arm_gif_ticker(Duration::from_millis(16));
    }

    fn arm_gif_ticker(&mut self, after: Duration) {
        self.gif_ticker
            .start(slint::TimerMode::SingleShot, after, move || {
                with_current(AppState::gif_tick);
            });
    }

    /// One animation tick: advance every playing chat GIF and the
    /// overlay GIF by the time since the last tick, then set the ticker
    /// for the next frame due — none when nothing plays. It used to fire
    /// every 33 ms whatever the GIFs asked for.
    pub(super) fn gif_tick(&mut self) {
        use crate::media::GifStep;

        // The gallery's and the send preview's player: the next frame
        // to show, if one is due. A stream that ended for good hands
        // back its first frame and stops.
        fn step_overlay(slot: &mut Option<GifPlayer>, dt_ms: f64) -> Option<slint::Image> {
            let player = slot.as_mut()?;
            match player.step(dt_ms) {
                GifStep::Idle => None,
                GifStep::Blit(pixels) => Some(slint::Image::from_rgba8(pixels)),
                GifStep::Freeze { first } => {
                    *slot = None;
                    Some(first)
                }
            }
        }

        // Nothing of ours is on screen — a phone app in the background,
        // the window in the tray, minimized or covered (the gallery
        // and the preview are overlays of the main window, not windows
        // of their own): stop ticking, every frame would be a decode
        // and a redraw nobody sees. `resume_gifs` restarts the ticker
        // when the window is back, and the players carry on from where
        // they were. It kept running minimized, and in the tray for as
        // long as the gallery had a GIF open.
        if !window_on_screen(&self.main) {
            self.gif_ticker.stop();
            return;
        }
        let now = Instant::now();
        let dt_ms = self
            .gif_last_tick
            .map_or(16.0, |last| now.duration_since(last).as_secs_f64() * 1000.0);
        self.gif_last_tick = Some(now);
        // The chat's rows are under a page (Settings, the admin panel,
        // a stream): their GIFs wait, as when the window is hidden.
        let rows_shown = self.main_on_screen();

        let mut blits: Vec<(i32, slint::Image)> = Vec::new();
        if rows_shown {
            for (&row_id, player) in &mut self.gifs {
                match player.step(dt_ms) {
                    GifStep::Idle => {}
                    GifStep::Blit(pixels) => {
                        blits.push((row_id, slint::Image::from_rgba8(pixels)));
                    }
                    GifStep::Freeze { first } => blits.push((row_id, first)),
                }
            }
        }
        for (row_id, image) in blits {
            // The GIFs that play are near the bottom: look from there.
            for i in (0..self.chat_model.row_count()).rev() {
                if let Some(mut row) = self.chat_model.row_data(i)
                    && row.row_id == row_id
                {
                    row.image = image;
                    self.chat_model.set_row_data(i, row);
                    break;
                }
            }
        }

        if let Some(img) = step_overlay(&mut self.gallery_gif, dt_ms) {
            self.main.global::<State>().set_viewer_image(img);
        }
        if let Some(img) = step_overlay(&mut self.preview_gif, dt_ms) {
            self.main.global::<State>().set_preview_image(img);
        }

        let rows = self.gifs.values().filter(|_| rows_shown);
        let next = rows
            .chain(self.gallery_gif.iter())
            .chain(self.preview_gif.iter())
            .filter_map(GifPlayer::due_in_ms)
            .reduce(f64::min);
        match next {
            Some(ms) => self.arm_gif_ticker(Duration::from_millis(ms.clamp(16.0, 1000.0) as u64)),
            None => self.gif_ticker.stop(),
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  ROSTER / STATUS
    // ════════════════════════════════════════════════════════════════

    /// A message in the general chat has a new text.
    pub(super) fn on_message_edited(&mut self, msg_id: u64, text: &str) {
        if self.session.chat.pending_edit == Some(msg_id) {
            self.session.chat.pending_edit = None;
        }
        // A blocked person's message: not shown, not narrated.
        if self.session.safety.hidden_messages.contains(&msg_id) {
            return;
        }
        if let Some(own) = self.session.chat.own_texts.get_mut(&msg_id) {
            text.clone_into(own);
        }
        let text = app_core::emoji::for_display(text);
        // In place when the message is on screen; a notice
        // when it scrolled out of the window (or predates it).
        let edited =
            self.with_conversation(None, |app| match app.history.edit_message(msg_id, &text) {
                Some(delta) => {
                    app.sync_range(&delta);
                    true
                }
                None => false,
            });
        if !edited {
            self.push_chat_system(&t!(
                "chat-message-edited",
                "text" => text.as_str()
            ));
        }
    }

    /// A message is gone from the general chat.
    pub(super) fn on_message_deleted(&mut self, msg_id: u64) {
        if self.session.chat.pending_delete == Some(msg_id) {
            self.session.chat.pending_delete = None;
        }
        if self.session.safety.hidden_messages.remove(&msg_id) {
            return;
        }
        self.session.chat.own_texts.remove(&msg_id);
        if self
            .session
            .chat
            .editing
            .as_ref()
            .is_some_and(|e| e.msg_id == msg_id)
        {
            self.edit_cancel();
        }
        // Off screen (scrolled out, or never shown): nothing to
        // say — an account's deletion takes up to 200 at once.
        self.with_conversation(None, |app| {
            if let Some(delta) = app.history.delete_message(msg_id) {
                app.sync_range(&delta);
            }
        });
    }

    /// The server has the bytes we announced, just sent or from before:
    /// the message or the profile that waited for them can name them.
    pub(super) fn on_upload_done(&mut self, upload_id: u32, blob_id: client::protocol::BlobId) {
        if let Some(upload) = self.session.transfers.pending_uploads.remove(&upload_id) {
            self.file_uploaded(upload_id, upload, blob_id);
        } else if upload_id == AVATAR_UPLOAD_ID {
            // The picture is on the server: now the profile
            // can point at it.
            self.session.own_avatar_blob = Some(blob_id);
            self.avatar_images
                .entry(blob_id)
                .or_insert_with(|| self.own_avatar.clone().unwrap_or_default());
            self.send_own_profile();
        }
    }

    /// The server refused an upload: its card goes, and we say why.
    pub(super) fn on_upload_rejected(
        &mut self,
        upload_id: u32,
        reason: client::protocol::UploadRejectReason,
    ) {
        if let Some(upload) = self.session.transfers.pending_uploads.remove(&upload_id) {
            self.session
                .transfers
                .pending_picture_uploads
                .remove(&upload_id);
            self.session
                .transfers
                .shown
                .remove(&(upload.conv, upload.placeholder));
            self.with_conversation(upload.conv, |app| {
                if let Some(delta) = app.history.discard_message(upload.placeholder) {
                    app.sync_range(&delta);
                }
            });
            let why = describe_upload_deny(reason, false);
            let line = t!(
                "file-upload-failed",
                "name" => upload.name.as_str(),
                "why" => why.as_str()
            );
            self.show_toast(ToastKind::Warning, &line);
        } else if upload_id == AVATAR_UPLOAD_ID {
            let why = describe_upload_deny(reason, true);
            self.show_toast(
                ToastKind::Warning,
                &t!("profile-avatar-refused", "why" => why.as_str()),
            );
            // The rest of the look still goes out.
            self.session.own_avatar_blob = None;
            self.send_own_profile();
        }
    }

    /// The server has no such file any more.
    pub(super) fn on_blob_missing(&mut self, blob_id: client::protocol::BlobId) {
        self.session.transfers.pending_pictures.remove(&blob_id);
        if let Some(PendingDownload { name, conv, msg_id }) =
            self.session.transfers.pending_downloads.remove(&blob_id)
        {
            self.set_transfer(conv, msg_id, None);
            self.show_toast(
                ToastKind::Warning,
                &t!("file-download-failed", "name" => name.as_str()),
            );
        } else {
            self.session.avatar_fetches.remove(&blob_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUTED: Option<TextMute> = Some(TextMute { until: None });
    const ANA: Option<client::UserId> = Some([7; 32]);

    #[test]
    fn the_general_mute_stops_a_picture_for_general_only() {
        assert_eq!(
            picture_route(None, MUTED, true),
            PictureRoute::Muted(TextMute { until: None })
        );
        assert_eq!(picture_route(ANA, MUTED, true), PictureRoute::File);
    }

    #[test]
    fn only_general_on_a_memory_mode_server_takes_the_live_relay() {
        assert_eq!(picture_route(None, None, false), PictureRoute::Relay);
        assert_eq!(picture_route(None, None, true), PictureRoute::File);
        assert_eq!(picture_route(ANA, None, false), PictureRoute::File);
    }
}
