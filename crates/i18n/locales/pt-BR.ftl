# ── Connect ───────────────────────────────────────────────────────────────
app-tagline = Temos discord em casa
nickname = Apelido
nickname-error = Digite um apelido.
nickname-taken = Esse apelido já está em uso aqui. Escolha outro.
fallback-username = Usuário{ $id }
invite-code = Código de convite
invite-code-placeholder = ex. K7FQ-2MX9-ABCD
server-manage = Gerenciar servidores
connect = Conectar
terms-link = Ao conectar, você concorda com os termos
# iOS apps never close themselves: what /quit says there.
quit-ios = No iPhone, os apps são fechados pelo seletor de apps: deslize para cima a partir da borda inferior, pare um instante e deslize o baucord para cima.

connect-need-invite = Este servidor pede um código de convite. Digite o seu e aperte Conectar.
connect-invite-expired = Esse código de convite expirou. Peça um novo.
connect-invite-revoked = Esse código de convite foi revogado. Peça um novo.
connect-invite-exhausted = Esse código de convite não tem mais usos. Peça um novo.
connect-invite-unknown = Esse não é um código de convite válido. Confira e tente de novo.
error-invite-code-malformed = Isso não é um código de convite. Um código é assim: K7FQ-2MX9-ABCD.
connect-key-retired = Este dispositivo foi desvinculado do seu usuário neste servidor. Peça a um admin para vinculá-lo de novo; regenerar sua identidade em Configurações faz de você um novo usuário em todos os servidores.

# ── Lobby and roster ──────────────────────────────────────────────────────
voice-header = Voz
lobby-banner = Entre em um canal para começar a falar.
lobby-mic-hint = Entre em um canal para falar
users-count = { $count ->
    [one] 1 pessoa aqui
   *[other] { $count } aqui
}
banner-not-persistent = Este servidor não guarda nada entre reinícios: papéis, convites e banimentos duram até ele parar.
channel-join = Entrar no canal

is-muted = Silenciado
is-deafened = Ensurdecido
live = Ao vivo
rec-label = REC
card-offline = Offline
tooltip-level = Nível { $level }
card-xp-line = { $have } / { $need } xp para o nível { $next }
tooltip-telemetry-age = Telemetria { $ago }
tooltip-no-telemetry = Ainda não chegou telemetria dessa pessoa.

channel-flag-afk = AFK
channel-flag-temporary = temporário
channel-flag-password = com senha
channel-flag-permanent = permanente
channel-list-limit = limite { $limit }

role-guest = Convidado
role-member = Membro
role-organizer = Organizador
role-admin = Admin

# ── A person's menu, reporting and blocking ───────────────────────────────
menu-message = Enviar mensagem
menu-show-profile = Ver perfil
menu-mute-for-me = Silenciar para mim
menu-unmute-for-me = Reativar som para mim
volume-reset = Redefinir volume
menu-block = Bloquear
menu-unblock = Desbloquear
menu-report = Denunciar…
menu-moderate = Moderar

toast-blocked = Você bloqueou { $name }
toast-unblocked = Você desbloqueou { $name }. Reconecte para ver as mensagens anteriores.

report-title-user = Denunciar { $name }
report-title-message = Denunciar uma mensagem de { $name }
report-hint = Os moderadores recebem a denúncia e a mensagem como está agora. A pessoa não fica sabendo quem enviou.
report-reason-placeholder = Escolha um motivo
report-reason-spam = Spam ou golpe
report-reason-harassment = Assédio ou bullying
report-reason-hate = Discurso de ódio
report-reason-sexual = Conteúdo sexual
report-reason-violence = Violência ou ameaças
report-reason-self-harm = Automutilação ou suicídio
report-reason-illegal = Algo ilegal
report-reason-other = Outra coisa
report-note = Algo a acrescentar
report-also-block = Bloquear também
report-also-block-hint = Deixar de ver as mensagens e de ouvir essa pessoa.
report-sent = Denúncia enviada aos moderadores.
report-refused-no-message = Essa mensagem não está mais no servidor.
report-refused-no-user = Essa conta não está mais no servidor.
report-refused-yourself = Você não pode denunciar a si mesmo.
report-refused-too-many = Denúncias demais em pouco tempo. Tente de novo em alguns minutos.

# ── Moderate ──────────────────────────────────────────────────────────────
staff-title = Moderar { $name }
staff-move-to = Mover para um canal
staff-change-role = Mudar papel
menu-channel-kick = Mandar para o canal principal
menu-mute-voice = Silenciar voz…
menu-mute-chat = Silenciar chat…
menu-unmute-voice = Reativar a voz
menu-unmute-chat = Reativar o chat
menu-disconnect = Desconectar…
menu-kick = Expulsar…
menu-ban = Banir…
menu-reset-profile = Redefinir perfil…
menu-purge = Excluir a conta dela…

moderation-duration = Duração
moderation-reason-hint = A pessoa vê, e fica na auditoria.

mod-title-mute-voice = Silenciar a voz de { $name }?
mod-hint-mute-voice = Continua conectado; o servidor descarta a voz até o silenciamento acabar.
mod-title-mute-chat = Silenciar { $name } no chat?
mod-hint-mute-chat = Continua conectado; o servidor descarta mensagens e imagens até o silenciamento acabar.
mod-confirm-mute = Silenciar { $name }
mod-title-disconnect = Desconectar { $name }?
mod-hint-disconnect = A conexão é fechada. A pessoa pode reconectar em seguida.
mod-confirm-disconnect = Desconectar { $name }
mod-title-kick = Expulsar { $name }?
mod-hint-kick = A pessoa é desconectada, e seus dispositivos e papéis são esquecidos. Ela precisa de um convite novo para voltar.
mod-confirm-kick = Expulsar { $name }
mod-title-ban = Banir { $name }?
mod-hint-ban = A pessoa é desconectada e recusada, por usuário, dispositivo e endereço, até o banimento acabar.
mod-confirm-ban = Banir { $name }

# ── What the server does not let us do ────────────────────────────────────
# $how: `timed` and `forever`, each with `-why` when a reason was given;
# `role` when it is our role that lacks the permission.
restricted-voice = { $how ->
    [role] Seu papel não permite falar.
    [forever] O servidor silenciou você até um moderador liberar.
    [forever-why] O servidor silenciou você até um moderador liberar: { $reason }
    [timed-why] O servidor silenciou você por { $left }: { $reason }
    *[timed] O servidor silenciou você por { $left }.
}
restricted-text = { $how ->
    [role] Seu papel não permite escrever no chat.
    [forever] Você não pode escrever no chat até um moderador permitir.
    [forever-why] Você não pode escrever no chat até um moderador permitir: { $reason }
    [timed-why] Você não pode escrever no chat por { $left }: { $reason }
    *[timed] Você não pode escrever no chat por { $left }.
}
restricted-dm = { $how ->
    [role] Seu papel não permite enviar mensagens diretas.
    [forever] Você não pode enviar mensagens diretas até um moderador permitir.
    [forever-why] Você não pode enviar mensagens diretas até um moderador permitir: { $reason }
    [timed-why] Você não pode enviar mensagens diretas por { $left }: { $reason }
    *[timed] Você não pode enviar mensagens diretas por { $left }.
}
restricted-upload = { $how ->
    [role] Seu papel não permite enviar arquivos.
    [forever] Você não pode enviar arquivos até um moderador permitir.
    [forever-why] Você não pode enviar arquivos até um moderador permitir: { $reason }
    [timed-why] Você não pode enviar arquivos por { $left }: { $reason }
    *[timed] Você não pode enviar arquivos por { $left }.
}
restricted-share = { $how ->
    [role] Seu papel não permite compartilhar a tela.
    [forever] Você não pode compartilhar a tela até um moderador permitir.
    [forever-why] Você não pode compartilhar a tela até um moderador permitir: { $reason }
    [timed-why] Você não pode compartilhar a tela por { $left }: { $reason }
    *[timed] Você não pode compartilhar a tela por { $left }.
}
restricted-profile = { $how ->
    [role] Seu papel não permite alterar seu perfil.
    [forever] Você não pode alterar seu perfil até um moderador permitir.
    [forever-why] Você não pode alterar seu perfil até um moderador permitir: { $reason }
    [timed-why] Você não pode alterar seu perfil por { $left }: { $reason }
    *[timed] Você não pode alterar seu perfil por { $left }.
}
restricted-server = { $how ->
    [role] Seu papel não permite entrar.
    [forever] Você não pode entrar até um moderador permitir.
    [forever-why] Você não pode entrar até um moderador permitir: { $reason }
    [timed-why] Você não pode entrar por { $left }: { $reason }
    *[timed] Você não pode entrar por { $left }.
}

