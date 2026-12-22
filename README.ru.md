# strawhat

Универсальный лёгкий демон и CLI-утилита на **Rust** для Wayland-композиторов (через стандартные Wayland-протоколы для других окружений).

[English](README.md)

## Быстрая установка одной командой

Из GitHub Releases:

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash
```

Скрипт [install.sh](install.sh) автоматически:
1. Устанавливает бинарник в `~/.local/bin/strawhat` (берёт свежую локальную сборку, бинарник рядом со скриптом или скачивает релиз `strawhat-linux-<arch>.tar.gz` с проверкой SHA-256; с `--from-source` принудительно собирает через `cargo build --release`).
2. Скачивает мультиязычные нейросетевые модели **PP-OCRv5** (`eslav`, `latin`, `cjk`) в `~/.local/share/strawhat/ocr/`.
3. На **Hyprland** в режиме `floating` компилирует нативный плагин **hyprbars** в `~/.local/lib/strawhat/hyprbars.so` (с векторными Cairo-иконками, точным таргетингом окна `%WIN%` и хуком `DragController` для живого превью Aero Snap) и отключает `suppress-maximize-events` в `windowrules.lua` (с бэкапом).
4. Применяет конфиг (`strawhat setup --apply`), перезагружает композитор и перезапускает демон.

Опции: `--mode floating|tiling`, `--compositor NAME`, `--ocr-all` (добавить `korean`), `--no-ocr-models`, `--no-hyprbars`, `--from-source`, `--uninstall`. Переменная `STRAWHAT_REPO` переопределяет репозиторий (по умолчанию `ExRyuske/strawhat`).

Удаление с восстановлением резервных копий конфигов:

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash -s -- --uninstall
```

## Почему такая архитектура

- **Минимум системных зависимостей**: статический musl-бинарник в релизах не привязан к GTK, Qt, `libwayland-client`, `libxkbcommon`, драйверам GPU или `libonnxruntime` — бинарник переживает обновления системы и композитора.
- **Одинаковый внешний вид везде**: векторный UI рисуется через `tiny-skia` + `fontdue` со встроенными шрифтами `DejaVuSans` / `DejaVuSans-Bold` (латиница + кириллица) и автоматически подхватывает системную тему и акцентные цвета (`GTK4`/`GTK3` CSS включая `@import` от Noctalia/Matugen/Pywal, KDE `kdeglobals`, GNOME `gsettings`; отключается через `"follow_system_theme": false`).
- **0% нагрузки и 0 МБ OCR-моделей в простое**: когда оверлей закрыт (и док скрыт), поверхности прозрачны и цикл событий спит в `poll()`. Нейросетевой OCR выполняется в короткоживущем подпроцессе `strawhat ocr-worker`.
- **Стандартные протоколы Wayland**: `zwlr_layer_shell_v1`, `ext_image_copy_capture_v1` (с фоллбэком на `zwlr_screencopy_manager_v1`), `ext_foreign_toplevel_list_v1` / `zwlr_foreign_toplevel_manager_v1`, `ext_data_control_v1` (с фоллбэком на `zwlr_data_control_v1` и `wl-copy`), `ext_workspace_manager_v1`, `wp_cursor_shape_v1`, `wp_fractional_scale_v1`, `wp_viewporter`.

## Реализованные функции

