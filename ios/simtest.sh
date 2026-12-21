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
shot() { # $1 Name, $2 Wartezeit, weitere = Umgebungsvariablen
  local name=$1 wait=$2; shift 2
  xcrun simctl terminate "$DEV" $BID 2>/dev/null
  env "$@" SIMCTL_CHILD_MLGRT_DEBUG=1 xcrun simctl launch --stdout="$PWD/dist/logs/$name.out" --stderr="$PWD/dist/logs/$name.err" "$DEV" $BID
  sleep "$wait"
  xcrun simctl io "$DEV" screenshot "dist/shots/$name.png"
  if ! xcrun simctl spawn "$DEV" launchctl list | grep -q "$BID"; then echo "ABSTURZ bei $name"; tail -40 "dist/logs/$name.err"; fi
}
shot 01-ladebildschirm 3
shot 02-hauptfenster 25
for v in main add addwin props transform multiview wizard filters capture timer clock; do
  shot "showcase-$v" 14 SIMCTL_CHILD_KLARSICHT_DEMO=1 SIMCTL_CHILD_MLGRT_SHOWCASE=$v
done
shot settings 12 SIMCTL_CHILD_KLARSICHT_DEMO=1 SIMCTL_CHILD_MLGRT_SETTINGS=video
xcrun simctl ui "$DEV" appearance dark || true
xcrun simctl spawn "$DEV" log show --last 10m --predicate 'process == "mlgrt-broadcast"' --style compact > dist/logs/system.log 2>/dev/null || true
cp ~/Library/Logs/DiagnosticReports/mlgrt* dist/logs/ 2>/dev/null || true
ls dist/shots
