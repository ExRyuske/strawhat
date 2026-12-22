#!/usr/bin/env bash
set -euo pipefail

if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
else
  SCRIPT_DIR=""
fi
REPO="${STRAWHAT_REPO:-ExRyuske/strawhat}"
FROM_SOURCE=0
MODE="floating"
COMP="auto"
OCR_PACK="default"
INSTALL_OCR=1
INSTALL_HYPRBARS=1
HYPRBARS_UPDATED=0
UNINSTALL=0

BIN_DIR="${HOME}/.local/bin"
BIN_DEST="${BIN_DIR}/strawhat"
LIB_DIR="${HOME}/.local/lib/strawhat"
HYPRBARS_DEST="${LIB_DIR}/hyprbars.so"
DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/strawhat"
CFG_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}"

usage() {
  cat <<'EOF'
strawhat installer — установка одной командой

Использование:
  ./install.sh [опции]

Опции:
  --mode floating|tiling   Режим управления окнами (по умолчанию: floating)
  --compositor NAME        auto|hyprland-lua|hyprland-conf|sway|niri|kde|gnome
  --ocr-all                Скачать все языковые пакеты PP-OCRv5 (включая korean)
  --no-ocr-models          Не скачивать нейросетевые модели PP-OCRv5
  --no-hyprbars            Не собирать нативный плагин hyprbars для Hyprland
  --from-source            Принудительно собрать из исходников (cargo build --release)
  --uninstall              Полностью удалить strawhat и восстановить бэкапы конфигов
  -h, --help               Показать эту справку

Переменные окружения:
  STRAWHAT_REPO            Репозиторий GitHub Releases (по умолчанию: ExRyuske/strawhat)
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode)
      MODE="${2:-}"
      shift 2
      ;;
    --mode=*)
      MODE="${1#*=}"
      shift
      ;;
    --compositor)
      COMP="${2:-}"
      shift 2
      ;;
    --compositor=*)
      COMP="${1#*=}"
      shift
      ;;
    --ocr-all)
      OCR_PACK="all"
      shift
      ;;
    --no-ocr-models)
      INSTALL_OCR=0
      shift
      ;;
    --no-hyprbars)
      INSTALL_HYPRBARS=0
      shift
      ;;
    --from-source)
      FROM_SOURCE=1
      shift
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Неизвестная опция: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

ensure_compositor_env() {
  export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
  if [[ -z "${HYPRLAND_INSTANCE_SIGNATURE:-}" && -d "${XDG_RUNTIME_DIR}/hypr" ]]; then
    local sig
    sig="$(ls -1t "${XDG_RUNTIME_DIR}/hypr" 2>/dev/null | head -n1 || true)"
    if [[ -n "$sig" ]]; then
      export HYPRLAND_INSTANCE_SIGNATURE="$sig"
    fi
  fi
  if [[ -z "${WAYLAND_DISPLAY:-}" ]]; then
    local ws
    ws="$(ls -1 "${XDG_RUNTIME_DIR}"/wayland-[0-9]* 2>/dev/null | head -n1 || true)"
    if [[ -n "$ws" ]]; then
      export WAYLAND_DISPLAY="$(basename "$ws")"
    fi
  fi
}

reload_compositor() {
  ensure_compositor_env
  if [[ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]] && command -v hyprctl >/dev/null 2>&1; then
    hyprctl reload >/dev/null 2>&1 || true
  fi
  if [[ -n "${SWAYSOCK:-}" ]] && command -v swaymsg >/dev/null 2>&1; then
    swaymsg reload >/dev/null 2>&1 || true
  fi
}

do_uninstall() {
  echo "==> Удаление strawhat..."
  ensure_compositor_env
  if [[ -x "$BIN_DEST" ]]; then
    "$BIN_DEST" quit >/dev/null 2>&1 || true
  fi
  pkill -x strawhat >/dev/null 2>&1 || true

  if [[ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]] && command -v hyprctl >/dev/null 2>&1; then
    hyprctl plugin unload "$HYPRBARS_DEST" >/dev/null 2>&1 || true
  fi

  rm -f "$BIN_DEST"
  rm -rf "$LIB_DIR" "$DATA_DIR"
  rm -f \
    "${CFG_DIR}/hypr/config/strawhat.lua" \
    "${CFG_DIR}/hypr/strawhat.conf" \
    "${CFG_DIR}/sway/strawhat.conf" \
    "${CFG_DIR}/niri/strawhat.kdl" \
    "${CFG_DIR}/autostart/strawhat.desktop"

  local pairs=(
    "${CFG_DIR}/hypr/hyprland.lua.bak.strawhat:${CFG_DIR}/hypr/hyprland.lua"
    "${CFG_DIR}/hypr/config/windowrules.lua.bak.strawhat:${CFG_DIR}/hypr/config/windowrules.lua"
    "${CFG_DIR}/hypr/hyprland.conf.bak.strawhat:${CFG_DIR}/hypr/hyprland.conf"
    "${CFG_DIR}/sway/config.bak.strawhat:${CFG_DIR}/sway/config"
  )
  for pair in "${pairs[@]}"; do
    local bak="${pair%%:*}"
    local orig="${pair#*:}"
    if [[ -f "$bak" ]]; then
      cp -f "$bak" "$orig"
      rm -f "$bak"
      echo "    Восстановлен: $orig"
    fi
  done

  reload_compositor
  echo "Готово: strawhat удалён, резервные копии восстановлены."
}

