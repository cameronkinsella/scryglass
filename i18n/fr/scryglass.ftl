# Comments that explain each message are in ../en/scryglass.ftl.

## Toolbar menus

menu-file = Fichier
menu-zoom = Zoom
menu-sort = Trier
menu-layout = Affichage

file-open = Ouvrir…
file-close = Fermer
file-settings = Paramètres…
file-quit = Quitter

zoom-auto = Automatique
zoom-lock-ratio = Conserver le niveau de zoom
zoom-to-width = Ajuster à la largeur
zoom-to-height = Ajuster à la hauteur
zoom-to-fit = Ajuster à la fenêtre
zoom-to-fill = Remplir la fenêtre
zoom-nearest-neighbor = Zoom au plus proche voisin

sort-name = Nom
sort-date-modified = Date de modification
sort-size = Taille
sort-descending = Décroissant
sort-explorer = Ordre de l’Explorateur de fichiers

layout-filmstrip = Bande de miniatures
layout-slider = Curseur
layout-footer = Barre d’état
layout-gallery-button = Bouton de la galerie
layout-favorites-button = Bouton des favoris
layout-info-panel = Panneau d’informations
layout-folder-button = Bouton du dossier
layout-checkerboard = Damier
layout-light-theme = Thème clair
gallery-tip = Galerie (G)

favorites-tip = Favoris (Maj+S)

## Folder panel

folder-panel-tip = Parcourir les dossiers (B)
folder-panel-favorites = Favoris
folder-panel-filter = Saisir pour filtrer
folder-panel-count = { $shown } sur { $total }
folder-panel-open = Ouvrir
folder-panel-open-tip = Ouvrir ce dossier (Ctrl+Entrée)
folder-panel-open-empty = Aucune image ni vidéo dans ce dossier
folder-panel-open-already = Ce dossier est déjà ouvert
folder-panel-open-loading = Ce dossier est en cours de chargement
folder-panel-open-never = Impossible à ouvrir
folder-panel-open-now = ouvert
folder-panel-no-matches = Aucun résultat
folder-panel-empty = Aucun dossier ni archive ici
folder-panel-unreadable = Impossible de lire ce dossier : { $reason }
folder-panel-drives = Lecteurs
folder-panel-connecting = Connexion à { $server }…
folder-panel-unreachable = Impossible de se connecter à { $server } : { $reason }
folder-panel-key-select = ↑ ↓ choisir
folder-panel-key-inside = → voir dedans
folder-panel-key-up = ← remonter
folder-panel-key-open = Entrée ouvrir
folder-panel-key-close = Échap fermer

## Right-click menu

context-toolbar = Barre d’outils
context-copy-image = Copier l’image
context-copy-file = Copier le fichier
context-copy-path = Copier le chemin du fichier
context-copy-filename = Copier le nom du fichier
context-new-window = Ouvrir dans une nouvelle fenêtre
context-open-folder = Ouvrir le dossier
context-open-location = Ouvrir l’emplacement de l’image
context-properties = Propriétés de l’image
context-rename = Renommer
context-delete = Supprimer

## Dialogs

dialog-cancel = Annuler
delete-title = Déplacer vers la Corbeille ?
delete-confirm = Supprimer
rename-title = Renommer
rename-confirm = Renommer
rename-placeholder = Nom du fichier
rename-mismatch = Enregistrement en .{ $extension }, mais le contenu est au format { $format }.

filter-images = Images
filter-archives = Archives

## Settings

settings-title = Paramètres
settings-language = Langue
language-system = Langue du système
settings-read-only = Lecture seule (ni suppression ni renommage)
settings-confirm-delete = Confirmer avant de supprimer
settings-mouse-nav = Naviguer en cliquant sur les bords de l’image
settings-prefetch-depth = Images préchargées
settings-disk-thumbs = Conserver les miniatures
settings-thumb-store = Cache des miniatures : { $size }
settings-thumb-gallery-store = Cache des miniatures et de la galerie : { $size }
settings-thumb-store-clear = Effacer
settings-hardware-decode = Décodage vidéo matériel
settings-associations-on = scryglass figure dans le menu « Ouvrir avec » des images
settings-associations-off = Proposer scryglass à l’ouverture des images
settings-associations-remove = Retirer
settings-associations-add = Configurer
settings-advanced = Paramètres avancés

update-check = Rechercher des mises à jour
update-checking = Recherche…
update-current = À jour
update-available = v{ $version } disponible
update-failed = Échec de la recherche

## Keyboard shortcut help

help-title = Raccourcis clavier
help-general = Général
help-video = Vidéo

key-ctrl = Ctrl
key-shift = Maj
key-arrows = ← → ou A D
key-home-end = Origine / Fin
key-scroll = Molette ou + −
key-double-click = Double-clic
key-drag = Glisser
key-fullscreen = F ou F11
key-delete = Suppr
key-right-click = Clic droit
key-click = Clic
key-middle-click = Clic du milieu
key-esc = Échap
key-enter = Entrée
key-space = Espace
key-up-down = ↑ / ↓

