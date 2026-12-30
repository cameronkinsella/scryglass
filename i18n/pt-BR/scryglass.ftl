# Comments that explain each message are in ../en/scryglass.ftl.

## Toolbar menus

menu-file = Arquivo
menu-zoom = Zoom
menu-sort = Classificar
menu-layout = Layout

file-open = Abrir…
file-close = Fechar
file-settings = Configurações…
file-quit = Sair

zoom-auto = Automático
zoom-lock-ratio = Manter o nível de zoom
zoom-to-width = Ajustar à largura
zoom-to-height = Ajustar à altura
zoom-to-fit = Ajustar à janela
zoom-to-fill = Preencher a janela
zoom-nearest-neighbor = Zoom por vizinho mais próximo

sort-name = Nome
sort-date-modified = Data de modificação
sort-size = Tamanho
sort-descending = Decrescente
sort-explorer = Ordem do Explorador de Arquivos

layout-filmstrip = Tira de miniaturas
layout-slider = Controle deslizante
layout-footer = Barra de status
layout-gallery-button = Botão da galeria
layout-favorites-button = Botão de favoritos
layout-info-panel = Painel de informações
layout-folder-button = Botão da pasta
layout-checkerboard = Fundo quadriculado
layout-light-theme = Tema claro
gallery-tip = Galeria (G)

favorites-tip = Favoritos (Shift+S)

## Folder panel

folder-panel-tip = Navegar pelas pastas (B)
folder-panel-favorites = Favoritos
folder-panel-filter = Digite para filtrar
folder-panel-count = { $shown } de { $total }
folder-panel-open = Abrir
folder-panel-open-tip = Abrir esta pasta (Ctrl+Enter)
folder-panel-open-empty = Não há imagens nem vídeos nesta pasta
folder-panel-open-already = Esta pasta já está aberta
folder-panel-open-loading = Esta pasta ainda está carregando
folder-panel-open-never = Não é possível abrir
folder-panel-open-now = aberta
folder-panel-no-matches = Nenhum resultado
folder-panel-empty = Não há pastas nem arquivos compactados aqui
folder-panel-unreadable = Não foi possível ler a pasta: { $reason }
folder-panel-drives = Unidades
folder-panel-connecting = Conectando a { $server }…
folder-panel-unreachable = Não foi possível conectar a { $server }: { $reason }
folder-panel-key-select = ↑ ↓ escolher
folder-panel-key-inside = → ver dentro
folder-panel-key-up = ← subir
folder-panel-key-open = Enter abrir
folder-panel-key-close = Esc fechar

## Right-click menu

context-toolbar = Barra de ferramentas
context-copy-image = Copiar imagem
context-copy-file = Copiar arquivo
context-copy-path = Copiar caminho do arquivo
context-copy-filename = Copiar nome do arquivo
context-new-window = Abrir em uma nova janela
context-open-folder = Abrir pasta
context-open-location = Abrir local da imagem
context-properties = Propriedades da imagem
context-rename = Renomear
context-delete = Excluir

## Dialogs

dialog-cancel = Cancelar
delete-title = Mover para a Lixeira?
delete-confirm = Excluir
rename-title = Renomear
rename-confirm = Renomear
rename-placeholder = Nome do arquivo
rename-mismatch = Será salvo como .{ $extension }, mas o conteúdo é { $format }.

filter-images = Imagens
filter-archives = Arquivos compactados

## Settings

settings-title = Configurações
settings-language = Idioma
language-system = Padrão do sistema
settings-read-only = Modo somente leitura (sem excluir ou renomear)
settings-confirm-delete = Confirmar antes de excluir
settings-mouse-nav = Navegar clicando nas bordas da imagem
settings-prefetch-depth = Imagens pré-carregadas
settings-disk-thumbs = Salvar miniaturas
settings-thumb-store = Cache de miniaturas: { $size }
settings-thumb-gallery-store = Cache de miniaturas e galeria: { $size }
settings-thumb-store-clear = Limpar
settings-hardware-decode = Decodificação de vídeo por hardware
settings-associations-on = O scryglass está no menu “Abrir com” das imagens
settings-associations-off = Oferecer o scryglass ao abrir imagens
settings-associations-remove = Remover
settings-associations-add = Configurar
settings-advanced = Configurações avançadas

update-check = Verificar atualizações
update-checking = Verificando…
update-current = Atualizado
update-available = v{ $version } disponível
update-failed = Não foi possível verificar

## Keyboard shortcut help

help-title = Atalhos de teclado
help-general = Geral
help-video = Vídeo

key-ctrl = Ctrl
key-shift = Shift
key-arrows = ← → ou A D
key-home-end = Home / End
key-scroll = Rolagem ou + −
key-double-click = Clique duplo
key-drag = Arrastar
key-fullscreen = F ou F11
key-delete = Delete
key-right-click = Clique direito
key-click = Clique
key-middle-click = Clique do meio
key-esc = Esc
key-enter = Enter
key-space = Espaço
key-up-down = ↑ / ↓

