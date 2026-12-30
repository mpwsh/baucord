# ── Connect ───────────────────────────────────────────────────────────────
app-tagline = We have discord at home
nickname = Nickname
nickname-error = Enter a nickname.
nickname-taken = That nickname is in use here. Pick another.
fallback-username = User{ $id }
invite-code = Invite code
invite-code-placeholder = e.g. K7FQ-2MX9-ABCD
server-manage = Manage servers
connect = Connect
terms-link = By connecting you agree to the terms
# iOS apps never close themselves: what /quit says there.
quit-ios = On iPhone, apps close from the app switcher: swipe up from the bottom edge and pause, then swipe baucord away.

connect-need-invite = This server needs an invite code. Enter yours and press Connect.
connect-invite-expired = That invite code has expired. Ask for a new one.
connect-invite-revoked = That invite code was revoked. Ask for a new one.
connect-invite-exhausted = That invite code has been used up. Ask for a new one.
connect-invite-unknown = That's not a valid invite code. Check it and try again.
error-invite-code-malformed = That isn't an invite code. A code looks like K7FQ-2MX9-ABCD.
connect-key-retired = This device was removed from your user on this server. Ask an admin to re-link it; regenerating your identity in Settings makes you a new user on every server.

# ── Lobby and roster ──────────────────────────────────────────────────────
voice-header = Voice
lobby-banner = Join a channel to start talking.
lobby-mic-hint = Join a channel to talk
users-count = { $count ->
    [one] 1 person here
   *[other] { $count } here
}
banner-not-persistent = This server keeps nothing between restarts: roles, invites and bans last until it stops.
channel-join = Join channel

is-muted = Muted
is-deafened = Deafened
live = Live
rec-label = REC
card-offline = Offline
tooltip-level = Level { $level }
card-xp-line = { $have } / { $need } xp to level { $next }
tooltip-telemetry-age = Telemetry { $ago }
tooltip-no-telemetry = No telemetry received from them yet.

channel-flag-afk = AFK
channel-flag-temporary = temporary
channel-flag-password = password
channel-flag-permanent = permanent
channel-list-limit = limit { $limit }

role-guest = Guest
role-member = Member
role-organizer = Organizer
role-admin = Admin

# ── A person's menu, reporting and blocking ───────────────────────────────
menu-message = Message
menu-show-profile = Show profile
menu-mute-for-me = Mute for me
menu-unmute-for-me = Unmute for me
volume-reset = Reset volume
menu-block = Block
menu-unblock = Unblock
menu-report = Report…
menu-moderate = Moderate

toast-blocked = Blocked { $name }
toast-unblocked = Unblocked { $name }. Reconnect for earlier messages.

report-title-user = Report { $name }
report-title-message = Report a message from { $name }
report-hint = Moderators get this report and the message as it is now. The person isn't told who sent it.
report-reason-placeholder = Pick a reason
report-reason-spam = Spam or scam
report-reason-harassment = Harassment or bullying
report-reason-hate = Hate speech
report-reason-sexual = Sexual content
report-reason-violence = Violence or threats
report-reason-self-harm = Self-harm or suicide
report-reason-illegal = Something illegal
report-reason-other = Something else
report-note = Anything to add
report-also-block = Also block them
report-also-block-hint = Stop seeing their messages and hearing them.
report-sent = Report sent to the moderators.
report-refused-no-message = That message isn't on the server anymore.
report-refused-no-user = That account isn't on the server anymore.
report-refused-yourself = You can't report yourself.
report-refused-too-many = Too many reports in a short time. Try again in a few minutes.

# ── Moderate ──────────────────────────────────────────────────────────────
staff-title = Moderate { $name }
staff-move-to = Move to channel
staff-change-role = Change role
menu-channel-kick = Send to the default channel
menu-mute-voice = Mute voice…
menu-mute-chat = Mute chat…
menu-unmute-voice = Unmute voice
menu-unmute-chat = Unmute chat
menu-disconnect = Disconnect…
menu-kick = Kick…
menu-ban = Ban…
menu-reset-profile = Reset profile…
menu-purge = Delete their account…

moderation-duration = Duration
moderation-reason-hint = They see it, and the audit keeps it.

mod-title-mute-voice = Mute { $name }'s voice?
mod-hint-mute-voice = They stay connected; the server drops their voice until the mute ends.
mod-title-mute-chat = Mute { $name } in chat?
mod-hint-mute-chat = They stay connected; the server drops their messages and images until the mute ends.
mod-confirm-mute = Mute { $name }
mod-title-disconnect = Disconnect { $name }?
mod-hint-disconnect = Their connection is closed. They can reconnect right away.
mod-confirm-disconnect = Disconnect { $name }
mod-title-kick = Kick { $name }?
mod-hint-kick = They are disconnected, and their devices and roles are forgotten. They need a new invite to come back.
mod-confirm-kick = Kick { $name }
mod-title-ban = Ban { $name }?
mod-hint-ban = They are disconnected and refused, by user, device and address, until the ban ends.
mod-confirm-ban = Ban { $name }

# ── What the server does not let us do ────────────────────────────────────
# $how: `timed` and `forever`, each with `-why` when a reason was given;
# `role` when it is our role that lacks the permission.
restricted-voice = { $how ->
    [role] Your role doesn't allow speaking.
    [forever] You're muted by the server until a moderator lifts it.
    [forever-why] You're muted by the server until a moderator lifts it: { $reason }
    [timed-why] You're muted by the server for { $left }: { $reason }
    *[timed] You're muted by the server for { $left }.
}
restricted-text = { $how ->
    [role] Your role doesn't allow writing in chat.
    [forever] You can't write in chat until a moderator allows it.
    [forever-why] You can't write in chat until a moderator allows it: { $reason }
    [timed-why] You can't write in chat for { $left }: { $reason }
    *[timed] You can't write in chat for { $left }.
}
restricted-dm = { $how ->
    [role] Your role doesn't allow direct messages.
    [forever] You can't send direct messages until a moderator allows it.
    [forever-why] You can't send direct messages until a moderator allows it: { $reason }
    [timed-why] You can't send direct messages for { $left }: { $reason }
    *[timed] You can't send direct messages for { $left }.
}
restricted-upload = { $how ->
    [role] Your role doesn't allow uploading files.
    [forever] You can't upload files until a moderator allows it.
    [forever-why] You can't upload files until a moderator allows it: { $reason }
    [timed-why] You can't upload files for { $left }: { $reason }
    *[timed] You can't upload files for { $left }.
}
restricted-share = { $how ->
    [role] Your role doesn't allow sharing your screen.
    [forever] You can't share your screen until a moderator allows it.
    [forever-why] You can't share your screen until a moderator allows it: { $reason }
    [timed-why] You can't share your screen for { $left }: { $reason }
    *[timed] You can't share your screen for { $left }.
}
restricted-profile = { $how ->
    [role] Your role doesn't allow changing your profile.
    [forever] You can't change your profile until a moderator allows it.
    [forever-why] You can't change your profile until a moderator allows it: { $reason }
    [timed-why] You can't change your profile for { $left }: { $reason }
    *[timed] You can't change your profile for { $left }.
}
restricted-server = { $how ->
    [role] Your role doesn't allow joining.
    [forever] You can't join until a moderator allows it.
    [forever-why] You can't join until a moderator allows it: { $reason }
    [timed-why] You can't join for { $left }: { $reason }
    *[timed] You can't join for { $left }.
}