lifted-voice = Seu silenciamento foi removido.
lifted-text = Você pode escrever no chat de novo.
lifted-dm = Você pode enviar mensagens diretas de novo.
lifted-upload = Você pode enviar arquivos de novo.
lifted-share = Você pode compartilhar a tela de novo.
lifted-profile = Você pode alterar seu perfil de novo.
lifted-server = Você pode entrar de novo.

chat-server-muted-locked = O servidor silenciou você. Você poderá ativar o microfone quando isso for removido.
chat-your-roles-changed = { $count ->
    [0] Agora você não tem nenhum papel.
    *[other] Seus papéis agora são: { $roles }
}

# ── Channels: the dialog, passwords and refusals ──────────────────────────
channel-new = Novo canal
channel-dialog-title-edit = Editar { $name }
channel-name-placeholder = Até 40 caracteres
channel-password-title = Senha do canal
channel-password-unknown = Este dispositivo não conhece a senha do canal. Digite-a para mantê-la, ou deixe vazia para removê-la.
channel-limit = Limite de pessoas
channel-limit-placeholder = Sem limite
channel-afk = Minutos de AFK
channel-afk-placeholder = Do servidor
channel-keep = Manter este canal
channel-keep-hint = Senão, é excluído depois de ficar vazio por um tempo.
channel-members-only = Só membros
channel-members-only-hint = Convidados não o veem nem podem entrar.
channel-not-persistent-note = Este servidor não guarda canais: ele dura até o servidor reiniciar.
channel-create = Criar canal
channel-error-name = Dê ao canal um nome de até 40 caracteres.
channel-error-limit = Digite um limite de 1 ou mais, ou deixe vazio.
channel-error-afk = Digite 1 ou mais minutos de AFK, ou deixe vazio.

menu-channel-edit = Editar canal…
menu-channel-delete = Excluir canal…
menu-channel-config-owned = Do arquivo de configuração
confirm-delete-channel-title = Excluir { $name }?
confirm-delete-channel-body = Todos que estão nele vão para o canal principal.
confirm-delete-channel = Excluir canal

channel-password-for = Senha de { $name }
channel-wrong-password = Senha incorreta. Tente de novo.
channel-full = Esse canal está cheio. Escolha outro.
channel-gone = Esse canal não existe mais.
channel-deny-not-permitted = Você não pode entrar nesse canal.

channel-denied-name-taken = Já existe um canal com esse nome. Escolha outro nome.
channel-denied-no-permission = Você não pode alterar este canal.
channel-denied-config-owned = Esse canal está definido no arquivo de configuração do servidor, então não pode ser alterado aqui.
channel-denied-limit = Você já tem tantos canais quanto este servidor permite.
channel-denied-invalid = O servidor não aceitou essas configurações.

# ── Invites ───────────────────────────────────────────────────────────────
invite-people = Convidar pessoas
invite-role = Entra como
invite-expiry = Expira
invite-expiry-1h = 1 hora
invite-expiry-1d = 1 dia
invite-expiry-note = Mais de um dia exige a permissão Gerenciar convites. Sem ela, o servidor encurta o convite.
invite-uses-label = Usos
invite-uses-1 = 1 uso
invite-uses-5 = 5 usos
invite-uses-10 = 10 usos
invite-uses-unlimited-option = Ilimitados
invite-create = Criar convite
invite-copy = Copiar código
invite-copied = Código de convite copiado
invite-share-hint = Passe o código junto com o endereço e a porta do servidor.

invite-uses = { $count ->
    [one] { $count } uso
   *[other] { $count } usos
}
invite-uses-unlimited = usos ilimitados
invite-expires-in = expira em { $left }
invite-never-expires = nunca expira
chat-invite-created = Código de convite { $code } copiado: { $role }, { $expiry }, { $uses }. Envie-o com o endereço e a porta do servidor.
chat-invite-usage = Uso: /invite [guest|member|organizer] [24h|7d] [usos]
chat-invite-no-permission = Você não pode criar esse convite aqui.
chat-invite-role-not-allowed = Códigos de convite não podem dar esse papel.

# ── The call and Channel view ─────────────────────────────────────────────
mute = Silenciar
unmute = Ativar microfone
deafen = Ensurdecer
undeafen = Reativar áudio
ptt-tooltip = Apertar para falar: segure { $key }
ptt-tooltip-unbound = Apertar para falar ainda não tem tecla
share-screen = Compartilhar tela
stop-sharing = Parar compartilhamento
camera-on = Ligar a câmera
camera-off = Desligar a câmera
camera-flip = Virar câmera
leave-call = Sair da chamada
disconnect = Desconectar
not-in-a-call = Fora de chamada

link-line = Conectado · { $ms } ms
link-line-loss = Conectado · { $ms } ms · { $loss }% perdido
link-rtt = Ida e volta
link-audio = Latência do áudio
link-rates = Envio · recepção
link-rates-value = { $up } · { $down } Mb/s
link-cpu = CPU
link-memory = Memória

view-call = Chamada
view-stage = Visão do canal
view-stage-none = Entre em um canal para ver quem está nele.
stage-context = { $here } aqui · { $cameras } com câmera
stage-empty = Ainda não tem mais ninguém aqui.
stage-more = +{ $count }
stage-more-hint = Aparecem quando falam
tile-level = Nv. { $level }
watch-stream = Assistir transmissão
tile-watching = Assistindo
tile-watching-tip = Mostrar transmissão

# ── Sharing the screen ────────────────────────────────────────────────────
start-sharing = Iniciar compartilhamento
share-screen-source = Tela
share-screen-option = { $main ->
    [yes] { $name } · { $size } · tela principal
    *[no] { $name } · { $size }
}
error-no-screens = Nenhuma tela encontrada
share-visibility = Visibilidade
share-channel-only = Meu canal
share-everyone = Todos

stream-watching = Sua transmissão · { $count } assistindo
stream-stats-quality = { $quality } · { $viewers } assistindo
stream-stats-frame = { $kb }KB · { $ms }ms cod
stream-stats-degraded = { $fps }% fps · perda { $loss }%

share-denied = Você não pode compartilhar a tela: { $why }
watch-denied = Não é possível assistir { $name }: { $why }
deny-share-limit = o servidor atingiu o limite de telas compartilhadas
deny-viewer-limit = esta transmissão atingiu o limite de espectadores
deny-not-sharing = a pessoa não está compartilhando a tela
deny-dimensions = o servidor recusou o tamanho da transmissão
deny-not-in-channel = esta transmissão só aparece no canal dela
deny-not-permitted = seu papel não permite

share-failed-capture = Não foi possível capturar sua tela. Verifique se o baucord pode gravá-la e compartilhe de novo.
share-failed-encoder = Não foi possível iniciar um codificador de vídeo. Escolha outro em Configurações.
stream-failed-decoder = Este dispositivo não consegue reproduzir esta transmissão.
viewer-open-failed = Não foi possível abrir a janela da transmissão. Os detalhes estão no baucord.log.

