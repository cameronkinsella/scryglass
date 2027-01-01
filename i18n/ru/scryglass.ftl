# Comments that explain each message are in ../en/scryglass.ftl.

## Toolbar menus

menu-file = Файл
menu-zoom = Масштаб
menu-sort = Сортировка
menu-layout = Вид

file-open = Открыть…
file-close = Закрыть
file-settings = Параметры…
file-quit = Выход

zoom-auto = Автоматически
zoom-lock-ratio = Сохранять масштаб
zoom-to-width = По ширине
zoom-to-height = По высоте
zoom-to-fit = По размеру окна
zoom-to-fill = Заполнить окно
zoom-nearest-neighbor = Увеличение без сглаживания

sort-name = Имя
sort-date-modified = Дата изменения
sort-size = Размер
sort-descending = По убыванию
sort-explorer = Порядок сортировки из Проводника

layout-filmstrip = Лента миниатюр
layout-slider = Ползунок
layout-footer = Строка состояния
layout-gallery-button = Кнопка галереи
layout-favorites-button = Кнопка избранного
layout-info-panel = Панель сведений
layout-folder-button = Кнопка папки
layout-checkerboard = Шахматный фон
layout-light-theme = Светлая тема
gallery-tip = Галерея (G)

favorites-tip = Избранное (Shift+S)

## Folder panel

folder-panel-tip = Обзор папок (B)
folder-panel-favorites = Избранное
folder-panel-filter = Введите текст для поиска
folder-panel-count = { $shown } из { $total }
folder-panel-open = Открыть
folder-panel-open-tip = Открыть эту папку (Ctrl+Enter)
folder-panel-open-empty = В этой папке нет изображений и видео
folder-panel-open-already = Эта папка уже открыта
folder-panel-open-loading = Эта папка ещё загружается
folder-panel-open-never = Невозможно открыть
folder-panel-open-now = открыто
folder-panel-no-matches = Ничего не найдено
folder-panel-empty = Здесь нет папок и архивов
folder-panel-unreadable = Не удалось прочитать папку: { $reason }
folder-panel-drives = Диски
folder-panel-connecting = Подключение к { $server }…
folder-panel-unreachable = Не удалось подключиться к { $server }: { $reason }
folder-panel-key-select = ↑ ↓ выбор
folder-panel-key-inside = → внутрь
folder-panel-key-up = ← вверх
folder-panel-key-open = Enter открыть
folder-panel-key-close = Esc закрыть

## Right-click menu

context-toolbar = Панель инструментов
context-copy-image = Копировать изображение
context-copy-file = Копировать файл
context-copy-path = Копировать путь к файлу
context-copy-filename = Копировать имя файла
context-new-window = Открыть в новом окне
context-open-folder = Открыть папку
context-open-location = Открыть расположение изображения
context-properties = Свойства изображения
context-rename = Переименовать
context-delete = Удалить

## Dialogs

dialog-cancel = Отмена
delete-title = Переместить в Корзину?
delete-confirm = Удалить
rename-title = Переименование
rename-confirm = Переименовать
rename-placeholder = Имя файла
rename-mismatch = Файл будет сохранён как .{ $extension }, но его содержимое имеет формат { $format }.

filter-images = Изображения
filter-archives = Архивы

## Settings

settings-title = Параметры
settings-language = Язык
language-system = Как в системе
settings-read-only = Только чтение (без удаления и переименования)
settings-confirm-delete = Подтверждать удаление
settings-mouse-nav = Переход щелчком по краю изображения
settings-prefetch-depth = Загружать заранее
settings-disk-thumbs = Сохранять миниатюры
settings-thumb-store = Кэш миниатюр: { $size }
settings-thumb-gallery-store = Кэш миниатюр и галереи: { $size }
settings-thumb-store-clear = Очистить
settings-hardware-decode = Аппаратное декодирование видео
settings-associations-on = scryglass есть в меню «Открыть с помощью»
settings-associations-off = Предлагать scryglass при открытии изображений
settings-associations-remove = Убрать
settings-associations-add = Настроить
settings-advanced = Дополнительные параметры

update-check = Проверить обновления
update-checking = Проверка…
update-current = Установлена последняя версия
update-available = Доступна версия v{ $version }
update-failed = Не удалось проверить

## Keyboard shortcut help

help-title = Сочетания клавиш
help-general = Общие
help-video = Видео

key-ctrl = Ctrl
key-shift = Shift
key-arrows = ← → или A D
key-home-end = Home / End
key-scroll = Колёсико или + −
key-double-click = Двойной щелчок
key-drag = Перетаскивание
key-fullscreen = F или F11
key-delete = Delete
key-right-click = Правый щелчок
key-click = Щелчок
key-middle-click = Средний щелчок
key-esc = Esc
key-enter = Enter
key-space = Пробел
key-up-down = ↑ / ↓