lifted-voice = Your mute was lifted.
lifted-text = You can write in chat again.
lifted-dm = You can send direct messages again.
lifted-upload = You can upload files again.
lifted-share = You can share your screen again.
lifted-profile = You can change your profile again.
lifted-server = You can join again.

chat-server-muted-locked = You're muted by the server. You can unmute once that's lifted.
chat-your-roles-changed = { $count ->
    [0] You have no roles now.
    *[other] Your roles are now: { $roles }
}

# ── Channels: the dialog, passwords and refusals ──────────────────────────
channel-new = New channel
channel-dialog-title-edit = Edit { $name }
channel-name-placeholder = Up to 40 characters
channel-password-title = Channel password
channel-password-unknown = This device doesn't know this channel's password. Type it to keep it, or leave it empty to remove it.
channel-limit = People limit
channel-limit-placeholder = No limit
channel-afk = AFK minutes
channel-afk-placeholder = Server default
channel-keep = Keep this channel
channel-keep-hint = Otherwise it's deleted after standing empty for a while.
channel-members-only = Members only
channel-members-only-hint = Guests don't see it and can't join.
channel-not-persistent-note = This server doesn't save channels: it lasts until the server restarts.
channel-create = Create channel
channel-error-name = Give the channel a name of up to 40 characters.
channel-error-limit = Enter a limit of 1 or more, or leave it empty.
channel-error-afk = Enter 1 or more AFK minutes, or leave it empty.

menu-channel-edit = Edit channel…
menu-channel-delete = Delete channel…
menu-channel-config-owned = From the config file
confirm-delete-channel-title = Delete { $name }?
confirm-delete-channel-body = Everyone in it is moved to the default channel.
confirm-delete-channel = Delete channel

channel-password-for = Password for { $name }
channel-wrong-password = Wrong password. Try again.
channel-full = That channel is full. Pick another.
channel-gone = That channel no longer exists.
channel-deny-not-permitted = You can't join that channel.

channel-denied-name-taken = A channel with that name already exists. Pick another name.
channel-denied-no-permission = You can't change this channel.
channel-denied-config-owned = That channel is set in the server's config file, so it can't be changed here.
channel-denied-limit = You already own as many channels as this server allows.
channel-denied-invalid = The server didn't accept those settings.

# ── Invites ───────────────────────────────────────────────────────────────
invite-people = Invite people
invite-role = Joins as
invite-expiry = Expires
invite-expiry-1h = 1 hour
invite-expiry-1d = 1 day
invite-expiry-note = Longer than a day needs the Manage invites permission. Without it the server shortens the invite.
invite-uses-label = Uses
invite-uses-1 = 1 use
invite-uses-5 = 5 uses
invite-uses-10 = 10 uses
invite-uses-unlimited-option = Unlimited
invite-create = Create invite
invite-copy = Copy code
invite-copied = Invite code copied
invite-share-hint = Give the code together with the server's address and port.

invite-uses = { $count ->
    [one] { $count } use
   *[other] { $count } uses
}
invite-uses-unlimited = unlimited uses
invite-expires-in = expires in { $left }
invite-never-expires = never expires
chat-invite-created = Copied invite code { $code }: { $role }, { $expiry }, { $uses }. Send it with the server's address and port.
chat-invite-usage = Usage: /invite [guest|member|organizer] [24h|7d] [uses]
chat-invite-no-permission = You can't create that invite here.
chat-invite-role-not-allowed = Invite codes can't grant that role.

# ── The call and Channel view ─────────────────────────────────────────────
mute = Mute
unmute = Unmute
deafen = Deafen
undeafen = Undeafen
ptt-tooltip = Push to talk: hold { $key }
ptt-tooltip-unbound = Push to talk has no key yet
share-screen = Share screen
stop-sharing = Stop sharing
camera-on = Turn camera on
camera-off = Turn camera off
camera-flip = Flip camera
leave-call = Leave call
disconnect = Disconnect
not-in-a-call = Not in a call

link-line = Connected · { $ms } ms
link-line-loss = Connected · { $ms } ms · { $loss }% lost
link-rtt = Round trip
link-audio = Audio latency
link-rates = Up · down
link-rates-value = { $up } · { $down } Mb/s
link-cpu = CPU
link-memory = Memory

view-call = Call
view-stage = Channel view
view-stage-none = Join a channel to see who is in it.
stage-context = { $here } here · { $cameras } on camera
stage-empty = Nobody else is here yet.
stage-more = +{ $count } more
stage-more-hint = Shown when they speak
tile-level = Lvl { $level }
watch-stream = Watch stream
tile-watching = Watching
tile-watching-tip = Show stream

# ── Sharing the screen ────────────────────────────────────────────────────
start-sharing = Start sharing
share-screen-source = Screen
share-screen-option = { $main ->
    [yes] { $name } · { $size } · main screen
    *[no] { $name } · { $size }
}
error-no-screens = No screen found
share-visibility = Visibility
share-channel-only = My channel
share-everyone = Everyone

stream-watching = Your stream · { $count } watching
stream-stats-quality = { $quality } · { $viewers } watching
stream-stats-frame = { $kb }KB · { $ms }ms enc
stream-stats-degraded = { $fps }% fps · loss { $loss }%

share-denied = Can't share your screen: { $why }
watch-denied = Can't watch { $name }: { $why }
deny-share-limit = the server's screen share limit is reached
deny-viewer-limit = this stream is at its viewer limit
deny-not-sharing = they aren't sharing their screen
deny-dimensions = the share's size was rejected
deny-not-in-channel = this stream is only visible in its channel
deny-not-permitted = your role doesn't allow it

share-failed-capture = Couldn't capture your screen. Check that baucord may record it, then share again.
share-failed-encoder = Couldn't start a video encoder. Pick another encoder in Settings.
stream-failed-decoder = This device can't play this stream.
viewer-open-failed = Couldn't open the stream window. Details are in baucord.log.

