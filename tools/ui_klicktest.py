#!/usr/bin/env python3
"""Klickt die Oberfläche von mlgrt-Broadcast per xdotool durch und prüft das Ergebnis in projekt.json.
Läuft innerhalb von xvfb-run (Bildschirm 1440x900). Aufruf: uitest.py <config-dir> <shot-dir>"""
import json, os, subprocess, sys, time

cfg, shots = sys.argv[1], sys.argv[2]
proj = os.path.join(cfg, "mlgrt-Broadcast", "projekt.json")
results = []

def sh(*a):
    subprocess.run(list(a), check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

def click(x, y, button=1):
    sh("xdotool", "mousemove", str(x), str(y))
    time.sleep(0.25)
    sh("xdotool", "mousedown", str(button))
    time.sleep(0.09)
    sh("xdotool", "mouseup", str(button))
    time.sleep(0.6)

def key(k):
    w = subprocess.run(["xdotool", "search", "--name", "mlgrt-Broadcast"], capture_output=True, text=True).stdout.split()
    if w:
        sh("xdotool", "windowfocus", "--sync", w[0])
    sh("xdotool", "key", k)
    time.sleep(0.6)

def shot(name):
    sh("import", "-window", "root", os.path.join(shots, f"ui-{name}.png"))

def project():
    time.sleep(3.0)  # Programm speichert alle 2 s
    with open(proj) as f:
        return json.load(f)

def check(name, ok, detail=""):
    results.append((name, ok, detail))
    print(("OK   " if ok else "FEHL ") + name + (f"  ({detail})" if detail else ""), flush=True)

env = dict(os.environ, KLARSICHT_DEMO="1", MLGRT_SHOWCASE="main")
app = subprocess.Popen(["/home/user/obs_rebuild/target/release/mlgrt-broadcast"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(10)
shot("start")
p = project()
names = [s["name"] for s in p["scenes"]]
check("Start: Showcase aktiv", names[p["active"]] == "Showcase", f"aktiv={names[p['active']]}")

# 1) Szenen anklicken
for idx, y in [(0, 648), (1, 688), (2, 728)]:
    click(70, y)
    p = project()
    check(f"Klick auf Szene „{names[idx]}“ schaltet um", p["active"] == idx, f"aktiv={names[p['active']]}")
shot("szenen")

# 2) Quelle anklicken und mit „−“ löschen
def items():
    q = project()
    return [i["name"] for i in q["scenes"][q["active"]]["items"]]
before = items()
click(330, 734)  # „Titel“ in der Quellenliste
shot("quelle-gewaehlt")
click(309, 835)  # „−“ unter den Quellen
shot("loeschen-dialog")
key("Return")
after = items()
check("Löschen mit Enter bestätigen", "Titel" in before and "Titel" not in after, f"nachher={after}")
if "Titel" in after:
    shot("nach-enter")
    click(589, 510)  # Knopf „Entfernen“
    after = items()
check("Quelle anklicken und löschen (Knopf)", "Titel" in before and "Titel" not in after, f"vorher={before} nachher={after}")
shot("nach-loeschen")

# 2b) Auge und Schloss an einer Quelle, Szene hinzufügen
def item(name):
    q = project()
    return next(i for i in q["scenes"][q["active"]]["items"] if i["name"] == name)
v0 = item("Countdown")["visible"]
shot("vor-auge")
click(460, 694)
check("Auge blendet Quelle aus/ein", item("Countdown")["visible"] != v0)
click(460, 694)
l0 = item("Countdown")["locked"]
click(433, 694)
check("Schloss sperrt Quelle", item("Countdown")["locked"] != l0)
click(433, 694)
n0 = len(project()["scenes"])
click(31, 834)
check("„+“ legt neue Szene an", len(project()["scenes"]) == n0 + 1)
shot("neue-szene")
click(70, 728)  # zurück auf Showcase

# 3) Mixer: Stummschalten und Mithören anklicken
def track(name):
    return next(t for t in project()["tracks"] if t["name"] == name)
m0 = track("Mikrofon")["muted"]
click(519, 807)
check("Mixer: Mikrofon stumm per Klick", track("Mikrofon")["muted"] != m0)
click(519, 807)
h0 = track("Mikrofon")["monitor"]
click(553, 807)
check("Mixer: Mithören per Klick", track("Mikrofon")["monitor"] != h0)
click(553, 807)

# 3b) FX öffnet Effekte, „+ Anwendung“ öffnet die Programmauswahl
click(519, 839)
shot("fx")
click(543, 606)  # zurück zum Reiter „Audio-Mixer“
click(1010, 717)
shot("anwendung-menue")
key("Escape")

# 4) Zoom mit Strg + Mausrad in der linken oberen Ecke der Vorschau
sh("xdotool", "mousemove", "230", "160")
time.sleep(0.3)
sh("xdotool", "keydown", "ctrl")
for _ in range(6):
    sh("xdotool", "click", "4")
    time.sleep(0.15)
sh("xdotool", "keyup", "ctrl")
time.sleep(1.0)
shot("zoom-ecke")

app.terminate()
fails = [r for r in results if not r[1]]
print(f"\n{len(results) - len(fails)} von {len(results)} Prüfungen bestanden")
sys.exit(1 if fails else 0)
