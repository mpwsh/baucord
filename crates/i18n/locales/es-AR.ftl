# ── Connect ───────────────────────────────────────────────────────────────
app-tagline = Tenemos discord en casa
nickname = Apodo
nickname-error = Escribí un apodo.
nickname-taken = Ese apodo ya está en uso acá. Elegí otro.
fallback-username = Usuario{ $id }
invite-code = Código de invitación
invite-code-placeholder = p. ej. K7FQ-2MX9-ABCD
server-manage = Administrar servidores
connect = Conectar
terms-link = Al conectarte aceptás los términos
# iOS apps never close themselves: what /quit says there.
quit-ios = En el iPhone las apps se cierran desde el selector de apps: deslizá hacia arriba desde el borde inferior, esperá un momento y deslizá baucord hacia arriba.

connect-need-invite = Este servidor pide un código de invitación. Escribí el tuyo y apretá Conectar.
connect-invite-expired = Ese código de invitación venció. Pedí uno nuevo.
connect-invite-revoked = Ese código de invitación fue revocado. Pedí uno nuevo.
connect-invite-exhausted = Ese código de invitación ya no tiene usos. Pedí uno nuevo.
connect-invite-unknown = Ese no es un código de invitación válido. Revisalo y probá de nuevo.
error-invite-code-malformed = Eso no es un código de invitación. Un código es así: K7FQ-2MX9-ABCD.
connect-key-retired = Este dispositivo fue desvinculado de tu usuario en este servidor. Pedile a un admin que lo vuelva a vincular; si regenerás tu identidad en Configuración, pasás a ser un usuario nuevo en todos los servidores.

# ── Lobby and roster ──────────────────────────────────────────────────────
voice-header = Voz
lobby-banner = Entrá a un canal para empezar a hablar.
lobby-mic-hint = Entrá a un canal para hablar
users-count = { $count ->
    [one] 1 persona acá
   *[other] { $count } acá
}
banner-not-persistent = Este servidor no guarda nada entre reinicios: roles, invitaciones y baneos duran hasta que se apaga.
channel-join = Entrar al canal

is-muted = Silenciado
is-deafened = Ensordecido
live = En vivo
rec-label = REC
card-offline = Desconectado
tooltip-level = Nivel { $level }
card-xp-line = { $have } / { $need } xp para el nivel { $next }
tooltip-telemetry-age = Telemetría { $ago }
tooltip-no-telemetry = Todavía no llegó telemetría de esta persona.

channel-flag-afk = AFK
channel-flag-temporary = temporal
channel-flag-password = con contraseña
channel-flag-permanent = permanente
channel-list-limit = límite { $limit }

role-guest = Invitado
role-member = Miembro
role-organizer = Organizador
role-admin = Admin

# ── A person's menu, reporting and blocking ───────────────────────────────
menu-message = Mandar mensaje
menu-show-profile = Ver perfil
menu-mute-for-me = Silenciar para mí
menu-unmute-for-me = Dejar de silenciar para mí
volume-reset = Restablecer volumen
menu-block = Bloquear
menu-unblock = Desbloquear
menu-report = Denunciar…
menu-moderate = Moderar

toast-blocked = Bloqueaste a { $name }
toast-unblocked = Desbloqueaste a { $name }. Reconectate para ver los mensajes anteriores.

report-title-user = Denunciar a { $name }
report-title-message = Denunciar un mensaje de { $name }
report-hint = Los moderadores reciben la denuncia y el mensaje tal como está ahora. A la persona no se le dice quién la mandó.
report-reason-placeholder = Elegí un motivo
report-reason-spam = Spam o estafa
report-reason-harassment = Acoso o bullying
report-reason-hate = Discurso de odio
report-reason-sexual = Contenido sexual
report-reason-violence = Violencia o amenazas
report-reason-self-harm = Autolesión o suicidio
report-reason-illegal = Algo ilegal
report-reason-other = Otra cosa
report-note = Algo para agregar
report-also-block = Bloquear también
report-also-block-hint = Dejar de ver sus mensajes y de escuchar su voz.
report-sent = Denuncia enviada a los moderadores.
report-refused-no-message = Ese mensaje ya no está en el servidor.
report-refused-no-user = Esa cuenta ya no está en el servidor.
report-refused-yourself = No te podés denunciar a vos.
report-refused-too-many = Demasiadas denuncias en poco tiempo. Probá de nuevo en unos minutos.

# ── Moderate ──────────────────────────────────────────────────────────────
staff-title = Moderar a { $name }
staff-move-to = Mover a un canal
staff-change-role = Cambiar rol
menu-channel-kick = Mandar al canal principal
menu-mute-voice = Silenciar voz…
menu-mute-chat = Silenciar chat…
menu-unmute-voice = Reactivar la voz
menu-unmute-chat = Reactivar el chat
menu-disconnect = Desconectar…
menu-kick = Expulsar…
menu-ban = Banear…
menu-reset-profile = Restablecer perfil…
menu-purge = Borrar su cuenta…

moderation-duration = Duración
moderation-reason-hint = La persona lo ve y queda en la auditoría.

mod-title-mute-voice = ¿Silenciar la voz de { $name }?
mod-hint-mute-voice = Sigue conectado; el servidor descarta su voz hasta que termine el silencio.
mod-title-mute-chat = ¿Silenciar a { $name } en el chat?
mod-hint-mute-chat = Sigue conectado; el servidor descarta sus mensajes e imágenes hasta que termine el silencio.
mod-confirm-mute = Silenciar a { $name }
mod-title-disconnect = ¿Desconectar a { $name }?
mod-hint-disconnect = Se cierra su conexión. Puede volver a conectarse enseguida.
mod-confirm-disconnect = Desconectar a { $name }
mod-title-kick = ¿Expulsar a { $name }?
mod-hint-kick = Se desconecta, y se olvidan sus dispositivos y roles. Necesita una invitación nueva para volver.
mod-confirm-kick = Expulsar a { $name }
mod-title-ban = ¿Banear a { $name }?
mod-hint-ban = Se desconecta y queda rechazado, por usuario, dispositivo y dirección, hasta que termine el baneo.
mod-confirm-ban = Banear a { $name }

# ── What the server does not let us do ────────────────────────────────────
# $how: `timed` and `forever`, each with `-why` when a reason was given;
# `role` when it is our role that lacks the permission.
restricted-voice = { $how ->
    [role] Tu rol no permite hablar.
    [forever] El servidor te silenció hasta que un moderador lo levante.
    [forever-why] El servidor te silenció hasta que un moderador lo levante: { $reason }
    [timed-why] El servidor te silenció por { $left }: { $reason }
    *[timed] El servidor te silenció por { $left }.
}
restricted-text = { $how ->
    [role] Tu rol no permite escribir en el chat.
    [forever] No podés escribir en el chat hasta que un moderador lo permita.
    [forever-why] No podés escribir en el chat hasta que un moderador lo permita: { $reason }
    [timed-why] No podés escribir en el chat por { $left }: { $reason }
    *[timed] No podés escribir en el chat por { $left }.
}
restricted-dm = { $how ->
    [role] Tu rol no permite mandar mensajes directos.
    [forever] No podés mandar mensajes directos hasta que un moderador lo permita.
    [forever-why] No podés mandar mensajes directos hasta que un moderador lo permita: { $reason }
    [timed-why] No podés mandar mensajes directos por { $left }: { $reason }
    *[timed] No podés mandar mensajes directos por { $left }.
}
restricted-upload = { $how ->
    [role] Tu rol no permite subir archivos.
    [forever] No podés subir archivos hasta que un moderador lo permita.
    [forever-why] No podés subir archivos hasta que un moderador lo permita: { $reason }
    [timed-why] No podés subir archivos por { $left }: { $reason }
    *[timed] No podés subir archivos por { $left }.
}
restricted-share = { $how ->
    [role] Tu rol no permite compartir pantalla.
    [forever] No podés compartir pantalla hasta que un moderador lo permita.
    [forever-why] No podés compartir pantalla hasta que un moderador lo permita: { $reason }
    [timed-why] No podés compartir pantalla por { $left }: { $reason }
    *[timed] No podés compartir pantalla por { $left }.
}
restricted-profile = { $how ->
    [role] Tu rol no permite cambiar tu perfil.
    [forever] No podés cambiar tu perfil hasta que un moderador lo permita.
    [forever-why] No podés cambiar tu perfil hasta que un moderador lo permita: { $reason }
    [timed-why] No podés cambiar tu perfil por { $left }: { $reason }
    *[timed] No podés cambiar tu perfil por { $left }.
}
restricted-server = { $how ->
    [role] Tu rol no permite entrar.
    [forever] No podés entrar hasta que un moderador lo permita.
    [forever-why] No podés entrar hasta que un moderador lo permita: { $reason }
    [timed-why] No podés entrar por { $left }: { $reason }
    *[timed] No podés entrar por { $left }.
}

