# strawhat

Универсальный лёгкий демон и CLI-утилита на **Rust** для Wayland-композиторов — постепенно вырастает из слоя UX поверх Hyprland в основу собственного Linux DE / оболочки рабочего стола.

[English](README.md)

## Быстрая установка одной командой

Из GitHub Releases:

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash
```

Скрипт [install.sh](install.sh) автоматически:
1. Устанавливает бинарник в `~/.local/bin/strawhat` (берёт свежую локальную сборку, бинарник рядом со скриптом или скачивает релиз `strawhat-linux-<arch>.tar.gz` с проверкой SHA-256; с `--from-source` собирает через `cargo build --release`).
2. Скачивает мультиязычные нейросетевые модели **PP-OCRv5** (`eslav`, `latin`, `cjk`) в `~/.local/share/strawhat/ocr/`.
3. На **Hyprland** в режиме `floating` компилирует пропатченный плагин **hyprbars** в `~/.local/lib/strawhat/hyprbars.so` (векторные Cairo-иконки `− □ ×`, точный `%WIN%`, живой Aero Snap через `DragController`, защита от перетаскивания полноэкранных окон `SUPER+ЛКМ/ПКМ`, исправление залипания кликов при потере фокуса/сворачивании, работа кнопок поверх fullscreen-окон вроде Citrix, умное размещение отделённых/дочерних плавающих панелей вроде OBS рядом с курсором и `refocus()` при переключении fullscreen/floating) и отключает `suppress-maximize-events` в `windowrules.lua` (с бэкапом).
4. Применяет конфиг (`strawhat setup --apply`), перезагружает композитор и перезапускает демон.

Опции: `--mode floating|tiling`, `--compositor NAME`, `--ocr-all` (добавить `korean`), `--no-ocr-models`, `--no-hyprbars`, `--from-source`, `--uninstall`. Переменная `STRAWHAT_REPO` переопределяет репозиторий (по умолчанию `ExRyuske/strawhat`).

Удаление с восстановлением резервных копий конфигов:

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash -s -- --uninstall
```

## Архитектура

- **Минимум системных зависимостей**: ядро на чистом Rust без GTK, Qt, `libwayland-client`, `libxkbcommon`, GPU-драйверов и `libonnxruntime`.
- **Единый стиль везде**: векторный UI на `tiny-skia` + `fontdue` со встроенными шрифтами `DejaVuSans` / `DejaVuSans-Bold` (латиница + кириллица, языки **Авто / EN / RU**) и автоматическим подхватом системной темы и акцента (`GTK4`/`GTK3` CSS включая Noctalia/Matugen/Pywal `@import`, KDE `kdeglobals`, GNOME `gsettings`).
- **0% нагрузки в простое**: когда оверлеи и AI HUD закрыты, а док скрыт, поверхности уничтожаются и цикл событий спит в `poll()` (мгновенное пробуждение ИИ/голоса через `eventfd`). Тяжёлые модели (`PP-OCRv5`, `GigaAM v4`) и видео-обои работают в отдельных процессах, не раздувая RAM демона.
- **Стандартные протоколы Wayland**: `zwlr_layer_shell_v1`, `ext_image_copy_capture_v1` (`zwlr_screencopy_manager_v1`), `ext_foreign_toplevel_list_v1` / `zwlr_foreign_toplevel_manager_v1`, `ext_data_control_v1` (`zwlr_data_control_v1` / `wl-copy`), `ext_workspace_manager_v1`, `wp_cursor_shape_v1`, `wp_fractional_scale_v1`, `wp_viewporter`, `zwlr_virtual_pointer_manager_v1`, `zwp_virtual_keyboard_manager_v1`.

## Возможности

1. **Обзор рабочих столов, сетка приложений, поиск и док (`SUPER`)**
   - Цикл `SUPER`: **1-е нажатие** → Overview всех столов с живыми превью и перетаскиванием окон; **2-е нажатие** → сетка всех `.desktop`-приложений с 2D-навигацией стрелками (`←/→/↑/↓/PageUp/PageDown/Home/End`); **3-е нажатие** → возврат на рабочий стол.
   - Повторный клик по кнопке 9 точек в доке возвращает прямо на рабочий стол; клик по пустому месту при открытой папке «Скрытые» закрывает только папку.
   - Общий нижний док с перетаскиванием для сортировки, автоскрытием (`exclusive_zone = 0`), скрытием при перетаскивании окон и уничтожением в fullscreen для direct scanout / VRR.
2. **Переключатели окон (`ALT + Tab` и `SUPER + ~`)**
   - `ALT + Tab` / `ALT + Shift + Tab`: визуальный свитчер в стиле Windows с плотными отступами и кнопкой закрытия `×` на карточке.
   - `SUPER + ~` / `SUPER + Shift + ~` (привязаны по физическому `code:49`, работают одинаково на EN `~` и RU `Ё`): переключение окон только **активного приложения** со счётчиком (`App (1/3)`).
3. **Стабильное управление плавающими и оконными режимами**
   - Правило `strawhat-float-default` применяется только к непустым классам (`^.+$`), не ломая XWayland drag/tooltip окна.
   - При возврате в оконный/тайлинг-режим явно выставляются `follow_mouse = 1`, `float_switch_override_focus = 1` и `mouse_refocus = true`, чтобы окна продолжали нормально реагировать на клики.
   - Протокольное определение CSD/SSD: **кнопки `− □ ×` определяются через `xdg-decoration-unstable-v1` (Wayland) и `_MOTIF_WM_HINTS` (XWayland)** без захардкоженного списка приложений (ручные исключения можно задать в `csd_skip_classes`).
   - Защита от перетаскивания полноэкранных окон (`SUPER + ЛКМ/ПКМ`), сброс fullscreen при сворачивании (фикс для Citrix/wfica + OpenCode) и открытие дочерних/отделённых панелей (например, OBS) рядом с курсором, а не в центре экрана.