if [[ "$UNINSTALL" -eq 1 ]]; then
  do_uninstall
  exit 0
fi

if [[ "$MODE" != "floating" && "$MODE" != "tiling" ]]; then
  echo "Ошибка: --mode должен быть 'floating' или 'tiling' (получено '$MODE')" >&2
  exit 1
fi

binary_is_fresh() {
  local bin="$1"
  [[ -n "$SCRIPT_DIR" && -x "$bin" ]] || return 1
  if [[ ! -f "${SCRIPT_DIR}/Cargo.toml" ]]; then
    return 0
  fi
  if [[ "${SCRIPT_DIR}/Cargo.toml" -nt "$bin" ]]; then
    return 1
  fi
  if [[ -d "${SCRIPT_DIR}/src" ]]; then
    if find "${SCRIPT_DIR}/src" -type f -newer "$bin" | grep -q .; then
      return 1
    fi
  fi
  return 0
}

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$@"
  elif command -v wget >/dev/null 2>&1; then
    local url="" out="" hdr=""
    while [[ $# -gt 0 ]]; do
      case "$1" in
        -o) out="$2"; shift 2 ;;
        -H) hdr="$2"; shift 2 ;;
        *) url="$1"; shift ;;
      esac
    done
    if [[ -n "$out" && -n "$hdr" ]]; then
      wget -qO "$out" --header="$hdr" "$url"
    elif [[ -n "$out" ]]; then
      wget -qO "$out" "$url"
    else
      wget -qO- "$url"
    fi
  else
    echo "Ошибка: не найден ни curl, ни wget для загрузки релиза." >&2
    return 1
  fi
}

extract_release_urls() {
  local name="$1"
  if command -v python3 >/dev/null 2>&1; then
    python3 -c '
import json, sys
target = sys.argv[1]
for asset in json.load(sys.stdin).get("assets") or []:
    if asset.get("name") == target:
        print(asset.get("url", "") + "\t" + asset.get("browser_download_url", ""))
        break
' "$name"
  else
    awk -v t="$name" '
    function get(s, k,  p, r, i) {
      p = "\"" k "\"[[:space:]]*:[[:space:]]*\""
      if (match(s, p)) { r = substr(s, RSTART + RLENGTH); i = index(r, "\""); if (i > 0) return substr(r, 1, i - 1) }
      return ""
    }
    { b = b " " $0 }
    END {
      n = split(b, o, "{")
      for (i = 1; i <= n; i++) {
        s = o[i]; sub(/}.*/, "", s)
        if (get(s, "name") == t) { print get(s, "url") "\t" get(s, "browser_download_url"); exit }
      }
    }'
  fi
}

download_release_asset() {
  local api_url="$1" br_url="$2" dest="$3"
  { [[ -n "$api_url" ]] && fetch -H "Accept: application/octet-stream" -o "$dest" "$api_url"; } ||
    { [[ -n "$br_url" ]] && fetch -o "$dest" "$br_url"; }
}

download_release_binary() {
  if [[ "$(uname -s)" != "Linux" ]]; then
    echo "Ошибка: готовые релизы доступны только для Linux." >&2
    exit 1
  fi
  local arch
  case "$(uname -m)" in
    x86_64|amd64) arch="x86_64" ;;
    aarch64|arm64) arch="aarch64" ;;
    *)
      echo "Ошибка: неподдерживаемая архитектура $(uname -m)." >&2
      exit 1
      ;;
  esac
  if ! command -v tar >/dev/null 2>&1; then
    echo "Ошибка: для распаковки релиза требуется tar." >&2
    exit 1
  fi

  local api asset json urls api_url br_url sha_urls sha_api sha_br
  api="https://api.github.com/repos/${REPO}/releases/latest"
  asset="strawhat-linux-${arch}.tar.gz"
  echo "    Загрузка релиза ${REPO} (${asset})..."
  json="$(fetch "$api")"
  urls="$(printf '%s' "$json" | extract_release_urls "$asset")"
  api_url="$(printf '%s' "$urls" | cut -f1)"
  br_url="$(printf '%s' "$urls" | cut -f2)"
  if [[ -z "${api_url}${br_url}" ]]; then
    echo "Ошибка: файл ${asset} не найден в последнем релизе ${REPO}." >&2
    exit 1
  fi

  _STRAWHAT_DL_TMP="$(mktemp -d)"
  trap 'rm -rf "${_STRAWHAT_DL_TMP:-}"; trap - RETURN' RETURN
  download_release_asset "$api_url" "$br_url" "${_STRAWHAT_DL_TMP}/${asset}"

  sha_urls="$(printf '%s' "$json" | extract_release_urls "${asset}.sha256")"
  sha_api="$(printf '%s' "$sha_urls" | cut -f1)"
  sha_br="$(printf '%s' "$sha_urls" | cut -f2)"
  if [[ -n "${sha_api}${sha_br}" ]] && command -v sha256sum >/dev/null 2>&1; then
    download_release_asset "$sha_api" "$sha_br" "${_STRAWHAT_DL_TMP}/${asset}.sha256"
    (cd "$_STRAWHAT_DL_TMP" && sha256sum -c "${asset}.sha256")
  fi

  tar -C "$_STRAWHAT_DL_TMP" -xzf "${_STRAWHAT_DL_TMP}/${asset}"
  local extracted_bin
  extracted_bin="$(find "$_STRAWHAT_DL_TMP" -maxdepth 2 -type f -name strawhat | head -n1 || true)"
  if [[ -z "$extracted_bin" ]]; then
    echo "Ошибка: бинарник strawhat не найден в архиве ${asset}." >&2
    exit 1
  fi
  install -Dm755 "$extracted_bin" "$BIN_DEST"
  rm -rf "$_STRAWHAT_DL_TMP"
  _STRAWHAT_DL_TMP=""
  trap - RETURN
  echo "    Установлен релизный бинарник из ${REPO}."
}

