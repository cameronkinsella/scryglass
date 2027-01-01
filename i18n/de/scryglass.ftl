# Comments that explain each message are in ../en/scryglass.ftl.

## Toolbar menus

menu-file = Datei
menu-zoom = Zoom
menu-sort = Sortieren
menu-layout = Layout

file-open = Öffnen…
file-close = Schließen
file-settings = Einstellungen…
file-quit = Beenden

zoom-auto = Automatisch
zoom-lock-ratio = Zoomstufe beibehalten
zoom-to-width = An Breite anpassen
zoom-to-height = An Höhe anpassen
zoom-to-fit = An Fenster anpassen
zoom-to-fill = Fenster ausfüllen
zoom-nearest-neighbor = Pixelgenaue Vergrößerung

sort-name = Name
sort-date-modified = Änderungsdatum
sort-size = Größe
sort-descending = Absteigend
sort-explorer = Sortierung aus dem Datei-Explorer

layout-filmstrip = Filmstreifen
layout-slider = Schieberegler
layout-footer = Statusleiste
layout-gallery-button = Galerie-Schaltfläche
layout-favorites-button = Favoriten-Schaltfläche
layout-info-panel = Infobereich
layout-folder-button = Ordner-Schaltfläche
layout-checkerboard = Schachbrettmuster
layout-light-theme = Helles Design
gallery-tip = Galerie (G)

favorites-tip = Favoriten (Umschalt+S)

## Folder panel

folder-panel-tip = Ordner durchsuchen (B)
folder-panel-favorites = Favoriten
folder-panel-filter = Zum Filtern tippen
folder-panel-count = { $shown } von { $total }
folder-panel-open = Öffnen
folder-panel-open-tip = Diesen Ordner öffnen (Strg+Eingabe)
folder-panel-open-empty = Keine Bilder oder Videos in diesem Ordner
folder-panel-open-already = Dieser Ordner ist bereits geöffnet
folder-panel-open-loading = Dieser Ordner wird noch geladen
folder-panel-open-never = Lässt sich nicht öffnen
folder-panel-open-now = geöffnet
folder-panel-no-matches = Keine Treffer
folder-panel-empty = Hier gibt es keine Ordner oder Archive
folder-panel-unreadable = Ordner konnte nicht gelesen werden: { $reason }
folder-panel-drives = Laufwerke
folder-panel-connecting = Verbindung mit { $server } wird hergestellt…
folder-panel-unreachable = Verbindung mit { $server } fehlgeschlagen: { $reason }
folder-panel-key-select = ↑ ↓ wählen
folder-panel-key-inside = → hinein
folder-panel-key-up = ← nach oben
folder-panel-key-open = Eingabe öffnen
folder-panel-key-close = Esc schließen

## Right-click menu

context-toolbar = Symbolleiste
context-copy-image = Bild kopieren
context-copy-file = Datei kopieren
context-copy-path = Dateipfad kopieren
context-copy-filename = Dateinamen kopieren
context-new-window = In neuem Fenster öffnen
context-open-folder = Ordner öffnen
context-open-location = Speicherort öffnen
context-properties = Bildeigenschaften
context-rename = Umbenennen
context-delete = Löschen

## Dialogs

dialog-cancel = Abbrechen
delete-title = In den Papierkorb verschieben?
delete-confirm = Löschen
rename-title = Umbenennen
rename-confirm = Umbenennen
rename-placeholder = Dateiname
rename-mismatch = Wird als .{ $extension } gespeichert, der Inhalt ist aber { $format }.

filter-images = Bilder
filter-archives = Archive

## Settings