# ── The stream window ─────────────────────────────────────────────────────
viewer-title = Tela de { $name }
viewer-stats = { $res } · { $fps } fps · { $kbps } KB/s · { $mb } MB · buffer { $depth }/{ $target } ms · jitter { $jitter } ms
stop-watching = Parar de assistir
viewer-stream-mute = Silenciar a transmissão
viewer-stream-unmute = Ativar o som da transmissão
viewer-stream-volume = Volume da transmissão
viewer-camera-hide = Ocultar a câmera
viewer-camera-show = Mostrar a câmera
viewer-camera-move = Mover a câmera
viewer-camera-resize = Redimensionar a câmera
viewer-rotate = Girar
viewer-unrotate = Girar de volta
viewer-fill = Ampliar para preencher
viewer-fit = Ajustar à tela
viewer-zoom-reset = Redefinir o zoom
viewer-fullscreen = Tela cheia
viewer-exit-fullscreen = Sair da tela cheia

# ── Our camera ────────────────────────────────────────────────────────────
camera-starting = Ligando a câmera
camera-denied = Não dá para ligar a câmera neste canal. Tente outro canal ou fale com um admin.
camera-join-first = Entre em um canal para ligar a câmera.
camera-none = Nenhuma câmera foi encontrada.
camera-not-allowed = O baucord não tem acesso à câmera. Permita nas configurações de privacidade do sistema.
camera-unsupported = Ainda não dá para enviar a câmera deste dispositivo.
camera-failed = A câmera não iniciou ou parou. Feche outros apps que a usam e tente de novo.

# ── Chat ──────────────────────────────────────────────────────────────────
chat-placeholder = Mensagem
chat-placeholder-dm = Mensagem para { $name }
send = Enviar
chat-emoji = Emojis
chat-emoji-tooltip = Emojis — ou digite :joy:
chat-attach-tooltip = Anexar arquivo
chat-counter = { $used }/{ $max }
chat-counter-bytes = { $used }/{ $max } bytes
chat-editing = Editando sua mensagem
chat-edit-cancel = Cancelar edição
drop-to-send = Solte para enviar

chat-clear = Limpar chat
chat-clear-hint = Limpar o chat neste dispositivo
confirm-clear-chat-title = Limpar este chat?
confirm-clear-chat-body = As mensagens saem só deste dispositivo; os outros continuam com as deles.

chat-empty-title = Nenhuma mensagem ainda
chat-empty-general = Diga algo para todos neste servidor.
chat-empty-dm = Diga oi para começar a conversa.
chat-load-earlier = Mostrar mensagens anteriores
chat-no-earlier = Não há mensagens anteriores.
chat-earlier-limit = O chat na tela não volta mais que isso.
chat-new-messages = { $count ->
    [one] { $count } mensagem nova
   *[other] { $count } mensagens novas
}
chat-newest = Mensagens mais recentes
chat-show-more = Mostrar mais
chat-show-less = Mostrar menos
chat-edited-mark = (editado)
chat-deleted-placeholder = Mensagem excluída
chat-message-edited = Uma mensagem anterior foi editada: { $text }

menu-copy-message = Copiar mensagem
menu-select-text = Selecionar texto
menu-show-formatting = Mostrar formatação
menu-open-link = Abrir link
menu-open-link-to = Abrir { $link }
menu-edit-message = Editar mensagem
menu-delete-message = Excluir mensagem…
menu-report-message = Denunciar mensagem…
menu-block-author = Bloquear quem enviou

confirm-delete-message-title = Excluir esta mensagem?
confirm-delete-message-body = É excluída para todos.
confirm-delete-message-body-admin = É excluída para todos; a auditoria mantém uma linha.
confirm-delete-message = Excluir mensagem

chat-too-long = Essa mensagem é longa demais. Encurte e envie de novo.
chat-paste-too-long = Esse texto é longo demais para uma mensagem. Anexe como arquivo.
chat-rate-limited = Você está enviando rápido demais. Tente de novo em { $secs } s.
chat-history-unavailable = Não dá para carregar mensagens anteriores agora. Tente de novo em { $secs } s.
chat-edit-not-applied = Não foi possível editar a mensagem. Ela pode ser antiga demais.
chat-delete-not-applied = Não foi possível excluir a mensagem. Ela pode ser antiga demais.

# ── Activity ──────────────────────────────────────────────────────────────
activity-show = Mostrar atividade
activity-hide = Mostrar o chat
activity-empty-title = Nenhuma atividade ainda
activity-empty = Entradas, saídas, mudanças de canal e telas compartilhadas aparecem aqui enquanto você está conectado.

chat-user-joined-channel = { $name } entrou em { $channel }
chat-user-moved = { $name } passou para { $channel }
chat-user-left = { $name } saiu
chat-user-renamed = { $old } agora é { $new }.
chat-you-moved = Você entrou em { $channel }
chat-moved-idle = Você foi movido para o canal AFK após { $min } minutos sem atividade.
chat-level-up = Subiu de nível! Agora você é nível { $level }, com { $xp } xp.
chat-channels-updated = { $server } atualizou os canais
chat-identity-pinned = Identidade do servidor fixada: { $fingerprint }

chat-share-started = Você começou a compartilhar a tela, { $quality }
chat-share-stopped = Você parou de compartilhar a tela
chat-peer-sharing = { $name } começou a compartilhar a tela
chat-peer-stopped-sharing = { $name } parou de compartilhar a tela
chat-watching = Assistindo à tela de { $name }
chat-stopped-watching = Você parou de assistir a { $name }

chat-mic-connected = Microfone conectado: { $name }
chat-mic-disconnected = Microfone desconectado: { $name }
chat-speaker-connected = Saída conectada: { $name }
chat-speaker-disconnected = Saída desconectada: { $name }
chat-input-lost = Microfone perdido — usando o padrão do sistema
chat-input-default-changed = O microfone padrão agora é { $name }
chat-output-lost = Saída perdida — usando a padrão do sistema
chat-output-default-changed = A saída padrão agora é { $name }

device-warning-mic = Seu microfone salvo, { $name }, não está conectado
device-warning-output = Sua saída salva, { $name }, não está conectada
device-warning-both = Seu microfone, { $mic }, e sua saída, { $output }, salvos não estão conectados
# The second line of the three above.
device-warning-hint = Abra as Configurações para escolher outro dispositivo

# ── Messages ──────────────────────────────────────────────────────────────
inbox-search = Procurar uma conversa
dm-list-empty = Ainda não há mensagens diretas. Escolha Enviar mensagem no menu de alguém para começar uma.
dm-pick = Escolha uma conversa para ler aqui.
dm-direct-message = Mensagem direta
dm-note-memory = Chega só enquanto a pessoa está online; este servidor não guarda nada.
dm-preview-you = Você: { $text }
dm-status-in = Em { $channel }
dm-status-online = Online
dm-remove = Remover conversa

dm-failed-offline = Está offline, e este servidor não guarda mensagens.
dm-failed-no-permission = Mensagens diretas são para membros.
dm-failed-no-such-user = Essa pessoa não está mais neste servidor.
dm-failed-no-such-blob = O arquivo não está no servidor
dm-failed-unavailable = Você não pode enviar mensagens para esta pessoa.
dm-failed-store = O servidor não conseguiu guardar a mensagem. Tente de novo.

server-conv-lead = As gravações em que você esteve chegam aqui. Só quem foi gravado pode baixá-las.
server-conv-read-only = Servidor só envia; respostas aqui não chegam a ninguém.