install_binary() {
  echo "==> Установка бинарника strawhat..."
  mkdir -p "$BIN_DIR"
  if [[ "$FROM_SOURCE" -eq 0 && -n "$SCRIPT_DIR" ]] && binary_is_fresh "${SCRIPT_DIR}/target/release/strawhat"; then
    install -Dm755 "${SCRIPT_DIR}/target/release/strawhat" "$BIN_DEST"
    echo "    Использована готовая release-сборка: target/release/strawhat"
  elif [[ "$FROM_SOURCE" -eq 0 && -n "$SCRIPT_DIR" ]] && binary_is_fresh "${SCRIPT_DIR}/strawhat"; then
    install -Dm755 "${SCRIPT_DIR}/strawhat" "$BIN_DEST"
    echo "    Использован готовый бинарник: ./strawhat"
  elif [[ "$FROM_SOURCE" -eq 0 && ( -z "$SCRIPT_DIR" || ! -f "${SCRIPT_DIR}/Cargo.toml" ) ]]; then
    download_release_binary
  elif command -v cargo >/dev/null 2>&1 && [[ -n "$SCRIPT_DIR" && -f "${SCRIPT_DIR}/Cargo.toml" ]]; then
    echo "    Сборка release-версии (cargo build --release)..."
    (cd "$SCRIPT_DIR" && cargo build --release)
    install -Dm755 "${SCRIPT_DIR}/target/release/strawhat" "$BIN_DEST"
  else
    download_release_binary
  fi
}

is_hyprland_target() {
  if [[ "$COMP" == "hyprland-lua" || "$COMP" == "hypr-lua" || "$COMP" == "hyprland-conf" || "$COMP" == "hyprland" || "$COMP" == "hypr" ]]; then
    return 0
  fi
  if [[ "$COMP" == "auto" ]]; then
    if [[ -f "${CFG_DIR}/hypr/hyprland.lua" || -f "${CFG_DIR}/hypr/hyprland.conf" || -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]]; then
      return 0
    fi
  fi
  return 1
}

build_hyprbars() {
  if [[ "$MODE" != "floating" || "$INSTALL_HYPRBARS" -eq 0 ]]; then
    return 0
  fi
  ensure_compositor_env
  if ! is_hyprland_target; then
    return 0
  fi
  if ! command -v hyprctl >/dev/null 2>&1 || ! command -v g++ >/dev/null 2>&1 || ! command -v make >/dev/null 2>&1 || ! command -v curl >/dev/null 2>&1 || ! command -v pkg-config >/dev/null 2>&1; then
    echo "    [!] Не хватает утилит для сборки hyprbars (нужны hyprctl, g++, make, curl, pkg-config). Будет использован встроенный fallback."
    return 0
  fi
  if [[ ! -d /usr/include/hyprland ]]; then
    echo "    [!] Не найдены заголовки /usr/include/hyprland. Сборка hyprbars пропущена (будет использован встроенный fallback)."
    return 0
  fi

  echo "==> Сборка нативного плагина hyprbars (встроенные кнопки окон)..."
  local hypr_ver hypr_commit plugin_commit tmp_dir
  hypr_ver="$(hyprctl version 2>/dev/null || true)"
  hypr_commit="$(printf '%s\n' "$hypr_ver" | sed -n 's/.*at commit \([0-9a-f]\{40\}\).*/\1/p' | head -n1 || true)"
  plugin_commit="main"

  tmp_dir="$(mktemp -d)"
  trap 'rm -rf "$tmp_dir"' RETURN

  if curl -fsSL "https://raw.githubusercontent.com/hyprwm/hyprland-plugins/main/hyprpm.toml" -o "${tmp_dir}/hyprpm.toml" 2>/dev/null && [[ -n "$hypr_commit" ]]; then
    local found
    found="$(python3 - "${tmp_dir}/hyprpm.toml" "$hypr_commit" <<'PY'
import sys, re
txt = open(sys.argv[1], encoding="utf-8", errors="replace").read()
target = sys.argv[2]
for m in re.finditer(r'\[\s*"([0-9a-f]{40})"\s*,\s*"([0-9a-f]{40})"\s*\]', txt):
    if m.group(1) == target:
        print(m.group(2))
        break
PY
)" || true
    if [[ -n "$found" ]]; then
      plugin_commit="$found"
    fi
  fi

  echo "    hyprland-plugins commit: ${plugin_commit}"
  mkdir -p "${tmp_dir}/hyprbars"
  local files=(main.cpp barDeco.cpp barDeco.hpp BarPassElement.cpp BarPassElement.hpp globals.hpp Makefile)
  local ok=1
  for f in "${files[@]}"; do
    if ! curl -fsSL "https://raw.githubusercontent.com/hyprwm/hyprland-plugins/${plugin_commit}/hyprbars/${f}" -o "${tmp_dir}/hyprbars/${f}"; then
      echo "    [!] Не удалось скачать hyprbars/${f}"
      ok=0
      break
    fi
  done

  if [[ "$ok" -eq 1 ]]; then
    # Patch hyprbars: (1) expand %WIN% & fix right-aligned button hitbox in barDeco.cpp,
    # (2) stream universal DragController motion/end events to strawhat daemon in main.cpp.
    python3 - "${tmp_dir}/hyprbars/barDeco.cpp" "${tmp_dir}/hyprbars/main.cpp" "$BIN_DEST" <<'PY' || true
