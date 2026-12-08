#!/bin/bash
# Claude Code hook (SessionEnd): tells Tabby Pro that a session closed, so it leaves the board at once
# instead of sitting there until six hours of silence have passed.
# Only the session id goes to the feed, on this Mac (port 47323). Nothing else leaves the hook.
#
# Set in ~/.claude/settings.json under hooks.SessionEnd. To remove it, delete that entry.

input=$(cat)
sid=$(printf '%s' "$input" | jq -r '.session_id // empty' 2>/dev/null)
[ -z "$sid" ] && exit 0
# Nothing to tell while this machine is switched off ("tabby-pro off") or the screen is stopped.
[ -e "$HOME/.config/tabby-pro/off" ] || [ -e "$HOME/.config/tabby-pro/screen-off" ] && exit 0

curl -s -m 2 -X POST -H 'content-type: application/json' \
  -d "$(jq -n --arg s "$sid" '{session_id: $s}')" \
  "http://127.0.0.1:${DISPLAY_STATUS_PORT:-47323}/ended" >/dev/null 2>&1

exit 0