lifted-voice = Te levantaron el silencio.
lifted-text = Ya podés escribir en el chat de nuevo.
lifted-dm = Ya podés mandar mensajes directos de nuevo.
lifted-upload = Ya podés subir archivos de nuevo.
lifted-share = Ya podés compartir pantalla de nuevo.
lifted-profile = Ya podés cambiar tu perfil de nuevo.
lifted-server = Ya podés entrar de nuevo.

chat-server-muted-locked = El servidor te silenció. Vas a poder activar el micrófono cuando se levante.
chat-your-roles-changed = { $count ->
    [0] Ahora no tenés ningún rol.
    *[other] Tus roles ahora son: { $roles }
}

# ── Channels: the dialog, passwords and refusals ──────────────────────────
channel-new = Canal nuevo
channel-dialog-title-edit = Editar { $name }
channel-name-placeholder = Hasta 40 caracteres
channel-password-title = Contraseña del canal
channel-password-unknown = Este dispositivo no conoce la contraseña del canal. Escribila para conservarla, o dejala vacía para quitarla.
channel-limit = Límite de personas
channel-limit-placeholder = Sin límite
channel-afk = Minutos de AFK
channel-afk-placeholder = Del servidor
channel-keep = Conservar este canal
channel-keep-hint = Si no, se borra después de estar vacío un rato.
channel-members-only = Solo miembros
channel-members-only-hint = Los invitados no lo ven ni pueden entrar.
channel-not-persistent-note = Este servidor no guarda canales: dura hasta que el servidor se reinicie.
channel-create = Crear canal
channel-error-name = Dale al canal un nombre de hasta 40 caracteres.
channel-error-limit = Escribí un límite de 1 o más, o dejalo vacío.
channel-error-afk = Escribí 1 o más minutos de AFK, o dejalo vacío.

menu-channel-edit = Editar canal…
menu-channel-delete = Borrar canal…
menu-channel-config-owned = Del archivo de configuración
confirm-delete-channel-title = ¿Borrar { $name }?
confirm-delete-channel-body = Todos los que están adentro pasan al canal principal.
confirm-delete-channel = Borrar canal

channel-password-for = Contraseña de { $name }
channel-wrong-password = Contraseña incorrecta. Probá de nuevo.
channel-full = Ese canal está lleno. Elegí otro.
channel-gone = Ese canal ya no existe.
channel-deny-not-permitted = No podés entrar a ese canal.

channel-denied-name-taken = Ya existe un canal con ese nombre. Elegí otro nombre.
channel-denied-no-permission = No podés cambiar este canal.
channel-denied-config-owned = Ese canal está definido en el archivo de configuración del servidor, así que acá no se puede cambiar.
channel-denied-limit = Ya tenés tantos canales como permite este servidor.
channel-denied-invalid = El servidor no aceptó esa configuración.

# ── Invites ───────────────────────────────────────────────────────────────
invite-people = Invitar gente
invite-role = Entra como
invite-expiry = Vence
invite-expiry-1h = 1 hora
invite-expiry-1d = 1 día
invite-expiry-note = Más de un día requiere el permiso Administrar invitaciones. Sin él, el servidor acorta la invitación.
invite-uses-label = Usos
invite-uses-1 = 1 uso
invite-uses-5 = 5 usos
invite-uses-10 = 10 usos
invite-uses-unlimited-option = Ilimitados
invite-create = Crear invitación
invite-copy = Copiar código
invite-copied = Código de invitación copiado
invite-share-hint = Pasá el código junto con la dirección y el puerto del servidor.

invite-uses = { $count ->
    [one] { $count } uso
   *[other] { $count } usos
}
invite-uses-unlimited = usos ilimitados
invite-expires-in = vence en { $left }
invite-never-expires = no vence
chat-invite-created = Se copió el código de invitación { $code }: { $role }, { $expiry }, { $uses }. Mandalo con la dirección y el puerto del servidor.
chat-invite-usage = Uso: /invite [guest|member|organizer] [24h|7d] [usos]
chat-invite-no-permission = No podés crear esa invitación acá.
chat-invite-role-not-allowed = Los códigos de invitación no pueden dar ese rol.

# ── The call and Channel view ─────────────────────────────────────────────
mute = Mutear
unmute = Activar micrófono
deafen = Ensordecer
undeafen = Desensordecer
ptt-tooltip = Pulsar para hablar: mantené { $key }
ptt-tooltip-unbound = Pulsar para hablar todavía no tiene tecla
share-screen = Compartir pantalla
stop-sharing = Dejar de compartir
camera-on = Encender la cámara
camera-off = Apagar la cámara
camera-flip = Cambiar de cámara
leave-call = Salir de la llamada
disconnect = Desconectar
not-in-a-call = Sin llamada

link-line = Conectado · { $ms } ms
link-line-loss = Conectado · { $ms } ms · { $loss }% perdido
link-rtt = Ida y vuelta
link-audio = Latencia de audio
link-rates = Subida · bajada
link-rates-value = { $up } · { $down } Mb/s
link-cpu = CPU
link-memory = Memoria

view-call = Llamada
view-stage = Vista del canal
view-stage-none = Entrá a un canal para ver quién está.
stage-context = { $here } acá · { $cameras } con cámara
stage-empty = Todavía no hay nadie más.
stage-more = +{ $count } más
stage-more-hint = Aparecen cuando hablan
tile-level = Nv. { $level }
watch-stream = Ver transmisión
tile-watching = Mirando
tile-watching-tip = Mostrar transmisión

# ── Sharing the screen ────────────────────────────────────────────────────
start-sharing = Empezar a compartir
share-screen-source = Pantalla
share-screen-option = { $main ->
    [yes] { $name } · { $size } · pantalla principal
    *[no] { $name } · { $size }
}
error-no-screens = No se encontró ninguna pantalla
share-visibility = Visibilidad
share-channel-only = Mi canal
share-everyone = Todos

stream-watching = Tu transmisión · { $count } viendo
stream-stats-quality = { $quality } · { $viewers } viendo
stream-stats-frame = { $kb }KB · { $ms }ms cod
stream-stats-degraded = { $fps }% fps · pérdida { $loss }%

share-denied = No podés compartir pantalla: { $why }
watch-denied = No se puede ver a { $name }: { $why }
deny-share-limit = el servidor llegó a su límite de pantallas compartidas
deny-viewer-limit = esta transmisión llegó a su límite de espectadores
deny-not-sharing = no está compartiendo su pantalla
deny-dimensions = el servidor rechazó el tamaño de la transmisión
deny-not-in-channel = esta transmisión solo se ve desde su canal
deny-not-permitted = tu rol no lo permite

share-failed-capture = No se pudo capturar tu pantalla. Revisá que baucord pueda grabarla y compartí de nuevo.
share-failed-encoder = No se pudo iniciar un codificador de video. Elegí otro en Configuración.
stream-failed-decoder = Este dispositivo no puede reproducir esta transmisión.
viewer-open-failed = No se pudo abrir la ventana de la transmisión. Los detalles están en baucord.log.