4. **Совместимость с Wallpaper Engine (`linux-wallpaperengine`)**
   - Весь рендеринг Wallpaper Engine (`Scene`, `Video`, `Web`, `Image`) выполняется исключительно через **`linux-wallpaperengine`** (установка: `strawhat wallpaper install-engine`) с автоматическим пробросом `--assets-dir`, `--fps`, `--volume`/`--silent`, `--scaling`, `--no-fullscreen-pause`, `--set-property` и `--screen-root` по мониторам.
   - **Мост к `config.json` Steam Wallpaper Engine**: сканирует библиотеки Steam, переводит Proton-пути (`Z:\`, `C:\`), читает метаданные `project.json`, запускает официальный интерфейс Wallpaper Engine (`strawhat wallpaper ui`) и умеет автоматически синхронизировать изменения (`sync_steam_ui`).
5. **ИИ-ассистент в стиле SkyDive (Computer Use, рисование на экране и GigaAM v4)**
   - **Сквозной оверлей без input lag** (`strawhat-ai-overlay`, пустой `wl_region`, `KeyboardInteractivity::None`), полностью уничтожаемый в простое.
   - **Зрение и виртуальные устройства ввода**: делает JPEG-скриншоты экрана, управляет виртуальной мышью и клавиатурой (`zwlr_virtual_pointer_v1` + `zwp_virtual_keyboard_v1`, поддержка кириллицы/Unicode через буфер обмена) и **возвращает ваш курсор на место** (`restore_cursor: true`).
   - **Рисование и HUD-текст вместо TTS**: подсветка областей, подчёркивания, стрелки, круги, свободные линии, заметки, отдельный курсор ИИ с пульсом клика и стеклянная карточка ответа.
   - **Голос и Wake Word**: отдельный воркер **GigaAM v4** (`v4_ctc.int8.onnx` через `onnx-asr[cpu]`) с адаптивным RMS VAD и нечётким распознаванием ключевого слова (`strawhat`, `страухат`, `ассистент`, `эй ассистент`), либо `whisper-api`.
   - **Любые провайдеры**: `openai`, `openai-compat` (OpenRouter/DeepSeek/vLLM/LiteLLM), `anthropic`, `gemini`, `ollama`, а также подписочные CLI (`codex-cli`, `claude-cli`, `gemini-cli`, `custom-cli`).
6. **Настройки (4 вкладки) и локализация (`Авто | EN | RU`)**
   - `strawhat settings [general|shortcuts|wallpapers|ai]`: **Общие** (язык и тумблеры всех изменений), **Горячие клавиши** (интерактивная запись), **Обои** (прослойка совместимости со Steam Wallpaper Engine — читает настройки прямо из `config.json` самого WE, автосинхронизация, запуск Steam UI, рендеринг через `linux-wallpaperengine`) и **ИИ-ассистент** (выпадающий список провайдеров, поля `Модель`, `Base URL`, скрываемый `API-ключ` с вставкой `Ctrl+V`, `CLI-команда`, ключевые слова, установка GigaAM v4).
7. **Плавный зум к курсору (`SUPER + колесо`)**
   - Мгновенный Lua-зум в Hyprland (`zoom_detached_camera = true`), `SUPER + СКМ` сбрасывает в `1.0`.
8. **Скриншоты и нейросетевой OCR (`SUPER + Shift + S` / `SUPER + Shift + T`)**
   - Перетаскиваемая иконочная панель с аннотациями и чистый Rust **PP-OCRv5** (`eslav`, `latin`, `cjk`, опционально `korean`) в подпроцессе `strawhat ocr-worker`.

## Основные команды CLI

```text
strawhat daemon                                      Запуск фонового демона (0% CPU в простое)
strawhat super                                       Цикл SUPER (Overview -> App Grid -> закрыть)
strawhat overview / overview-ws <index> / apps       Обзор столов или сетка приложений
strawhat settings                                    Открыть настройки (4 вкладки)
strawhat switcher [next|prev] [--hold] [--same-app]  Переключение окон (Alt+Tab или SUPER+~)
strawhat app-switcher [next|prev] [--hold]           Переключение окон активного приложения
strawhat search <запрос> / close                     Поиск или закрытие оверлея
strawhat window <action>                             maximize|restore-or-minimize|minimize-active|minimize-id|maximize-id|close-id|snap-left|snap-right|snap-zone|snap-at-cursor|center|cycle|close
strawhat zoom <in|out|reset>                         Масштабирование к курсору
strawhat screenshot [region|ocr|full]                Скриншот / аннотации / OCR
strawhat ocr-full / ocr-install [default|all|...]    OCR всего экрана / установка PP-OCRv5
strawhat wallpaper <list|set|stop|status|sync|ui|install-engine|props>  Управление Wallpaper Engine через linux-wallpaperengine
strawhat ai <toggle|ask|stop|clear|listen|annotate|status>  Управление ИИ-ассистентом
strawhat voice <install|status|transcribe <wav>>     Установка и запуск GigaAM v4
strawhat setup [--apply] [--compositor] [--mode floating|tiling]
strawhat status / quit / -V, --version
```

Поддерживаемые цели `--compositor`: `auto`, `hyprland-lua`, `hyprland-conf`, `sway`, `niri`, `kde`, `gnome`.

## Лицензия

Код распространяется под лицензией [GPL-3.0-or-later](LICENSE). Встроенные шрифты DejaVu распространяются на условиях [LICENSE-DejaVu.txt](assets/fonts/LICENSE-DejaVu.txt).
