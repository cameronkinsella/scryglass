# Comments that explain each message are in ../en/scryglass.ftl.

## Toolbar menus

menu-file = 파일
menu-zoom = 확대/축소
menu-sort = 정렬
menu-layout = 레이아웃

file-open = 열기…
file-close = 닫기
file-settings = 설정…
file-quit = 끝내기

zoom-auto = 자동
zoom-lock-ratio = 배율 고정
zoom-to-width = 너비에 맞춤
zoom-to-height = 높이에 맞춤
zoom-to-fit = 창에 맞춤
zoom-to-fill = 창 채우기
zoom-nearest-neighbor = 최근접 이웃 확대

sort-name = 이름
sort-date-modified = 수정한 날짜
sort-size = 크기
sort-descending = 내림차순
sort-explorer = 파일 탐색기 정렬 순서 사용

layout-filmstrip = 축소판 목록
layout-slider = 슬라이더
layout-footer = 상태 표시줄
layout-gallery-button = 갤러리 단추
layout-favorites-button = 즐겨찾기 단추
layout-info-panel = 정보 패널
layout-folder-button = 폴더 단추
layout-checkerboard = 바둑판 무늬 배경
layout-light-theme = 밝은 테마
gallery-tip = 갤러리 (G)

favorites-tip = 즐겨찾기(Shift+S)

## Folder panel

folder-panel-tip = 폴더 찾아보기 (B)
folder-panel-favorites = 즐겨찾기
folder-panel-filter = 입력하여 필터링
folder-panel-count = { $total }개 중 { $shown }개
folder-panel-open = 열기
folder-panel-open-tip = 이 폴더 열기 (Ctrl+Enter)
folder-panel-open-empty = 이 폴더에 이미지나 동영상이 없습니다
folder-panel-open-already = 이미 열려 있는 폴더입니다
folder-panel-open-loading = 이 폴더를 아직 불러오는 중입니다
folder-panel-open-never = 열 수 없습니다
folder-panel-open-now = 열려 있음
folder-panel-no-matches = 일치하는 항목 없음
folder-panel-empty = 폴더나 압축 파일이 없습니다
folder-panel-unreadable = 폴더를 읽을 수 없습니다: { $reason }
folder-panel-drives = 드라이브
folder-panel-connecting = { $server }에 연결하는 중…
folder-panel-unreachable = { $server }에 연결할 수 없습니다: { $reason }
folder-panel-key-select = ↑ ↓ 선택
folder-panel-key-inside = → 안 보기
folder-panel-key-up = ← 위로
folder-panel-key-open = Enter 열기
folder-panel-key-close = Esc 닫기

## Right-click menu

context-toolbar = 도구 모음
context-copy-image = 이미지 복사
context-copy-file = 파일 복사
context-copy-path = 파일 경로 복사
context-copy-filename = 파일 이름 복사
context-new-window = 새 창에서 열기
context-open-folder = 폴더 열기
context-open-location = 이미지 위치 열기
context-properties = 이미지 속성
context-rename = 이름 바꾸기
context-delete = 삭제

## Dialogs

dialog-cancel = 취소
delete-title = 휴지통으로 이동할까요?
delete-confirm = 삭제
rename-title = 이름 바꾸기
rename-confirm = 이름 바꾸기
rename-placeholder = 파일 이름
rename-mismatch = .{ $extension } 파일로 저장하지만 실제 형식은 { $format }입니다.

filter-images = 이미지
filter-archives = 압축 파일

## Settings