# ── The stream window ─────────────────────────────────────────────────────
viewer-title = Pantalla de { $name }
viewer-stats = { $res } · { $fps } fps · { $kbps } KB/s · { $mb } MB · búfer { $depth }/{ $target } ms · jitter { $jitter } ms
stop-watching = Dejar de ver
viewer-stream-mute = Mutear la transmisión
viewer-stream-unmute = Desmutear la transmisión
viewer-stream-volume = Volumen de la transmisión
viewer-camera-hide = Ocultar la cámara
viewer-camera-show = Mostrar la cámara
viewer-camera-move = Mover la cámara
viewer-camera-resize = Cambiar el tamaño de la cámara
viewer-rotate = Girar
viewer-unrotate = Volver a girar
viewer-fill = Ampliar hasta llenar
viewer-fit = Ajustar a la pantalla
viewer-zoom-reset = Restablecer el zoom
viewer-fullscreen = Pantalla completa
viewer-exit-fullscreen = Salir de pantalla completa

# ── Our camera ────────────────────────────────────────────────────────────
camera-starting = Encendiendo la cámara
camera-denied = No podés encender la cámara en este canal. Probá en otro canal o consultá a un admin.
camera-join-first = Entrá a un canal para encender la cámara.
camera-none = No se encontró ninguna cámara.
camera-not-allowed = baucord no tiene acceso a la cámara. Permitilo en la configuración de privacidad del sistema.
camera-unsupported = Todavía no se puede enviar la cámara desde este dispositivo.
camera-failed = La cámara no arrancó o se detuvo. Cerrá otras apps que la usen y probá de nuevo.

# ── Chat ──────────────────────────────────────────────────────────────────
chat-placeholder = Mensaje
chat-placeholder-dm = Mensaje para { $name }
send = Enviar
chat-emoji = Emojis
chat-emoji-tooltip = Emojis — o escribí :joy:
chat-attach-tooltip = Adjuntar archivo
chat-counter = { $used }/{ $max }
chat-counter-bytes = { $used }/{ $max } bytes
chat-editing = Editando tu mensaje
chat-edit-cancel = Cancelar la edición
drop-to-send = Soltá para enviar

chat-clear = Limpiar chat
chat-clear-hint = Limpiar el chat en este dispositivo
confirm-clear-chat-title = ¿Limpiar este chat?
confirm-clear-chat-body = Sus mensajes se van solo de este dispositivo; los demás conservan los suyos.

chat-empty-title = Todavía no hay mensajes
chat-empty-general = Escribí algo para todos en este servidor.
chat-empty-dm = Saludá para empezar la conversación.
chat-load-earlier = Ver mensajes anteriores
chat-no-earlier = No hay mensajes anteriores.
chat-earlier-limit = Hasta acá llega el chat en pantalla.
chat-new-messages = { $count ->
    [one] 1 mensaje nuevo
   *[other] { $count } mensajes nuevos
}
chat-newest = Mensajes más nuevos
chat-show-more = Ver más
chat-show-less = Ver menos
chat-edited-mark = (editado)
chat-deleted-placeholder = Mensaje borrado
chat-message-edited = Se editó un mensaje anterior: { $text }

menu-copy-message = Copiar mensaje
menu-select-text = Seleccionar texto
menu-show-formatting = Mostrar formato
menu-open-link = Abrir enlace
menu-open-link-to = Abrir { $link }
menu-edit-message = Editar mensaje
menu-delete-message = Borrar mensaje…
menu-report-message = Denunciar mensaje…
menu-block-author = Bloquear a quien lo envió

confirm-delete-message-title = ¿Borrar este mensaje?
confirm-delete-message-body = Se borra para todos.
confirm-delete-message-body-admin = Se borra para todos; la auditoría conserva una línea.
confirm-delete-message = Borrar mensaje

chat-too-long = Ese mensaje es muy largo. Acortalo y mandalo de nuevo.
chat-paste-too-long = Ese texto es muy largo para un mensaje. Adjuntalo como archivo.
chat-rate-limited = Estás mandando muy rápido. Probá de nuevo en { $secs } s.
chat-history-unavailable = No se pueden cargar mensajes anteriores ahora. Probá de nuevo en { $secs } s.
chat-edit-not-applied = No se pudo editar el mensaje. Puede ser muy viejo.
chat-delete-not-applied = No se pudo borrar el mensaje. Puede ser muy viejo.

# ── Activity ──────────────────────────────────────────────────────────────
activity-show = Ver la actividad
activity-hide = Ver el chat
activity-empty-title = Todavía no hay actividad
activity-empty = Las entradas, salidas, cambios de canal y pantallas compartidas aparecen acá mientras estás conectado.

chat-user-joined-channel = { $name } entró a { $channel }
chat-user-moved = { $name } pasó a { $channel }
chat-user-left = { $name } se fue
chat-user-renamed = { $old } ahora es { $new }.
chat-you-moved = Entraste a { $channel }
chat-moved-idle = Te movieron al canal AFK después de { $min } minutos sin actividad.
chat-level-up = ¡Subiste de nivel! Ahora sos nivel { $level }, con { $xp } xp.
chat-channels-updated = { $server } actualizó sus canales
chat-identity-pinned = Identidad del servidor fijada: { $fingerprint }

chat-share-started = Empezaste a compartir tu pantalla, { $quality }
chat-share-stopped = Dejaste de compartir tu pantalla
chat-peer-sharing = { $name } empezó a compartir su pantalla
chat-peer-stopped-sharing = { $name } dejó de compartir su pantalla
chat-watching = Viendo la pantalla de { $name }
chat-stopped-watching = Dejaste de ver a { $name }

chat-mic-connected = Micrófono conectado: { $name }
chat-mic-disconnected = Micrófono desconectado: { $name }
chat-speaker-connected = Salida conectada: { $name }
chat-speaker-disconnected = Salida desconectada: { $name }
chat-input-lost = Se perdió el micrófono — se usa el del sistema
chat-input-default-changed = El micrófono predeterminado ahora es { $name }
chat-output-lost = Se perdió la salida — se usa la del sistema
chat-output-default-changed = La salida predeterminada ahora es { $name }

device-warning-mic = Tu micrófono guardado, { $name }, no está conectado
device-warning-output = Tu salida guardada, { $name }, no está conectada
device-warning-both = Tu micrófono, { $mic }, y tu salida, { $output }, guardados no están conectados
# The second line of the three above.
device-warning-hint = Abrí Configuración para elegir otro dispositivo

# ── Messages ──────────────────────────────────────────────────────────────
inbox-search = Buscar una conversación
dm-list-empty = Todavía no hay mensajes directos. Elegí Mandar mensaje en el menú de alguien para empezar uno.
dm-pick = Elegí una conversación para leerla acá.
dm-direct-message = Mensaje directo
dm-note-memory = Le llega solo mientras esté conectado; este servidor no guarda nada.
dm-preview-you = Vos: { $text }
dm-status-in = En { $channel }
dm-status-online = Conectado
dm-remove = Quitar conversación

dm-failed-offline = No está conectado, y este servidor no guarda mensajes.
dm-failed-no-permission = Los mensajes directos son para miembros.
dm-failed-no-such-user = Ya no está en este servidor.
dm-failed-no-such-blob = El archivo no está en el servidor
dm-failed-unavailable = No podés escribirle a esta persona.
dm-failed-store = El servidor no pudo guardar el mensaje. Probá de nuevo.

server-conv-lead = Acá llegan las grabaciones en las que estuviste. Solo las pueden descargar quienes fueron grabados.
server-conv-read-only = Servidor solo envía; lo que respondas acá no le llega a nadie.