# ── The stream window ─────────────────────────────────────────────────────
viewer-title = { $name }'s screen
viewer-stats = { $res } · { $fps } fps · { $kbps } KB/s · { $mb } MB · buffer { $depth }/{ $target } ms · jitter { $jitter } ms
stop-watching = Stop watching
viewer-stream-mute = Mute stream
viewer-stream-unmute = Unmute stream
viewer-stream-volume = Stream volume
viewer-camera-hide = Hide camera
viewer-camera-show = Show camera
viewer-camera-move = Move camera
viewer-camera-resize = Resize camera
viewer-rotate = Rotate
viewer-unrotate = Rotate back
viewer-fill = Zoom to fill
viewer-fit = Fit to screen
viewer-zoom-reset = Reset zoom
viewer-fullscreen = Full screen
viewer-exit-fullscreen = Exit full screen

# ── Our camera ────────────────────────────────────────────────────────────
camera-starting = Starting the camera
camera-denied = Your camera can't be turned on in this channel. Try another channel or ask an admin.
camera-join-first = Join a channel to turn your camera on.
camera-none = No camera was found.
camera-not-allowed = Camera access is off for baucord. Allow it in your system's privacy settings.
camera-unsupported = Your camera can't be sent from this device yet.
camera-failed = The camera didn't start, or it stopped. Close other apps that use it and try again.

# ── Chat ──────────────────────────────────────────────────────────────────
chat-placeholder = Message
chat-placeholder-dm = Message { $name }
send = Send
chat-emoji = Emoji
chat-emoji-tooltip = Emoji — or type :joy:
chat-attach-tooltip = Attach file
chat-counter = { $used }/{ $max }
chat-counter-bytes = { $used }/{ $max } bytes
chat-editing = Editing your message
chat-edit-cancel = Cancel edit
drop-to-send = Drop to send

chat-clear = Clear chat
chat-clear-hint = Clear chat on this device
confirm-clear-chat-title = Clear this chat?
confirm-clear-chat-body = Its messages go from this device only; others keep theirs.

chat-empty-title = No messages yet
chat-empty-general = Say something to everyone on this server.
chat-empty-dm = Say hello to start the conversation.
chat-load-earlier = Show earlier messages
chat-no-earlier = No earlier messages.
chat-earlier-limit = This is as far back as the chat goes on screen.
chat-new-messages = { $count ->
    [one] 1 new message
   *[other] { $count } new messages
}
chat-newest = Newest messages
chat-show-more = Show more
chat-show-less = Show less
chat-edited-mark = (edited)
chat-deleted-placeholder = Message deleted
chat-message-edited = An earlier message was edited: { $text }

menu-copy-message = Copy message
menu-select-text = Select text
menu-show-formatting = Show formatting
menu-open-link = Open link
menu-open-link-to = Open { $link }
menu-edit-message = Edit message
menu-delete-message = Delete message…
menu-report-message = Report message…
menu-block-author = Block sender

confirm-delete-message-title = Delete this message?
confirm-delete-message-body = It's deleted for everyone.
confirm-delete-message-body-admin = It's deleted for everyone; the audit keeps a line.
confirm-delete-message = Delete message

chat-too-long = That message is too long. Shorten it and send again.
chat-paste-too-long = That text is too long for a message. Attach it as a file.
chat-rate-limited = You're sending too fast. Try again in { $secs } s.
chat-history-unavailable = Can't load earlier messages now. Try again in { $secs } s.
chat-edit-not-applied = Couldn't edit the message. It may be too old.
chat-delete-not-applied = Couldn't delete the message. It may be too old.

# ── Activity ──────────────────────────────────────────────────────────────
activity-show = Show activity
activity-hide = Show chat
activity-empty-title = No activity yet
activity-empty = Joins, leaves, channel moves and screen shares appear here while you're connected.

chat-user-joined-channel = { $name } joined { $channel }
chat-user-moved = { $name } moved to { $channel }
chat-user-left = { $name } left
chat-user-renamed = { $old } is now { $new }.
chat-you-moved = You joined { $channel }
chat-moved-idle = You were moved to the AFK channel after { $min } idle minutes.
chat-level-up = Level up! You are now level { $level }, with { $xp } xp.
chat-channels-updated = { $server } updated its channels
chat-identity-pinned = Pinned this server's identity: { $fingerprint }

chat-share-started = You started sharing your screen, { $quality }
chat-share-stopped = You stopped sharing your screen
chat-peer-sharing = { $name } started sharing their screen
chat-peer-stopped-sharing = { $name } stopped sharing their screen
chat-watching = Watching { $name }'s screen
chat-stopped-watching = You stopped watching { $name }

chat-mic-connected = Microphone connected: { $name }
chat-mic-disconnected = Microphone disconnected: { $name }
chat-speaker-connected = Output connected: { $name }
chat-speaker-disconnected = Output disconnected: { $name }
chat-input-lost = Microphone lost — using the system default
chat-input-default-changed = Default microphone is now { $name }
chat-output-lost = Output lost — using the system default
chat-output-default-changed = Default output is now { $name }

device-warning-mic = Your saved microphone, { $name }, isn't connected
device-warning-output = Your saved output, { $name }, isn't connected
device-warning-both = Your saved microphone, { $mic }, and output, { $output }, aren't connected
# The second line of the three above.
device-warning-hint = Open Settings to pick another device

# ── Messages ──────────────────────────────────────────────────────────────
inbox-search = Find a conversation
dm-list-empty = No direct messages yet. Pick Message on someone's menu to start one.
dm-pick = Pick a conversation to read it here.
dm-direct-message = Direct message
dm-note-memory = Reaches them only while they are online; this server keeps nothing.
dm-preview-you = You: { $text }
dm-status-in = In { $channel }
dm-status-online = Online
dm-remove = Remove conversation

dm-failed-offline = They're offline, and this server doesn't keep messages.
dm-failed-no-permission = Direct messages are for members.
dm-failed-no-such-user = They're not on this server anymore.
dm-failed-no-such-blob = The file is not on the server
dm-failed-unavailable = You can't message this person.
dm-failed-store = The server couldn't store the message. Try again.

server-conv-lead = Recordings you were in arrive here. Only the people recorded can download them.
server-conv-read-only = Server only sends; replies here go nowhere.