1. **`SUPER` — Обзор всех рабочих столов, окон, поиск и сетка приложений (как в GNOME)**
   - Одиночный `SUPER`: открывает горизонтальную карусель **всех рабочих столов** (центральный стол + выглядывающие соседние с обоями и окнами внутри) и верхнюю полосу миниатюр всех столов с живыми превью окон.
   - Переключение столов в Overview: клик по соседу / миниатюре, колесо мыши, `PageUp`/`PageDown` или стрелки `←`/`→`.
   - Перетаскивание окон между рабочими столами (drag-and-drop мышью на соседний стол или миниатюру сверху).
   - При выборе окна в Overview оверлей закрывается, а окно гарантированно поднимается поверх остальных и получает фокус.
   - `SUPER + Tab` / `SUPER + Shift + Tab`: визуальный переключатель окон в стиле Windows (удерживайте `SUPER`, переключайте `Tab` / `Shift+Tab`, отпустите `SUPER` для перехода к окну).
   - В нижней части **и на рабочем столе, и внутри Overview** встроена общая панель приложений (dock в стиле macOS/GNOME): закреплённые + открытые окна (с точками состояния), **перетаскивание для изменения порядка** (перетаскивание незакреплённого приложения в зону закреплённых закрепляет его на этом месте), кнопка 9 точек (`Приложения`), ПКМ-меню. На рабочем столе док **автоматически скрывается** (`dock_autohide: true`, `exclusive_zone = 0`), не отнимает место у окон и плавно появляется при подведении курсора к нижнему краю экрана (в Overview виден всегда, при перетаскивании окон и в полноэкранном режиме скрыт и не мешает direct scanout/VRR).
   - Двойной `SUPER` (в пределах `double_tap_ms`, по умолчанию 450 мс) или кнопка 9 точек в доке: открывает сетку всех установленных `.desktop`-приложений с SVG/PNG-иконками. Правый клик по плитке открывает меню: закрепить/открепить или **скрыть в папку «Скрытые»**.
   - Ввод текста (латиница/кириллица) прямо из Overview или App Grid ищет одновременно по **открытым окнам всех столов** и **установленным приложениям**; поддерживается `Ctrl+A` (в любой раскладке) для выделения всего текста.
   - Интерфейс адаптируется под целый и дробный масштаб монитора (`wp_fractional_scale_v1` / ручной `ui_scale`) и оптимизирован под 3440×1440 (локальные маски карточек вместо полноэкранных, кэшированные фоны и слои скриншота, переиспользуемые буферы, vsync frame pacing).
2. **Обычное плавающее управление окнами (как в Windows, без тайлинга)**
   - По умолчанию (`--mode floating`) все новые окна открываются плавающими (`float = true`), включены прилипание к краям/окнам (`snap`), ресайз за границы, фокус по клику (`follow_mouse = 2`).
   - На **Hyprland** (при установленном `hyprbars.so`) кнопки `−` свернуть, `□` развернуть/восстановить и `×` закрыть встраиваются **нативно в рамку самого окна** (с векторными Cairo-иконками, цветами системной темы, точным таргетингом окна `%WIN%`, исправленным хитбоксом и отступом заголовка при разворачивании). CSD-окна (Brave, Chromium, Electron, Firefox, GTK и др.) автоматически пропускаются по `suggestsNoBorder`, `appID` и `/proc/<pid>/maps`.
   - `SUPER + ЛКМ / ПКМ` — перемещение и изменение размера окон. При перетаскивании любого плавающего окна к краю/углу экрана через `DragController` в `hyprbars` показывается живое полупрозрачное превью зоны Aero Snap во **все стороны**.
   - `SUPER + ← / →` — Aero Snap на левую/правую половину экрана; `SUPER + ↑` — развернуть/восстановить; `SUPER + ↓` — восстановить размер или свернуть.
   - Для возврата тайлинга используйте `strawhat setup --mode tiling --apply`.
3. **`SUPER + колесо мыши` — плавный зум к курсору (как в KDE / macOS)**
   - На **Hyprland** управляет нативным `cursor:zoom_factor` через Unix-сокет с `zoom_detached_camera = false` для плавного пропорционального панорамирования; **колесо вверх** приближает, **вниз** отдаляет, `SUPER + СКМ` сбрасывает масштаб в `1.0`. На Sway/Niri работает встроенный пропорциональный Wayland-магнайзер.