help-navigate = Предыдущее / следующее изображение (удерживайте для прокрутки)
help-first-last = Первое / последнее изображение
help-zoom = Масштаб (относительно курсора / центра)
help-reset-zoom = Сбросить масштаб
help-zoom-100 = Масштаб 100 %
help-pan = Перемещение увеличенного изображения
help-fullscreen = Полный экран
help-gallery = Галерея
help-gallery-keys = Галерея: выбрать и открыть фото
help-info = Панель сведений
help-toolbar = Панель инструментов
help-copy-image = Копировать изображение
help-copy-path = Копировать путь к файлу
help-open = Открыть файл
help-open-new-window = Открыть в новом окне
help-rotate = Повернуть изображение на экране
help-delete = Переместить в Корзину
help-rename = Переименовать
help-favorite = Добавить в избранное / убрать
help-favorites = Открыть / закрыть избранное
help-favorite-folder = Открыть папку избранного изображения
help-folder-panel = Обзор папок
help-context-menu = Контекстное меню
help-new-window = Открыть миниатюру или фото в новом окне
help-help = Эта справка
help-escape = Закрыть справку / выйти из полного экрана / закрыть меню / закрыть галерею
help-play-pause = Воспроизведение / пауза
help-volume = Громкость
help-mute = Отключить звук
help-seek = Назад / вперёд на 10 с
help-step = Следующий / предыдущий кадр

## Image area, footer, and info panel

drop-prompt = Перетащите сюда изображение, чтобы начать
dimensions = { $width } × { $height } пикс.

decimal-separator = ,
size-gb = { $size } ГБ
size-mb = { $size } МБ
size-kb = { $size } КБ
size-bytes = { $size } Б

group-separator = { "\u00A0" }
items =
    { $count ->
        [one] { $number } элемент
        [few] { $number } элемента
       *[many] { $number } элементов
    }

info-dimensions = Размеры
info-file-size = Размер файла
info-position = Номер в папке
info-no-metadata = Нет метаданных камеры

exif-camera-make = Производитель камеры
exif-camera-model = Модель камеры
exif-lens = Объектив
exif-exposure = Выдержка
exif-aperture = Диафрагма
exif-iso = ISO
exif-focal-length = Фокусное расстояние
exif-taken = Дата съёмки
exif-location = Место съёмки

favorite-add = Добавить в избранное (S)
favorite-remove = Убрать из избранного (S)

## Notifications

copied-image = Изображение скопировано
copied-file = Файл скопирован
copied-path = Путь скопирован
copied-filename = Имя файла скопировано
still-loading = Изображение ещё загружается
moved-to-bin = Перемещено в Корзину
thumb-store-cleared = Кэш миниатюр очищен
thumb-gallery-store-cleared = Кэш миниатюр и галереи очищен
associations-added = Готово. Чтобы использовать scryglass по умолчанию, выберите его в разделе Параметры Windows > Приложения по умолчанию.
associations-removed = scryglass больше не отображается в меню «Открыть с помощью».
archive-read-only = Файлы внутри архивов нельзя изменять
favorite-archive = Изображения из архивов нельзя добавить в избранное
favorite-added = Добавлено в избранное
favorite-removed = Убрано из избранного
favorites-empty = В избранном пока ничего нет. Нажмите S, чтобы добавить изображение.
favorites-missing = Не удалось найти ни одного избранного изображения
read-only-on = Включён режим только для чтения
too-large-to-rotate = Это изображение слишком велико для поворота.
animation-too-large = Анимация слишком велика для показа ({ $width }x{ $height })

config-unparsable = Не удалось прочитать config.toml. Используются параметры по умолчанию. Ваш файл сохранён как config.toml.bak.
config-invalid = В config.toml есть синтаксическая ошибка. Текущие параметры сохранены.
config-no-location = Нет доступного места для хранения параметров.
data-folder-read-only = Папка data рядом с scryglass недоступна для записи. Вместо неё используется системная папка параметров.

## Errors

failed-copy = Не удалось скопировать: { $reason }
failed-delete = Не удалось удалить: { $reason }
failed-rename = Не удалось переименовать: { $reason }
failed-open = Не удалось открыть: { $reason }
failed-open-archive = Не удалось открыть архив: { $reason }
failed-play = Не удалось воспроизвести видео: { $reason }
failed-update = Не удалось обновить: { $reason }
favorites-unreadable = Не удалось прочитать избранное: { $reason }
favorites-unsaved = Не удалось сохранить избранное: { $reason }

error-no-pixels = нет данных пикселей
error-pixel-size = данные пикселей не соответствуют размеру
error-name-empty = Имя не может быть пустым
error-name-invalid = Имя содержит недопустимые символы
error-name-extension = У имени должно остаться поддерживаемое расширение изображения
error-name-taken = Файл с таким именем уже существует
error-explorer-busy = предыдущий запрос всё ещё ожидает ответа Проводника
error-no-such-path = { $path }: нет такого файла или папки
error-unsupported-type = неподдерживаемый тип файла
error-unsupported-extension = неподдерживаемый тип файла (.{ $extension })
error-empty-archive = { $archive }: в архиве нет поддерживаемых изображений
error-not-an-archive = неподдерживаемый архив
error-empty-folder = в папке нет поддерживаемых изображений
error-start-missing = файл не найден в списке папки
error-scan = ошибка ввода-вывода при чтении папки: { $reason }
error-load-cancelled = загрузка отменена
error-unsupported-format = неподдерживаемый формат
error-read = не удалось прочитать файл: { $reason }
error-decode = не удалось декодировать изображение: { $reason }