# ── Slash commands ────────────────────────────────────────────────────────
chat-commands-help = Comandos: { $commands }
chat-command-unknown = Comando desconhecido /{ $command }. Tente /help.
chat-command-usage = Uso: /{ $command } nome …
chat-command-usage-dm = Uso: /dm <nome> <mensagem>
chat-command-usage-link = Uso: /link <nome> <hash da chave, 64 dígitos hex>
chat-command-usage-unlink = Uso: /unlink <hash da chave, 64 dígitos hex>
activity-role-unknown = { $command }: os papéis de { $name } não são conhecidos aqui enquanto essa pessoa está offline. Defina um em Administração, Usuários.
activity-role-none-left = { $command }: { $name } ficaria sem papel e não poderia entrar em nenhum canal. Antes, dê outro com /grant.
chat-dm-unknown = Ninguém aqui se chama { $name }.
chat-admin-refused = Recusado: { $why }.
chat-admin-no-telemetry = Nada recebido dessa pessoa nesta execução.
activity-command-done = { $command }: feito

# ── Files and pictures ────────────────────────────────────────────────────
file-open = Abrir
file-save-again = Salvar de novo
file-cancel = Cancelar transferência
menu-open-file = Abrir arquivo
menu-save-file = Salvar arquivo
file-uploading-pct = Enviando { $percent }%
file-downloading-pct = Baixando { $percent }%
file-saved = Salvo em { $path }
file-shown-in-folder = { $name } pode executar programas, então a pasta dele é aberta: inicie-o de lá se confiar nele.

file-upload-failed = Não foi possível enviar { $name }: { $why }
file-too-large = { $name } tem mais de { $max } MB. Escolha um arquivo menor.
file-too-large-unnamed = Esse arquivo tem mais de { $max } MB. Escolha um menor.
file-read-error = Não foi possível ler { $name }.
file-read-error-unnamed = Não foi possível ler esse arquivo. Escolha-o de novo.
file-pick-busy = Ainda lendo o último arquivo que você escolheu. Tente de novo em instantes.
file-save-error = Não foi possível salvar { $name }.
file-open-error = Não foi possível abrir o arquivo.
file-gone = Esse arquivo não está mais na sua pasta Downloads
file-server-changed = O arquivo não foi enviado porque você mudou de servidor.
file-download-failed = { $name } não está mais no servidor
file-failed-no-permission = Você não pode publicar arquivos aqui.
download-failed = Não foi possível baixar { $name }. Tente de novo.

upload-deny-too-large = o arquivo é maior do que este servidor aceita
upload-deny-bad-type = só são aceitas imagens PNG, JPEG, WebP e GIF
upload-deny-bad-type-avatar = a foto de perfil precisa ser PNG, JPEG ou WebP
upload-deny-damaged = o arquivo chegou corrompido; tente de novo
upload-deny-refused = o servidor recusou o arquivo
upload-deny-quota = você já usou sua cota de envios de hoje
upload-deny-full = o servidor não tem mais espaço para arquivos
upload-deny-not-permitted = você não pode enviar arquivos aqui

# iOS: where to pick from, beside `files`.
pick-from-photos = Fotos

image-preview-title = Enviar imagem
image-previous = Imagem anterior
image-next = Próxima imagem
menu-open-image = Abrir imagem
menu-copy-image = Copiar imagem
menu-save-image = Salvar imagem
image-save-filter = Imagem PNG
image-save-filter-gif = Imagem GIF
image-save-filter-jpeg = Imagem JPEG
chat-downloading-image = Baixando a imagem

chat-image-undisplayable = { $name } enviou uma imagem que não pôde ser exibida
chat-image-load-error = Não foi possível carregar essa imagem. Tente outra.
chat-image-save-error = Não foi possível salvar a imagem. Tente de novo.
chat-image-too-large = Essa imagem é grande demais para enviar, mesmo reduzida. Escolha uma menor.
chat-gif-too-large = Esse GIF tem mais de { $mb } MB. Escolha um menor.
chat-gif-too-big = Esse GIF tem mais de { $dim } px de largura ou altura. Escolha um menor.

# ── Settings: Profile ─────────────────────────────────────────────────────
tab-profile = Perfil
profile-lead = Como você aparece para os outros.
profile-no-name = Ainda sem apelido
profile-nickname-hint = Renomeia você para todos enquanto conectado.
profile-name-color = Cor do nome
name-color-default = Cor padrão
profile-name-style = Estilo do nome
name-style-normal = Normal
name-style-bold = Negrito
name-style-italic = Itálico
profile-avatar-choose = Escolher foto…
profile-avatar-remove = Remover foto
profile-avatar-error = Não foi possível usar essa foto. Escolha outra.
profile-avatar-refused = O servidor não aceitou a foto: { $why }
profile-role-line = Em { $server }: { $role } · Nível { $level }
profile-role-line-no-level = Em { $server }: { $role }
profile-not-connected = Você não está conectado. Seu papel aparece aqui quando se conectar.

rename-denied-rate-limited = Espere 30 segundos entre trocas de apelido.
profile-denied-reserved-color = Nomes dourados são para admins. Escolha outra cor.
profile-denied-low-contrast = Essa cor é difícil de ler no chat. Escolha outra.
profile-denied-rate-limited = Espere 30 segundos entre mudanças de perfil.
profile-denied-locked = Um admin bloqueou seu perfil.
profile-denied-bad-avatar = O servidor não aceitou essa foto. Escolha outra.

identity-header = Identidade
identity-note = Esta chave é quem você é em cada servidor. Exporte-a para usar outro dispositivo.
identity-export = Exportar
identity-import = Importar
identity-regenerate = Regenerar
identity-missing = sem chave de identidade
identity-exported = Identidade exportada.
identity-imported = Identidade importada. Reconecte para usá-la.
identity-regenerated = Nova identidade criada. A próxima conexão precisa de um convite.
identity-older-kept = { $done } Uma chave mais antiga ficou em { $file }.
identity-restored = Identidade anterior restaurada. Reconecte para usá-la.
identity-failed = Não foi possível usar o arquivo da chave. Os detalhes estão em baucord.log.

blocked-header = Pessoas bloqueadas
blocked-lead = Você não vê as mensagens nem ouve essas pessoas, e elas não podem lhe enviar mensagens diretas. Elas não são avisadas.
blocked-none = Ninguém
blocked-not-connected = Conecte-se a um servidor para ver quem você bloqueou lá.

account-delete-header = Excluir sua conta
account-delete-lead = Sua conta em { $server }.
account-delete-note = Exclui sua conta neste servidor e tudo o que você publicou nele: mensagens, arquivos, mensagens diretas. Não dá para desfazer. Para entrar de novo você precisa de um convite novo.
account-delete = Excluir conta
account-delete-confirm = Excluir tudo
account-deleting = Excluindo
account-delete-last-admin = Você é o único admin deste servidor. Torne outra pessoa admin primeiro e depois exclua sua conta.
account-deleted = Sua conta em { $server } foi excluída, com tudo o que você publicou nele. Para entrar de novo você vai precisar de um convite novo.

color-red = Vermelho
color-orange = Laranja
color-coral = Coral
color-lime = Lima
color-green = Verde
color-emerald = Esmeralda
color-teal = Verde-azulado
color-sky = Azul-celeste
color-blue = Azul
color-indigo = Índigo
color-violet = Violeta
color-orchid = Orquídea
color-pink = Rosa
color-sage = Sálvia
color-silver = Prateado
color-white = Branco
color-gold = Dourado

# ── Settings: Appearance ──────────────────────────────────────────────────
tab-appearance = Aparência
appearance-lead = Vale para todas as janelas, na hora.
theme = Tema
theme-graphite = Grafite
theme-black = Preto
highlight = Cor de destaque
highlight-hint = Marca o que está escolhido, em foco ou não lido.
highlight-cobalt = Cobalto
highlight-cyan = Ciano
text-size = Tamanho do texto
text-size-small = Pequeno
text-size-default = Padrão
text-size-large = Grande
text-size-larger = Maior