# ── Slash commands ────────────────────────────────────────────────────────
chat-commands-help = Comandos: { $commands }
chat-command-unknown = Comando desconocido /{ $command }. Probá /help.
chat-command-usage = Uso: /{ $command } nombre …
chat-command-usage-dm = Uso: /dm <nombre> <mensaje>
chat-command-usage-link = Uso: /link <nombre> <hash de clave, 64 dígitos hex>
chat-command-usage-unlink = Uso: /unlink <hash de clave, 64 dígitos hex>
activity-role-unknown = { $command }: acá no se conocen los roles de { $name } mientras no está conectado. Asignale uno en Administración, Usuarios.
activity-role-none-left = { $command }: { $name } se quedaría sin rol y no podría entrar a ningún canal. Antes dale otro con /grant.
chat-dm-unknown = Acá nadie se llama { $name }.
chat-admin-refused = Rechazado: { $why }.
chat-admin-no-telemetry = No llegó telemetría de esa persona en esta sesión.
activity-command-done = { $command }: listo

# ── Files and pictures ────────────────────────────────────────────────────
file-open = Abrir
file-save-again = Guardar de nuevo
file-cancel = Cancelar la transferencia
menu-open-file = Abrir archivo
menu-save-file = Guardar archivo
file-uploading-pct = Subiendo { $percent }%
file-downloading-pct = Descargando { $percent }%
file-saved = Guardado en { $path }
file-shown-in-folder = { $name } puede ejecutar programas, así que se abre su carpeta: inicialo desde ahí si confiás en él.

file-upload-failed = No se pudo subir { $name }: { $why }
file-too-large = { $name } pesa más de { $max } MB. Elegí un archivo más chico.
file-too-large-unnamed = Ese archivo pesa más de { $max } MB. Elegí uno más chico.
file-read-error = No se pudo leer { $name }.
file-read-error-unnamed = No se pudo leer ese archivo. Elegilo de nuevo.
file-pick-busy = Todavía se está leyendo el último archivo que elegiste. Probá de nuevo en un momento.
file-save-error = No se pudo guardar { $name }.
file-open-error = No se pudo abrir el archivo.
file-gone = Ese archivo ya no está en tu carpeta de Descargas
file-server-changed = El archivo no se envió porque cambiaste de servidor.
file-download-failed = { $name } ya no está en el servidor
file-failed-no-permission = No podés publicar archivos acá.
download-failed = No se pudo descargar { $name }. Probá de nuevo.

upload-deny-too-large = el archivo supera el tamaño que acepta este servidor
upload-deny-bad-type = solo se aceptan imágenes PNG, JPEG, WebP y GIF
upload-deny-bad-type-avatar = la foto de perfil tiene que ser PNG, JPEG o WebP
upload-deny-damaged = el archivo llegó dañado; probá de nuevo
upload-deny-refused = el servidor rechazó el archivo
upload-deny-quota = ya usaste tu cupo de subidas de hoy
upload-deny-full = el servidor no tiene más lugar para archivos
upload-deny-not-permitted = no podés subir archivos acá

# iOS: where to pick from, beside `files`.
pick-from-photos = Fotos

image-preview-title = Enviar imagen
image-previous = Imagen anterior
image-next = Imagen siguiente
menu-open-image = Abrir imagen
menu-copy-image = Copiar imagen
menu-save-image = Guardar imagen
image-save-filter = Imagen PNG
image-save-filter-gif = Imagen GIF
image-save-filter-jpeg = Imagen JPEG
chat-downloading-image = Descargando la imagen

chat-image-undisplayable = { $name } mandó una imagen que no se pudo mostrar
chat-image-load-error = No se pudo cargar esa imagen. Probá con otra.
chat-image-save-error = No se pudo guardar la imagen. Probá de nuevo.
chat-image-too-large = Esa imagen es muy grande para mandarla, incluso achicada. Elegí otra más chica.
chat-gif-too-large = Ese GIF pesa más de { $mb } MB. Elegí uno más chico.
chat-gif-too-big = Ese GIF mide más de { $dim } px de ancho o de alto. Elegí uno más chico.

# ── Settings: Profile ─────────────────────────────────────────────────────
tab-profile = Perfil
profile-lead = Cómo te ven los demás.
profile-no-name = Todavía sin apodo
profile-nickname-hint = Te renombra para todos mientras estés conectado.
profile-name-color = Color del nombre
name-color-default = Color predeterminado
profile-name-style = Estilo del nombre
name-style-normal = Normal
name-style-bold = Negrita
name-style-italic = Cursiva
profile-avatar-choose = Elegir foto…
profile-avatar-remove = Quitar foto
profile-avatar-error = No se pudo usar esa foto. Elegí otra.
profile-avatar-refused = El servidor no aceptó la foto: { $why }
profile-role-line = En { $server }: { $role } · Nivel { $level }
profile-role-line-no-level = En { $server }: { $role }
profile-not-connected = No estás conectado. Tu rol aparece acá cuando te conectes.

rename-denied-rate-limited = Esperá 30 segundos entre cambios de apodo.
profile-denied-reserved-color = Los nombres dorados son para admins. Elegí otro color.
profile-denied-low-contrast = Ese color se lee mal en el chat. Elegí otro.
profile-denied-rate-limited = Esperá 30 segundos entre cambios de perfil.
profile-denied-locked = Un admin bloqueó tu perfil.
profile-denied-bad-avatar = El servidor no aceptó esa foto. Elegí otra.

identity-header = Identidad
identity-note = Esta clave es quién sos en cada servidor. Exportala para usar otro dispositivo.
identity-export = Exportar
identity-import = Importar
identity-regenerate = Regenerar
identity-missing = sin clave de identidad
identity-exported = Identidad exportada.
identity-imported = Identidad importada. Reconectá para usarla.
identity-regenerated = Nueva identidad creada. La próxima conexión necesita una invitación.
identity-older-kept = { $done } Una clave anterior quedó en { $file }.
identity-restored = Identidad anterior restaurada. Reconectá para usarla.
identity-failed = No se pudo usar el archivo de la clave. Los detalles están en baucord.log.

blocked-header = Personas bloqueadas
blocked-lead = No ves sus mensajes ni escuchás su voz, y no te pueden mandar mensajes directos. No se les avisa.
blocked-none = Nadie
blocked-not-connected = Conectate a un servidor para ver a quién bloqueaste ahí.

account-delete-header = Borrar tu cuenta
account-delete-lead = Tu cuenta en { $server }.
account-delete-note = Borra tu cuenta en este servidor y todo lo que publicaste ahí: mensajes, archivos, mensajes directos. No se puede deshacer. Para volver a entrar necesitás una invitación nueva.
account-delete = Borrar cuenta
account-delete-confirm = Borrar todo
account-deleting = Borrando
account-delete-last-admin = Sos el único admin de este servidor. Hacé admin a otra persona primero y después borrá tu cuenta.
account-deleted = Se borró tu cuenta en { $server }, con todo lo que publicaste ahí. Para volver a entrar vas a necesitar una invitación nueva.

color-red = Rojo
color-orange = Naranja
color-coral = Coral
color-lime = Lima
color-green = Verde
color-emerald = Esmeralda
color-teal = Verde azulado
color-sky = Celeste
color-blue = Azul
color-indigo = Índigo
color-violet = Violeta
color-orchid = Orquídea
color-pink = Rosa
color-sage = Salvia
color-silver = Plateado
color-white = Blanco
color-gold = Dorado

# ── Settings: Appearance ──────────────────────────────────────────────────
tab-appearance = Apariencia
appearance-lead = Se aplica a todas las ventanas, enseguida.
theme = Tema
theme-graphite = Grafito
theme-black = Negro
highlight = Color de realce
highlight-hint = Marca lo elegido, lo enfocado y lo no leído.
highlight-cobalt = Cobalto
highlight-cyan = Cian
text-size = Tamaño del texto
text-size-small = Chico
text-size-default = Normal
text-size-large = Grande
text-size-larger = Más grande