import sys, re

deco_path, main_path, bin_path = sys.argv[1], sys.argv[2], sys.argv[3]
deco = open(deco_path, encoding="utf-8").read()
main = open(main_path, encoding="utf-8").read()

# --- 1. barDeco.cpp: %WIN% expansion + exact right-aligned hitbox ---
dbl_anchor = "Config::Supplementary::executor()->spawn(ON_DOUBLE_CLICK);"
dbl_repl = """{
            std::string cmd = ON_DOUBLE_CLICK;
            const auto  addr = std::format("0x{:x}", (uintptr_t)PWINDOW.get());
            for (size_t pos = cmd.find("%WIN%"); pos != std::string::npos; pos = cmd.find("%WIN%", pos + addr.size()))
                cmd.replace(pos, 5, addr);
            Config::Supplementary::executor()->spawn(cmd);
        }"""

btn_anchor = """        Vector2D   currentPos = Vector2D{(BUTTONSRIGHT ? BARBUF.x - barButtonPadding - b.size - offset : offset), (BARBUF.y - b.size) / 2.0}.floor();

        if (VECINRECT(COORDS, currentPos.x, currentPos.y, currentPos.x + b.size + barButtonPadding, currentPos.y + b.size)) {
            // hit on close
            Config::Supplementary::executor()->spawn(b.cmd);
            return true;
        }"""
btn_repl = """        const float bx0 = BUTTONSRIGHT ? (BARBUF.x - offset - b.size) : offset;
        if (VECINRECT(COORDS, bx0 - 2.0, 0.0, bx0 + b.size + 2.0, BARBUF.y)) {
            std::string cmd = b.cmd;
            const auto  addr = std::format("0x{:x}", (uintptr_t)m_pWindow.lock().get());
            for (size_t pos = cmd.find("%WIN%"); pos != std::string::npos; pos = cmd.find("%WIN%", pos + addr.size()))
                cmd.replace(pos, 5, addr);
            Config::Supplementary::executor()->spawn(cmd);
            return true;
        }"""

patched_deco = False
if dbl_anchor in deco and btn_anchor in deco:
    deco = deco.replace(dbl_anchor, dbl_repl, 1).replace(btn_anchor, btn_repl, 1)
    if "#include <format>" not in deco:
        deco = "#include <format>\n#include <algorithm>\n#include <cmath>\n" + deco
    patched_deco = True
    print("    Патч %WIN% и хитбокса кнопок hyprbars применён.")
else:
    print("    [!] Якоря barDeco.cpp не совпали; патч кнопок пропущен.")