help-navigate = Image précédente / suivante (maintenir pour défiler)
help-first-last = Première / dernière image
help-zoom = Zoomer (vers le pointeur / le centre)
help-reset-zoom = Réinitialiser le zoom
help-zoom-100 = Zoom à 100 %
help-pan = Déplacer l’image agrandie
help-fullscreen = Plein écran
help-gallery = Galerie
help-gallery-keys = Galerie : choisir et ouvrir une photo
help-info = Panneau d’informations
help-toolbar = Barre d’outils
help-copy-image = Copier l’image
help-copy-path = Copier le chemin du fichier
help-open = Ouvrir un fichier
help-open-new-window = Ouvrir dans une nouvelle fenêtre
help-rotate = Faire pivoter l’affichage
help-delete = Déplacer vers la Corbeille
help-rename = Renommer
help-favorite = Ajouter aux favoris / retirer
help-favorites = Ouvrir / quitter les favoris
help-favorite-folder = Ouvrir le dossier d’un favori
help-folder-panel = Parcourir les dossiers
help-context-menu = Menu contextuel
help-new-window = Ouvrir la miniature ou la photo dans une nouvelle fenêtre
help-help = Cette aide
help-escape = Fermer l’aide / quitter le plein écran / fermer les menus / fermer la galerie
help-play-pause = Lecture / pause
help-volume = Volume
help-mute = Couper le son
help-seek = Reculer / avancer de 10 s
help-step = Trame suivante / précédente

## Image area, footer, and info panel

drop-prompt = Déposez une image ici pour commencer
dimensions = { $width } × { $height } pixels

decimal-separator = ,
size-gb = { $size } Go
size-mb = { $size } Mo
size-kb = { $size } Ko
size-bytes = { $size } o

group-separator = { "\u202F" }
items =
    { $count ->
        [one] { $number } élément
       *[other] { $number } éléments
    }

info-dimensions = Dimensions
info-file-size = Taille du fichier
info-position = Position
info-no-metadata = Aucune métadonnée d’appareil photo

exif-camera-make = Marque de l’appareil
exif-camera-model = Modèle de l’appareil
exif-lens = Objectif
exif-exposure = Temps d’exposition
exif-aperture = Ouverture
exif-iso = ISO
exif-focal-length = Distance focale
exif-taken = Prise de vue
exif-location = Lieu

favorite-add = Ajouter aux favoris (S)
favorite-remove = Retirer des favoris (S)

## Notifications

copied-image = Image copiée
copied-file = Fichier copié
copied-path = Chemin copié
copied-filename = Nom du fichier copié
still-loading = L’image est en cours de chargement
moved-to-bin = Déplacé vers la Corbeille
thumb-store-cleared = Cache des miniatures effacé
thumb-gallery-store-cleared = Cache des miniatures et de la galerie effacé
associations-added = Terminé. Pour utiliser scryglass par défaut, choisissez-le dans Paramètres Windows > Applications par défaut.
associations-removed = scryglass n’apparaît plus dans le menu « Ouvrir avec ».
archive-read-only = Le contenu des archives ne peut pas être modifié
favorite-archive = Les images des archives ne peuvent pas être ajoutées aux favoris
favorite-added = Ajouté aux favoris
favorite-removed = Retiré des favoris
favorites-empty = Aucun favori pour l’instant. Appuyez sur S pour ajouter l’image affichée.
favorites-missing = Aucun de vos favoris n’a été trouvé
read-only-on = Le mode lecture seule est activé
too-large-to-rotate = Cette image est trop grande pour être pivotée.
animation-too-large = L’animation est trop grande pour être affichée ({ $width }x{ $height })

config-unparsable = Impossible de lire config.toml. Les paramètres par défaut sont utilisés. Votre fichier a été conservé sous le nom config.toml.bak.
config-invalid = config.toml contient une erreur de syntaxe. Les paramètres actuels sont conservés.
config-no-location = Aucun emplacement de configuration n’est disponible.
data-folder-read-only = Le dossier data à côté de scryglass n’est pas accessible en écriture. L’emplacement de configuration du système est utilisé à la place.

## Errors

failed-copy = Impossible de copier : { $reason }
failed-delete = Impossible de supprimer : { $reason }
failed-rename = Impossible de renommer : { $reason }
failed-open = Impossible d’ouvrir : { $reason }
failed-open-archive = Impossible d’ouvrir l’archive : { $reason }
failed-play = Impossible de lire la vidéo : { $reason }
failed-update = Impossible de mettre à jour : { $reason }
favorites-unreadable = Impossible de lire les favoris : { $reason }
favorites-unsaved = Impossible d’enregistrer les favoris : { $reason }

error-no-pixels = aucune donnée de pixels disponible
error-pixel-size = les données de pixels ne correspondent pas à la taille
error-name-empty = Le nom ne peut pas être vide
error-name-invalid = Le nom contient des caractères non valides
error-name-extension = Le nom doit garder une extension d’image prise en charge
error-name-taken = Un fichier portant ce nom existe déjà
error-explorer-busy = une demande précédente attend encore l’Explorateur de fichiers
error-no-such-path = { $path } : fichier ou dossier introuvable
error-unsupported-type = type de fichier non pris en charge
error-unsupported-extension = type de fichier non pris en charge (.{ $extension })
error-empty-archive = { $archive } : l’archive ne contient aucune image prise en charge
error-not-an-archive = ce n’est pas une archive prise en charge
error-empty-folder = le dossier ne contient aucune image prise en charge
error-start-missing = fichier à ouvrir introuvable dans le dossier
error-scan = erreur d’E/S lors de l’analyse du dossier : { $reason }
error-load-cancelled = chargement annulé
error-unsupported-format = format non pris en charge
error-read = impossible de lire le fichier : { $reason }
error-decode = impossible de décoder l’image : { $reason }
