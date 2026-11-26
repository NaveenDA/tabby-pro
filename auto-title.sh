#!/bin/bash
# Claude Code hook (UserPromptSubmit): gives a session a name if nobody has named it, so Tabby Pro can show
# "Fix the login bug" instead of "claude · 3c6c".
#
# - A name you set (/rename, --name) is never touched: Claude Code puts it in session_title, and this script stops there.
# - Otherwise it uses the first few words of your prompt. A prompt that is too short ("yes", "ok go") or a slash command is
#   skipped, and the next prompt gets its turn. Once a title is set, session_title is present and this stops running.
# - Nothing leaves this Mac and no model is called, so it costs no usage.
#
# Set in ~/.claude/settings.json under hooks.UserPromptSubmit. To remove it, delete that entry.

input=$(cat)

# A title queued for this session (a file named after the session id in ~/.cache/tabby-pro/rename/, holding the title) is
# applied once on the next prompt, even if the session already has a title. This is how Claude renames a chat on request.
sid=$(printf '%s' "$input" | jq -r '.session_id // empty' 2>/dev/null)
queued="$HOME/.cache/tabby-pro/rename/$sid"
if [ -n "$sid" ] && [ -f "$queued" ]; then
  queued_title=$(head -n 1 "$queued")
  rm -f "$queued"
  [ -n "$queued_title" ] && jq -n --arg t "$queued_title" '{hookSpecificOutput: {hookEventName: "UserPromptSubmit", sessionTitle: $t}}' && exit 0
fi

# Already named (by you or by this hook): leave it alone.
[ -n "$(printf '%s' "$input" | jq -r '.session_title // empty' 2>/dev/null)" ] && exit 0

prompt=$(printf '%s' "$input" | jq -r '.prompt // ""' 2>/dev/null)

# Drop pasted blocks and image markers, then take the first line that has text.
line=$(printf '%s' "$prompt" \
  | perl -0pe 's/<pasted_content[^>]*>.*?<\/pasted_content>//gs; s/\[Image[^\]]*\]//g; s/<system-reminder>.*?<\/system-reminder>//gs' \
  | tr '\r' '\n' | sed -n 's/^[[:space:]]*//; /./{p;q;}')

# Slash commands and shell lines make poor titles.
case "$line" in /*|'!'*|'') exit 0 ;; esac

words=$(printf '%s' "$line" | wc -w | tr -d ' ')
[ "$words" -lt 3 ] && exit 0

title=$(printf '%s' "$line" \
  | sed 's/[.!?]  *.*$//' \
  | awk '{ n = (NF < 7 ? NF : 7); for (i = 1; i <= n; i++) printf "%s%s", $i, (i < n ? " " : "") }' \
  | sed 's/[[:punct:]]*$//' \
  | awk '{ print toupper(substr($0, 1, 1)) substr($0, 2) }' \
  | cut -c1-48)

[ -z "$title" ] && exit 0

jq -n --arg t "$title" '{hookSpecificOutput: {hookEventName: "UserPromptSubmit", sessionTitle: $t}}'