# --- 1b. barDeco.cpp: pixel-crisp centered Cairo vector icons for − / □ / × ---
cfg_col_anchor = """static CHyprColor configColor(Config::INTEGER color) {
    return CHyprColor{sc<uint64_t>(color)};
}"""
cfg_col_repl = """static CHyprColor configColor(Config::INTEGER color) {
    return CHyprColor{sc<uint64_t>(color)};
}

static SP<Render::ITexture> renderStrawhatButtonIcon(const std::string& icon, const CHyprColor& col, int pxSize) {
    const bool isClose = (icon == "×" || icon == "x" || icon == "X");
    const bool isMax   = (icon == "□" || icon == "+");
    const bool isMin   = (icon == "−" || icon == "-");
    if (!isClose && !isMax && !isMin)
        return nullptr;

    pxSize = std::max(8, pxSize);
    cairo_surface_t* surf = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, pxSize, pxSize);
    cairo_t*         cr   = cairo_create(surf);
    cairo_set_antialias(cr, CAIRO_ANTIALIAS_BEST);
    cairo_set_source_rgba(cr, col.r, col.g, col.b, col.a);
    cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
    cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);

    const double s = pxSize / 18.0;
    const double c = pxSize * 0.5;
    if (isClose) {
        cairo_set_line_width(cr, 1.55 * s);
        const double d = 3.2 * s;
        cairo_move_to(cr, c - d, c - d);
        cairo_line_to(cr, c + d, c + d);
        cairo_move_to(cr, c + d, c - d);
        cairo_line_to(cr, c - d, c + d);
        cairo_stroke(cr);
    } else if (isMax) {
        cairo_set_line_width(cr, 1.35 * s);
        const double half = std::max(2.5, std::round(3.5 * s) - 0.5);
        cairo_rectangle(cr, c - half, c - half, half * 2.0, half * 2.0);
        cairo_stroke(cr);
    } else {
        cairo_set_line_width(cr, 1.55 * s);
        const double hw = 3.6 * s;
        cairo_move_to(cr, c - hw, c);
        cairo_line_to(cr, c + hw, c);
        cairo_stroke(cr);
    }

    cairo_surface_flush(surf);
    auto tex = g_pHyprRenderer->createTexture(surf);
    cairo_destroy(cr);
    cairo_surface_destroy(surf);
    return tex;
}"""

hov_anchor = """        // check if hovering here
        const auto BARBUF     = Vector2D{assignedBoxGlobal().w, sc<double>(HEIGHT)};
        Vector2D   currentPos = Vector2D{(BUTTONSRIGHT ? BARBUF.x - BARBUTTONPADDING - button.size - noScaleOffset : noScaleOffset), (BARBUF.y - button.size) / 2.0}.floor();
        bool       hovering   = VECINRECT(COORDS, currentPos.x, currentPos.y, currentPos.x + button.size + BARBUTTONPADDING, currentPos.y + button.size);"""
hov_repl = """        // check if hovering here
        const auto  BARBUF   = Vector2D{assignedBoxGlobal().w, sc<double>(HEIGHT)};
        const float bx0      = BUTTONSRIGHT ? (BARBUF.x - noScaleOffset - button.size) : noScaleOffset;
        bool        hovering = VECINRECT(COORDS, bx0 - 2.0, 0.0, bx0 + button.size + 2.0, BARBUF.y);"""

icon_anchor = """            button.iconTex =
                g_pHyprRenderer->renderText(button.icon, fgcol, std::round(button.size * 0.62 * scale), false, g_pGlobalState->config.barTextFont->value(), scaledButtonSize);"""
icon_repl = """            button.iconTex = renderStrawhatButtonIcon(button.icon, fgcol, std::max(8, (int)std::round(scaledButtonSize)));
            if (!button.iconTex)
                button.iconTex =
                    g_pHyprRenderer->renderText(button.icon, fgcol, std::round(button.size * 0.62 * scale), false, g_pGlobalState->config.barTextFont->value(), scaledButtonSize);"""

pos_anchor = """        const auto iconX = barBox->x + (BUTTONSRIGHT ? barBox->width - offset - scaledButtonSize / 2.0 : offset + scaledButtonSize / 2.0) - button.iconTex->m_size.x / 2.0;
        const auto iconY = barBox->y + barBox->height / 2.0 - button.iconTex->m_size.y / 2.0;
        CBox       pos   = {iconX, iconY, button.iconTex->m_size.x, button.iconTex->m_size.y};
        pos.round(); // snap to whole pixels, otherwise the icon is sampled at a half-pixel offset and blurs"""
pos_repl = """        CBox pos;
        if (std::abs(button.iconTex->m_size.x - std::round(scaledButtonSize)) <= 1.0 && std::abs(button.iconTex->m_size.y - std::round(scaledButtonSize)) <= 1.0) {
            pos = {barBox->x + (BUTTONSRIGHT ? barBox->w - offset - scaledButtonSize : offset), barBox->y + (barBox->h - scaledButtonSize) / 2.0, scaledButtonSize, scaledButtonSize};
        } else {
            const auto iconX = barBox->x + (BUTTONSRIGHT ? barBox->width - offset - scaledButtonSize / 2.0 : offset + scaledButtonSize / 2.0) - button.iconTex->m_size.x / 2.0;
            const auto iconY = barBox->y + barBox->height / 2.0 - button.iconTex->m_size.y / 2.0;
            pos              = {iconX, iconY, button.iconTex->m_size.x, button.iconTex->m_size.y};
        }
        pos.round(); // snap to whole pixels, otherwise the icon is sampled at a half-pixel offset and blurs"""

if cfg_col_anchor in deco and hov_anchor in deco and icon_anchor in deco and pos_anchor in deco:
    deco = deco.replace(cfg_col_anchor, cfg_col_repl, 1).replace(hov_anchor, hov_repl, 1).replace(icon_anchor, icon_repl, 1).replace(pos_anchor, pos_repl, 1)
    open(deco_path, "w", encoding="utf-8").write(deco)
    print("    Патч векторных Cairo-иконок кнопок hyprbars применён.")
else:
    print("    [!] Якоря Cairo-иконок barDeco.cpp не совпали; патч иконок пропущен.")