4. **`SUPER + Shift + S` — скриншот с перетаскиваемой иконочной панелью (работает везде, включая Overview и fullscreen)**
   - Захватывает экран (в том числе активный Overview/App Grid и полноэкранные приложения), позволяет выделить регион (или нажать `Enter` для всего экрана, `Esc`/ПКМ для отмены), сразу сохраняет PNG в `$XDG_PICTURES_DIR/Screenshots` и копирует в буфер обмена (`image/png`).
   - Панель инструментов **перетаскивается** за левый 6-точечный хват, содержит только векторные иконки: область (`1`), OCR (`T`), перо (`2`), стрелка (`3`), рамка (`4`), маркер (`5`), 5 цветов, отмена (`Ctrl+Z`) и очистка рисунков.
5. **`SUPER + Shift + T` — мультиязычный нейросетевой OCR (PP-OCRv5 на чистом Rust)**
   - Мгновенно размораживает экран и запускает подпроцесс `strawhat ocr-worker` на движке `pure-onnx-ocr` (`tract-onnx`).
   - Поддерживает **русский, украинский, белорусский, болгарский, английский, 32 европейских латинских языка, китайский, японский** (и опционально корейский через `--ocr-all`). При отсутствии моделей используется резервный `tesseract`.

## Сборка и разработка

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release
```

## Настройка под композитор

```bash
# Предпросмотр сгенерированного конфига (по умолчанию Windows-режим floating)
strawhat setup

# Автоматически записать конфиг (делает бэкап основного файла)
strawhat setup --apply

# Тайлинг-режим вместо плавающих окон
strawhat setup --mode tiling --apply
```

Поддерживаемые цели `--compositor`: `auto`, `hyprland-lua`, `hyprland-conf`, `sway`, `niri`, `kde`, `gnome`.

## Основные команды CLI

```text
strawhat daemon                          Запуск фонового демона
strawhat super                           Обработка нажатия SUPER (1x Overview, 2x App Grid)
strawhat overview                        Открыть обзор всех рабочих столов
strawhat overview-ws <index>             Открыть обзор с фокусом на стол <index>
strawhat apps                            Открыть сетку приложений
strawhat switcher [next|prev] [--hold]   Переключение окон (как в Windows, SUPER+Tab)
strawhat search <запрос>                 Открыть поиск с готовым запросом
strawhat close                           Закрыть активный оверлей
strawhat window <action>                 maximize|restore-or-minimize|minimize-active|minimize-id <addr>|maximize-id <addr>|close-id <addr>|snap-left|snap-right|snap-zone <zone>|snap-at-cursor|center|cycle|close
strawhat drag-update <x> <y>             Обновить зону живого превью Aero Snap
strawhat drag-end                        Завершить перетаскивание и применить snap
strawhat zoom <in|out|reset>             Масштабирование к курсору
strawhat screenshot [region|full|ocr]    Скриншот области, всего экрана или OCR
strawhat ocr-full                        Распознать текст со всего экрана и скопировать в буфер
strawhat ocr-install [default|all|...]   Скачать нейросетевые модели PP-OCRv5
strawhat status                          JSON-статус демона и активных протоколов
strawhat setup [--apply] [--compositor] [--mode floating|tiling]
strawhat quit                            Остановить демон
strawhat -V, --version                   Показать версию
```

## Конфигурация

Необязательный файл `~/.config/strawhat/config.json`:

```json
{
  "double_tap_ms": 450,
  "animation_ms": 170,
  "zoom_step": 1.18,
  "zoom_max": 6.0,
  "screenshot_dir": null,
  "show_notifications": true,
  "window_mode": "floating",
  "wallpaper_path": null,
  "snap_gap": 4,
  "window_titlebar": true,
  "ocr_langs": "auto",
  "dock_enabled": true,
  "dock_autohide": true,
  "pinned_apps": [],
  "hidden_apps": [],
  "ui_scale": null,
  "follow_system_theme": true
}
```

## Лицензия

Код распространяется под лицензией [GPL-3.0-or-later](LICENSE). Встроенные шрифты DejaVu распространяются на условиях [LICENSE-DejaVu.txt](assets/fonts/LICENSE-DejaVu.txt).
