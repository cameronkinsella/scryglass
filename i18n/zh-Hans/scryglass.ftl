# Comments that explain each message are in ../en/scryglass.ftl.

## Toolbar menus

menu-file = 文件
menu-zoom = 缩放
menu-sort = 排序
menu-layout = 布局

file-open = 打开…
file-close = 关闭
file-settings = 设置…
file-quit = 退出

zoom-auto = 自动
zoom-lock-ratio = 锁定缩放比例
zoom-to-width = 适合宽度
zoom-to-height = 适合高度
zoom-to-fit = 适合窗口
zoom-to-fill = 填满窗口
zoom-nearest-neighbor = 最近邻缩放

sort-name = 名称
sort-date-modified = 修改日期
sort-size = 大小
sort-descending = 降序
sort-explorer = 使用文件资源管理器的排序

layout-filmstrip = 缩略图栏
layout-slider = 滑块
layout-footer = 状态栏
layout-gallery-button = 图库按钮
layout-favorites-button = 收藏按钮
layout-info-panel = 信息面板
layout-folder-button = 文件夹按钮
layout-checkerboard = 棋盘格背景
layout-light-theme = 浅色主题
gallery-tip = 图库 (G)

favorites-tip = 收藏 (Shift+S)

## Folder panel

folder-panel-tip = 浏览文件夹 (B)
folder-panel-favorites = 收藏
folder-panel-filter = 输入以筛选
folder-panel-count = { $shown } / { $total }
folder-panel-open = 打开
folder-panel-open-tip = 打开此文件夹 (Ctrl+Enter)
folder-panel-open-empty = 此文件夹中没有图像或视频
folder-panel-open-already = 此文件夹已打开
folder-panel-open-loading = 此文件夹仍在加载
folder-panel-open-never = 无法打开
folder-panel-open-now = 已打开
folder-panel-no-matches = 没有匹配项
folder-panel-empty = 这里没有文件夹或压缩文件
folder-panel-unreadable = 无法读取文件夹：{ $reason }
folder-panel-drives = 驱动器
folder-panel-connecting = 正在连接到 { $server }…
folder-panel-unreachable = 无法连接到 { $server }：{ $reason }
folder-panel-key-select = ↑ ↓ 选择
folder-panel-key-inside = → 查看内容
folder-panel-key-up = ← 上一级
folder-panel-key-open = Enter 打开
folder-panel-key-close = Esc 关闭

## Right-click menu

context-toolbar = 工具栏
context-copy-image = 复制图像
context-copy-file = 复制文件
context-copy-path = 复制文件路径
context-copy-filename = 复制文件名
context-new-window = 在新窗口中打开
context-open-folder = 打开文件夹
context-open-location = 打开图像所在位置
context-properties = 图像属性
context-rename = 重命名
context-delete = 删除

## Dialogs

dialog-cancel = 取消
delete-title = 移到回收站？
delete-confirm = 删除
rename-title = 重命名
rename-confirm = 重命名
rename-placeholder = 文件名
rename-mismatch = 将保存为 .{ $extension }，但内容是 { $format }。

filter-images = 图像
filter-archives = 压缩文件

## Settings

settings-title = 设置
settings-language = 语言
language-system = 系统默认
settings-read-only = 只读模式（不能删除或重命名）
settings-confirm-delete = 删除前确认
settings-mouse-nav = 点击图像边缘切换图像
settings-prefetch-depth = 预加载数量
settings-disk-thumbs = 保存缩略图
settings-thumb-store = 缩略图缓存：{ $size }
settings-thumb-gallery-store = 缩略图和图库缓存：{ $size }
settings-thumb-store-clear = 清除
settings-hardware-decode = 硬件视频解码
settings-associations-on = scryglass 已在图像的“打开方式”菜单中
settings-associations-off = 打开图像时提供 scryglass 选项
settings-associations-remove = 移除
settings-associations-add = 设置
settings-advanced = 高级设置

update-check = 检查更新
update-checking = 正在检查…
update-current = 已是最新版本
update-available = v{ $version } 可用
update-failed = 无法检查更新

## Keyboard shortcut help

help-title = 键盘快捷键
help-general = 常规
help-video = 视频

key-ctrl = Ctrl
key-shift = Shift
key-arrows = ← → 或 A D
key-home-end = Home / End
key-scroll = 滚轮或 + −
key-double-click = 双击
key-drag = 拖动
key-fullscreen = F 或 F11
key-delete = Delete
key-right-click = 右键单击
key-click = 单击
key-middle-click = 中键单击
key-esc = Esc
key-enter = Enter
key-space = 空格
key-up-down = ↑ / ↓