# --- 2. main.cpp: universal DragController live snap preview IPC + CSD auto-skip ---
inc_anchor = '#include "globals.hpp"'
inc_repl = """#include "globals.hpp"
#include <sys/socket.h>
#include <sys/un.h>
#include <fcntl.h>
#include <chrono>
#include <cstdlib>
#include <cstring>
#include <format>
#include <fstream>
#include <cctype>
#include <unordered_map>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/layout/LayoutManager.hpp>
#include <hyprland/src/layout/supplementary/DragController.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#ifndef NO_XWAYLAND
#include <hyprland/src/xwayland/XWayland.hpp>
#endif

static bool isStrawhatCsdWindow(PHLWINDOW window) {
    if (!window)
        return true;

    std::string app = window->metadata().appID();
    std::transform(app.begin(), app.end(), app.begin(), [](unsigned char c) { return (char)std::tolower(c); });
    if (app == "com.obsproject.studio" || app == "obs" || app == "opencode" || app.rfind("ai.opencode.", 0) == 0)
        return false;

    const auto& backend = window->backend();
    if (backend.traits().suggestsNoBorder)
        return true;

    static const char* kCsdExact[] = {
        "code", "code-oss", "code-insiders", "code-url-handler", "vscodium", "codium",
        "zen", "zen-browser", "app.zen_browser.zen",
        "zed", "dev.zed.zed",
        "steam", "lutris", "heroic",
        "nautilus", "gedit", "bottles", "flatseal", "loupe", "evince", "papers",
        "obsidian", "slack", "element", "signal",
        "discord", "vesktop", "armcord", "webcord",
        "linux-wallpaperengine",
    };
    for (const char* ex : kCsdExact) {
        if (app == ex)
            return true;
    }

    static const char* kCsdTokens[] = {
        "brave", "firefox", "librewolf", "floorp", "waterfox",
        "chromium", "google-chrome", "vivaldi", "opera", "microsoft-edge", "msedge",
        "cursor", "windsurf", "spotify",
        "org.telegram.", "org.gnome.", "gnome-", "org.cachyos.",
    };
    for (const char* tok : kCsdTokens) {
        if (app.find(tok) != std::string::npos)
            return true;
    }

    const pid_t pid = backend.pid();
    if (pid > 0) {
        std::ifstream f("/proc/" + std::to_string(pid) + "/maps");
        if (f.is_open()) {
            bool hasQt = false;
            bool hasStrictCsd = false;
            bool hasElectron = false;
            std::string line;
            while (std::getline(f, line)) {
                std::transform(line.begin(), line.end(), line.begin(), [](unsigned char c) { return (char)std::tolower(c); });
                if (line.find("libqt5") != std::string::npos || line.find("libqt6") != std::string::npos)
                    hasQt = true;
                if (line.find("libadwaita") != std::string::npos ||
                    line.find("libhandy") != std::string::npos ||
                    line.find("libxul") != std::string::npos ||
                    line.find("/brave") != std::string::npos ||
                    line.find("/chrome") != std::string::npos ||
                    line.find("/vivaldi") != std::string::npos ||
                    line.find("/opera") != std::string::npos ||
                    line.find("/msedge") != std::string::npos) {
                    hasStrictCsd = true;
                    break;
                }
                if (line.find("chromium") != std::string::npos || line.find("electron") != std::string::npos)
                    hasElectron = true;
            }
            if (hasStrictCsd || (hasElectron && !hasQt))
                return true;
        }
    }
    return false;
}

static bool g_strawhatDragActive = false;
static std::chrono::steady_clock::time_point g_strawhatLastDragSend{};

static void sendStrawhatIpc(const std::string& msg) {
    const char* xdg = std::getenv("XDG_RUNTIME_DIR");
    if (!xdg || !*xdg)
        return;
    std::string path = std::string(xdg) + "/strawhat.sock";
    if (path.size() >= sizeof(sockaddr_un::sun_path))
        return;
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0)
        return;
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    std::memcpy(addr.sun_path, path.c_str(), path.size() + 1);
    if (connect(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0) {
        (void)write(fd, msg.data(), msg.size());
    }
    close(fd);
}

static std::unordered_map<uintptr_t, CHyprSignalListener> g_strawhatMinListeners;

static void sendStrawhatMinimizeWindow(PHLWINDOW w) {
    if (!w || !w->backend().isMapped())
        return;
    const auto addr = std::format("0x{:x}", (uintptr_t)w.get());
    sendStrawhatIpc("{\\"cmd\\":\\"window\\",\\"action\\":{\\"type\\":\\"minimize-id\\",\\"id\\":\\"" + addr + "\\"}}\\n");
}

static void attachStrawhatMinimizeListener(PHLWINDOW window) {
    if (!window)
        return;
    const uintptr_t key = (uintptr_t)window.get();
    if (g_strawhatMinListeners.contains(key))
        return;
    PHLWINDOWREF weak = window;
    g_strawhatMinListeners.emplace(
        key,
        window->backend().m_events.stateRequest.listen([weak](const Desktop::View::SBackendStateRequest& req) {
            if (!req.minimized.value_or(false))
                return;
            if (auto w = weak.lock())
                sendStrawhatMinimizeWindow(w);
        }));
}

#ifndef NO_XWAYLAND
static CFunctionHook* g_strawhatXwmHook = nullptr;
using origStrawhatXwmClientMsg = void (*)(void*, xcb_client_message_event_t*);

static PHLWINDOW findStrawhatX11Window(uint32_t xid) {
    if (xid == 0)
        return nullptr;
    for (auto& w : Desktop::windowState()->windows()) {
        if (!w || !w->backend().isMapped())
            continue;
        const auto cid = w->backend().clientID();
        if (cid.type == Desktop::View::eBackendType::WINDOW_BACKEND_X11 && cid.id == xid)
            return w;
    }
    return nullptr;
}

static void hkStrawhatXwmClientMessage(void* thisptr, xcb_client_message_event_t* e) {
    if (e) {
        const auto moveAtom = HYPRATOMS["_NET_WM_MOVERESIZE"];
        if (moveAtom && e->type == moveAtom) {
            const uint32_t dir = e->data.data32[2];
            if (dir == 11) {
                if (g_layoutManager)
                    g_layoutManager->endDragTarget();
                return;
            }
            auto w = findStrawhatX11Window(e->window);
            if (!w)
                w = Desktop::focusState()->window();
            if (w && w->backend().isMapped() && g_layoutManager && w->layoutTarget()) {
                Desktop::focusState()->fullWindowFocus(w, Desktop::FOCUS_REASON_CLICK);
                if (dir == 8) {
                    g_layoutManager->beginDragTarget(w->layoutTarget(), MBIND_MOVE, std::nullopt, false);
                    return;
                }
                if (dir <= 7) {
                    static const Layout::eRectCorner kCorners[8] = {
                        Layout::CORNER_TOPLEFT,
                        Layout::CORNER_TOP,
                        Layout::CORNER_TOPRIGHT,
                        Layout::CORNER_RIGHT,
                        Layout::CORNER_BOTTOMRIGHT,
                        Layout::CORNER_BOTTOM,
                        Layout::CORNER_BOTTOMLEFT,
                        Layout::CORNER_LEFT,
                    };
                    g_layoutManager->beginDragTarget(w->layoutTarget(), MBIND_RESIZE, kCorners[dir], false);
                    return;
                }
            }
        }
        const auto chgAtom = HYPRATOMS["WM_CHANGE_STATE"];
        if (chgAtom && e->type == chgAtom && e->data.data32[0] == 3) {
            if (auto w = findStrawhatX11Window(e->window))
                sendStrawhatMinimizeWindow(w);
        }
    }
    if (g_strawhatXwmHook && g_strawhatXwmHook->m_original)
        ((origStrawhatXwmClientMsg)g_strawhatXwmHook->m_original)(thisptr, e);
}
#endif"""