# ── Settings: General ─────────────────────────────────────────────────────
tab-general = General
general-lead = Idioma, inicio, chat, archivos y privacidad.
language = Idioma
language-system = Idioma del sistema
language-note = Se aplica enseguida. El historial del chat conserva su idioma original.
startup-header = Inicio
startup-auto-connect = Conectar al abrir
startup-auto-connect-hint = Entra al servidor predeterminado; necesita un apodo.
startup-minimized = Iniciar en la bandeja
startup-minimized-hint = Oculta hasta abrirla desde el ícono de la bandeja.
startup-check-updates = Buscar actualizaciones al abrir
chat-show-timestamps = Mostrar la hora de los mensajes
chat-compact-rows = Filas compactas
chat-image-size = Tamaño de imagen al enviar
chat-image-size-hint = Las imágenes más grandes se achican para entrar.
image-size-max = Máximo, 10 MB
files-note = Tu configuración, tu clave de identidad y tu foto están en esta carpeta.
about-open-config = Abrir carpeta de configuración
privacy-header = Privacidad
privacy-note = Un servidor conectado ve tu apodo, el id de tu clave, tus roles, tu nivel y tu canal.
privacy-more = Más sobre lo que ven los servidores
privacy-detail = Con la telemetría activada, un servidor también recibe una línea cada 10 segundos: latencia de ida y vuelta, pérdida de paquetes, los nombres de tus dispositivos de audio, tu cámara y tus codificadores de video, tu versión de la app y tu sistema. Sus admins pueden leer la última línea.
telemetry-send = Enviar telemetría a los servidores
telemetry-send-hint = Ayuda a los admins de un servidor a ver por qué una llamada suena o se ve mal. Apagada, nada de eso sale de este dispositivo; las llamadas funcionan igual.

reset-defaults = Restablecer
reset-confirm-title = ¿Restablecer toda la configuración?
reset-confirm-body = Los servidores, el apodo y la foto también vuelven a los valores predeterminados.
reset-confirm = Restablecer todo

# ── Settings: Audio ───────────────────────────────────────────────────────
tab-audio = Audio
audio-lead = Los cambios se aplican enseguida.
audio-devices-header = Dispositivos
audio-input-device = Micrófono
audio-output-device = Salida
audio-output-device-phone = Reproducir el sonido por
audio-output-hint-phone = Llamadas y sonido de las transmisiones. En automático usa los auriculares si hay unos conectados; si no, el parlante.
audio-system-default = Predeterminado del sistema
audio-route-speaker = Parlante
audio-route-earpiece = Auricular del teléfono
audio-route-wired = Auriculares con cable

audio-input-header = Tu voz
audio-transmission = Modo del micrófono
audio-vad = Detección de voz
audio-vad-hint = Tu voz se envía cada vez que supera la sensibilidad de abajo.
audio-ptt-hint = Mantené { $key } para hablar.
audio-ptt-unbound = Todavía no hay tecla. Asigná una en Teclado.
audio-capture-level = Nivel
audio-input-gain = Ganancia
audio-gate-hint = El sonido por debajo de la línea roja no se envía.
audio-sensitivity-line = Sensibilidad: { $name }
sensitivity-very-high = Muy alta
sensitivity-high = Alta
sensitivity-medium = Media
sensitivity-low = Baja
sensitivity-very-low = Muy baja
audio-test-mic = Probar micrófono
audio-stop-testing = Detener prueba
audio-test-hint = Escuchá tu propio micrófono. Los demás no te van a escuchar.
audio-testing-hint = Probando. Los demás no te escuchan.
audio-testing-hint-delayed = Decí algo: lo vas a escuchar medio segundo después. Los demás no te escuchan.
audio-output-header = Lo que escuchás

audio-aec = Cancelación de eco
audio-aec-hint = Evita que los demás se escuchen a sí mismos por tus parlantes. En automático no toca los auriculares.
audio-aec-hint-windows = Evita que los demás se escuchen a sí mismos por tus parlantes. En automático no toca los auriculares. Con parlantes, Windows puede bajar el volumen de otras apps mientras estás en un canal.
audio-aec-hint-android = Evita que los demás se escuchen a sí mismos por el parlante. En automático no toca los auriculares. Con el parlante, el teléfono trata la voz como una llamada: los botones de volumen ajustan el volumen de llamada.
audio-aec-hint-ios = Evita que los demás se escuchen a sí mismos por el parlante. En automático no toca los auriculares. Con el parlante, el iPhone trata la voz como una llamada: los botones de volumen ajustan el volumen de llamada y las otras apps suenan un poco más bajo.
audio-aec-auto = Automática, solo con parlantes
audio-aec-always = Siempre
audio-aec-off = Desactivada
aec-status-on = Activa — está funcionando la cancelación de eco de tu dispositivo.
aec-status-headphones = Desactivada — estás con auriculares.
aec-status-no-canceller = No disponible — este dispositivo no tiene cancelación de eco.
aec-status-canceller-off = No disponible — la cancelación de eco no se pudo activar. Los detalles están en baucord.log.
aec-status-refused = No disponible — el sistema no abrió el audio de llamada. Los detalles están en baucord.log.
aec-status-unsupported = Todavía no está disponible en este sistema.
aec-status-idle = Se aplica cuando entrás a un canal.
aec-lowering = Windows baja el volumen de tus otras apps mientras estás en un canal, y no dejó que baucord lo desactive. En la configuración de sonido de Windows, pestaña Comunicaciones, elegí "No hacer nada".
aec-lowering-fix = Abrir configuración de sonido
aec-lowering-told = Windows está bajando el volumen de tus otras apps. En Configuración está cómo evitarlo.

voice-failed-playback = No se pudieron abrir los parlantes ni los auriculares. Elegí una salida en Configuración.
voice-failed-microphone = No se pudo abrir el micrófono. Revisá que baucord pueda usarlo, o elegí otro en Configuración.
voice-failed-input = No se pudo cambiar a ese micrófono. Elegí otro en Configuración.
voice-failed-output = No se pudo cambiar a esa salida. Elegí otra en Configuración.

# ── Settings: Camera ──────────────────────────────────────────────────────
camera-lead = La cámara que enviás en un canal.
camera-first = Primera cámara
camera-quality-default = { $size }, predeterminada
camera-quality-hint = El video más grande que enviás. Baja solo, hasta 480p como mínimo, cuando quienes miran pierden paquetes.
camera-mirror = Ver mi cámara como en un espejo
camera-mirror-hint = Tu recuadro te muestra como un espejo. Los demás siempre te ven del lado correcto.
camera-preview-header = Vista previa
camera-preview-hint = Mirá tu cámara acá antes de encenderla en un canal.
camera-preview-start = Vista previa
camera-preview-stop = Detener vista previa

# ── Settings: Stream ──────────────────────────────────────────────────────
tab-stream = Transmisión
stream-lead = Valores iniciales de tu pantalla compartida. El diálogo de compartir abre con estos.
stream-video-header = Video
stream-resolution = Resolución
stream-frame-rate = Cuadros por segundo
stream-fps = { $fps } fps
stream-quality-hint = 1080p a 60 pide un codificador de GPU; 1440p va a 30.
stream-encoder = Codificador
stream-encoder-gpu = GPU
stream-encoder-cpu = CPU, x264
stream-encoder-hint = Automático usa la GPU cuando puede; GPU solo no arranca sin una.
stream-sharing-header = Compartir
stream-pointer = Mostrar el puntero
stream-pointer-hint = Apagalo si aparece en el lugar equivocado.
stream-gpu-header = Prioridad de codificación de la transmisión
stream-gpu-priority = Priorizar la transmisión sobre los juegos
stream-gpu-priority-hint = Corre la captura y la codificación de la transmisión por delante de los juegos en la GPU.

