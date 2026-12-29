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
    MACH_ARCH=arm64
    ARCH_LABEL="Apple Silicon (arm64)"
    ;;
  x86_64)
    ARCH_PATTERN="x64"
    MACH_ARCH=x86_64
    ARCH_LABEL="Intel (x86_64)"
    ;;
  *)
    echo "不支持的 macOS 架构: $ARCH" >&2
    exit 1
    ;;
esac
echo "    检测到: $ARCH_LABEL"

RELEASE_JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" "https://api.github.com/repos/${REPO}/releases/latest")"
ASSET="$(python3 -c '
import json, re, sys
data = json.load(sys.stdin)
tag = data["tag_name"]
if not re.fullmatch(r"v[0-9]+[.][0-9]+[.][0-9]+",tag):
    sys.exit("发行版本号无效")
name = f"XiaoJu.Desk_{tag[1:]}_{sys.argv[1]}.dmg"
url = f"https://github.com/{sys.argv[2]}/releases/download/{tag}/{name}"
for asset in data["assets"]:
    digest = asset.get("digest") or ""
    if asset["browser_download_url"] == url and re.fullmatch(r"sha256:[a-f0-9]{64}", digest):
        print(tag, url, digest[7:])
        break
else:
    sys.exit("未找到对应架构的安装包或可信 SHA-256，已保留原版本。")
' "$ARCH_PATTERN" "$REPO" <<< "$RELEASE_JSON")"
read -r TAG_NAME DOWNLOAD_URL EXPECTED <<< "$ASSET"

TMP_DIR="$(mktemp -d /tmp/xiaoju-install.XXXXXX)"
DMG_PATH="${TMP_DIR}/XiaoJuDesk.dmg"
MOUNT_DIR="${TMP_DIR}/mount"
mkdir -p "$MOUNT_DIR"

cleanup() {
  hdiutil detach "$MOUNT_DIR" -quiet >/dev/null 2>&1 || true
  rm -rf "$TMP_DIR" >/dev/null 2>&1 || true
}
trap cleanup EXIT

PUBLIC_KEY="$(cd "$(dirname "$0")" && pwd)/release-key.pem"
for item in SHA256SUMS SHA256SUMS.sig; do
  curl -fsSL --proto '=https' "https://github.com/$REPO/releases/download/$TAG_NAME/$item" -o "$TMP_DIR/$item"
done
openssl dgst -sha256 -verify "$PUBLIC_KEY" -signature "$TMP_DIR/SHA256SUMS.sig" "$TMP_DIR/SHA256SUMS"
grep -Fxq "$EXPECTED  ${DOWNLOAD_URL##*/}" "$TMP_DIR/SHA256SUMS" || { echo '发行签名与安装包不匹配' >&2; exit 1; }

echo "==> 正在下载 ${TAG_NAME} (${ARCH_LABEL})..."
curl -fL --progress-bar "$DOWNLOAD_URL" -o "$DMG_PATH"

printf '%s  %s\n' "$EXPECTED" "$DMG_PATH" | shasum -a 256 -c -
echo "==> 正在挂载镜像并安装到 ${TARGET_DIR}/${APP_NAME}..."
hdiutil attach "$DMG_PATH" -nobrowse -readonly -quiet -mountpoint "$MOUNT_DIR"

SRC_APP="$(find "$MOUNT_DIR" -maxdepth 2 -name "*.app" -print -quit)"
if [[ -z "$SRC_APP" ]]; then
  echo "镜像中未找到 .app 文件。" >&2
  exit 1
fi

DEST_APP="${TARGET_DIR}/${APP_NAME}"
STAGE="$(mktemp -d "$TARGET_DIR/.xiaoju.XXXXXX")"
ditto "$SRC_APP" "$STAGE/$APP_NAME"
lipo "$STAGE/$APP_NAME/Contents/MacOS/xiaoju-desk-app" -verify_arch "$MACH_ARCH"
if pgrep -x xiaoju-desk-app >/dev/null; then
  osascript -e 'quit app "XiaoJu Desk"' || true
  for ((i=0; i<50; i++)); do
    if ! pgrep -x xiaoju-desk-app >/dev/null; then break; fi
    sleep 0.1
  done
  if pgrep -x xiaoju-desk-app >/dev/null; then
    echo "请先退出 XiaoJu Desk，已保留旧版。" >&2
    exit 1
  fi
fi
if [[ -e "$DEST_APP" ]]; then mv "$DEST_APP" "$STAGE/previous.app"; fi
if mv "$STAGE/$APP_NAME" "$DEST_APP" && open "$DEST_APP"; then
  sleep 3
  if pgrep -f '^/Applications/XiaoJu Desk[.]app/Contents/MacOS/xiaoju-desk-app( |$)' >/dev/null; then
    rm -rf "$STAGE/previous.app"
    rmdir "$STAGE"
    echo "✓ 已安装 $TAG_NAME ($ARCH_LABEL)"
    exit 0
  fi
fi
if [[ -e "$DEST_APP" ]]; then mv "$DEST_APP" "$STAGE/failed.app"; fi
if [[ -e "$STAGE/previous.app" ]]; then
  mv "$STAGE/previous.app" "$DEST_APP"
  open "$DEST_APP"
fi
echo "新版启动失败，已取消升级。" >&2
exit 1