init_anchor = 'static auto P5 = Event::bus()->m_events.config.reloaded.listen([&] { onConfigReloaded(); });'
init_repl = """static auto P5 = Event::bus()->m_events.config.reloaded.listen([&] { onConfigReloaded(); });
    static CHyprSignalListener s_dragMotionListener;
    static CHyprSignalListener s_dragEndedListener;
    if (g_layoutManager && g_layoutManager->dragController()) {
        s_dragMotionListener = g_layoutManager->dragController()->m_events.motion.listen([] {
            if (!g_layoutManager || !g_layoutManager->dragController())
                return;
            const auto& dc = g_layoutManager->dragController();
            if (dc->mode() != MBIND_MOVE || !dc->dragThresholdReached())
                return;
            const auto now = std::chrono::steady_clock::now();
            if (g_strawhatDragActive && std::chrono::duration_cast<std::chrono::milliseconds>(now - g_strawhatLastDragSend).count() < 25)
                return;
            g_strawhatLastDragSend = now;
            g_strawhatDragActive = true;
            const auto pos = g_pInputManager->getMouseCoordsInternal();
            sendStrawhatIpc(std::string("{\\"cmd\\":\\"drag_update\\",\\"x\\":") + std::to_string((int)pos.x) + ",\\"y\\":" + std::to_string((int)pos.y) + "}\\n");
        });
        s_dragEndedListener = g_layoutManager->dragController()->m_events.ended.listen([] {
            if (!g_strawhatDragActive)
                return;
            g_strawhatDragActive = false;
            sendStrawhatIpc("{\\"cmd\\":\\"drag_end\\"}\\n");
        });
    }
    static CHyprSignalListener s_destroyMinListener;
    s_destroyMinListener = Event::bus()->m_events.window.destroy.listen([](PHLWINDOWREF w) {
        if (auto p = w.lock())
            g_strawhatMinListeners.erase((uintptr_t)p.get());
    });
    for (auto& w : Desktop::windowState()->windows()) {
        if (w && w->backend().isMapped())
            attachStrawhatMinimizeListener(w);
    }
#ifndef NO_XWAYLAND
    {
        auto matches = HyprlandAPI::findFunctionsByName(PHANDLE, "handleClientMessage");
        for (const auto& m : matches) {
            if (m.demangled.find("CXWM::handleClientMessage") != std::string::npos) {
                g_strawhatXwmHook = HyprlandAPI::createFunctionHook(PHANDLE, m.address, (void*)&hkStrawhatXwmClientMessage);
                if (g_strawhatXwmHook)
                    g_strawhatXwmHook->hook();
                break;
            }
        }
    }
#endif"""