help-navigate = Imagem anterior / próxima (segure para avançar)
help-first-last = Primeira / última imagem
help-zoom = Zoom (em direção ao cursor / centro)
help-reset-zoom = Redefinir o zoom
help-zoom-100 = Zoom em 100%
help-pan = Mover a imagem ampliada
help-fullscreen = Tela cheia
help-gallery = Galeria
help-gallery-keys = Galeria: escolher e abrir uma foto
help-info = Painel de informações
help-toolbar = Barra de ferramentas
help-copy-image = Copiar imagem
help-copy-path = Copiar caminho do arquivo
help-open = Abrir arquivo
help-open-new-window = Abrir em uma nova janela
help-rotate = Girar a visualização
help-delete = Mover para a Lixeira
help-rename = Renomear
help-favorite = Adicionar aos favoritos / remover
help-favorites = Abrir / sair dos favoritos
help-favorite-folder = Abrir a pasta de um favorito
help-folder-panel = Navegar pelas pastas
help-context-menu = Menu de contexto
help-new-window = Abrir a miniatura ou a foto em uma nova janela
help-help = Esta ajuda
help-escape = Fechar a ajuda / sair da tela cheia / fechar menus / fechar a galeria
help-play-pause = Reproduzir / pausar
help-volume = Volume
help-mute = Silenciar
help-seek = Voltar / avançar 10 s
help-step = Próximo quadro / quadro anterior

## Image area, footer, and info panel

drop-prompt = Solte uma imagem aqui para começar
dimensions = { $width } × { $height } pixels

decimal-separator = ,
size-gb = { $size } GB
size-mb = { $size } MB
size-kb = { $size } KB
size-bytes = { $size } B

group-separator = .
items =
    { $count ->
        [one] { $number } item
       *[other] { $number } itens
    }

info-dimensions = Dimensões
info-file-size = Tamanho do arquivo
info-position = Posição
info-no-metadata = Sem metadados da câmera

exif-camera-make = Marca da câmera
exif-camera-model = Modelo da câmera
exif-lens = Lente
exif-exposure = Tempo de exposição
exif-aperture = Abertura
exif-iso = ISO
exif-focal-length = Distância focal
exif-taken = Data da foto
exif-location = Local

favorite-add = Adicionar aos favoritos (S)
favorite-remove = Remover dos favoritos (S)

## Notifications

copied-image = Imagem copiada
copied-file = Arquivo copiado
copied-path = Caminho copiado
copied-filename = Nome do arquivo copiado
still-loading = A imagem ainda está carregando
moved-to-bin = Movido para a Lixeira
thumb-store-cleared = Cache de miniaturas limpo
thumb-gallery-store-cleared = Cache de miniaturas e galeria limpo
associations-added = Pronto. Para usar o scryglass como padrão, selecione-o em Configurações do Windows > Aplicativos padrão.
associations-removed = O scryglass não aparece mais no menu “Abrir com”.
archive-read-only = Não é possível modificar itens dentro de arquivos compactados
favorite-archive = Imagens em arquivos compactados não podem ser adicionadas aos favoritos
favorite-added = Adicionado aos favoritos
favorite-removed = Removido dos favoritos
favorites-empty = Ainda não há favoritos. Pressione S em uma imagem para adicioná-la.
favorites-missing = Nenhum dos seus favoritos foi encontrado
read-only-on = O modo somente leitura está ativado
too-large-to-rotate = Esta imagem é grande demais para ser girada.
animation-too-large = A animação é grande demais para ser exibida ({ $width }x{ $height })

config-unparsable = Não foi possível ler o config.toml. As configurações padrão estão em uso. Seu arquivo foi mantido como config.toml.bak.
config-invalid = O config.toml tem um erro de sintaxe. As configurações atuais foram mantidas.
config-no-location = Nenhum local de configuração está disponível.
data-folder-read-only = Não é possível gravar na pasta data ao lado do scryglass. O local de configuração do sistema será usado.

## Errors

failed-copy = Não foi possível copiar: { $reason }
failed-delete = Não foi possível excluir: { $reason }
failed-rename = Não foi possível renomear: { $reason }
failed-open = Não foi possível abrir: { $reason }
failed-open-archive = Não foi possível abrir o arquivo compactado: { $reason }
failed-play = Não foi possível reproduzir o vídeo: { $reason }
failed-update = Não foi possível atualizar: { $reason }
favorites-unreadable = Não foi possível ler os favoritos: { $reason }
favorites-unsaved = Não foi possível salvar os favoritos: { $reason }

error-no-pixels = não há dados de pixels disponíveis
error-pixel-size = os dados de pixels não correspondem ao tamanho
error-name-empty = O nome não pode ficar vazio
error-name-invalid = O nome contém caracteres inválidos
error-name-extension = O nome deve manter uma extensão de imagem compatível
error-name-taken = Já existe um arquivo com esse nome
error-explorer-busy = uma solicitação anterior ainda está aguardando o Explorador de Arquivos
error-no-such-path = { $path }: arquivo ou pasta não encontrado
error-unsupported-type = tipo de arquivo não compatível
error-unsupported-extension = tipo de arquivo não compatível (.{ $extension })
error-empty-archive = { $archive }: não contém imagens compatíveis
error-not-an-archive = não é um arquivo compactado compatível
error-empty-folder = a pasta não contém imagens compatíveis
error-start-missing = o arquivo não foi encontrado na pasta
error-scan = erro de E/S ao examinar a pasta: { $reason }
error-load-cancelled = carregamento cancelado
error-unsupported-format = formato não compatível
error-read = não foi possível ler o arquivo: { $reason }
error-decode = não foi possível decodificar a imagem: { $reason }