# ── Settings: General ─────────────────────────────────────────────────────
tab-general = Geral
general-lead = Idioma, inicialização, chat, arquivos e privacidade.
language = Idioma
language-system = Padrão do sistema
language-note = Vale na hora. O histórico do chat mantém o idioma original.
startup-header = Inicialização
startup-auto-connect = Conectar ao abrir
startup-auto-connect-hint = Entra no servidor padrão; precisa de um apelido.
startup-minimized = Iniciar na bandeja
startup-minimized-hint = Oculta até abrir pelo ícone da bandeja.
startup-check-updates = Verificar atualizações ao abrir
chat-show-timestamps = Mostrar a hora das mensagens
chat-compact-rows = Linhas compactas
chat-image-size = Tamanho da imagem ao enviar
chat-image-size-hint = Imagens maiores são reduzidas para caber.
image-size-max = Máximo, 10 MB
files-note = Suas configurações, chave de identidade e foto ficam nesta pasta.
about-open-config = Abrir pasta de configurações
privacy-header = Privacidade
privacy-note = Um servidor conectado vê seu apelido, o id da sua chave, seus papéis, seu nível e seu canal.
privacy-more = Saiba mais sobre o que os servidores veem
privacy-detail = Com a telemetria ligada, um servidor também recebe uma linha a cada 10 segundos: tempo de ida e volta, perda de pacotes, os nomes dos seus dispositivos de áudio, câmera e codificadores de vídeo, a versão do app e o sistema. Os admins dele podem ler a última linha.
telemetry-send = Enviar telemetria aos servidores
telemetry-send-hint = Ajuda os admins de um servidor a descobrir por que uma chamada soa ou aparece mal. Desligada, nada disso sai deste dispositivo; as chamadas funcionam igual.

reset-defaults = Restaurar padrões
reset-confirm-title = Restaurar todas as configurações?
reset-confirm-body = Servidores, apelido e foto também voltam aos padrões.
reset-confirm = Restaurar tudo

# ── Settings: Audio ───────────────────────────────────────────────────────
tab-audio = Áudio
audio-lead = As mudanças valem na hora.
audio-devices-header = Dispositivos
audio-input-device = Microfone
audio-output-device = Saída
audio-output-device-phone = Tocar o som no
audio-output-hint-phone = Chamadas e som das transmissões. No automático usa o fone quando há um conectado; senão, o alto-falante.
audio-system-default = Padrão do sistema
audio-route-speaker = Alto-falante
audio-route-earpiece = Fone do celular
audio-route-wired = Fone com fio

audio-input-header = Sua voz
audio-transmission = Modo do microfone
audio-vad = Detecção de voz
audio-vad-hint = Sua voz é enviada sempre que passa da sensibilidade abaixo.
audio-ptt-hint = Segure { $key } para falar.
audio-ptt-unbound = Nenhuma tecla ainda. Defina uma em Teclado.
audio-capture-level = Nível
audio-input-gain = Ganho
audio-gate-hint = O som abaixo da linha vermelha não é enviado.
audio-sensitivity-line = Sensibilidade: { $name }
sensitivity-very-high = Muito alta
sensitivity-high = Alta
sensitivity-medium = Média
sensitivity-low = Baixa
sensitivity-very-low = Muito baixa
audio-test-mic = Testar microfone
audio-stop-testing = Parar teste
audio-test-hint = Ouça seu próprio microfone. Os outros não vão ouvir você.
audio-testing-hint = Testando. Os outros não ouvem você.
audio-testing-hint-delayed = Diga algo: você vai ouvir meio segundo depois. Os outros não ouvem você.
audio-output-header = O que você ouve

audio-aec = Cancelamento de eco
audio-aec-hint = Evita que os outros se ouçam pelos seus alto-falantes. No automático, fones de ouvido ficam como estão.
audio-aec-hint-windows = Evita que os outros se ouçam pelos seus alto-falantes. No automático, fones de ouvido ficam como estão. Nos alto-falantes, o Windows pode abaixar outros apps enquanto você está num canal.
audio-aec-hint-android = Evita que os outros se ouçam pelo alto-falante. No automático, fones de ouvido ficam como estão. No alto-falante, o celular trata a voz como uma chamada: os botões de volume ajustam o volume da chamada.
audio-aec-hint-ios = Evita que os outros se ouçam pelo alto-falante. No automático, fones de ouvido ficam como estão. No alto-falante, o iPhone trata a voz como uma chamada: os botões de volume ajustam o volume da chamada e os outros apps tocam um pouco mais baixo.
audio-aec-auto = Automático, só com alto-falantes
audio-aec-always = Sempre
audio-aec-off = Desligado
aec-status-on = Ligado — o cancelamento de eco do seu dispositivo está funcionando.
aec-status-headphones = Desligado — você está de fones de ouvido.
aec-status-no-canceller = Indisponível — este dispositivo não tem cancelamento de eco.
aec-status-canceller-off = Indisponível — não foi possível ligar o cancelamento de eco. Os detalhes estão no baucord.log.
aec-status-refused = Indisponível — o sistema não abriu o áudio de chamada. Os detalhes estão no baucord.log.
aec-status-unsupported = Ainda não disponível neste sistema.
aec-status-idle = Vale quando você entrar em um canal.
aec-lowering = O Windows abaixa o volume dos seus outros apps enquanto você está num canal, e não deixou o baucord desativar isso. Nas configurações de som do Windows, na aba Comunicações, escolha "Não fazer nada".
aec-lowering-fix = Abrir configurações de som
aec-lowering-told = O Windows está abaixando seus outros apps. Em Configurações você vê como evitar.

voice-failed-playback = Não foi possível abrir os alto-falantes ou fones. Escolha uma saída em Configurações.
voice-failed-microphone = Não foi possível abrir o microfone. Verifique se o baucord pode usá-lo, ou escolha outro em Configurações.
voice-failed-input = Não foi possível mudar para esse microfone. Escolha outro em Configurações.
voice-failed-output = Não foi possível mudar para essa saída. Escolha outra em Configurações.

# ── Settings: Camera ──────────────────────────────────────────────────────
camera-lead = A câmera que você envia em um canal.
camera-first = Primeira câmera
camera-quality-default = { $size }, padrão
camera-quality-hint = O maior vídeo que você envia. Ele diminui sozinho, até 480p no mínimo, quando quem assiste perde pacotes.
camera-mirror = Espelhar minha câmera
camera-mirror-hint = Seu quadro mostra você como um espelho. Os outros sempre veem você do lado certo.
camera-preview-header = Prévia
camera-preview-hint = Veja sua câmera aqui antes de ligá-la em um canal.
camera-preview-start = Pré-visualizar
camera-preview-stop = Parar pré-visualização

# ── Settings: Stream ──────────────────────────────────────────────────────
tab-stream = Transmissão
stream-lead = Padrões do compartilhamento de tela. A janela de compartilhar abre com eles.
stream-video-header = Vídeo
stream-resolution = Resolução
stream-frame-rate = Quadros por segundo
stream-fps = { $fps } fps
stream-quality-hint = 1080p a 60 pede um codificador de GPU; 1440p vai a 30.
stream-encoder = Codificador
stream-encoder-gpu = GPU
stream-encoder-cpu = CPU, x264
stream-encoder-hint = Automático usa a GPU quando pode; GPU sozinho não inicia sem uma.
stream-sharing-header = Compartilhar
stream-pointer = Mostrar o ponteiro
stream-pointer-hint = Desligue se aparecer no lugar errado.
stream-gpu-header = Prioridade de codificação da transmissão
stream-gpu-priority = Priorizar a transmissão sobre os jogos
stream-gpu-priority-hint = Roda a captura e a codificação da transmissão na frente dos jogos na GPU.

