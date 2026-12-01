#!/bin/bash
# Claude Code status line, set in ~/.claude/settings.json as "statusLine".
#
# Claude Code runs this after each message (and every few seconds) and sends the session's
# data as JSON on stdin: model, cost, time, lines changed, context use, your usage limits,
# prompt cache, pull request.
#
# It does two things:
#   1. Posts that JSON to the Tabby Pro feed (lcd.cjs) on this Mac, port 47323.
#      Fire and forget: if the feed is not running the post fails at once and nothing is shown.
#      Nothing leaves this machine.
#   2. Prints one short line for the terminal: model, context used, cost.
#      Or, given another status line command after it, hands that command the same JSON and prints its line instead, so
#      Tabby Pro can sit in front of a status line you already use:
#        "command": "/full/path/to/tabby-pro/statusline.sh /path/to/your/other-statusline.sh"
#
# To remove: delete the "statusLine" entry from ~/.claude/settings.json (or put the other command back on its own).

input=$(cat)
port="${DISPLAY_STATUS_PORT:-47323}"

# 1. Send it to the screen feed, in the background so the terminal never waits for it.
(printf '%s' "$input" | curl -s -m 1 -o /dev/null -X POST \
  -H 'content-type: application/json' --data-binary @- \
  "http://127.0.0.1:${port}/status" >/dev/null 2>&1 &)

# 2. The terminal line: the other status line's, if one was given.
if [ $# -gt 0 ]; then
  printf '%s' "$input" | "$@"
  exit $?
fi
printf '%s' "$input" | jq -r '
  [ (.model.display_name // "Claude"),
    ("ctx " + ((.context_window.used_percentage // 0) | floor | tostring) + "%"),
    ("$" + (((.cost.total_cost_usd // 0) * 100 | round) / 100 | tostring))
  ] | join(" · ")' 2>/dev/null || echo "Claude"