# ── Slash commands ────────────────────────────────────────────────────────
chat-commands-help = Commands: { $commands }
chat-command-unknown = Unknown command /{ $command }. Try /help.
chat-command-usage = Usage: /{ $command } name …
chat-command-usage-dm = Usage: /dm <name> <message>
chat-command-usage-link = Usage: /link <name> <key hash, 64 hex digits>
chat-command-usage-unlink = Usage: /unlink <key hash, 64 hex digits>
activity-role-unknown = { $command }: { $name }'s roles aren't known here while they're offline. Set one in Admin, Users.
activity-role-none-left = { $command }: { $name } would have no role left and could join nothing. Use /grant to give them another first.
chat-dm-unknown = Nobody here is called { $name }.
chat-admin-refused = Refused: { $why }.
chat-admin-no-telemetry = Nothing received from them this run.
activity-command-done = { $command }: done

# ── Files and pictures ────────────────────────────────────────────────────
file-open = Open
file-save-again = Save again
file-cancel = Cancel transfer
menu-open-file = Open file
menu-save-file = Save file
file-uploading-pct = Uploading { $percent }%
file-downloading-pct = Downloading { $percent }%
file-saved = Saved to { $path }
file-shown-in-folder = { $name } can run programs, so its folder opens instead: start it from there if you trust it.

file-upload-failed = Couldn't upload { $name }: { $why }
file-too-large = { $name } is over { $max } MB. Pick a smaller file.
file-too-large-unnamed = That file is over { $max } MB. Pick a smaller one.
file-read-error = Couldn't read { $name }.
file-read-error-unnamed = Couldn't read that file. Pick it again.
file-pick-busy = Still reading the last file you picked. Try again in a moment.
file-save-error = Couldn't save { $name }.
file-open-error = Couldn't open the file.
file-gone = That file is no longer in your Downloads folder
file-server-changed = The file wasn't sent because you changed servers.
file-download-failed = { $name } is no longer on the server
file-failed-no-permission = You can't post files here.
download-failed = Couldn't download { $name }. Try again.

upload-deny-too-large = the file is larger than this server allows
upload-deny-bad-type = only PNG, JPEG, WebP and GIF images are accepted
upload-deny-bad-type-avatar = a profile picture must be PNG, JPEG or WebP
upload-deny-damaged = the upload arrived damaged; try again
upload-deny-refused = the server refused the upload
upload-deny-quota = you have used today's upload allowance
upload-deny-full = the server's file store is full
upload-deny-not-permitted = you can't upload here

# iOS: where to pick from, beside `files`.
pick-from-photos = Photos

image-preview-title = Send image
image-previous = Previous image
image-next = Next image
menu-open-image = Open image
menu-copy-image = Copy image
menu-save-image = Save image
image-save-filter = PNG image
image-save-filter-gif = GIF image
image-save-filter-jpeg = JPEG image
chat-downloading-image = Downloading image

chat-image-undisplayable = { $name } sent an image that couldn't be displayed
chat-image-load-error = Couldn't load that image. Try another.
chat-image-save-error = Couldn't save the image. Try again.
chat-image-too-large = That image is too large to send, even shrunk. Pick a smaller one.
chat-gif-too-large = That GIF is over { $mb } MB. Pick a smaller one.
chat-gif-too-big = That GIF is over { $dim } px wide or tall. Pick a smaller one.

# ── Settings: Profile ─────────────────────────────────────────────────────
tab-profile = Profile
profile-lead = How you appear to others.
profile-no-name = No nickname yet
profile-nickname-hint = Renames you for everyone while connected.
profile-name-color = Name color
name-color-default = Default color
profile-name-style = Name style
name-style-normal = Normal
name-style-bold = Bold
name-style-italic = Italic
profile-avatar-choose = Choose picture…
profile-avatar-remove = Remove picture
profile-avatar-error = Couldn't use that picture. Pick another.
profile-avatar-refused = The server didn't take the picture: { $why }
profile-role-line = On { $server }: { $role } · Level { $level }
profile-role-line-no-level = On { $server }: { $role }
profile-not-connected = Not connected. Your role shows here once you are.

rename-denied-rate-limited = Wait 30 seconds between renames.
profile-denied-reserved-color = Gold names are for admins. Pick another color.
profile-denied-low-contrast = That color is hard to read in chat. Pick another.
profile-denied-rate-limited = Wait 30 seconds between profile changes.
profile-denied-locked = An admin locked your profile.
profile-denied-bad-avatar = The server didn't accept that picture. Pick another.

identity-header = Identity
identity-note = This key is who you are on every server. Export it to use another device.
identity-export = Export
identity-import = Import
identity-regenerate = Regenerate
identity-missing = no identity key
identity-exported = Identity exported.
identity-imported = Identity imported. Reconnect to use it.
identity-regenerated = New identity created. The next connection needs an invite.
identity-older-kept = { $done } An older key is kept in { $file }.
identity-restored = Previous identity restored. Reconnect to use it.
identity-failed = Couldn't use the key file. Details are in baucord.log.

blocked-header = Blocked people
blocked-lead = You don't see their messages or hear them, and they can't send you direct messages. They aren't told.
blocked-none = Nobody
blocked-not-connected = Connect to a server to see who you blocked there.

account-delete-header = Delete your account
account-delete-lead = Your account on { $server }.
account-delete-note = Deletes your account on this server and everything you posted there: messages, files, direct messages. It can't be undone. Joining again needs a new invite.
account-delete = Delete account
account-delete-confirm = Delete everything
account-deleting = Deleting
account-delete-last-admin = You're this server's only admin. Make someone else admin first, then delete your account.
account-deleted = Your account on { $server } was deleted, with everything you posted there. Joining again needs a new invite.

color-red = Red
color-orange = Orange
color-coral = Coral
color-lime = Lime
color-green = Green
color-emerald = Emerald
color-teal = Teal
color-sky = Sky blue
color-blue = Blue
color-indigo = Indigo
color-violet = Violet
color-orchid = Orchid
color-pink = Pink
color-sage = Sage
color-silver = Silver
color-white = White
color-gold = Gold

# ── Settings: Appearance ──────────────────────────────────────────────────
tab-appearance = Appearance
appearance-lead = Applies to every window, right away.
theme = Theme
theme-graphite = Graphite
theme-black = Black
highlight = Highlight
highlight-hint = Marks what is chosen, focused or unread.
highlight-cobalt = Cobalt
highlight-cyan = Cyan
text-size = Text size
text-size-small = Small
text-size-default = Default
text-size-large = Large
text-size-larger = Larger