settings-title = Einstellungen
settings-language = Sprache
language-system = Systemstandard
settings-read-only = Schreibgeschützt (kein Löschen oder Umbenennen)
settings-confirm-delete = Vor dem Löschen nachfragen
settings-mouse-nav = Blättern durch Klick auf den Bildrand
settings-prefetch-depth = Vorausgeladene Bilder
settings-disk-thumbs = Miniaturansichten speichern
settings-thumb-store = Cache für Miniaturansichten: { $size }
settings-thumb-gallery-store = Cache für Miniaturansichten und Galerie: { $size }
settings-thumb-store-clear = Leeren
settings-hardware-decode = Hardware-Videodecodierung
settings-associations-on = scryglass ist für Bilder im Menü „Öffnen mit“
settings-associations-off = scryglass beim Öffnen von Bildern anbieten
settings-associations-remove = Entfernen
settings-associations-add = Einrichten
settings-advanced = Erweiterte Einstellungen

update-check = Nach Updates suchen
update-checking = Suche läuft…
update-current = Auf dem neuesten Stand
update-available = v{ $version } verfügbar
update-failed = Updatesuche fehlgeschlagen

## Keyboard shortcut help

help-title = Tastenkombinationen
help-general = Allgemein
help-video = Video

key-ctrl = Strg
key-shift = Umschalt
key-arrows = ← → oder A D
key-home-end = Pos1 / Ende
key-scroll = Mausrad oder + −
key-double-click = Doppelklick
key-drag = Ziehen
key-fullscreen = F oder F11
key-delete = Entf
key-right-click = Rechtsklick
key-click = Klick
key-middle-click = Mittelklick
key-esc = Esc
key-enter = Eingabe
key-space = Leertaste
key-up-down = ↑ / ↓

help-navigate = Voriges / nächstes Bild (halten zum Blättern)
help-first-last = Erstes / letztes Bild
help-zoom = Zoomen (zum Mauszeiger / zur Mitte)
help-reset-zoom = Zoom zurücksetzen
help-zoom-100 = Zoom auf 100 %
help-pan = Vergrößertes Bild verschieben
help-fullscreen = Vollbild
help-gallery = Galerie
help-gallery-keys = Galerie: Foto auswählen und öffnen
help-info = Infobereich
help-toolbar = Symbolleiste
help-copy-image = Bild kopieren
help-copy-path = Dateipfad kopieren
help-open = Datei öffnen
help-open-new-window = In neuem Fenster öffnen
help-rotate = Ansicht drehen
help-delete = In den Papierkorb verschieben
help-rename = Umbenennen
help-favorite = Zu Favoriten hinzufügen / entfernen
help-favorites = Favoriten öffnen / verlassen
help-favorite-folder = Ordner eines Favoriten öffnen
help-folder-panel = Ordner durchsuchen
help-context-menu = Kontextmenü
help-new-window = Miniaturansicht oder Foto in neuem Fenster öffnen
help-help = Diese Hilfe
help-escape = Hilfe schließen / Vollbild beenden / Menüs schließen / Galerie schließen
help-play-pause = Wiedergabe / Pause
help-volume = Lautstärke
help-mute = Stummschalten
help-seek = 10 s zurück / vor
help-step = Nächster / voriger Frame

## Image area, footer, and info panel

drop-prompt = Bild hier ablegen, um zu beginnen
dimensions = { $width } × { $height } Pixel

decimal-separator = ,
size-gb = { $size } GB
size-mb = { $size } MB
size-kb = { $size } KB
size-bytes = { $size } B

group-separator = .
items =
    { $count ->
        [one] { $number } Element
       *[other] { $number } Elemente
    }

info-dimensions = Abmessungen
info-file-size = Dateigröße
info-position = Position
info-no-metadata = Keine Kamera-Metadaten

exif-camera-make = Kamerahersteller
exif-camera-model = Kameramodell
exif-lens = Objektiv
exif-exposure = Belichtungszeit
exif-aperture = Blende
exif-iso = ISO
exif-focal-length = Brennweite
exif-taken = Aufgenommen
exif-location = Aufnahmeort

favorite-add = Zu Favoriten hinzufügen (S)
favorite-remove = Aus Favoriten entfernen (S)

