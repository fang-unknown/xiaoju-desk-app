#!/bin/bash
# Called after staging, with the previous app still intact.
set -eu
old_pid=$1
stage=$2
target="/Applications/XiaoJu Desk.app"
for ((i=0; i<100; i++)); do
  if ! kill -0 "$old_pid" 2>/dev/null; then break; fi
  sleep 0.1
done
if kill -0 "$old_pid" 2>/dev/null; then exit 1; fi
if [[ -e "$target" ]]; then mv "$target" "$stage/previous.app"; fi
if mv "$stage/XiaoJu Desk.app" "$target" && /usr/bin/open "$target"; then
  sleep 3
  if pgrep -f '^/Applications/XiaoJu Desk[.]app/Contents/MacOS/xiaoju-desk-app( |$)' >/dev/null; then
    rm -rf "$stage/previous.app"
    rmdir "$stage"
    exit 0
  fi
fi
if [[ -e "$target" ]]; then mv "$target" "$stage/failed.app"; fi
if [[ -e "$stage/previous.app" ]]; then
  mv "$stage/previous.app" "$target"
  /usr/bin/open "$target"
fi
exit 1
