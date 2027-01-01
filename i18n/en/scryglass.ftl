# English is the reference. A test checks that every other language has the same
# messages and variables.

## Toolbar menus

menu-file = File
menu-zoom = Zoom
menu-sort = Sort
menu-layout = Layout

file-open = Open…
file-close = Close
file-settings = Settings…
file-quit = Quit

zoom-auto = Auto
# Keeps the zoom level when moving to another image.
zoom-lock-ratio = Lock Zoom Ratio
zoom-to-width = Scale to Width
zoom-to-height = Scale to Height
# The whole image is visible.
zoom-to-fit = Scale to Fit
# The image covers the whole window and may be cropped.
zoom-to-fill = Scale to Fill
# Sharp pixels instead of smoothing when zoomed in.
zoom-nearest-neighbor = Nearest-neighbor zoom

sort-name = Name
sort-date-modified = Date modified
sort-size = Size
sort-descending = Descending
# File Explorer is the Windows file manager.
sort-explorer = File Explorer sort order

# The strip of thumbnails below the image.
layout-filmstrip = Filmstrip
layout-slider = Slider
layout-footer = Footer
layout-gallery-button = Gallery button
layout-favorites-button = Favorites button
layout-info-panel = Info panel
layout-folder-button = Folder button
# The pattern shown behind transparent images.
layout-checkerboard = Checkerboard
layout-light-theme = Light theme
gallery-tip = Gallery (G)

favorites-tip = Favorites (Shift+S)

## Folder panel

# The toolbar button that opens the folder panel.
folder-panel-tip = Browse folders (B)
# Named on that button while the favorites are open.
folder-panel-favorites = Favorites
folder-panel-filter = Type to filter
folder-panel-count = { $shown } of { $total }
# The button at the end of the path, for the folder being listed.
folder-panel-open = Open
folder-panel-open-tip = Open this folder (Ctrl+Enter)
# Why the button is greyed out.
folder-panel-open-empty = No images or videos in this folder
folder-panel-open-already = This folder is already open
folder-panel-open-loading = This folder is still loading
# For the list of drives, a server, or a folder that couldn't be read.
folder-panel-open-never = This can't be opened
# Marks the folder or archive that is on screen.
folder-panel-open-now = open now
folder-panel-no-matches = No matches
folder-panel-empty = No folders or archives in here
folder-panel-unreadable = Couldn't read this folder: { $reason }
# The list of all drives and network servers, above the drives themselves.
folder-panel-drives = Drives
# Beside a spinner, while a network server is asked for its shares.
folder-panel-connecting = Connecting to { $server }…
folder-panel-unreachable = Couldn't connect to { $server }: { $reason }
# Keys and what they do, along the bottom of the panel. They share one line.
folder-panel-key-select = ↑ ↓ select
folder-panel-key-inside = → look inside
folder-panel-key-up = ← up
folder-panel-key-open = Enter go
folder-panel-key-close = Esc close

## Right-click menu

context-toolbar = Toolbar
context-copy-image = Copy image
context-copy-file = Copy file
context-copy-path = Copy file path
context-copy-filename = Copy filename
context-new-window = Open in new window
context-open-folder = Open folder
context-open-location = Open image location
context-properties = Image properties
context-rename = Rename
context-delete = Delete

## Dialogs

dialog-cancel = Cancel
delete-title = Move to Recycle Bin?
delete-confirm = Delete
rename-title = Rename
rename-confirm = Rename
rename-placeholder = File name
# $extension is what was typed, such as "jpg". $format is the real format, such as "PNG".
rename-mismatch = Saving as .{ $extension }, but the contents are { $format }.

# File types in the system's open dialog.
filter-images = Images
filter-archives = Archives

## Settings

settings-title = Settings
settings-language = Language
# Follow the language of the operating system.
language-system = System default
settings-read-only = Read-only mode (no delete or rename)
settings-confirm-delete = Confirm before deleting
# Clicking the left or right edge of the image goes to the previous or next one.
settings-mouse-nav = Mouse edge navigation
# How many images are loaded ahead of time.
settings-prefetch-depth = Prefetch depth
settings-disk-thumbs = Persistent thumbnails
# $size is a formatted size, such as "2.0 KB".
settings-thumb-store = Thumbnail cache: { $size }
settings-thumb-gallery-store = Thumbnail and gallery cache: { $size }
settings-thumb-store-clear = Clear
settings-hardware-decode = Hardware video decode
# "Open with" is the Windows menu of that name.
settings-associations-on = scryglass is in the "Open with" menu for images
settings-associations-off = Offer scryglass when opening images
settings-associations-remove = Remove
settings-associations-add = Set up
settings-advanced = Advanced settings

update-check = Check for updates
update-checking = Checking…
update-current = Up to date
# $version is a version number, such as "0.5.0".
update-available = v{ $version } available
update-failed = Couldn't check for updates

## Keyboard shortcut help

help-title = Keyboard shortcuts
help-general = General
help-video = Video