# ── Settings: General ─────────────────────────────────────────────────────
tab-general = General
general-lead = Language, startup, chat, files and privacy.
language = Language
language-system = System default
language-note = Applies right away. Chat history keeps its original language.
startup-header = Startup
startup-auto-connect = Connect on launch
startup-auto-connect-hint = Joins the default server; needs a nickname.
startup-minimized = Start in the tray
startup-minimized-hint = Hidden until opened from the tray icon.
startup-check-updates = Check for updates on launch
chat-show-timestamps = Show message times
chat-compact-rows = Compact rows
chat-image-size = Image upload size
chat-image-size-hint = Larger images are shrunk to fit.
image-size-max = Largest, 10 MB
files-note = Your settings, identity key and picture are in this folder.
about-open-config = Open settings folder
privacy-header = Privacy
privacy-note = A connected server sees your nickname, key id, roles, level and channel.
privacy-more = Learn more about what servers see
privacy-detail = With telemetry on, a server also gets a line every 10 seconds: round-trip time, packet loss, the names of your audio devices, camera and video encoders, your app version and system. Its admins can read the latest line.
telemetry-send = Send telemetry to servers
telemetry-send-hint = Helps a server's admins find why a call sounds or looks bad. Off, nothing of it leaves this device; calls work the same.

reset-defaults = Reset to defaults
reset-confirm-title = Reset every setting?
reset-confirm-body = Servers, nickname and picture go back to defaults too.
reset-confirm = Reset everything

# ── Settings: Audio ───────────────────────────────────────────────────────
tab-audio = Audio
audio-lead = Changes apply right away.
audio-devices-header = Devices
audio-input-device = Microphone
audio-output-device = Output
audio-output-device-phone = Play sound on
audio-output-hint-phone = Calls and stream sound. Automatic uses a headset when one is connected, otherwise the speaker.
audio-system-default = System default
audio-route-speaker = Speaker
audio-route-earpiece = Phone earpiece
audio-route-wired = Wired headset

audio-input-header = Your voice
audio-transmission = Microphone mode
audio-vad = Voice activity
audio-vad-hint = Your voice is sent whenever it crosses the sensitivity below.
audio-ptt-hint = Hold { $key } to talk.
audio-ptt-unbound = No key yet. Set one in Keyboard.
audio-capture-level = Level
audio-input-gain = Gain
audio-gate-hint = Sound below the red line isn't sent.
audio-sensitivity-line = Sensitivity: { $name }
sensitivity-very-high = Very high
sensitivity-high = High
sensitivity-medium = Medium
sensitivity-low = Low
sensitivity-very-low = Very low
audio-test-mic = Test microphone
audio-stop-testing = Stop testing
audio-test-hint = Hear your own microphone. Others won't hear you.
audio-testing-hint = Testing. Others can't hear you.
audio-testing-hint-delayed = Say something: you'll hear it half a second later. Others can't hear you.
audio-output-header = What you hear

audio-aec = Echo cancellation
audio-aec-hint = Keeps others from hearing themselves through your speakers. Automatic leaves headphones alone.
audio-aec-hint-windows = Keeps others from hearing themselves through your speakers. Automatic leaves headphones alone. On speakers, Windows may lower other apps while you're in a channel.
audio-aec-hint-android = Keeps others from hearing themselves through your speaker. Automatic leaves headphones alone. On the speaker your phone treats voice as a call: the volume buttons set call volume.
audio-aec-hint-ios = Keeps others from hearing themselves through your speaker. Automatic leaves headphones alone. On the speaker your iPhone treats voice as a call: the volume buttons set call volume, and other apps play a little quieter.
audio-aec-auto = Automatic, speakers only
audio-aec-always = Always
audio-aec-off = Off
aec-status-on = On — your device's echo canceller is running.
aec-status-headphones = Off — you're on headphones.
aec-status-no-canceller = Unavailable — this device has no echo canceller.
aec-status-canceller-off = Unavailable — the echo canceller wouldn't switch on. Details are in baucord.log.
aec-status-refused = Unavailable — the system wouldn't open call audio. Details are in baucord.log.
aec-status-unsupported = Not available on this system yet.
aec-status-idle = Takes effect when you join a channel.
aec-lowering = Windows is lowering your other apps while you're in a channel, and it wouldn't let baucord turn that off. In Windows' sound settings, on the Communications tab, choose "Do nothing".
aec-lowering-fix = Open sound settings
aec-lowering-told = Windows is lowering your other apps. See how to stop it in Settings.

voice-failed-playback = Couldn't open your speakers or headphones. Pick an output in Settings.
voice-failed-microphone = Couldn't open the microphone. Check that baucord may use it, or pick another in Settings.
voice-failed-input = Couldn't switch to that microphone. Pick another in Settings.
voice-failed-output = Couldn't switch to that output. Pick another in Settings.

# ── Settings: Camera ──────────────────────────────────────────────────────
camera-lead = The camera you send in a channel.
camera-first = First camera
camera-quality-default = { $size }, default
camera-quality-hint = The largest video you send. It steps down by itself, to 480p at the least, when people watching lose packets.
camera-mirror = Mirror my camera
camera-mirror-hint = Your tile shows you as a mirror does. The others always see you the right way round.
camera-preview-header = Preview
camera-preview-hint = Preview your camera here before you turn it on in a channel.
camera-preview-start = Preview
camera-preview-stop = Stop preview

# ── Settings: Stream ──────────────────────────────────────────────────────
tab-stream = Stream
stream-lead = Defaults for your screen share. The share dialog opens on these.
stream-video-header = Video
stream-resolution = Resolution
stream-frame-rate = Frame rate
stream-fps = { $fps } fps
stream-quality-hint = 1080p at 60 needs a GPU encoder; 1440p streams at 30.
stream-encoder = Encoder
stream-encoder-gpu = GPU
stream-encoder-cpu = CPU, x264
stream-encoder-hint = Automatic uses the GPU when it can; GPU alone won't start without one.
stream-sharing-header = Sharing
stream-pointer = Show mouse pointer
stream-pointer-hint = Off if it draws in the wrong place.
stream-gpu-header = Stream encoding priority
stream-gpu-priority = Prioritize the stream over games
stream-gpu-priority-hint = Runs the stream's capture and encoding ahead of games on the GPU.

# ── Settings: Sounds and notifications ────────────────────────────────────
tab-sounds = Sounds
sounds-lead = Which events play a sound.
sounds-enabled = Play sounds
sounds-events-header = Events
sounds-join-leave = Someone joins or leaves your channel
sounds-share-started = Someone in your channel starts or stops sharing
sounds-viewer-joined = Someone starts watching your stream
sounds-viewer-joined-hint = Softer, and only you hear it.
sounds-mute-toggle = You mute or deafen yourself
sounds-mute-toggle-hint = A soft note: lower going quiet, higher coming back.
sounds-mention = A message names you
sounds-mention-hint = Matches your nickname as a whole word, or @nickname.
sounds-dm = A direct message arrives