newwin_anchor = """static void onNewWindow(PHLWINDOW window) {
    if (true) {"""
newwin_repl = """static void onNewWindow(PHLWINDOW window) {
    if (!window)
        return;
    attachStrawhatMinimizeListener(window);
    if (isStrawhatCsdWindow(window))
        return;
    if (true) {"""

exit_anchor = '    Desktop::Rule::windowEffects()->unregisterEffect(g_pGlobalState->nobarRuleIdx);\n}'
exit_repl = """    Desktop::Rule::windowEffects()->unregisterEffect(g_pGlobalState->nobarRuleIdx);
    g_strawhatMinListeners.clear();
#ifndef NO_XWAYLAND
    if (g_strawhatXwmHook) {
        HyprlandAPI::removeFunctionHook(PHANDLE, g_strawhatXwmHook);
        g_strawhatXwmHook = nullptr;
    }
#endif
}"""

if inc_anchor in main and init_anchor in main:
    main = main.replace(inc_anchor, inc_repl, 1).replace(init_anchor, init_repl, 1)
    if exit_anchor in main:
        main = main.replace(exit_anchor, exit_repl, 1)
    if newwin_anchor in main:
        main = main.replace(newwin_anchor, newwin_repl, 1)
        print("    Патч автопропуска CSD-окон, минимизации CSD и XWayland move/resize применён.")
    else:
        print("    [!] Якорь onNewWindow не найден; патч CSD пропущен.")
    open(main_path, "w", encoding="utf-8").write(main)
    print("    Патч DragController live snap-preview применён.")
else:
    print("    [!] Якоря main.cpp не совпали; патч drag preview пропущен.")
PY

    if make -C "${tmp_dir}/hyprbars" all >"${tmp_dir}/build.log" 2>&1 && [[ -f "${tmp_dir}/hyprbars/hyprbars.so" ]]; then
      mkdir -p "$LIB_DIR"
      install -Dm755 "${tmp_dir}/hyprbars/hyprbars.so" "$HYPRBARS_DEST"
      HYPRBARS_UPDATED=1
      echo "    Установлен плагин: ${HYPRBARS_DEST}"
    else
      echo "    [!] Не удалось собрать hyprbars.so (последние строки лога):"
      tail -n 20 "${tmp_dir}/build.log" || true
      echo "    Продолжаю без hyprbars (будет работать встроенная компактная капсула кнопок)."
    fi
  fi
}

install_binary

if [[ "$INSTALL_OCR" -eq 1 ]]; then
  echo "==> Загрузка нейросетевых моделей PP-OCRv5 (${OCR_PACK})..."
  if ! "$BIN_DEST" ocr-install "$OCR_PACK"; then
    echo "    [!] Не удалось скачать модели PP-OCRv5 (нет сети?). При наличии tesseract OCR всё равно будет работать."
  fi
fi

build_hyprbars

echo "==> Применение конфигурации (${COMP}, mode=${MODE})..."
"$BIN_DEST" setup --compositor "$COMP" --mode "$MODE" --apply

ensure_compositor_env
if [[ "$HYPRBARS_UPDATED" -eq 1 && -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]] && command -v hyprctl >/dev/null 2>&1; then
  hyprctl plugin unload "$HYPRBARS_DEST" >/dev/null 2>&1 || true
  hyprctl plugin load "$HYPRBARS_DEST" >/dev/null 2>&1 || true
fi

reload_compositor

echo "==> Перезапуск демона strawhat..."
ensure_compositor_env
if [[ -n "${WAYLAND_DISPLAY:-}" ]]; then
  "$BIN_DEST" quit >/dev/null 2>&1 || true
  for _ in $(seq 1 15); do
    pgrep -x strawhat >/dev/null 2>&1 || break
    sleep 0.1
  done
  nohup "$BIN_DEST" daemon >/tmp/strawhat-daemon.log 2>&1 </dev/null &
  for _ in $(seq 1 30); do
    if "$BIN_DEST" status >/dev/null 2>&1; then
      break
    fi
    sleep 0.1
  done
  echo "==> Статус:"
  "$BIN_DEST" status || true
else
  echo "    Wayland-сессия не найдена; демон запустится автоматически при входе."
fi

if [[ -n "$SCRIPT_DIR" ]]; then
  UNINSTALL_CMD="${SCRIPT_DIR}/install.sh --uninstall"
else
  UNINSTALL_CMD="curl -fsSL https://raw.githubusercontent.com/${REPO}/main/install.sh | bash -s -- --uninstall"
fi

cat <<EOF

Готово! strawhat установлен и настроен:
  Бинарник:   ${BIN_DEST}
  OCR-модели: ${DATA_DIR}/ocr
  Hyprbars:   ${HYPRBARS_DEST} (если собран)
  Удаление:   ${UNINSTALL_CMD}
EOF
