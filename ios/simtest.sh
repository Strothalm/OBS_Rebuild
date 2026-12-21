#!/bin/bash
# Startet die App im iPad-Simulator, ruft die Vorführansichten auf und speichert Screenshots + Protokolle.
set -uo pipefail
cd "$(dirname "$0")/.."
mkdir -p dist/shots dist/logs
DEV=$(xcrun simctl list devices available -j | python3 -c '
import json,sys
d=json.load(sys.stdin)["devices"]
c=[x for k,v in d.items() if "iOS" in k for x in v if "iPad Pro" in x["name"] and "13" in x["name"]] or [x for k,v in d.items() if "iOS" in k for x in v if "iPad" in x["name"]]
print(c[0]["udid"])')
echo "Gerät: $DEV"
xcrun simctl boot "$DEV" || true
xcrun simctl bootstatus "$DEV" -b
xcrun simctl status_bar "$DEV" override --time 9:41 || true
xcrun simctl install "$DEV" dist/sim/mlgrt-Broadcast.app
BID=de.mlgrt.broadcast
touch /tmp/marker
DATA=""
shot() { # $1 Name, $2 Wartezeit, weitere = Umgebungsvariablen
  local name=$1 wait=$2; shift 2
  xcrun simctl terminate "$DEV" $BID 2>/dev/null
  env "$@" SIMCTL_CHILD_MLGRT_DEBUG=1 xcrun simctl launch --stdout="$PWD/dist/logs/$name.out" --stderr="$PWD/dist/logs/$name.err" "$DEV" $BID
  sleep "$wait"
  xcrun simctl io "$DEV" screenshot "dist/shots/$name.png"
  if ! pgrep -x mlgrt-broadcast >/dev/null; then
    echo "ABSTURZ bei $name"
    DATA=$(xcrun simctl get_app_container "$DEV" $BID data 2>/dev/null)
    echo "Datencontainer: $DATA"
    cat "$DATA/Library/Application Support/absturz.txt" "$DATA/Library/Application Support/startfehler.txt" 2>/dev/null | head -60
    tail -30 "$DATA/Library/Application Support/ios.log" 2>/dev/null
    tail -40 "dist/logs/$name.err"
  fi
}
# Selbsttest: Aufnahme (AVAssetWriter) und Stream (VideoToolbox + AAC + RTMP) an ffmpeg auf dem Mac.
if command -v ffmpeg >/dev/null || brew install ffmpeg >/dev/null 2>&1; then
  ffmpeg -hide_banner -loglevel warning -y -listen 1 -timeout 120 -i rtmp://127.0.0.1:19350/live/test -c copy dist/logs/stream-empfangen.flv 2> dist/logs/rtmp-server.txt &
  FFPID=$!
  sleep 2
  xcrun simctl terminate "$DEV" $BID 2>/dev/null
  SIMCTL_CHILD_MLGRT_SELFTEST=1 SIMCTL_CHILD_MLGRT_SELFTEST_URL=rtmp://127.0.0.1:19350/live/test xcrun simctl launch --stdout="$PWD/dist/logs/selbsttest.out" --stderr="$PWD/dist/logs/selbsttest.err" "$DEV" $BID
  for i in $(seq 1 30); do sleep 3; D=$(xcrun simctl get_app_container "$DEV" $BID data); grep -q FERTIG "$D/Documents/selbsttest.txt" 2>/dev/null && break; done
  if ! grep -q FERTIG "$D/Documents/selbsttest.txt" 2>/dev/null && pgrep -x mlgrt-broadcast >/dev/null; then
    echo "== Selbsttest hängt – Stack-Mitschnitt:"
    sample $(pgrep -x mlgrt-broadcast) 3 -file dist/logs/haenger.txt >/dev/null 2>&1
    grep -E "Thread_|mlgrt_broadcast::|Audio|VT|CoreMedia|AVF|lock|wait" dist/logs/haenger.txt | grep -v "^\s*$" | head -120
  fi
  grep -E "Stream|VideoToolbox|Selbsttest" "$D/Library/Application Support/ios.log" | head -20
  DATA=$(xcrun simctl get_app_container "$DEV" $BID data)
  echo "---- Selbsttest ----"; cat "$DATA/Documents/selbsttest.txt"
  cp "$DATA"/Documents/Aufnahmen/*.mp4 dist/logs/ 2>/dev/null
  for f in dist/logs/*.mp4 dist/logs/stream-empfangen.flv; do echo "== $f"; ffprobe -hide_banner "$f" 2>&1 | grep -E "Duration|Stream"; done
  sleep 3; kill $FFPID 2>/dev/null; echo "== RTMP-Server:"; tail -5 dist/logs/rtmp-server.txt
  echo "== App-Ausgabe:"; tail -20 dist/logs/selbsttest.err
  echo "== Absturz:"; cat "$D/Library/Application Support/absturz.txt" 2>/dev/null | head -30
  for r in $(find ~/Library/Logs/DiagnosticReports -newer /tmp/marker -name "mlgrt*" 2>/dev/null); do
    echo "== Bericht $r"; python3 -c "import json,sys;t=open(sys.argv[1]).read().split('\n',1)[1];d=json.loads(t);print(d.get('exception'));th=[x for x in d['threads'] if x.get('triggered')][0];[print(f.get('symbol','?'),f.get('imageIndex')) for f in th['frames'][:15]]" "$r" 2>&1 | head -25
    cp "$r" dist/logs/
  done
  xcrun simctl terminate "$DEV" $BID 2>/dev/null
  DATA=""
else
  echo "ffmpeg nicht installierbar – Selbsttest übersprungen"
fi

[ -n "${NUR_SELBSTTEST:-}" ] && { echo "Nur Selbsttest"; exit 0; }

# Erster Start mit Konsole (zeigt Panics direkt im Protokoll).
( xcrun simctl launch --console-pty "$DEV" $BID > dist/logs/konsole.txt 2>&1 & sleep 20; kill $! 2>/dev/null ) ; head -80 dist/logs/konsole.txt
shot 01-ladebildschirm 3
shot 02-hauptfenster 25
if [ -n "$DATA" ]; then echo "App läuft nicht – Vorführansichten übersprungen"; SKIP=1; fi
for v in main add addwin props transform multiview wizard filters capture timer clock; do
  [ -n "${SKIP:-}" ] && break
  shot "showcase-$v" 14 SIMCTL_CHILD_KLARSICHT_DEMO=1 SIMCTL_CHILD_MLGRT_SHOWCASE=$v
done
[ -z "${SKIP:-}" ] && shot settings 12
# Querformat (über die Simulator-App, wenn sie sich steuern lässt).
open -a Simulator; sleep 8
osascript -e 'tell application "Simulator" to activate' -e 'tell application "System Events" to key code 123 using command down' && sleep 3 || echo "Drehen nicht möglich"
[ -z "${SKIP:-}" ] && shot quer-hauptfenster 20 SIMCTL_CHILD_KLARSICHT_DEMO=1
[ -z "${SKIP:-}" ] && shot quer-showcase-main 14 SIMCTL_CHILD_KLARSICHT_DEMO=1 SIMCTL_CHILD_MLGRT_SHOWCASE=main SIMCTL_CHILD_KLARSICHT_DEMO=1 SIMCTL_CHILD_MLGRT_SETTINGS=video
xcrun simctl ui "$DEV" appearance dark || true
xcrun simctl spawn "$DEV" log show --last 15m --predicate 'process == "mlgrt-broadcast" OR eventMessage CONTAINS[c] "mlgrt"' --style compact > dist/logs/system.log 2>/dev/null || true
find ~/Library/Logs/DiagnosticReports -newer /tmp/marker -type f -exec cp {} dist/logs/ \; 2>/dev/null || true
DATA=$(xcrun simctl get_app_container "$DEV" $BID data 2>/dev/null)
echo "Datencontainer: $DATA"
if [ -n "$DATA" ]; then
  mkdir -p dist/logs/app-support dist/logs/documents
  cp -R "$DATA/Library/Application Support/." dist/logs/app-support/ || true
  cp -R "$DATA/Documents/." dist/logs/documents/ || true
fi
ls dist/logs
ls dist/shots
