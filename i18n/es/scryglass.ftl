# Comments that explain each message are in ../en/scryglass.ftl.

## Toolbar menus

menu-file = Archivo
menu-zoom = Zoom
menu-sort = Ordenar
menu-layout = Diseño

file-open = Abrir…
file-close = Cerrar
file-settings = Configuración…
file-quit = Salir

zoom-auto = Automático
zoom-lock-ratio = Mantener el nivel de zoom
zoom-to-width = Ajustar al ancho
zoom-to-height = Ajustar al alto
zoom-to-fit = Ajustar a la ventana
zoom-to-fill = Rellenar la ventana
zoom-nearest-neighbor = Zoom por vecino más próximo

sort-name = Nombre
sort-date-modified = Fecha de modificación
sort-size = Tamaño
sort-descending = Descendente
sort-explorer = Orden del Explorador de archivos

layout-filmstrip = Tira de miniaturas
layout-slider = Control deslizante
layout-footer = Barra de estado
layout-gallery-button = Botón de galería
layout-favorites-button = Botón de favoritos
layout-info-panel = Panel de información
layout-folder-button = Botón de carpeta
layout-checkerboard = Fondo de cuadros
layout-light-theme = Tema claro
gallery-tip = Galería (G)

favorites-tip = Favoritos (Mayús+S)

## Folder panel

folder-panel-tip = Explorar carpetas (B)
folder-panel-favorites = Favoritos
folder-panel-filter = Escribe para filtrar
folder-panel-count = { $shown } de { $total }
folder-panel-open = Abrir
folder-panel-open-tip = Abrir esta carpeta (Ctrl+Intro)
folder-panel-open-empty = No hay imágenes ni vídeos en esta carpeta
folder-panel-open-already = Esta carpeta ya está abierta
folder-panel-open-loading = Esta carpeta aún se está cargando
folder-panel-open-never = No se puede abrir
folder-panel-open-now = abierta
folder-panel-no-matches = Sin coincidencias
folder-panel-empty = Aquí no hay carpetas ni archivos comprimidos
folder-panel-unreadable = No se pudo leer la carpeta: { $reason }
folder-panel-drives = Unidades
folder-panel-connecting = Conectando con { $server }…
folder-panel-unreachable = No se pudo conectar con { $server }: { $reason }
folder-panel-key-select = ↑ ↓ elegir
folder-panel-key-inside = → ver dentro
folder-panel-key-up = ← subir
folder-panel-key-open = Intro abrir
folder-panel-key-close = Esc cerrar

## Right-click menu

context-toolbar = Barra de herramientas
context-copy-image = Copiar imagen
context-copy-file = Copiar archivo
context-copy-path = Copiar ruta del archivo
context-copy-filename = Copiar nombre del archivo
context-new-window = Abrir en una ventana nueva
context-open-folder = Abrir carpeta
context-open-location = Abrir ubicación de la imagen
context-properties = Propiedades de la imagen
context-rename = Cambiar nombre
context-delete = Eliminar

## Dialogs

dialog-cancel = Cancelar
delete-title = ¿Mover a la Papelera de reciclaje?
delete-confirm = Eliminar
rename-title = Cambiar nombre
rename-confirm = Cambiar
rename-placeholder = Nombre del archivo
rename-mismatch = Se guardará como .{ $extension }, pero el contenido es { $format }.

filter-images = Imágenes
filter-archives = Archivos comprimidos

## Settings

settings-title = Configuración
settings-language = Idioma
language-system = Predeterminado del sistema
settings-read-only = Modo de solo lectura (sin eliminar ni renombrar)
settings-confirm-delete = Confirmar antes de eliminar
settings-mouse-nav = Navegar al hacer clic en los bordes
settings-prefetch-depth = Imágenes precargadas
settings-disk-thumbs = Guardar miniaturas
settings-thumb-store = Caché de miniaturas: { $size }
settings-thumb-gallery-store = Caché de miniaturas y galería: { $size }
settings-thumb-store-clear = Borrar
settings-hardware-decode = Decodificación de vídeo por hardware
settings-associations-on = scryglass está en el menú «Abrir con» de las imágenes
settings-associations-off = Ofrecer scryglass al abrir imágenes
settings-associations-remove = Quitar
settings-associations-add = Configurar
settings-advanced = Configuración avanzada

update-check = Buscar actualizaciones
update-checking = Buscando…
update-current = Actualizado
update-available = v{ $version } disponible
update-failed = No se pudo buscar

## Keyboard shortcut help

help-title = Atajos de teclado
help-general = General
help-video = Vídeo

key-ctrl = Ctrl
key-shift = Mayús
key-arrows = ← → o A D
key-home-end = Inicio / Fin
key-scroll = Rueda o + −
key-double-click = Doble clic
key-drag = Arrastrar
key-fullscreen = F o F11
key-delete = Supr
key-right-click = Clic derecho
key-click = Clic
key-middle-click = Clic central
key-esc = Esc
key-enter = Intro
key-space = Espacio
key-up-down = ↑ / ↓

