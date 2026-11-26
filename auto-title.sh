#!/bin/bash
# Claude Code hook (UserPromptSubmit): names a session so Tabby Pro can show "Fix the login bug" instead of "claude · 3c6c".
#
# 1. Straight away: if nobody has named the session, the first few words of your prompt become its title. A prompt that is too
#    short ("yes", "ok go") or a slash command is skipped, and the next prompt gets its turn.
# 2. After your third real prompt: a small model (Haiku, one short call, in the background) reads the three prompts and writes a
#    title of about four words that says what the work is about. It is applied on your next prompt, replacing the first-words title.
#    The call costs a little usage, once per session, and never delays you.
# 3. A name you set yourself (/rename, --name) is never touched. The hook remembers the titles it set; any other title is yours.
# 4. A title queued by hand (a file named after the session id in ~/.cache/tabby-pro/rename/) is applied once on the next prompt.
#    This is how Claude renames a chat when you ask.
#
# Set in ~/.claude/settings.json under hooks.UserPromptSubmit. To remove it, delete that entry.

# The background title call is itself a Claude Code run: it must not trigger this hook again.
[ -n "$TABBY_TITLE_RUN" ] && exit 0

input=$(cat)
sid=$(printf '%s' "$input" | jq -r '.session_id // empty' 2>/dev/null)
[ -z "$sid" ] && exit 0

cache="$HOME/.cache/tabby-pro"
state="$cache/titles"
mkdir -p "$state" "$cache/rename"

emit() {
  jq -n --arg t "$1" '{hookSpecificOutput: {hookEventName: "UserPromptSubmit", sessionTitle: $t}}'
}

# A queued title wins, and counts as one of ours.
queued="$cache/rename/$sid"
if [ -f "$queued" ]; then
  queued_title=$(head -n 1 "$queued")
  rm -f "$queued"
  if [ -n "$queued_title" ]; then
    printf '%s' "$queued_title" > "$state/$sid.ours"
    emit "$queued_title"
    exit 0
  fi
fi

# A title that is not one we set belongs to you: leave it alone.
current=$(printf '%s' "$input" | jq -r '.session_title // empty' 2>/dev/null)
ours=$(cat "$state/$sid.ours" 2>/dev/null)
[ -n "$current" ] && [ "$current" != "$ours" ] && exit 0

prompt=$(printf '%s' "$input" | jq -r '.prompt // ""' 2>/dev/null)

# Drop pasted blocks and image markers, then take the first line that has text.
line=$(printf '%s' "$prompt" \
  | perl -0pe 's/<pasted_content[^>]*>.*?<\/pasted_content>//gs; s/\[Image[^\]]*\]//g; s/<system-reminder>.*?<\/system-reminder>//gs' \
  | tr '\r' '\n' | sed -n 's/^[[:space:]]*//; /./{p;q;}')

# Slash commands and shell lines make poor titles.
case "$line" in /*|'!'*|'') exit 0 ;; esac

words=$(printf '%s' "$line" | wc -w | tr -d ' ')
[ "$words" -lt 3 ] && exit 0

# Keep each real prompt (shortened). The third one starts the model title.
printf '%s\n' "$(printf '%s' "$line" | cut -c1-300)" >> "$state/$sid.prompts"
count=$(wc -l < "$state/$sid.prompts" | tr -d ' ')

if [ "$count" -eq 3 ] && [ ! -f "$state/$sid.modelled" ] && command -v claude >/dev/null 2>&1; then
  touch "$state/$sid.modelled"
  (
    cd "$cache" || exit 0
    TABBY_TITLE_RUN=1 nohup bash -c '
      prompts=$(cat "$1")
      out=$(claude -p --model haiku --no-session-persistence --disable-slash-commands "Give a title for a chat, to be read at a glance on a small screen. At most 4 words, no quotes, no punctuation. Say what the work is about, not what the latest words were. The first three messages of the chat were:
$prompts
Reply with the title only." 2>/dev/null | head -n 1)
      out=$(printf "%s" "$out" | tr -d "\"" | sed "s/[[:punct:]]*$//" | cut -c1-40)
      [ ${#out} -ge 4 ] && printf "%s\n" "$out" > "$2"
    ' _ "$state/$sid.prompts" "$cache/rename/$sid" >/dev/null 2>&1 &
  )
fi

# No title yet: the first few words of the prompt.
if [ -z "$current" ]; then
  title=$(printf '%s' "$line" \
    | sed 's/[.!?]  *.*$//' \
    | awk '{ n = (NF < 7 ? NF : 7); for (i = 1; i <= n; i++) printf "%s%s", $i, (i < n ? " " : "") }' \
    | sed 's/[[:punct:]]*$//' \
    | awk '{ print toupper(substr($0, 1, 1)) substr($0, 2) }' \
    | cut -c1-48)
  if [ -n "$title" ]; then
    printf '%s' "$title" > "$state/$sid.ours"
    emit "$title"
  fi
fi
exit 0