notifs-header = Notifications
notifs-lead = While baucord is in the background and still connected. Your phone's silent and Do Not Disturb modes apply here, and to the message sounds above.
notifs-messages = Direct messages
notifs-messages-hint = The message and who sent it; tap to open the conversation.
notifs-first-join = Someone starts a call
notifs-first-join-hint = The first person to join a channel while they are all empty. At most once every 10 minutes.

# ── Settings: Keyboard ────────────────────────────────────────────────────
tab-keyboard = Keyboard
keybinds-hint = Press an action's button, then the keys. Esc cancels, Backspace clears.
keybinds-access = macOS lets baucord see your keybinds while you are in another app only with the Accessibility permission. Until it has it, a bound key still works, but macOS takes it from the app you are in: it types nothing there.
keybinds-access-ask = Allow in System Settings…
keybind-not-set = Not set
keybind-press-combo = Press a key combo
action-toggle-mute = Mute or unmute
action-toggle-deafen = Deafen or undeafen

# ── Settings: Servers ─────────────────────────────────────────────────────
tab-servers = Servers
servers-lead = Saved servers; the default is the one the connect screen starts on.
server-add = Add server
server-new-name = New server
server-default = Default
server-make-default = Make default
server-removed = Removed { $name }
server-editor-header = Chosen server
server-ip = IP address
server-port = Port
server-invite-note = Sent once, on your first visit; from then on this device's key is the login.
server-fingerprint = Server identity
server-config-note = Learned on first connect and pinned. To verify the server up front, paste its SHA256:… or address line from the server's startup log. Applies on the next connect.
server-name-error-empty = Enter a name.
server-name-error-taken = Another server has this name. Pick another.
server-ip-error = Enter an IP address, such as 192.168.1.20.
server-port-error = Enter a port from 1 to 65535.
server-fingerprint-error = Paste the whole identity, from SHA256: on.

# ── Settings: Debug ───────────────────────────────────────────────────────
tab-debug = Debug
debug-lead = The app's log, and ways to share it.
log-level = Log level
log-level-hint = How much baucord.log records. Debug when reporting a problem.
log-level-error = Errors only
log-level-warn = Warnings
log-level-info = Info, the default
log-level-debug = Debug
log-level-trace = Trace, everything
debug-log-header = Log
debug-log-file = Log file: { $path }, { $size }
debug-no-log-file = This build writes its log to the terminal, not to a file.
debug-tail-label = Last 100 lines
debug-tail-empty = Nothing logged yet.
debug-copy-log = Copy log
debug-send-log = Send log to server
debug-send-hint = Send gives this server's admin up to 2 MB of the log, once every 10 minutes.
debug-clear-log = Clear log
debug-copied = Copied the last { $size } of the log.
debug-copy-empty = Nothing to copy: the log is empty.
debug-copy-failed = Couldn't copy the log.
debug-sent = Sent { $size } of the log to { $server }.
debug-send-wait = Already sent: the server takes one every 10 minutes. Try again in { $minutes } min.
debug-send-offline = Connect to a server first.
debug-send-empty = Nothing to send: the log is empty.
debug-cleared = Log cleared
debug-restored = Log restored
debug-restore-failed = Couldn't bring the log back. It is in baucord.log.old.
debug-clear-failed = Couldn't clear the log.
debug-read-failed = Couldn't read the log.

# ── Settings: About, Credits and Licenses ─────────────────────────────────
tab-about = About baucord
about-header = About
about-running-from = Running from: { $path }
about-config-file = Settings file: { $path }
about-built-with = Built with
tech-rust = Rust — programming language
tech-slint = Slint — user interface
tech-quinn = quinn-proto — QUIC transport
tech-ffmpeg = FFmpeg — video encoding and decoding
tech-xcap = Xcap — screen capture
tech-cpal = CPAL — audio I/O
tech-opus = Opus — audio codec
tech-rnnoise = RNNoise — noise suppression
tech-rubato = Rubato — audio resampling

tab-credits = Credits
credits-super-testers = Super beta testers
credits-beta-testers = Beta testers

tab-licenses = Licenses
licenses-title = Open-source licenses
licenses-lead = baucord is free software under the Apache License 2.0, built on the open-source work below. Each part keeps its own license; open one to read it.
licenses-section-components = Components
licenses-section-crates = Rust crates, { $count }
licenses-crates-count = { $count ->
    [one] 1 crate
   *[other] { $count } crates
}
licenses-used-by = Used by: { $crates }

# ── Admin ─────────────────────────────────────────────────────────────────
admin-title = Admin
admin-refresh = Refresh
admin-now = now
admin-yours = yours
admin-people = { $count ->
    [one] { $count } person
   *[other] { $count } people
}

admin-users = Users
admin-users-lead = Everyone the server knows, online or not. Actions are kept in the audit with the reason.
admin-users-none = No one yet.
admin-actions = Actions
admin-actions-for = Actions for { $name }
admin-role-of = Role of { $name }
admin-set-role = Set role…
admin-ban = Ban
admin-reset-profile = Reset profile
admin-purge = Delete their account
admin-confirm-purge = Delete { $name }'s account?
admin-confirm-purge-text = Deletes their account, keys, roles and messages. It can't be undone. If they might come back, ban instead.
admin-confirm-reset-profile = Reset { $name }'s profile?
admin-confirm-reset-profile-text = Resets their name color, name style and picture. They can set them again afterwards.

admin-roles = Roles
admin-roles-lead = Permission sets. A role's standing follows what it can do.
admin-roles-none = No roles yet.
admin-builtin = built-in
admin-edit = Edit
admin-delete = Delete
admin-role-new = New role
admin-role-editing = Edit role
admin-roles-back = Back to roles
admin-role-name-placeholder = streamer
admin-role-name-hint = 1–32 lowercase letters, digits and hyphens.
admin-role-permissions = What it can do
admin-role-rank-hint = Where the role stands for moderation follows from its permissions: everything a member has ranks above members, everything an organizer has above organizers.
admin-role-save = Save role
admin-standing-admin = admin
admin-standing-above-organizers = above organizers
admin-standing-above-members = above members
admin-standing-above-guests = above guests
admin-confirm-delete-role = Delete the role { $name }?
admin-confirm-delete-role-text = Whoever holds it loses it now; their other roles stay.