help-navigate = Imagen anterior / siguiente (mantener para avanzar)
help-first-last = Primera / última imagen
help-zoom = Zoom (hacia el cursor / el centro)
help-reset-zoom = Restablecer el zoom
help-zoom-100 = Zoom al 100 %
help-pan = Desplazar la imagen ampliada
help-fullscreen = Pantalla completa
help-gallery = Galería
help-gallery-keys = Galería: elegir y abrir una foto
help-info = Panel de información
help-toolbar = Barra de herramientas
help-copy-image = Copiar imagen
help-copy-path = Copiar ruta del archivo
help-open = Abrir archivo
help-open-new-window = Abrir en una ventana nueva
help-rotate = Girar la vista
help-delete = Mover a la Papelera de reciclaje
help-rename = Cambiar nombre
help-favorite = Añadir a favoritos / quitar
help-favorites = Abrir / cerrar favoritos
help-favorite-folder = Abrir la carpeta de un favorito
help-folder-panel = Explorar carpetas
help-context-menu = Menú contextual
help-new-window = Abrir la miniatura o la foto en una ventana nueva
help-help = Esta ayuda
help-escape = Cerrar la ayuda / salir de pantalla completa / cerrar menús / cerrar la galería
help-play-pause = Reproducir / pausar
help-volume = Volumen
help-mute = Silenciar
help-seek = Retroceder / avanzar 10 s
help-step = Fotograma siguiente / anterior

## Image area, footer, and info panel

drop-prompt = Suelta una imagen aquí para empezar
dimensions = { $width } × { $height } píxeles

decimal-separator = ,
size-gb = { $size } GB
size-mb = { $size } MB
size-kb = { $size } KB
size-bytes = { $size } B

group-separator = .
items =
    { $count ->
        [one] { $number } elemento
       *[other] { $number } elementos
    }

info-dimensions = Dimensiones
info-file-size = Tamaño del archivo
info-position = Posición
info-no-metadata = Sin metadatos de la cámara

exif-camera-make = Marca de la cámara
exif-camera-model = Modelo de la cámara
exif-lens = Objetivo
exif-exposure = Tiempo de exposición
exif-aperture = Apertura
exif-iso = ISO
exif-focal-length = Distancia focal
exif-taken = Fecha de captura
exif-location = Ubicación

favorite-add = Añadir a favoritos (S)
favorite-remove = Quitar de favoritos (S)

## Notifications

copied-image = Imagen copiada
copied-file = Archivo copiado
copied-path = Ruta copiada
copied-filename = Nombre del archivo copiado
still-loading = La imagen aún se está cargando
moved-to-bin = Movido a la Papelera de reciclaje
thumb-store-cleared = Caché de miniaturas borrada
thumb-gallery-store-cleared = Caché de miniaturas y galería borrada
associations-added = Listo. Para usar scryglass como predeterminado, elígelo en Configuración de Windows > Aplicaciones predeterminadas.
associations-removed = scryglass ya no aparece en el menú «Abrir con».
archive-read-only = No se puede modificar el contenido de los archivos comprimidos
favorite-archive = No se pueden añadir a favoritos las imágenes de archivos comprimidos
favorite-added = Añadido a favoritos
favorite-removed = Quitado de favoritos
favorites-empty = Aún no hay favoritos. Pulsa S en una imagen para añadirla.
favorites-missing = No se encontró ninguno de tus favoritos
read-only-on = El modo de solo lectura está activado
too-large-to-rotate = Esta imagen es demasiado grande para girarla.
animation-too-large = La animación es demasiado grande para mostrarla ({ $width }x{ $height })

config-unparsable = No se pudo leer config.toml. Se usa la configuración predeterminada. Tu archivo se guardó como config.toml.bak.
config-invalid = config.toml tiene un error de sintaxis. Se mantiene la configuración actual.
config-no-location = No hay ninguna ubicación disponible para la configuración.
data-folder-read-only = No se puede escribir en la carpeta data junto a scryglass. Se usará la ubicación de configuración del sistema.

## Errors

failed-copy = No se pudo copiar: { $reason }
failed-delete = No se pudo eliminar: { $reason }
failed-rename = No se pudo cambiar el nombre: { $reason }
failed-open = No se pudo abrir: { $reason }
failed-open-archive = No se pudo abrir el archivo comprimido: { $reason }
failed-play = No se pudo reproducir el vídeo: { $reason }
failed-update = No se pudo actualizar: { $reason }
favorites-unreadable = No se pudieron leer los favoritos: { $reason }
favorites-unsaved = No se pudieron guardar los favoritos: { $reason }

error-no-pixels = no hay datos de píxeles disponibles
error-pixel-size = los datos de píxeles no coinciden con el tamaño
error-name-empty = El nombre no puede estar vacío
error-name-invalid = El nombre contiene caracteres no válidos
error-name-extension = El nombre debe conservar una extensión de imagen compatible
error-name-taken = Ya existe un archivo con ese nombre
error-explorer-busy = una solicitud anterior sigue esperando al Explorador de archivos
error-no-such-path = { $path }: no existe ese archivo o carpeta
error-unsupported-type = tipo de archivo no compatible
error-unsupported-extension = tipo de archivo no compatible (.{ $extension })
error-empty-archive = { $archive }: no contiene imágenes compatibles
error-not-an-archive = no es un archivo comprimido compatible
error-empty-folder = la carpeta no contiene imágenes compatibles
error-start-missing = no se encontró el archivo en la carpeta
error-scan = error de E/S al examinar la carpeta: { $reason }
error-load-cancelled = carga cancelada
error-unsupported-format = formato no compatible
error-read = no se pudo leer el archivo: { $reason }
error-decode = no se pudo decodificar la imagen: { $reason }
