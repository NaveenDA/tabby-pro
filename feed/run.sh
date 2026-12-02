#!/bin/bash
# Run the screen with the Rust feed: lcd.cjs keeps the page and its data up to date, tabby-feed takes and sends the pictures.
# Stop with Ctrl+C (or SIGTERM): the Rust feed stops first, then lcd.cjs blanks the screen and exits.
#   FPS=10 JPEG_QUALITY=65 feed/run.sh
set -u
cd "$(dirname "$0")/.." || exit 1
feed=feed/target/release/tabby-feed
if [ ! -x "$feed" ]; then
  echo "Build the feed first: (cd feed && cargo build --release)" >&2
  exit 1
fi
if pgrep -f "node lcd.cjs" >/dev/null; then
  echo "A feed is already running (node lcd.cjs). Stop it from the menu bar first: two feeds fight over the screen." >&2
  exit 1
fi
export CDP_PORT="${CDP_PORT:-9333}"

CAPTURE=rust node lcd.cjs &
node_pid=$!
"$feed" &
feed_pid=$!

stop() {
  kill "$feed_pid" 2>/dev/null
  wait "$feed_pid" 2>/dev/null
  kill "$node_pid" 2>/dev/null
  wait "$node_pid" 2>/dev/null
  exit 0
}
trap stop INT TERM

# If either half exits, stop the other: one without the other shows nothing. (macOS bash 3.2 has no `wait -n`.)
while kill -0 "$node_pid" 2>/dev/null && kill -0 "$feed_pid" 2>/dev/null; do
  sleep 1
done
stop