# ── Settings: Sounds and notifications ────────────────────────────────────
tab-sounds = Sonidos
sounds-lead = Qué eventos hacen sonar algo.
sounds-enabled = Reproducir sonidos
sounds-events-header = Eventos
sounds-join-leave = Alguien entra o sale de tu canal
sounds-share-started = Alguien en tu canal empieza o deja de compartir
sounds-viewer-joined = Alguien empieza a ver tu transmisión
sounds-viewer-joined-hint = Más suave, y solo lo escuchás vos.
sounds-mute-toggle = Te silenciás o ensordecés
sounds-mute-toggle-hint = Una nota suave: más grave al silenciarte, más aguda al volver.
sounds-mention = Un mensaje te nombra
sounds-mention-hint = Tu apodo como palabra completa, o @apodo.
sounds-dm = Llega un mensaje directo

notifs-header = Notificaciones
notifs-lead = Mientras baucord está en segundo plano y sigue conectado. Los modos silencio y No molestar del teléfono valen acá, y también para los sonidos de mensajes de arriba.
notifs-messages = Mensajes directos
notifs-messages-hint = El mensaje y quién lo mandó; tocá para abrir la conversación.
notifs-first-join = Alguien empieza una llamada
notifs-first-join-hint = La primera persona que entra a un canal cuando están todos vacíos. Como mucho una vez cada 10 minutos.

# ── Settings: Keyboard ────────────────────────────────────────────────────
tab-keyboard = Teclado
keybinds-hint = Apretá el botón de una acción y después las teclas. Esc cancela, Retroceso borra.
keybinds-access = macOS deja que baucord vea tus atajos mientras estás en otra app solo con el permiso de Accesibilidad. Hasta tenerlo, una tecla asignada funciona igual, pero macOS se la saca a la app en la que estás: ahí no escribe nada.
keybinds-access-ask = Permitir en Ajustes del Sistema…
keybind-not-set = Sin asignar
keybind-press-combo = Apretá una combinación
action-toggle-mute = Mutear o activar el micrófono
action-toggle-deafen = Ensordecer o desensordecer

# ── Settings: Servers ─────────────────────────────────────────────────────
tab-servers = Servidores
servers-lead = Servidores guardados; el predeterminado es con el que arranca la pantalla de conexión.
server-add = Agregar servidor
server-new-name = Servidor nuevo
server-default = Predeterminado
server-make-default = Usar como predeterminado
server-removed = Se quitó { $name }
server-editor-header = Servidor elegido
server-ip = Dirección IP
server-port = Puerto
server-invite-note = Se manda una sola vez, en tu primera visita; después la clave de este dispositivo es el login.
server-fingerprint = Identidad del servidor
server-config-note = Se aprende en la primera conexión y queda fijada. Para verificar el servidor de antemano, pegá su SHA256:… o la línea con su dirección del registro de inicio del servidor. Se aplica en la próxima conexión.
server-name-error-empty = Escribí un nombre.
server-name-error-taken = Otro servidor ya tiene ese nombre. Elegí otro.
server-ip-error = Escribí una dirección IP, como 192.168.1.20.
server-port-error = Escribí un puerto del 1 al 65535.
server-fingerprint-error = Pegá la identidad completa, desde SHA256: en adelante.

# ── Settings: Debug ───────────────────────────────────────────────────────
tab-debug = Depuración
debug-lead = El registro de la app y cómo compartirlo.
log-level = Nivel del registro
log-level-hint = Cuánto guarda baucord.log. Debug cuando reportás un problema.
log-level-error = Solo errores
log-level-warn = Advertencias
log-level-info = Info, el predeterminado
log-level-debug = Debug
log-level-trace = Trace, todo
debug-log-header = Registro
debug-log-file = Archivo de registro: { $path }, { $size }
debug-no-log-file = Esta compilación escribe el registro en la terminal, no en un archivo.
debug-tail-label = Últimas 100 líneas
debug-tail-empty = Todavía no hay nada registrado.
debug-copy-log = Copiar registro
debug-send-log = Enviar registro al servidor
debug-send-hint = Enviar le manda al admin del servidor hasta 2 MB del registro, una vez cada 10 minutos.
debug-clear-log = Borrar registro
debug-copied = Se copiaron los últimos { $size } del registro.
debug-copy-empty = No hay nada para copiar: el registro está vacío.
debug-copy-failed = No se pudo copiar el registro.
debug-sent = Se enviaron { $size } del registro a { $server }.
debug-send-wait = Ya lo mandaste: el servidor acepta uno cada 10 minutos. Probá de nuevo en { $minutes } min.
debug-send-offline = Primero conectate a un servidor.
debug-send-empty = No hay nada para mandar: el registro está vacío.
debug-cleared = Registro borrado
debug-restored = Registro recuperado
debug-restore-failed = No se pudo recuperar el registro. Está en baucord.log.old.
debug-clear-failed = No se pudo borrar el registro.
debug-read-failed = No se pudo leer el registro.

# ── Settings: About, Credits and Licenses ─────────────────────────────────
tab-about = Acerca de baucord
about-header = Acerca de
about-running-from = Se ejecuta desde: { $path }
about-config-file = Archivo de configuración: { $path }
about-built-with = Hecho con
tech-rust = Rust — lenguaje de programación
tech-slint = Slint — interfaz de usuario
tech-quinn = quinn-proto — transporte QUIC
tech-ffmpeg = FFmpeg — codificación y decodificación de video
tech-xcap = Xcap — captura de pantalla
tech-cpal = CPAL — entrada/salida de audio
tech-opus = Opus — códec de audio
tech-rnnoise = RNNoise — supresión de ruido
tech-rubato = Rubato — remuestreo de audio

tab-credits = Créditos
credits-super-testers = Súper beta testers
credits-beta-testers = Beta testers

tab-licenses = Licencias
licenses-title = Licencias de código abierto
licenses-lead = baucord es software libre bajo la Apache License 2.0, hecho sobre el software de código abierto de abajo. Cada parte mantiene su propia licencia; abrí una para leerla.
licenses-section-components = Componentes
licenses-section-crates = Crates de Rust, { $count }
licenses-crates-count = { $count ->
    [one] 1 crate
   *[other] { $count } crates
}
licenses-used-by = Lo usan: { $crates }

# ── Admin ─────────────────────────────────────────────────────────────────
admin-title = Administración
admin-refresh = Actualizar
admin-now = ahora
admin-yours = tuyo
admin-people = { $count ->
    [one] { $count } persona
   *[other] { $count } personas
}

admin-users = Usuarios
admin-users-lead = Todos los que el servidor conoce, conectados o no. Las acciones quedan en la auditoría con el motivo.
admin-users-none = Todavía no hay nadie.
admin-actions = Acciones
admin-actions-for = Acciones para { $name }
admin-role-of = Rol de { $name }
admin-set-role = Asignar rol…
admin-ban = Banear
admin-reset-profile = Restablecer perfil
admin-purge = Borrar su cuenta
admin-confirm-purge = ¿Borrar la cuenta de { $name }?
admin-confirm-purge-text = Borra su cuenta, claves, roles y mensajes. No se puede deshacer. Si puede volver, mejor baneá.
admin-confirm-reset-profile = ¿Restablecer el perfil de { $name }?
admin-confirm-reset-profile-text = Restablece el color y el estilo del nombre y la foto. Puede volver a ponerlos después.

admin-roles = Roles
admin-roles-lead = Conjuntos de permisos. La posición de un rol sigue a lo que puede hacer.
admin-roles-none = Todavía no hay roles.
admin-builtin = integrado
admin-edit = Editar
admin-delete = Borrar
admin-role-new = Rol nuevo
admin-role-editing = Editar rol
admin-roles-back = Volver a los roles
admin-role-name-placeholder = streamer
admin-role-name-hint = 1–32 letras minúsculas, dígitos y guiones.
admin-role-permissions = Qué puede hacer
admin-role-rank-hint = La posición del rol para moderar sigue a sus permisos: todo lo que tiene un miembro queda por encima de los miembros, todo lo de un organizador por encima de los organizadores.
admin-role-save = Guardar rol
admin-standing-admin = admin
admin-standing-above-organizers = por encima de organizadores
admin-standing-above-members = por encima de miembros
admin-standing-above-guests = por encima de invitados
admin-confirm-delete-role = ¿Borrar el rol { $name }?
admin-confirm-delete-role-text = Quien lo tenga lo pierde ahora; sus otros roles quedan.