settings-title = 설정
settings-language = 언어
language-system = 시스템 기본값
settings-read-only = 읽기 전용 모드(삭제 및 이름 바꾸기 안 함)
settings-confirm-delete = 삭제하기 전에 확인
settings-mouse-nav = 이미지 가장자리를 클릭하여 이동
settings-prefetch-depth = 미리 불러올 이미지 수
settings-disk-thumbs = 축소판 저장
settings-thumb-store = 축소판 캐시: { $size }
settings-thumb-gallery-store = 축소판 및 갤러리 캐시: { $size }
settings-thumb-store-clear = 지우기
settings-hardware-decode = 하드웨어 비디오 디코딩
settings-associations-on = 이미지의 연결 프로그램 메뉴에 scryglass가 있음
settings-associations-off = 이미지를 열 때 scryglass 표시
settings-associations-remove = 제거
settings-associations-add = 설정
settings-advanced = 고급 설정

update-check = 업데이트 확인
update-checking = 확인 중…
update-current = 최신 버전입니다
update-available = v{ $version } 사용 가능
update-failed = 업데이트를 확인할 수 없습니다

## Keyboard shortcut help

help-title = 바로 가기 키
help-general = 일반
help-video = 비디오

key-ctrl = Ctrl
key-shift = Shift
key-arrows = ← → 또는 A D
key-home-end = Home / End
key-scroll = 스크롤 또는 + −
key-double-click = 두 번 클릭
key-drag = 끌기
key-fullscreen = F 또는 F11
key-delete = Delete
key-right-click = 마우스 오른쪽 클릭
key-click = 클릭
key-middle-click = 마우스 가운데 클릭
key-esc = Esc
key-enter = Enter
key-space = 스페이스바
key-up-down = ↑ / ↓

help-navigate = 이전 / 다음 이미지(길게 눌러 계속 이동)
help-first-last = 첫 / 마지막 이미지
help-zoom = 확대/축소(커서 / 가운데 기준)
help-reset-zoom = 확대/축소 초기화
help-zoom-100 = 100%로 보기
help-pan = 확대한 상태에서 이동
help-fullscreen = 전체 화면
help-gallery = 갤러리
help-gallery-keys = 갤러리: 사진 선택 및 열기
help-info = 정보 패널
help-toolbar = 도구 모음
help-copy-image = 이미지 복사
help-copy-path = 파일 경로 복사
help-open = 파일 열기
help-open-new-window = 새 창에서 열기
help-rotate = 보기 회전
help-delete = 휴지통으로 이동
help-rename = 이름 바꾸기
help-favorite = 즐겨찾기에 추가 / 제거
help-favorites = 즐겨찾기 열기 / 닫기
help-favorite-folder = 즐겨찾기 이미지의 폴더 열기
help-folder-panel = 폴더 찾아보기
help-context-menu = 상황에 맞는 메뉴
help-new-window = 축소판 또는 사진을 새 창에서 열기
help-help = 이 도움말
help-escape = 도움말 닫기 / 전체 화면 끝내기 / 메뉴 닫기 / 갤러리 닫기
help-play-pause = 재생 / 일시 중지
help-volume = 볼륨
help-mute = 음소거
help-seek = 10초 뒤로 / 앞으로
help-step = 다음 / 이전 프레임

## Image area, footer, and info panel

drop-prompt = 시작하려면 여기에 이미지를 끌어다 놓으세요
dimensions = { $width } × { $height } 픽셀

decimal-separator = .
size-gb = { $size } GB
size-mb = { $size } MB
size-kb = { $size } KB
size-bytes = { $size } B

group-separator = ,
items =
    { $count ->
       *[other] 항목 { $number }개
    }

info-dimensions = 이미지 크기
info-file-size = 파일 크기
info-position = 위치
info-no-metadata = 카메라 메타데이터 없음

exif-camera-make = 카메라 제조업체
exif-camera-model = 카메라 모델
exif-lens = 렌즈
exif-exposure = 노출 시간
exif-aperture = 조리개
exif-iso = ISO
exif-focal-length = 초점 거리
exif-taken = 찍은 날짜
exif-location = 찍은 장소

favorite-add = 즐겨찾기에 추가(S)
favorite-remove = 즐겨찾기에서 제거(S)

## Notifications

