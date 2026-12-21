#!/bin/zsh
# One honest navigation run: a cold file cache, a HOME nobody has used (no session database, no
# settings, nothing cached), the release app in its real window, and real key events.
#
#   scripts/stress/run.sh <shoot folder> <out dir> <hz> <keys> [left|right|both|jump] [repeat|tap]
#
# `both` holds → for <keys> presses, then ← for as many. `jump` presses ⌘→ (next batch).
#
# Writes <out>/trace.jsonl (one line per painted frame), <out>/rss.txt and <out>/app.log, then
# prints the analysis. Needs `sudo -n purge` and Accessibility for the key events.
set -eu
folder=$1 out=$2 hz=$3 count=$4 direction=${5:-right} mode=${6:-repeat}
root=${0:A:h:h:h}
app=$root/target/release/firstcut
keys=$root/target/stress/keys
if [[ ! -x $keys || $root/scripts/stress/keys.c -nt $keys ]]; then
  mkdir -p ${keys:h}
  clang -O2 -framework ApplicationServices -o $keys $root/scripts/stress/keys.c
fi
code=124; [[ $direction == left ]] && code=123
mods=-; [[ $direction == jump ]] && mods=cmd
mkdir -p $out; rm -f $out/trace.jsonl $out/rss.txt
home=$(mktemp -d ${TMPDIR:-/tmp}/firstcut-home.XXXXXX)
sync; sudo -n purge
started=$(python3 -c 'import time;print(time.time())')
HOME=$home FIRSTCUT_TRACE=$out/trace.jsonl $app $folder > $out/app.log 2>&1 &
pid=$!
# Full screen, the way the culling session is used: the window's own ⌃⌘F, pressed for real.
sleep 1
osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $pid) to true" >/dev/null
$keys 3 1 1 ctrl,cmd tap >/dev/null
sleep 1.5   # the full-screen animation
# A person starts holding the key about half a second after the first photograph appears.
python3 - "$out/trace.jsonl" <<'P'
import json, sys, time
deadline = time.time() + 30
while time.time() < deadline:
    try:
        lines = open(sys.argv[1]).read().splitlines()
    except FileNotFoundError:
        lines = []
    if any('"tier":"none"' not in l and '"phase":"Culling"' in l for l in lines):
        break
    time.sleep(0.05)
P
sleep 0.5
( while kill -0 $pid 2>/dev/null; do ps -o rss= -p $pid >> $out/rss.txt; sleep 0.25; done ) &
$keys $code $hz $count $mods $mode $out/sent.txt
if [[ $direction == both ]]; then
  $keys 123 $hz $count - $mode $out/sent-back.txt
  cat $out/sent-back.txt >> $out/sent.txt
  count=$((count * 2))
fi
sleep 2   # let the last photo settle, the way a person stops and looks
$keys 12 1 1 cmd tap >/dev/null   # Cmd+Q, so the trace is flushed
for _ in {1..50}; do kill -0 $pid 2>/dev/null || break; sleep 0.1; done
kill $pid 2>/dev/null || true
rm -rf $home
python3 $root/scripts/stress/analyze.py $out/trace.jsonl $out/rss.txt $hz $count $out/sent.txt