# ── Settings: Sounds and notifications ────────────────────────────────────
tab-sounds = Sons
sounds-lead = Quais eventos tocam um som.
sounds-enabled = Tocar sons
sounds-events-header = Eventos
sounds-join-leave = Alguém entra ou sai do seu canal
sounds-share-started = Alguém no seu canal começa ou para de compartilhar
sounds-viewer-joined = Alguém começa a assistir sua transmissão
sounds-viewer-joined-hint = Mais suave, e só você ouve.
sounds-mute-toggle = Você se silencia ou ensurdece
sounds-mute-toggle-hint = Uma nota suave: mais grave ao silenciar, mais aguda ao voltar.
sounds-mention = Uma mensagem cita você
sounds-mention-hint = Seu apelido como palavra inteira, ou @apelido.
sounds-dm = Chega uma mensagem direta

notifs-header = Notificações
notifs-lead = Enquanto o baucord está em segundo plano e ainda conectado. Os modos silencioso e Não perturbe do celular valem aqui, e também para os sons de mensagens acima.
notifs-messages = Mensagens diretas
notifs-messages-hint = A mensagem e quem enviou; toque para abrir a conversa.
notifs-first-join = Alguém começa uma chamada
notifs-first-join-hint = A primeira pessoa a entrar em um canal quando estão todos vazios. No máximo uma vez a cada 10 minutos.

# ── Settings: Keyboard ────────────────────────────────────────────────────
tab-keyboard = Teclado
keybinds-hint = Aperte o botão de uma ação e depois as teclas. Esc cancela, Backspace limpa.
keybinds-access = O macOS só deixa o baucord ver seus atalhos enquanto você está em outro app com a permissão de Acessibilidade. Até lá, uma tecla atribuída continua funcionando, mas o macOS a tira do app em que você está: ela não digita nada ali.
keybinds-access-ask = Permitir nos Ajustes do Sistema…
keybind-not-set = Não definido
keybind-press-combo = Aperte uma combinação
action-toggle-mute = Silenciar ou ativar o microfone
action-toggle-deafen = Ensurdecer ou reativar o áudio

# ── Settings: Servers ─────────────────────────────────────────────────────
tab-servers = Servidores
servers-lead = Servidores salvos; o padrão é o que a tela de conexão abre.
server-add = Adicionar servidor
server-new-name = Novo servidor
server-default = Padrão
server-make-default = Tornar padrão
server-removed = { $name } removido
server-editor-header = Servidor escolhido
server-ip = Endereço IP
server-port = Porta
server-invite-note = Enviado uma vez, na sua primeira visita; depois a chave deste dispositivo é o login.
server-fingerprint = Identidade do servidor
server-config-note = É aprendida na primeira conexão e fixada. Para verificar o servidor antes, cole o SHA256:… ou a linha com o endereço do registro de inicialização do servidor. Vale na próxima conexão.
server-name-error-empty = Digite um nome.
server-name-error-taken = Outro servidor já tem esse nome. Escolha outro.
server-ip-error = Digite um endereço IP, como 192.168.1.20.
server-port-error = Digite uma porta de 1 a 65535.
server-fingerprint-error = Cole a identidade completa, a partir de SHA256:.

# ── Settings: Debug ───────────────────────────────────────────────────────
tab-debug = Depuração
debug-lead = O registro do app e como compartilhá-lo.
log-level = Nível do registro
log-level-hint = Quanto o baucord.log registra. Debug ao relatar um problema.
log-level-error = Só erros
log-level-warn = Avisos
log-level-info = Info, o padrão
log-level-debug = Debug
log-level-trace = Trace, tudo
debug-log-header = Registro
debug-log-file = Arquivo de registro: { $path }, { $size }
debug-no-log-file = Esta versão escreve o registro no terminal, não em um arquivo.
debug-tail-label = Últimas 100 linhas
debug-tail-empty = Nada registrado ainda.
debug-copy-log = Copiar registro
debug-send-log = Enviar registro ao servidor
debug-send-hint = Enviar manda ao admin do servidor até 2 MB do registro, uma vez a cada 10 minutos.
debug-clear-log = Limpar registro
debug-copied = Últimos { $size } do registro copiados.
debug-copy-empty = Nada para copiar: o registro está vazio.
debug-copy-failed = Não foi possível copiar o registro.
debug-sent = { $size } do registro enviados para { $server }.
debug-send-wait = Já enviado: o servidor aceita um a cada 10 minutos. Tente de novo em { $minutes } min.
debug-send-offline = Conecte-se a um servidor primeiro.
debug-send-empty = Nada para enviar: o registro está vazio.
debug-cleared = Registro limpo
debug-restored = Registro recuperado
debug-restore-failed = Não foi possível trazer o registro de volta. Ele está em baucord.log.old.
debug-clear-failed = Não foi possível limpar o registro.
debug-read-failed = Não foi possível ler o registro.

# ── Settings: About, Credits and Licenses ─────────────────────────────────
tab-about = Sobre o baucord
about-header = Sobre
about-running-from = Executando de: { $path }
about-config-file = Arquivo de configurações: { $path }
about-built-with = Feito com
tech-rust = Rust — linguagem de programação
tech-slint = Slint — interface de usuário
tech-quinn = quinn-proto — transporte QUIC
tech-ffmpeg = FFmpeg — codificação e decodificação de vídeo
tech-xcap = Xcap — captura de tela
tech-cpal = CPAL — E/S de áudio
tech-opus = Opus — codec de áudio
tech-rnnoise = RNNoise — supressão de ruído
tech-rubato = Rubato — reamostragem de áudio

tab-credits = Créditos
credits-super-testers = Super beta testers
credits-beta-testers = Beta testers

tab-licenses = Licenças
licenses-title = Licenças de código aberto
licenses-lead = baucord é software livre sob a Apache License 2.0, feito sobre o software de código aberto abaixo. Cada parte mantém sua própria licença; abra uma para lê-la.
licenses-section-components = Componentes
licenses-section-crates = Crates do Rust, { $count }
licenses-crates-count = { $count ->
    [one] { $count } crate
   *[other] { $count } crates
}
licenses-used-by = Usado por: { $crates }

# ── Admin ─────────────────────────────────────────────────────────────────
admin-title = Administração
admin-refresh = Atualizar
admin-now = agora
admin-yours = seu
admin-people = { $count ->
    [one] { $count } pessoa
   *[other] { $count } pessoas
}

admin-users = Usuários
admin-users-lead = Todos que o servidor conhece, online ou não. As ações ficam na auditoria com o motivo.
admin-users-none = Ninguém ainda.
admin-actions = Ações
admin-actions-for = Ações para { $name }
admin-role-of = Papel de { $name }
admin-set-role = Definir papel…
admin-ban = Banir
admin-reset-profile = Redefinir perfil
admin-purge = Excluir a conta dela
admin-confirm-purge = Excluir a conta de { $name }?
admin-confirm-purge-text = Exclui a conta, as chaves, os papéis e as mensagens. Não dá para desfazer. Se a pessoa puder voltar, prefira banir.
admin-confirm-reset-profile = Redefinir o perfil de { $name }?
admin-confirm-reset-profile-text = Redefine a cor e o estilo do nome e a foto. A pessoa pode definir de novo depois.

admin-roles = Papéis
admin-roles-lead = Conjuntos de permissões. A posição de um papel segue o que ele pode fazer.
admin-roles-none = Nenhum papel ainda.
admin-builtin = integrado
admin-edit = Editar
admin-delete = Excluir
admin-role-new = Novo papel
admin-role-editing = Editar papel
admin-roles-back = Voltar aos papéis
admin-role-name-placeholder = streamer
admin-role-name-hint = 1–32 letras minúsculas, dígitos e hifens.
admin-role-permissions = O que ele pode fazer
admin-role-rank-hint = A posição do papel na moderação segue suas permissões: tudo que um membro tem fica acima dos membros, tudo que um organizador tem fica acima dos organizadores.
admin-role-save = Salvar papel
admin-standing-admin = admin
admin-standing-above-organizers = acima dos organizadores
admin-standing-above-members = acima dos membros
admin-standing-above-guests = acima dos convidados
admin-confirm-delete-role = Excluir o papel { $name }?
admin-confirm-delete-role-text = Quem o tem perde agora; os outros papéis ficam.

