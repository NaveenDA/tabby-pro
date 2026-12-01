#!/bin/bash
# Claude Code hook: tells Tabby Pro's work map server (workmap/server.cjs, port 47321) what the session is doing, so the
# board can draw it. Set in ~/.claude/settings.json for the events listed in the README (PreToolUse, PostToolUse, ...).
#
# Fire and forget, on this Mac only: the hook's JSON is posted in the background and the hook ends at once, so Claude never
# waits for it, and with the server down nothing happens. It prints nothing, so it never decides anything for Claude.
# The server keeps a short name of each call (a file's last two path parts, a host, Claude's own description), never its content.
#
# To remove: delete its entries from ~/.claude/settings.json.

input=$(cat)
(printf '%s' "$input" | curl -s -m 2 -o /dev/null -X POST \
  -H 'content-type: application/json' --data-binary @- \
  "http://127.0.0.1:${WORK_MAP_PORT:-47321}/event" >/dev/null 2>&1 &)
exit 0