# Names of keys and mouse actions, as printed on a keyboard in this language.
key-ctrl = Ctrl
key-shift = Shift
key-arrows = ← → or A D
key-home-end = Home / End
key-scroll = Scroll or + −
key-double-click = Double-click
key-drag = Drag
key-fullscreen = F or F11
key-delete = Delete
key-right-click = Right-click
key-click = Click
key-middle-click = Middle-click
key-esc = Esc
key-enter = Enter
key-space = Space
key-up-down = Up / Down

help-navigate = Previous / next image (hold to scroll)
help-first-last = First / last image
help-zoom = Zoom (toward cursor / center)
help-reset-zoom = Reset zoom
help-zoom-100 = Zoom to 100%
help-pan = Pan when zoomed in
help-fullscreen = Fullscreen
help-gallery = Gallery
help-gallery-keys = Gallery: choose and open a photo
help-info = Info panel
help-toolbar = Toolbar
help-copy-image = Copy image
help-copy-path = Copy file path
help-open = Open file
help-open-new-window = Open in new window
help-rotate = Rotate view
help-delete = Move to Recycle Bin
help-rename = Rename
help-favorite = Add to or remove from favorites
help-favorites = Open or leave favorites
help-favorite-folder = Open the folder of a favorite
help-folder-panel = Browse folders
help-context-menu = Context menu
help-new-window = Open thumbnail or photo in a new window
help-help = This help
help-escape = Close help / leave fullscreen / dismiss menus / close the gallery
help-play-pause = Play / pause
help-volume = Volume
help-mute = Mute
help-seek = Back / forward 10s
help-step = Next / previous frame

## Image area, footer, and info panel

drop-prompt = Drop an image here to begin
dimensions = { $width } × { $height } pixels

# The character between whole numbers and decimals in the sizes below.
decimal-separator = .
size-gb = { $size } GB
size-mb = { $size } MB
size-kb = { $size } KB
size-bytes = { $size } B

# The character between groups of three digits in the number below.
group-separator = ,
# How many images a folder or archive has. $number is $count with its digits grouped.
items =
    { $count ->
        [one] { $number } item
       *[other] { $number } items
    }

info-dimensions = Dimensions
info-file-size = File size
# Which file this is in the folder, such as "3/10".
info-position = Position
info-no-metadata = No camera metadata

exif-camera-make = Camera make
exif-camera-model = Camera model
exif-lens = Lens
exif-exposure = Exposure
exif-aperture = Aperture
exif-iso = ISO
exif-focal-length = Focal length
exif-taken = Taken
exif-location = Location

favorite-add = Add to favorites (S)
favorite-remove = Remove from favorites (S)

## Notifications

copied-image = Image copied
copied-file = File copied
copied-path = Path copied
copied-filename = Filename copied
still-loading = Image is still loading
moved-to-bin = Moved to Recycle Bin
thumb-store-cleared = Thumbnail cache cleared
thumb-gallery-store-cleared = Thumbnail and gallery cache cleared
associations-added = Done. To make scryglass the default, pick it under Windows Settings > Default apps.
associations-removed = scryglass no longer appears in the "Open with" menu.
archive-read-only = Archive entries can't be modified
favorite-archive = Images in archives can't be added to favorites
favorite-added = Added to favorites
favorite-removed = Removed from favorites
favorites-empty = No favorites yet. Press S on an image to add it.
favorites-missing = None of your favorites could be found
read-only-on = Read-only mode is on
too-large-to-rotate = This image is too large to rotate.
animation-too-large = Animation is too large to display ({ $width }x{ $height })

# config.toml and config.toml.bak are file names.
config-unparsable = config.toml couldn't be parsed. Running on defaults. Your file was kept as config.toml.bak.
config-invalid = config.toml has a syntax error. Keeping the current settings.
config-no-location = No config location is available.
data-folder-read-only = The data folder next to scryglass isn't writable. Using the system config location instead.

## Errors
## $reason is one of the messages below or an English message from the system.

failed-copy = Couldn't copy: { $reason }
failed-delete = Couldn't delete: { $reason }
failed-rename = Couldn't rename: { $reason }
failed-open = Couldn't open: { $reason }
failed-open-archive = Couldn't open archive: { $reason }
failed-play = Couldn't play video: { $reason }
failed-update = Couldn't update: { $reason }
favorites-unreadable = Couldn't read favorites: { $reason }
favorites-unsaved = Couldn't save favorites: { $reason }

error-no-pixels = no pixel data available
error-pixel-size = pixel data does not match its size
error-name-empty = Name can't be empty
error-name-invalid = Name contains invalid characters
error-name-extension = Name must keep a supported image extension
error-name-taken = a file with that name already exists
error-explorer-busy = an earlier request is still waiting for File Explorer
error-no-such-path = { $path }: no such file or folder
error-unsupported-type = unsupported file type
error-unsupported-extension = unsupported file type (.{ $extension })
error-empty-archive = { $archive }: archive contains no supported images
error-not-an-archive = not a supported archive
error-empty-folder = directory contains no supported images
error-start-missing = start file not found in directory listing
error-scan = I/O error scanning directory: { $reason }
error-load-cancelled = load cancelled
error-unsupported-format = unsupported format
error-read = could not read file: { $reason }
error-decode = could not decode image: { $reason }
