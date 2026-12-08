#!/bin/bash
# Claude Code status line, set in ~/.claude/settings.json as "statusLine".
#
# Claude Code runs this after each message (and every few seconds) and sends the session's
# data as JSON on stdin: model, cost, time, lines changed, context use, your usage limits,
# prompt cache, pull request.
#
# It does two things:
#   1. Posts that JSON to the Tabby Pro screen (tabby-native) on this Mac, port 47323.
#      Fire and forget: if the feed is not running the post fails at once and nothing is shown.
#      Nothing leaves this machine.
#   2. Prints one short line for the terminal: model, context used, cost.
#
# To remove: delete the "statusLine" entry from ~/.claude/settings.json.

input=$(cat)
port="${DISPLAY_STATUS_PORT:-47323}"

# 1. Send it to the screen, in the background so the terminal never waits for it.
#    Over SSH the port is a reverse forward to the Mac. When the screen there is stopped, each post fails with
#    "couldn't connect" (curl exit 7) and the Mac's ssh client prints "connect_to 127.0.0.1 port 47323: failed"
#    over Claude's screen. Only then does the script pause posting for 10 minutes. A slow or timed-out post
#    (exit 28) is a blip, not a stopped screen, so it never pauses: a pause hides the session from the board,
#    which drops a session after two minutes without a status line.
#    On a VM, the screen on the Mac also says when it stops and starts (config "vms"): it creates screen-off here when
#    it stops, so nothing is sent at all, and removes it (and the pause) when it starts, so posting resumes at once.
down="$HOME/.cache/tabby-pro/feed-down"
#    "tabby-pro off" (the file off) stops it too, by hand, whatever the screen does.
if [ ! -e "$HOME/.config/tabby-pro/off" ] && [ ! -e "$HOME/.config/tabby-pro/screen-off" ] && [ -z "$(find "$down" -mmin -10 2>/dev/null)" ]; then
  (
    printf '%s' "$input" | curl -s -m 3 -o /dev/null -X POST \
      -H 'content-type: application/json' --data-binary @- \
      "http://127.0.0.1:${port}/status"
    code=$?
    # Three timeouts in a row (exit 28: the Mac asleep, or a half-dead SSH tab) pause it too; one never does.
    slow="${down%/*}/feed-slow"
    case $code in
      0) rm -f "$down" "$slow" ;;
      7) mkdir -p "${down%/*}" && touch "$down" ;;
      28)
        mkdir -p "${down%/*}"
        n=$(( $(cat "$slow" 2>/dev/null || echo 0) + 1 ))
        if [ "$n" -ge 3 ]; then touch "$down"; rm -f "$slow"; else echo "$n" > "$slow"; fi
        ;;
    esac
  ) >/dev/null 2>&1 &
fi

# 2. The terminal line.
printf '%s' "$input" | jq -r '
  [ (.model.display_name // "Claude"),
    ("ctx " + ((.context_window.used_percentage // 0) | floor | tostring) + "%"),
    ("$" + (((.cost.total_cost_usd // 0) * 100 | round) / 100 | tostring))
  ] | join(" · ")' 2>/dev/null || echo "Claude"