admin-role-badge = Badge
role-icon-none = No badge
role-icon-star = Star
role-icon-crown = Crown
role-icon-shield = Shield
role-icon-wrench = Wrench
role-icon-zap = Lightning
role-icon-flame = Flame
role-icon-heart = Heart
role-icon-gem = Gem
role-icon-trophy = Trophy
role-icon-sword = Sword
role-icon-music = Music
role-icon-gamepad = Gamepad
role-icon-video = Video
role-icon-mic = Microphone
role-icon-eye = Eye
role-icon-bot = Robot
role-color-none = No color

perm-all = Everything
perm-join = Join channels
perm-speak = Speak in channels
perm-text = Write in chat
perm-dm = Send direct messages
perm-share = Share screen
perm-camera = Turn on their camera
perm-upload = Upload files
perm-record = Record channels
perm-invite = Create invites
perm-create-channels = Create channels
perm-manage-own-channels = Manage their own channels
perm-manage-channels = Manage every channel
perm-disconnect = Disconnect people
perm-kick = Kick people
perm-ban = Ban people
perm-mute = Mute people
perm-restrict = Restrict people
perm-delete-messages = Delete other people's messages
perm-manage-roles = Manage roles
perm-manage-users = Manage users
perm-manage-invites = Manage invites
perm-bypass-limits = Ignore share and upload limits
perm-gold = Gold name
perm-panel = Open the admin panel
perm-admin-channel = See the audit as it happens

admin-restrictions = Restrictions
admin-restrictions-lead = Bans, mutes and locks in force.
admin-restrictions-none = No restrictions in force.
admin-restriction-by = { $why ->
    [given] { $reason } · by { $by }
    *[none] By { $by }
}
admin-lift = Lift
restriction-for = For { $left }
restriction-server = Ban
restriction-voice = Voice mute
restriction-text = Chat mute
restriction-dm = Direct message lock
restriction-upload = Upload lock
restriction-share = Screen share lock
restriction-profile = Profile lock

admin-invites = Invites
admin-invites-lead = Codes that admit people, and how many times they were used.
admin-invites-none = No invites yet.
admin-revoke = Revoke
admin-revoked = revoked
admin-confirm-revoke = Revoke the invite { $code }?
admin-confirm-revoke-text = The code stops admitting anyone. People already in stay.

admin-channels-lead = The ones from the config file can't be deleted here.
admin-channels-none = No channels yet.
admin-config-owned = from the config file

admin-files-lead = Everything stored on the server, with who uploaded it.
admin-files-none = No files stored.
admin-blobs-line = { $count ->
    [one] { $count } file, { $used } of { $cap }
   *[other] { $count } files, { $used } of { $cap }
}
admin-refs = { $count ->
    [one] in { $count } message
   *[other] in { $count } messages
}
admin-confirm-delete-file = Delete this file?
admin-confirm-delete-file-text = It's deleted from the server. Messages keep its card, but Save will say it's gone.

admin-reports = Reports
admin-reports-lead = What people reported to the moderators, newest first.
admin-reports-show-resolved = Show handled reports
admin-reports-none = No open reports.
admin-reports-none-handled = No handled reports.
admin-reports-by = Reported by { $name }
admin-reports-by-gone = Reported by a deleted account
admin-reports-resolve = Mark handled
admin-reports-what-general = a message in Chat
admin-reports-what-dm = a direct message
admin-reports-what-person = the person

admin-audit = Audit
admin-audit-lead = Who did what, newest first.
admin-audit-none = Nothing in the audit yet.
admin-audit-more = Show older
admin-col-when = When
admin-col-who = Who
admin-col-what = What
admin-col-target = On
admin-col-detail = Details

admin-act-join = joined
admin-act-kick = kicked
admin-act-disconnect = disconnected
admin-act-move = moved
admin-act-roles = set roles
admin-act-purge = deleted the account of
admin-act-user-delete = deleted, at its owner's request, the account
admin-act-restrict = restricted
admin-act-lift = lifted a restriction
admin-act-message-delete = deleted a message
admin-act-invite-create = created an invite
admin-act-invite-revoke = revoked an invite
admin-act-key-link = linked a key
admin-act-key-unlink = unlinked a key
admin-act-profile-reset = reset a profile
admin-act-role-create = created a role
admin-act-role-edit = edited a role
admin-act-role-delete = deleted a role
admin-act-channel-create = created a channel
admin-act-channel-edit = edited a channel
admin-act-channel-delete = deleted a channel
admin-act-blob-delete = deleted a file
admin-act-recording-start = started recording
admin-act-recording-stop = stopped recording
admin-act-recording-fail = recording failed
admin-act-report-message = reported a message by
admin-act-report-user = reported
admin-act-report-resolve = handled report

admin-server-lead = The server's counters.
admin-stat-version = Version
admin-stat-uptime = Uptime
admin-stat-online = Online
admin-stat-users = Users known
admin-stat-blobs = Files stored
admin-storage = { $used } of { $cap } stored
admin-stat-persistence = Saves to disk
admin-persistent-on = yes, SQLite
admin-persistent-off = no, memory only
admin-stat-queue = Write queue
admin-stat-dropped = Dropped writes
admin-stat-errors = Write errors

admin-error-no-permission = you can't do that
admin-error-no-user = no such user
admin-error-no-restriction = no such restriction
admin-error-no-invite = no such invite
admin-error-no-role = no such role
admin-error-no-channel = no such channel
admin-error-outranked = they rank at or above you
admin-error-last-admin = the last admin keeps admin
admin-error-yourself = you can't do that to yourself

# ── Recordings and transcripts ────────────────────────────────────────────
recording-start = Start recording
recording-stop = Stop recording
recording-tip = Recording, started by { $name } · { $elapsed }
recording-joined-toast = This channel is being recorded.
recording-not-in-it = Not recorded
recording-stop-title = Stop recording { $channel }?
recording-stop-body = { $count ->
    [one] The file goes to the one person who was here when it started.
   *[other] The file goes to the { $count } people who were here when it started.
}
recording-stop-body-unknown = The file goes to the people who were here when it started.
recording-stop-body-outside = It started before you came, so you aren't in it.
recording-keep = Keep recording

recording-ready = Your recording of { $channel } is ready in Messages, under Server.
recording-card = Recording of { $channel }, { $duration }, started by { $name }
recording-transcript-ready = The transcript of { $channel } is ready in Messages, under Server.
recording-transcript-card = Transcript of { $channel }: who said what and when. Text, JSON and captions.
recording-remove = Remove recording…
recording-remove-title = Remove this recording?
recording-remove-body = You can't download it again.