copied-image = 이미지를 복사했습니다
copied-file = 파일을 복사했습니다
copied-path = 경로를 복사했습니다
copied-filename = 파일 이름을 복사했습니다
still-loading = 이미지를 아직 불러오는 중입니다
moved-to-bin = 휴지통으로 이동했습니다
thumb-store-cleared = 축소판 캐시를 지웠습니다
thumb-gallery-store-cleared = 축소판 및 갤러리 캐시를 지웠습니다
associations-added = 완료했습니다. scryglass를 기본 앱으로 지정하려면 Windows 설정 > 기본 앱에서 선택하세요.
associations-removed = scryglass가 더 이상 연결 프로그램 메뉴에 나타나지 않습니다.
archive-read-only = 압축 파일 안의 항목은 수정할 수 없습니다
favorite-archive = 압축 파일 안의 이미지는 즐겨찾기에 추가할 수 없습니다
favorite-added = 즐겨찾기에 추가했습니다
favorite-removed = 즐겨찾기에서 제거했습니다
favorites-empty = 아직 즐겨찾기가 없습니다. 이미지에서 S를 눌러 추가하세요.
favorites-missing = 즐겨찾기한 이미지를 찾을 수 없습니다
read-only-on = 읽기 전용 모드가 켜져 있습니다
too-large-to-rotate = 이미지가 너무 커서 회전할 수 없습니다.
animation-too-large = 애니메이션이 너무 커서 표시할 수 없습니다({ $width }x{ $height })

config-unparsable = config.toml을 해석할 수 없어 기본 설정으로 실행합니다. 원본 파일은 config.toml.bak으로 보관했습니다.
config-invalid = config.toml에 구문 오류가 있습니다. 현재 설정을 유지합니다.
config-no-location = 사용할 수 있는 설정 위치가 없습니다.
data-folder-read-only = scryglass 옆의 data 폴더에 쓸 수 없습니다. 대신 시스템 설정 위치를 사용합니다.

## Errors

failed-copy = 복사할 수 없습니다: { $reason }
failed-delete = 삭제할 수 없습니다: { $reason }
failed-rename = 이름을 바꿀 수 없습니다: { $reason }
failed-open = 열 수 없습니다: { $reason }
failed-open-archive = 압축 파일을 열 수 없습니다: { $reason }
failed-play = 비디오를 재생할 수 없습니다: { $reason }
failed-update = 업데이트할 수 없습니다: { $reason }
favorites-unreadable = 즐겨찾기를 읽을 수 없습니다: { $reason }
favorites-unsaved = 즐겨찾기를 저장할 수 없습니다: { $reason }

error-no-pixels = 사용할 수 있는 픽셀 데이터가 없습니다
error-pixel-size = 픽셀 데이터가 크기와 일치하지 않습니다
error-name-empty = 이름을 입력하세요
error-name-invalid = 이름에 사용할 수 없는 문자가 있습니다
error-name-extension = 지원되는 이미지 확장명을 유지해야 합니다
error-name-taken = 같은 이름의 파일이 이미 있습니다
error-explorer-busy = 이전 요청이 아직 파일 탐색기의 응답을 기다리고 있습니다
error-no-such-path = { $path }: 파일이나 폴더가 없습니다
error-unsupported-type = 지원되지 않는 파일 형식입니다
error-unsupported-extension = 지원되지 않는 파일 형식입니다(.{ $extension })
error-empty-archive = { $archive }: 압축 파일에 지원되는 이미지가 없습니다
error-not-an-archive = 지원되는 압축 파일이 아닙니다
error-empty-folder = 폴더에 지원되는 이미지가 없습니다
error-start-missing = 폴더 목록에서 열려는 파일을 찾을 수 없습니다
error-scan = 폴더를 검색하는 중 I/O 오류가 발생했습니다: { $reason }
error-load-cancelled = 불러오기가 취소되었습니다
error-unsupported-format = 지원되지 않는 형식입니다
error-read = 파일을 읽을 수 없습니다: { $reason }
error-decode = 이미지를 디코딩할 수 없습니다: { $reason }
