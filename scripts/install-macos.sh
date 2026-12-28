#!/usr/bin/env bash
set -euo pipefail

REPO="fang-unknown/xiaoju-desk-app"
APP_NAME="XiaoJu Desk.app"
TARGET_DIR="/Applications"

echo "==> 正在检测本机架构..."
ARCH="$(uname -m)"
case "$ARCH" in
  arm64|aarch64)
    ARCH_PATTERN="aarch64"
    ARCH_LABEL="Apple Silicon (arm64)"
    ;;
  x86_64)
    ARCH_PATTERN="x64"
    ARCH_LABEL="Intel (x86_64)"
    ;;
  *)
    echo "不支持的 macOS 架构: $ARCH" >&2
    exit 1
    ;;
esac
echo "    检测到: $ARCH_LABEL"

if [[ -n "${XIAOJU_DMG_URL:-}" ]]; then
  DOWNLOAD_URL="$XIAOJU_DMG_URL"
  TAG_NAME="${XIAOJU_TAG_NAME:-local-test}"
  echo "==> 使用指定测试镜像: ${DOWNLOAD_URL}"
else
  echo "==> 正在查询 GitHub Releases 最新版本..."
  RELEASE_JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" "https://api.github.com/repos/${REPO}/releases/latest")"

  DOWNLOAD_URL="$(python3 -c '
import json, sys
data = json.load(sys.stdin)
arch = sys.argv[1]
assets = data.get("assets") or []
# Prefer exact arch match .dmg
for a in assets:
    name = (a.get("name") or "").lower()
    if name.endswith(".dmg") and arch in name:
        print(a.get("browser_download_url", ""))
        sys.exit(0)
# Fallback to any .dmg
for a in assets:
    name = (a.get("name") or "").lower()
    if name.endswith(".dmg"):
        print(a.get("browser_download_url", ""))
        sys.exit(0)
' "$ARCH_PATTERN" <<< "$RELEASE_JSON")"

  TAG_NAME="$(python3 -c 'import json, sys; print(json.load(sys.stdin).get("tag_name", ""))' <<< "$RELEASE_JSON")"
fi

if [[ -z "$DOWNLOAD_URL" ]]; then
  echo "未在最新 Release (${TAG_NAME:-unknown}) 中找到适合 ${ARCH_LABEL} 的 .dmg 安装包。" >&2
  echo "请前往 https://github.com/${REPO}/releases 查看。" >&2
  exit 1
fi

TMP_DIR="$(mktemp -d /tmp/xiaoju-install.XXXXXX)"
DMG_PATH="${TMP_DIR}/XiaoJuDesk.dmg"
MOUNT_DIR="${TMP_DIR}/mount"
mkdir -p "$MOUNT_DIR"

cleanup() {
  hdiutil detach "$MOUNT_DIR" -quiet >/dev/null 2>&1 || true
  rm -rf "$TMP_DIR" >/dev/null 2>&1 || true
}
trap cleanup EXIT

echo "==> 正在下载 ${TAG_NAME} (${ARCH_LABEL})..."
curl -fL --progress-bar "$DOWNLOAD_URL" -o "$DMG_PATH"

echo "==> 正在挂载镜像并安装到 ${TARGET_DIR}/${APP_NAME}..."
hdiutil attach "$DMG_PATH" -nobrowse -readonly -quiet -mountpoint "$MOUNT_DIR"

SRC_APP="$(find "$MOUNT_DIR" -maxdepth 2 -name "*.app" -print -quit)"
if [[ -z "$SRC_APP" ]]; then
  echo "镜像中未找到 .app 文件。" >&2
  exit 1
fi

# Quit running XiaoJu Desk gracefully before replacing
if pgrep -x "xiaoju-desk-app" >/dev/null 2>&1; then
  echo "==> 正在关闭运行中的 XiaoJu Desk..."
  osascript -e 'quit app "XiaoJu Desk"' >/dev/null 2>&1 || true
  sleep 1
  pkill -x "xiaoju-desk-app" >/dev/null 2>&1 || true
fi

DEST_APP="${TARGET_DIR}/${APP_NAME}"
rm -rf "$DEST_APP"
ditto "$SRC_APP" "$DEST_APP"
xattr -cr "$DEST_APP" >/dev/null 2>&1 || true

echo "==> 安装完成！正在启动 XiaoJu Desk..."
open "$DEST_APP"
echo "✓ 已安装 ${TAG_NAME} 到 ${DEST_APP}（无隔离标记，可直接打开）"