help-navigate = 上一张 / 下一张图像（按住可连续切换）
help-first-last = 第一张 / 最后一张图像
help-zoom = 缩放（以光标 / 中心为基准）
help-reset-zoom = 重置缩放
help-zoom-100 = 缩放到 100%
help-pan = 放大后平移
help-fullscreen = 全屏
help-gallery = 图库
help-gallery-keys = 图库：选择并打开照片
help-info = 信息面板
help-toolbar = 工具栏
help-copy-image = 复制图像
help-copy-path = 复制文件路径
help-open = 打开文件
help-open-new-window = 在新窗口中打开
help-rotate = 旋转视图
help-delete = 移到回收站
help-rename = 重命名
help-favorite = 添加到收藏 / 取消收藏
help-favorites = 打开 / 退出收藏
help-favorite-folder = 打开收藏图像所在的文件夹
help-folder-panel = 浏览文件夹
help-context-menu = 右键菜单
help-new-window = 在新窗口中打开缩略图或照片
help-help = 显示此帮助
help-escape = 关闭帮助 / 退出全屏 / 关闭菜单 / 关闭图库
help-play-pause = 播放 / 暂停
help-volume = 音量
help-mute = 静音
help-seek = 后退 / 前进 10 秒
help-step = 下一帧 / 上一帧

## Image area, footer, and info panel

drop-prompt = 将图像拖放到此处开始
dimensions = { $width } × { $height } 像素

decimal-separator = .
size-gb = { $size } GB
size-mb = { $size } MB
size-kb = { $size } KB
size-bytes = { $size } B

group-separator = ,
items =
    { $count ->
       *[other] { $number } 个项目
    }

info-dimensions = 尺寸
info-file-size = 文件大小
info-position = 位置
info-no-metadata = 没有相机元数据

exif-camera-make = 相机制造商
exif-camera-model = 相机型号
exif-lens = 镜头
exif-exposure = 曝光时间
exif-aperture = 光圈
exif-iso = ISO
exif-focal-length = 焦距
exif-taken = 拍摄时间
exif-location = 拍摄地点

favorite-add = 添加到收藏 (S)
favorite-remove = 取消收藏 (S)

## Notifications

copied-image = 已复制图像
copied-file = 已复制文件
copied-path = 已复制路径
copied-filename = 已复制文件名
still-loading = 图像仍在加载
moved-to-bin = 已移到回收站
thumb-store-cleared = 已清除缩略图缓存
thumb-gallery-store-cleared = 已清除缩略图和图库缓存
associations-added = 完成。要将 scryglass 设为默认应用，请在 Windows 设置 > 默认应用中选择它。
associations-removed = scryglass 不再出现在“打开方式”菜单中。
archive-read-only = 无法修改压缩文件中的内容
favorite-archive = 无法收藏压缩文件中的图像
favorite-added = 已添加到收藏
favorite-removed = 已取消收藏
favorites-empty = 还没有收藏。按 S 可收藏当前图像。
favorites-missing = 找不到任何收藏的图像
read-only-on = 只读模式已开启
too-large-to-rotate = 此图像太大，无法旋转。
animation-too-large = 动画太大，无法显示（{ $width }x{ $height }）

config-unparsable = 无法解析 config.toml，正在使用默认设置。原文件已保存为 config.toml.bak。
config-invalid = config.toml 存在语法错误，将保留当前设置。
config-no-location = 没有可用的配置位置。
data-folder-read-only = scryglass 旁边的 data 文件夹不可写，将改用系统配置位置。

## Errors

failed-copy = 无法复制：{ $reason }
failed-delete = 无法删除：{ $reason }
failed-rename = 无法重命名：{ $reason }
failed-open = 无法打开：{ $reason }
failed-open-archive = 无法打开压缩文件：{ $reason }
failed-play = 无法播放视频：{ $reason }
failed-update = 无法更新：{ $reason }
favorites-unreadable = 无法读取收藏：{ $reason }
favorites-unsaved = 无法保存收藏：{ $reason }

error-no-pixels = 没有可用的像素数据
error-pixel-size = 像素数据与其尺寸不符
error-name-empty = 名称不能为空
error-name-invalid = 名称包含无效字符
error-name-extension = 名称必须保留受支持的图像扩展名
error-name-taken = 已存在同名文件
error-explorer-busy = 之前的请求仍在等待文件资源管理器响应
error-no-such-path = { $path }：没有这个文件或文件夹
error-unsupported-type = 不支持的文件类型
error-unsupported-extension = 不支持的文件类型（.{ $extension }）
error-empty-archive = { $archive }：压缩文件中没有受支持的图像
error-not-an-archive = 不是受支持的压缩文件
error-empty-folder = 文件夹中没有受支持的图像
error-start-missing = 在文件夹列表中找不到要打开的文件
error-scan = 扫描文件夹时发生 I/O 错误：{ $reason }
error-load-cancelled = 加载已取消
error-unsupported-format = 不支持的格式
error-read = 无法读取文件：{ $reason }
error-decode = 无法解码图像：{ $reason }