admin-role-badge = Insígnia
role-icon-none = Sem insígnia
role-icon-star = Estrela
role-icon-crown = Coroa
role-icon-shield = Escudo
role-icon-wrench = Chave inglesa
role-icon-zap = Raio
role-icon-flame = Chama
role-icon-heart = Coração
role-icon-gem = Gema
role-icon-trophy = Troféu
role-icon-sword = Espada
role-icon-music = Música
role-icon-gamepad = Controle
role-icon-video = Vídeo
role-icon-mic = Microfone
role-icon-eye = Olho
role-icon-bot = Robô
role-color-none = Sem cor

perm-all = Tudo
perm-join = Entrar nos canais
perm-speak = Falar nos canais
perm-text = Escrever no chat
perm-dm = Enviar mensagens diretas
perm-share = Compartilhar tela
perm-camera = Ligar a câmera
perm-upload = Enviar arquivos
perm-record = Gravar canais
perm-invite = Criar convites
perm-create-channels = Criar canais
perm-manage-own-channels = Gerenciar os próprios canais
perm-manage-channels = Gerenciar todos os canais
perm-disconnect = Desconectar pessoas
perm-kick = Expulsar pessoas
perm-ban = Banir pessoas
perm-mute = Silenciar pessoas
perm-restrict = Restringir pessoas
perm-delete-messages = Excluir mensagens de outros
perm-manage-roles = Gerenciar papéis
perm-manage-users = Gerenciar usuários
perm-manage-invites = Gerenciar convites
perm-bypass-limits = Ignorar os limites de tela e arquivos
perm-gold = Nome dourado
perm-panel = Abrir o painel de administração
perm-admin-channel = Ver a auditoria ao vivo

admin-restrictions = Restrições
admin-restrictions-lead = Banimentos, silenciamentos e bloqueios em vigor.
admin-restrictions-none = Nenhuma restrição em vigor.
admin-restriction-by = { $why ->
    [given] { $reason } · por { $by }
    *[none] Por { $by }
}
admin-lift = Remover
restriction-for = Por { $left }
restriction-server = Banimento
restriction-voice = Voz silenciada
restriction-text = Chat silenciado
restriction-dm = Mensagens diretas bloqueadas
restriction-upload = Envio de arquivos bloqueado
restriction-share = Compartilhamento de tela bloqueado
restriction-profile = Perfil bloqueado

admin-invites = Convites
admin-invites-lead = Códigos que dão entrada, e quantas vezes foram usados.
admin-invites-none = Nenhum convite ainda.
admin-revoke = Revogar
admin-revoked = revogado
admin-confirm-revoke = Revogar o convite { $code }?
admin-confirm-revoke-text = O código deixa de admitir alguém. Quem já entrou fica.

admin-channels-lead = Os do arquivo de configuração não podem ser excluídos aqui.
admin-channels-none = Nenhum canal ainda.
admin-config-owned = do arquivo de configuração

admin-files-lead = Tudo guardado no servidor, com quem enviou.
admin-files-none = Nenhum arquivo guardado.
admin-blobs-line = { $count ->
    [one] { $count } arquivo, { $used } de { $cap }
   *[other] { $count } arquivos, { $used } de { $cap }
}
admin-refs = { $count ->
    [one] em { $count } mensagem
   *[other] em { $count } mensagens
}
admin-confirm-delete-file = Excluir este arquivo?
admin-confirm-delete-file-text = É excluído do servidor. As mensagens mantêm o cartão, mas Salvar dirá que ele não existe mais.

admin-reports = Denúncias
admin-reports-lead = O que as pessoas denunciaram aos moderadores, mais recentes primeiro.
admin-reports-show-resolved = Mostrar denúncias tratadas
admin-reports-none = Nenhuma denúncia aberta.
admin-reports-none-handled = Nenhuma denúncia tratada.
admin-reports-by = Denunciado por { $name }
admin-reports-by-gone = Denunciado por uma conta excluída
admin-reports-resolve = Marcar como tratada
admin-reports-what-general = uma mensagem no chat
admin-reports-what-dm = uma mensagem direta
admin-reports-what-person = a pessoa

admin-audit = Auditoria
admin-audit-lead = Quem fez o quê, mais novo primeiro.
admin-audit-none = Nada na auditoria ainda.
admin-audit-more = Mostrar anteriores
admin-col-when = Quando
admin-col-who = Quem
admin-col-what = O quê
admin-col-target = Sobre
admin-col-detail = Detalhes

admin-act-join = entrou
admin-act-kick = expulsou
admin-act-disconnect = desconectou
admin-act-move = moveu
admin-act-roles = definiu papéis
admin-act-purge = excluiu a conta de
admin-act-user-delete = excluiu, a pedido do dono, a conta
admin-act-restrict = restringiu
admin-act-lift = removeu uma restrição
admin-act-message-delete = excluiu uma mensagem
admin-act-invite-create = criou um convite
admin-act-invite-revoke = revogou um convite
admin-act-key-link = vinculou uma chave
admin-act-key-unlink = desvinculou uma chave
admin-act-profile-reset = redefiniu um perfil
admin-act-role-create = criou um papel
admin-act-role-edit = editou um papel
admin-act-role-delete = excluiu um papel
admin-act-channel-create = criou um canal
admin-act-channel-edit = editou um canal
admin-act-channel-delete = excluiu um canal
admin-act-blob-delete = excluiu um arquivo
admin-act-recording-start = começou a gravar
admin-act-recording-stop = parou de gravar
admin-act-recording-fail = uma gravação falhou
admin-act-report-message = denunciou uma mensagem de
admin-act-report-user = denunciou
admin-act-report-resolve = tratou a denúncia

admin-server-lead = Os contadores do servidor.
admin-stat-version = Versão
admin-stat-uptime = No ar há
admin-stat-online = Online
admin-stat-users = Usuários conhecidos
admin-stat-blobs = Arquivos guardados
admin-storage = { $used } de { $cap } usados
admin-stat-persistence = Salva em disco
admin-persistent-on = sim, SQLite
admin-persistent-off = não, só na memória
admin-stat-queue = Fila de escrita
admin-stat-dropped = Escritas perdidas
admin-stat-errors = Erros de escrita

admin-error-no-permission = você não pode fazer isso
admin-error-no-user = esse usuário não existe
admin-error-no-restriction = essa restrição não existe
admin-error-no-invite = esse convite não existe
admin-error-no-role = esse papel não existe
admin-error-no-channel = esse canal não existe
admin-error-outranked = a pessoa tem o seu nível ou um maior
admin-error-last-admin = o último administrador continua administrador
admin-error-yourself = você não pode fazer isso consigo mesmo

# ── Recordings and transcripts ────────────────────────────────────────────
recording-start = Começar a gravar
recording-stop = Parar de gravar
recording-tip = Gravando, iniciado por { $name } · { $elapsed }
recording-joined-toast = Este canal está sendo gravado.
recording-not-in-it = Fora da gravação
recording-stop-title = Parar de gravar { $channel }?
recording-stop-body = { $count ->
    [one] O arquivo vai para a única pessoa que estava aqui quando começou.
   *[other] O arquivo vai para as { $count } pessoas que estavam aqui quando começou.
}
recording-stop-body-unknown = O arquivo vai para as pessoas que estavam aqui quando começou.
recording-stop-body-outside = Começou antes de você chegar, então você não está na gravação.
recording-keep = Continuar gravando

recording-ready = Sua gravação de { $channel } está pronta em Mensagens, em Servidor.
recording-card = Gravação de { $channel }, { $duration }, iniciada por { $name }
recording-transcript-ready = A transcrição de { $channel } está pronta em Mensagens, em Servidor.
recording-transcript-card = Transcrição de { $channel }: quem disse o quê e quando. Texto, JSON e legendas.
recording-remove = Remover gravação…
recording-remove-title = Remover esta gravação?
recording-remove-body = Não vai dar para baixá-la de novo.