admin-role-badge = Insignia
role-icon-none = Sin insignia
role-icon-star = Estrella
role-icon-crown = Corona
role-icon-shield = Escudo
role-icon-wrench = Llave inglesa
role-icon-zap = Rayo
role-icon-flame = Llama
role-icon-heart = Corazón
role-icon-gem = Gema
role-icon-trophy = Trofeo
role-icon-sword = Espada
role-icon-music = Música
role-icon-gamepad = Mando
role-icon-video = Video
role-icon-mic = Micrófono
role-icon-eye = Ojo
role-icon-bot = Robot
role-color-none = Sin color

perm-all = Todo
perm-join = Entrar a los canales
perm-speak = Hablar en los canales
perm-text = Escribir en el chat
perm-dm = Enviar mensajes directos
perm-share = Compartir pantalla
perm-camera = Encender su cámara
perm-upload = Subir archivos
perm-record = Grabar canales
perm-invite = Crear invitaciones
perm-create-channels = Crear canales
perm-manage-own-channels = Administrar sus propios canales
perm-manage-channels = Administrar todos los canales
perm-disconnect = Desconectar gente
perm-kick = Expulsar gente
perm-ban = Banear gente
perm-mute = Mutear gente
perm-restrict = Restringir gente
perm-delete-messages = Borrar mensajes de otros
perm-manage-roles = Administrar roles
perm-manage-users = Administrar usuarios
perm-manage-invites = Administrar invitaciones
perm-bypass-limits = Ignorar los límites de pantalla y archivos
perm-gold = Nombre dorado
perm-panel = Abrir el panel de administración
perm-admin-channel = Ver la auditoría en vivo

admin-restrictions = Restricciones
admin-restrictions-lead = Baneos, silencios y bloqueos vigentes.
admin-restrictions-none = No hay restricciones vigentes.
admin-restriction-by = { $why ->
    [given] { $reason } · por { $by }
    *[none] Por { $by }
}
admin-lift = Levantar
restriction-for = Por { $left }
restriction-server = Baneo
restriction-voice = Voz muteada
restriction-text = Chat muteado
restriction-dm = Mensajes directos bloqueados
restriction-upload = Subida de archivos bloqueada
restriction-share = Pantalla compartida bloqueada
restriction-profile = Perfil bloqueado

admin-invites = Invitaciones
admin-invites-lead = Códigos que dan entrada, y cuántas veces se usaron.
admin-invites-none = Todavía no hay invitaciones.
admin-revoke = Revocar
admin-revoked = revocada
admin-confirm-revoke = ¿Revocar la invitación { $code }?
admin-confirm-revoke-text = El código deja de admitir a nadie. Quienes ya entraron se quedan.

admin-channels-lead = Los del archivo de configuración no se pueden borrar acá.
admin-channels-none = Todavía no hay canales.
admin-config-owned = del archivo de configuración

admin-files-lead = Todo lo guardado en el servidor, con quién lo subió.
admin-files-none = No hay archivos guardados.
admin-blobs-line = { $count ->
    [one] { $count } archivo, { $used } de { $cap }
   *[other] { $count } archivos, { $used } de { $cap }
}
admin-refs = { $count ->
    [one] en { $count } mensaje
   *[other] en { $count } mensajes
}
admin-confirm-delete-file = ¿Borrar este archivo?
admin-confirm-delete-file-text = Se borra del servidor. Los mensajes conservan su tarjeta, pero Guardar dirá que ya no está.

admin-reports = Denuncias
admin-reports-lead = Lo que la gente denunció a los moderadores, lo más nuevo primero.
admin-reports-show-resolved = Mostrar denuncias atendidas
admin-reports-none = No hay denuncias abiertas.
admin-reports-none-handled = No hay denuncias atendidas.
admin-reports-by = Denunciado por { $name }
admin-reports-by-gone = Denunciado por una cuenta borrada
admin-reports-resolve = Marcar atendida
admin-reports-what-general = un mensaje en el chat
admin-reports-what-dm = un mensaje directo
admin-reports-what-person = la persona

admin-audit = Auditoría
admin-audit-lead = Quién hizo qué, lo más nuevo primero.
admin-audit-none = Todavía no hay nada en la auditoría.
admin-audit-more = Mostrar anteriores
admin-col-when = Cuándo
admin-col-who = Quién
admin-col-what = Qué
admin-col-target = Sobre
admin-col-detail = Detalles

admin-act-join = entró
admin-act-kick = expulsó
admin-act-disconnect = desconectó
admin-act-move = movió
admin-act-roles = asignó roles
admin-act-purge = borró la cuenta de
admin-act-user-delete = borró, a pedido de su dueño, la cuenta
admin-act-restrict = restringió
admin-act-lift = levantó una restricción
admin-act-message-delete = borró un mensaje
admin-act-invite-create = creó una invitación
admin-act-invite-revoke = revocó una invitación
admin-act-key-link = vinculó una clave
admin-act-key-unlink = desvinculó una clave
admin-act-profile-reset = restableció un perfil
admin-act-role-create = creó un rol
admin-act-role-edit = editó un rol
admin-act-role-delete = borró un rol
admin-act-channel-create = creó un canal
admin-act-channel-edit = editó un canal
admin-act-channel-delete = borró un canal
admin-act-blob-delete = borró un archivo
admin-act-recording-start = empezó a grabar
admin-act-recording-stop = dejó de grabar
admin-act-recording-fail = falló una grabación
admin-act-report-message = denunció un mensaje de
admin-act-report-user = denunció a
admin-act-report-resolve = atendió la denuncia

admin-server-lead = Los contadores del servidor.
admin-stat-version = Versión
admin-stat-uptime = En marcha
admin-stat-online = Conectados
admin-stat-users = Usuarios conocidos
admin-stat-blobs = Archivos guardados
admin-storage = { $used } de { $cap } usados
admin-stat-persistence = Guarda en disco
admin-persistent-on = sí, SQLite
admin-persistent-off = no, solo en memoria
admin-stat-queue = Cola de escritura
admin-stat-dropped = Escrituras perdidas
admin-stat-errors = Errores de escritura

admin-error-no-permission = no podés hacer eso
admin-error-no-user = no existe ese usuario
admin-error-no-restriction = no existe esa restricción
admin-error-no-invite = no existe esa invitación
admin-error-no-role = no existe ese rol
admin-error-no-channel = no existe ese canal
admin-error-outranked = tiene tu mismo rango o uno mayor
admin-error-last-admin = el último administrador sigue siendo administrador
admin-error-yourself = no podés hacerte eso a vos mismo

# ── Recordings and transcripts ────────────────────────────────────────────
recording-start = Empezar a grabar
recording-stop = Dejar de grabar
recording-tip = Grabando, empezó { $name } · { $elapsed }
recording-joined-toast = Este canal se está grabando.
recording-not-in-it = No se graba
recording-stop-title = ¿Dejar de grabar { $channel }?
recording-stop-body = { $count ->
    [one] El archivo le llega a la única persona que estaba cuando empezó.
   *[other] El archivo les llega a las { $count } personas que estaban cuando empezó.
}
recording-stop-body-unknown = El archivo les llega a las personas que estaban cuando empezó.
recording-stop-body-outside = Empezó antes de que llegaras, así que no estás en la grabación.
recording-keep = Seguir grabando

recording-ready = Tu grabación de { $channel } está lista en Mensajes, en Servidor.
recording-card = Grabación de { $channel }, { $duration }, empezada por { $name }
recording-transcript-ready = La transcripción de { $channel } está lista en Mensajes, en Servidor.
recording-transcript-card = Transcripción de { $channel }: quién dijo qué y cuándo. Texto, JSON y subtítulos.
recording-remove = Quitar grabación…
recording-remove-title = ¿Quitar esta grabación?
recording-remove-body = No vas a poder descargarla de nuevo.