activity-recording-started = { $name } started recording { $channel }
activity-recording-stopped-by = { $name } stopped recording { $channel } after { $duration }
# $why it ended on its own.
activity-recording-ended = { $why ->
    [stopped] The recording of { $channel } was stopped after { $duration }.
    [empty] The recording of { $channel } ended after { $duration }: everyone left.
    [time-limit] The recording of { $channel } ended after { $duration }: it reached the time limit.
    [storage] The recording of { $channel } ended after { $duration }: the server ran out of room.
    [channel-gone] The recording of { $channel } ended after { $duration }: the channel was deleted.
    [restart] The recording of { $channel } ended after { $duration }: the server restarted.
    *[interrupted] The recording of { $channel } ended after { $duration }: it was interrupted.
}

recording-join-first = Join the channel to record it.
recording-denied-permission = Your role doesn't allow recording.
recording-denied-already = This channel is already being recorded.
recording-denied-not-recording = This channel isn't being recorded.
recording-denied-unavailable = This server doesn't record.
recording-denied-busy = Too many recordings are running on this server. Try again later.
recording-denied-storage = The server is out of room for recordings.
recording-denied-old-clients = Someone here uses an older baucord that can't show a recording is on. Ask them to update, then try again.

# ── Update ────────────────────────────────────────────────────────────────
splash-checking = Checking for updates
update-available-heading = New version available
update-version-info =
    Your version: { $current }
    Latest version: { $latest }
update-now = Update
update-not-now = Not now
update-downloading-heading = Downloading update v{ $version }
update-progress = { $percent }%
update-downloaded-heading = Update downloaded
update-ready-info = Ready to install. baucord restarts by itself.
update-install-restart = Install and restart
update-failed-heading = Download failed
update-failed-body = Check your connection and try again.
update-continue = Continue without updating
update-install-failed = Couldn't install the update. Details are in baucord.log.

# ── Tray and notifications ────────────────────────────────────────────────
tray-show = Show baucord
tray-tip-muted = baucord — muted
tray-tip-deafened = baucord — deafened
# One item per person in our channel: it mutes them for you alone.
tray-mute-person = Mute { $name } for me
tray-unmute-person = Unmute { $name } for me

notif-channel-voice = Connection to the server
notif-channel-activity = Calls starting
notif-connected-title = Connected to { $server }
notif-connected-text = Tap to open baucord.
notif-dm-file = Sent a file: { $name }
notif-first-join-text = First in a call on { $server }.

# ── Errors: the connection ────────────────────────────────────────────────
error-invalid-address = Enter the server's IP address and port in Settings.
error-no-identity = Couldn't read your identity key at { $path }. Restore it from a backup and restart.
error-local = Couldn't start the connection. Details are in baucord.log.
error-outdated = baucord and this server run different versions. Update baucord; if it is up to date, the server needs updating.
error-server-full = The server is full right now.
error-refused-rate-limited = Too many failed attempts. Wait a minute and try again.
error-identity-changed = This server's identity changed, so nothing was sent. Expected { $expected }, got { $observed }. If its admin confirms the new key, clear the identity in Settings, under Servers, and connect again.
error-banned = { $how ->
    [forever] You're banned from this server until a moderator lifts the ban.
    [forever-why] You're banned from this server until a moderator lifts the ban: { $reason }
    [timed-why] You're banned from this server for { $left }: { $reason }
    *[timed] You're banned from this server for { $left }.
}
# $why: `given` when the admin wrote a reason.
removed-disconnected = { $why ->
    [given] { $by } disconnected you: { $reason }
    *[none] { $by } disconnected you.
}
removed-kicked = { $why ->
    [given] { $by } kicked you: { $reason } — you need a new invite to come back.
    *[none] { $by } kicked you. You need a new invite to come back.
}
removed-banned = { $how ->
    [forever] { $by } banned you until a moderator lifts the ban.
    [forever-why] { $by } banned you until a moderator lifts the ban: { $reason }
    [timed-why] { $by } banned you for { $left }: { $reason }
    *[timed] { $by } banned you for { $left }.
}
removed-replaced = You connected from somewhere else, so this session was closed.

# The technical reason is in baucord.log.
error-lost-timeout = The server stopped answering. Check your internet connection.
error-lost-reset = Your connection went quiet, so the server closed this session. Check your internet connection.
error-lost-unreachable = Can't reach the server. Check its address and port, and your connection.
error-lost-restart = The server is restarting.
error-lost-generic = Connection lost. Press Connect to try again.
error-reconnecting = Reconnecting in { $secs } s
error-lost-gave-up = Couldn't reconnect. Press Connect to try again.

# ── Shared: words, spans and dates ────────────────────────────────────────
name = Name
server = Server
channels = Channels
chat = Chat
messages = Messages
files = Files
camera = Camera
volume = Volume
quality = Quality
reason = Reason
optional = Optional
automatic = Automatic
loading = Loading
remove = Remove
cancel = Cancel
close = Close
save = Save
back = Back
undo = Undo
settings = Settings
quit = Quit
unknown = Unknown
unknown-device = unknown device
push-to-talk = Push to talk
# Who did it, when no person did.
by-the-server = server

duration-10m = 10 minutes
duration-30m = 30 minutes
duration-2h = 2 hours
duration-24h = 24 hours
duration-7d = 7 days
duration-30d = 30 days
duration-forever = Until lifted

span-days = { $n } d
span-hours = { $n } h
span-minutes = { $n } min
span-seconds = { $n } s
span-days-hours = { $d } d { $h } h
span-hours-minutes = { $h } h { $m } min
span-ago = { $span } ago

chat-day-today = Today
chat-day-yesterday = Yesterday
chat-day-label = { $weekday }, { $month } { $day }{ $suffix }
chat-day-label-year = { $weekday }, { $month } { $day }{ $suffix }, { $year }
inbox-date = { $month } { $day }
inbox-date-year = { $month } { $day }, { $year }

weekday-mon = Monday
weekday-tue = Tuesday
weekday-wed = Wednesday
weekday-thu = Thursday
weekday-fri = Friday
weekday-sat = Saturday
weekday-sun = Sunday

month-1 = January
month-2 = February
month-3 = March
month-4 = April
month-5 = May
month-6 = June
month-7 = July
month-8 = August
month-9 = September
month-10 = October
month-11 = November
month-12 = December

month-short-1 = Jan
month-short-2 = Feb
month-short-3 = Mar
month-short-4 = Apr
month-short-5 = May
month-short-6 = Jun
month-short-7 = Jul
month-short-8 = Aug
month-short-9 = Sep
month-short-10 = Oct
month-short-11 = Nov
month-short-12 = Dec

menu-cut = Cut
menu-copy = Copy
menu-paste = Paste

window-minimize = Minimize
window-maximize = Maximize
window-restore = Restore