activity-recording-started = { $name } começou a gravar { $channel }
activity-recording-stopped-by = { $name } parou de gravar { $channel } depois de { $duration }
# $why it ended on its own.
activity-recording-ended = { $why ->
    [stopped] A gravação de { $channel } foi parada depois de { $duration }.
    [empty] A gravação de { $channel } terminou depois de { $duration }: todos saíram.
    [time-limit] A gravação de { $channel } terminou depois de { $duration }: chegou ao tempo máximo.
    [storage] A gravação de { $channel } terminou depois de { $duration }: o servidor ficou sem espaço.
    [channel-gone] A gravação de { $channel } terminou depois de { $duration }: o canal foi excluído.
    [restart] A gravação de { $channel } terminou depois de { $duration }: o servidor reiniciou.
    *[interrupted] A gravação de { $channel } terminou depois de { $duration }: foi interrompida.
}

recording-join-first = Entre no canal para gravá-lo.
recording-denied-permission = Seu papel não permite gravar.
recording-denied-already = Este canal já está sendo gravado.
recording-denied-not-recording = Este canal não está sendo gravado.
recording-denied-unavailable = Este servidor não grava.
recording-denied-busy = Há gravações demais em andamento neste servidor. Tente mais tarde.
recording-denied-storage = O servidor está sem espaço para gravações.
recording-denied-old-clients = Alguém neste canal usa um baucord antigo que não consegue mostrar que há gravação. Peça para atualizar e tente de novo.

# ── Update ────────────────────────────────────────────────────────────────
splash-checking = Procurando atualizações
update-available-heading = Nova versão disponível
update-version-info =
    Sua versão: { $current }
    Versão mais recente: { $latest }
update-now = Atualizar
update-not-now = Agora não
update-downloading-heading = Baixando a atualização v{ $version }
update-progress = { $percent }%
update-downloaded-heading = Atualização baixada
update-ready-info = Pronta para instalar. O baucord reinicia sozinho.
update-install-restart = Instalar e reiniciar
update-failed-heading = Falha no download
update-failed-body = Verifique sua conexão e tente de novo.
update-continue = Continuar sem atualizar
update-install-failed = Não foi possível instalar a atualização. Os detalhes estão no baucord.log.

# ── Tray and notifications ────────────────────────────────────────────────
tray-show = Mostrar o baucord
tray-tip-muted = baucord — silenciado
tray-tip-deafened = baucord — ensurdecido
# One item per person in our channel: it mutes them for you alone.
tray-mute-person = Silenciar { $name } para mim
tray-unmute-person = Reativar { $name } para mim

notif-channel-voice = Conexão com o servidor
notif-channel-activity = Chamadas começando
notif-connected-title = Conectado a { $server }
notif-connected-text = Toque para abrir o baucord.
notif-dm-file = Enviou um arquivo: { $name }
notif-first-join-text = A primeira pessoa em uma chamada em { $server }.

# ── Errors: the connection ────────────────────────────────────────────────
error-invalid-address = Informe o endereço IP e a porta do servidor em Configurações.
error-no-identity = Não foi possível ler sua chave de identidade em { $path }. Restaure-a de um backup e reinicie.
error-local = Não foi possível iniciar a conexão. Os detalhes estão no baucord.log.
error-outdated = O baucord e este servidor usam versões diferentes. Atualize o baucord; se já estiver atualizado, é o servidor que precisa de atualização.
error-server-full = O servidor está cheio no momento.
error-refused-rate-limited = Tentativas falhas demais. Espere um minuto e tente de novo.
error-identity-changed = A identidade deste servidor mudou, então nada foi enviado. Esperado { $expected }, recebido { $observed }. Se o admin confirmar a chave nova, limpe a identidade em Configurações, em Servidores, e conecte de novo.
error-banned = { $how ->
    [forever] Você está banido deste servidor até um moderador remover o banimento.
    [forever-why] Você está banido deste servidor até um moderador remover o banimento: { $reason }
    [timed-why] Você está banido deste servidor por { $left }: { $reason }
    *[timed] Você está banido deste servidor por { $left }.
}
# $why: `given` when the admin wrote a reason.
removed-disconnected = { $why ->
    [given] { $by } desconectou você: { $reason }
    *[none] { $by } desconectou você.
}
removed-kicked = { $why ->
    [given] { $by } expulsou você: { $reason } — para voltar você precisa de um convite novo.
    *[none] { $by } expulsou você. Para voltar você precisa de um convite novo.
}
removed-banned = { $how ->
    [forever] { $by } baniu você até um moderador remover o banimento.
    [forever-why] { $by } baniu você até um moderador remover o banimento: { $reason }
    [timed-why] { $by } baniu você por { $left }: { $reason }
    *[timed] { $by } baniu você por { $left }.
}
removed-replaced = Você se conectou de outro lugar, então esta sessão foi encerrada.

# The technical reason is in baucord.log.
error-lost-timeout = O servidor parou de responder. Verifique sua conexão com a internet.
error-lost-reset = Sua conexão ficou muda e o servidor encerrou a sessão. Verifique sua conexão com a internet.
error-lost-unreachable = Não dá para alcançar o servidor. Confira o endereço e a porta dele, e a sua conexão.
error-lost-restart = O servidor está reiniciando.
error-lost-generic = Conexão perdida. Aperte Conectar para tentar de novo.
error-reconnecting = Reconectando em { $secs } s
error-lost-gave-up = Não foi possível reconectar. Aperte Conectar para tentar de novo.

# ── Shared: words, spans and dates ────────────────────────────────────────
name = Nome
server = Servidor
channels = Canais
chat = Chat
messages = Mensagens
files = Arquivos
camera = Câmera
volume = Volume
quality = Qualidade
reason = Motivo
optional = Opcional
automatic = Automático
loading = Carregando
remove = Remover
cancel = Cancelar
close = Fechar
save = Salvar
back = Voltar
undo = Desfazer
settings = Configurações
quit = Sair
unknown = Desconhecido
unknown-device = dispositivo desconhecido
push-to-talk = Apertar para falar
# Who did it, when no person did.
by-the-server = servidor

duration-10m = 10 minutos
duration-30m = 30 minutos
duration-2h = 2 horas
duration-24h = 24 horas
duration-7d = 7 dias
duration-30d = 30 dias
duration-forever = Até ser removido

span-days = { $n } d
span-hours = { $n } h
span-minutes = { $n } min
span-seconds = { $n } s
span-days-hours = { $d } d { $h } h
span-hours-minutes = { $h } h { $m } min
span-ago = há { $span }

chat-day-today = Hoje
chat-day-yesterday = Ontem
chat-day-label = { $weekday }, { $day } de { $month }
chat-day-label-year = { $weekday }, { $day } de { $month } de { $year }
inbox-date = { $day } { $month }
inbox-date-year = { $day } { $month } { $year }

weekday-mon = segunda-feira
weekday-tue = terça-feira
weekday-wed = quarta-feira
weekday-thu = quinta-feira
weekday-fri = sexta-feira
weekday-sat = sábado
weekday-sun = domingo

month-1 = janeiro
month-2 = fevereiro
month-3 = março
month-4 = abril
month-5 = maio
month-6 = junho
month-7 = julho
month-8 = agosto
month-9 = setembro
month-10 = outubro
month-11 = novembro
month-12 = dezembro

month-short-1 = jan
month-short-2 = fev
month-short-3 = mar
month-short-4 = abr
month-short-5 = mai
month-short-6 = jun
month-short-7 = jul
month-short-8 = ago
month-short-9 = set
month-short-10 = out
month-short-11 = nov
month-short-12 = dez

menu-cut = Recortar
menu-copy = Copiar
menu-paste = Colar

window-minimize = Minimizar
window-maximize = Maximizar
window-restore = Restaurar