activity-recording-started = { $name } empezó a grabar { $channel }
activity-recording-stopped-by = { $name } dejó de grabar { $channel } después de { $duration }
# $why it ended on its own.
activity-recording-ended = { $why ->
    [stopped] Se detuvo la grabación de { $channel } después de { $duration }.
    [empty] La grabación de { $channel } terminó después de { $duration }: se fueron todos.
    [time-limit] La grabación de { $channel } terminó después de { $duration }: llegó al tiempo máximo.
    [storage] La grabación de { $channel } terminó después de { $duration }: el servidor se quedó sin lugar.
    [channel-gone] La grabación de { $channel } terminó después de { $duration }: se borró el canal.
    [restart] La grabación de { $channel } terminó después de { $duration }: el servidor se reinició.
    *[interrupted] La grabación de { $channel } terminó después de { $duration }: se interrumpió.
}

recording-join-first = Entrá al canal para grabarlo.
recording-denied-permission = Tu rol no permite grabar.
recording-denied-already = Este canal ya se está grabando.
recording-denied-not-recording = Este canal no se está grabando.
recording-denied-unavailable = Este servidor no graba.
recording-denied-busy = Hay demasiadas grabaciones en curso en este servidor. Probá más tarde.
recording-denied-storage = El servidor no tiene más lugar para grabaciones.
recording-denied-old-clients = Alguien en este canal usa un baucord viejo que no puede mostrar que se está grabando. Pedile que actualice y probá de nuevo.

# ── Update ────────────────────────────────────────────────────────────────
splash-checking = Buscando actualizaciones
update-available-heading = Nueva versión disponible
update-version-info =
    Tu versión: { $current }
    Última versión: { $latest }
update-now = Actualizar
update-not-now = Ahora no
update-downloading-heading = Descargando la actualización v{ $version }
update-progress = { $percent }%
update-downloaded-heading = Actualización descargada
update-ready-info = Lista para instalar. baucord se reinicia solo.
update-install-restart = Instalar y reiniciar
update-failed-heading = Falló la descarga
update-failed-body = Revisá tu conexión y probá de nuevo.
update-continue = Seguir sin actualizar
update-install-failed = No se pudo instalar la actualización. Los detalles están en baucord.log.

# ── Tray and notifications ────────────────────────────────────────────────
tray-show = Mostrar baucord
tray-tip-muted = baucord — muteado
tray-tip-deafened = baucord — ensordecido
# One item per person in our channel: it mutes them for you alone.
tray-mute-person = Silenciar a { $name } para mí
tray-unmute-person = Dejar de silenciar a { $name } para mí

notif-channel-voice = Conexión al servidor
notif-channel-activity = Llamadas que empiezan
notif-connected-title = Conectado a { $server }
notif-connected-text = Tocá para abrir baucord.
notif-dm-file = Mandó un archivo: { $name }
notif-first-join-text = La primera persona en una llamada en { $server }.

# ── Errors: the connection ────────────────────────────────────────────────
error-invalid-address = Poné la dirección IP y el puerto del servidor en Configuración.
error-no-identity = No se pudo leer tu clave de identidad en { $path }. Restaurala de una copia y reiniciá.
error-local = No se pudo iniciar la conexión. Los detalles están en baucord.log.
error-outdated = baucord y este servidor usan versiones distintas. Actualizá baucord; si ya está al día, hay que actualizar el servidor.
error-server-full = El servidor está lleno en este momento.
error-refused-rate-limited = Demasiados intentos fallidos. Esperá un minuto y probá de nuevo.
error-identity-changed = La identidad de este servidor cambió, así que no se envió nada. Se esperaba { $expected }, se recibió { $observed }. Si su admin confirma la clave nueva, borrá la identidad en Configuración, en Servidores, y conectate de nuevo.
error-banned = { $how ->
    [forever] Estás baneado de este servidor hasta que un moderador levante el baneo.
    [forever-why] Estás baneado de este servidor hasta que un moderador levante el baneo: { $reason }
    [timed-why] Estás baneado de este servidor por { $left }: { $reason }
    *[timed] Estás baneado de este servidor por { $left }.
}
# $why: `given` when the admin wrote a reason.
removed-disconnected = { $why ->
    [given] { $by } te desconectó: { $reason }
    *[none] { $by } te desconectó.
}
removed-kicked = { $why ->
    [given] { $by } te expulsó: { $reason } — para volver necesitás una invitación nueva.
    *[none] { $by } te expulsó. Para volver necesitás una invitación nueva.
}
removed-banned = { $how ->
    [forever] { $by } te baneó hasta que un moderador levante el baneo.
    [forever-why] { $by } te baneó hasta que un moderador levante el baneo: { $reason }
    [timed-why] { $by } te baneó por { $left }: { $reason }
    *[timed] { $by } te baneó por { $left }.
}
removed-replaced = Te conectaste desde otro lado, así que esta sesión se cerró.

# The technical reason is in baucord.log.
error-lost-timeout = El servidor dejó de responder. Revisá tu conexión a internet.
error-lost-reset = Tu conexión se quedó muda y el servidor cerró la sesión. Revisá tu conexión a internet.
error-lost-unreachable = No se puede llegar al servidor. Revisá su dirección y puerto, y tu conexión.
error-lost-restart = El servidor se está reiniciando.
error-lost-generic = Se perdió la conexión. Apretá Conectar para intentar de nuevo.
error-reconnecting = Reconectando en { $secs } s
error-lost-gave-up = No se pudo reconectar. Apretá Conectar para probar de nuevo.

# ── Shared: words, spans and dates ────────────────────────────────────────
name = Nombre
server = Servidor
channels = Canales
chat = Chat
messages = Mensajes
files = Archivos
camera = Cámara
volume = Volumen
quality = Calidad
reason = Motivo
optional = Opcional
automatic = Automático
loading = Cargando
remove = Quitar
cancel = Cancelar
close = Cerrar
save = Guardar
back = Volver
undo = Deshacer
settings = Configuración
quit = Salir
unknown = Desconocido
unknown-device = dispositivo desconocido
push-to-talk = Pulsar para hablar
# Who did it, when no person did.
by-the-server = servidor

duration-10m = 10 minutos
duration-30m = 30 minutos
duration-2h = 2 horas
duration-24h = 24 horas
duration-7d = 7 días
duration-30d = 30 días
duration-forever = Hasta que se levante

span-days = { $n } d
span-hours = { $n } h
span-minutes = { $n } min
span-seconds = { $n } s
span-days-hours = { $d } d { $h } h
span-hours-minutes = { $h } h { $m } min
span-ago = hace { $span }

chat-day-today = Hoy
chat-day-yesterday = Ayer
chat-day-label = { $weekday }, { $day } de { $month }
chat-day-label-year = { $weekday }, { $day } de { $month } de { $year }
inbox-date = { $day } { $month }
inbox-date-year = { $day } { $month } { $year }

weekday-mon = lunes
weekday-tue = martes
weekday-wed = miércoles
weekday-thu = jueves
weekday-fri = viernes
weekday-sat = sábado
weekday-sun = domingo

month-1 = enero
month-2 = febrero
month-3 = marzo
month-4 = abril
month-5 = mayo
month-6 = junio
month-7 = julio
month-8 = agosto
month-9 = septiembre
month-10 = octubre
month-11 = noviembre
month-12 = diciembre

month-short-1 = ene
month-short-2 = feb
month-short-3 = mar
month-short-4 = abr
month-short-5 = may
month-short-6 = jun
month-short-7 = jul
month-short-8 = ago
month-short-9 = sep
month-short-10 = oct
month-short-11 = nov
month-short-12 = dic

menu-cut = Cortar
menu-copy = Copiar
menu-paste = Pegar

window-minimize = Minimizar
window-maximize = Maximizar
window-restore = Restaurar
