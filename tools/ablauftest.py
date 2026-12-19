import json, os, subprocess, sys, time
cfg, shots, mode = sys.argv[1], sys.argv[2], sys.argv[3]
proj = os.path.join(cfg, "mlgrt-Broadcast", "projekt.json")
def sh(*a): subprocess.run(list(a), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
def click(x, y):
    sh("xdotool", "mousemove", str(x), str(y)); time.sleep(0.3)
    sh("xdotool", "mousedown", "1"); time.sleep(0.09); sh("xdotool", "mouseup", "1"); time.sleep(0.9)
def focus():
    w = subprocess.run(["xdotool", "search", "--name", "mlgrt-Broadcast"], capture_output=True, text=True).stdout.split()
    if w: sh("xdotool", "windowfocus", "--sync", w[0])
def project():
    time.sleep(3); return json.load(open(proj))
env = dict(os.environ, KLARSICHT_DEMO="1", MLGRT_SHOWCASE=mode)
app = subprocess.Popen(["/home/user/obs_rebuild/target/release/mlgrt-broadcast"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(10)
ok = True
if mode == "timer":
    p = project()
    start = p["scenes"][p["active"]]["name"]
    time.sleep(8)
    p = project()
    now = p["scenes"][p["active"]]["name"]
    print(("OK   " if now == "Hauptszene" and start == "Showcase" else "FEHL ") + f"Countdown schaltet automatisch um ({start} → {now})")
    ok = now == "Hauptszene"
else:
    click(276, 835); click(315, 587); click(800, 245)
    focus(); sh("xdotool", "type", "Ticker"); time.sleep(0.4); sh("xdotool", "key", "Return"); time.sleep(2)
    sh("import", "-window", "root", os.path.join(shots, "flow-props.png"))
    p = project()
    names = [i["name"] for i in p["scenes"][p["active"]]["items"]]
    print(("OK   " if "Ticker" in names else "FEHL ") + f"Neue Textquelle „Ticker“ angelegt ({names})")
    ok = "Ticker" in names
app.terminate()
sys.exit(0 if ok else 1)