## Notifications

copied-image = Bild kopiert
copied-file = Datei kopiert
copied-path = Pfad kopiert
copied-filename = Dateiname kopiert
still-loading = Das Bild wird noch geladen
moved-to-bin = In den Papierkorb verschoben
thumb-store-cleared = Cache für Miniaturansichten geleert
thumb-gallery-store-cleared = Cache für Miniaturansichten und Galerie geleert
associations-added = Fertig. Um scryglass als Standard festzulegen, wähle es unter Windows-Einstellungen > Standard-Apps aus.
associations-removed = scryglass wird nicht mehr im Menü „Öffnen mit“ angezeigt.
archive-read-only = Dateien in Archiven können nicht geändert werden
favorite-archive = Bilder in Archiven können nicht zu den Favoriten hinzugefügt werden
favorite-added = Zu Favoriten hinzugefügt
favorite-removed = Aus Favoriten entfernt
favorites-empty = Noch keine Favoriten. Mit S wird das aktuelle Bild hinzugefügt.
favorites-missing = Keiner deiner Favoriten wurde gefunden
read-only-on = Der Schreibschutz ist aktiviert
too-large-to-rotate = Dieses Bild ist zu groß zum Drehen.
animation-too-large = Die Animation ist zu groß für die Anzeige ({ $width }x{ $height })

config-unparsable = config.toml konnte nicht gelesen werden. Es gelten die Standardeinstellungen. Deine Datei wurde als config.toml.bak aufbewahrt.
config-invalid = config.toml enthält einen Syntaxfehler. Die aktuellen Einstellungen bleiben erhalten.
config-no-location = Es ist kein Speicherort für die Konfiguration verfügbar.
data-folder-read-only = Der Ordner „data“ neben scryglass ist schreibgeschützt. Stattdessen wird der Konfigurationsordner des Systems verwendet.

## Errors

failed-copy = Kopieren fehlgeschlagen: { $reason }
failed-delete = Löschen fehlgeschlagen: { $reason }
failed-rename = Umbenennen fehlgeschlagen: { $reason }
failed-open = Öffnen fehlgeschlagen: { $reason }
failed-open-archive = Archiv konnte nicht geöffnet werden: { $reason }
failed-play = Video konnte nicht abgespielt werden: { $reason }
failed-update = Aktualisierung fehlgeschlagen: { $reason }
favorites-unreadable = Favoriten konnten nicht gelesen werden: { $reason }
favorites-unsaved = Favoriten konnten nicht gespeichert werden: { $reason }

error-no-pixels = keine Pixeldaten verfügbar
error-pixel-size = die Pixeldaten passen nicht zur Bildgröße
error-name-empty = Der Name darf nicht leer sein
error-name-invalid = Der Name enthält ungültige Zeichen
error-name-extension = Der Name muss eine unterstützte Bilddateiendung behalten
error-name-taken = Eine Datei mit diesem Namen ist bereits vorhanden
error-explorer-busy = eine frühere Anfrage wartet noch auf den Datei-Explorer
error-no-such-path = { $path }: Datei oder Ordner nicht gefunden
error-unsupported-type = nicht unterstützter Dateityp
error-unsupported-extension = nicht unterstützter Dateityp (.{ $extension })
error-empty-archive = { $archive }: Das Archiv enthält keine unterstützten Bilder
error-not-an-archive = kein unterstütztes Archiv
error-empty-folder = der Ordner enthält keine unterstützten Bilder
error-start-missing = die zu öffnende Datei wurde im Ordner nicht gefunden
error-scan = E/A-Fehler beim Durchsuchen des Ordners: { $reason }
error-load-cancelled = Laden abgebrochen
error-unsupported-format = nicht unterstütztes Format
error-read = Datei konnte nicht gelesen werden: { $reason }
error-decode = Bild konnte nicht decodiert werden: { $reason }
