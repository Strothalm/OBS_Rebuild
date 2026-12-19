# mlgrt-Broadcast

Studio für die Schülerzeitung mit Superquelle (mehrere Laptops per LAN). Schlankes Studio zum Aufnehmen und Streamen für Windows, geschrieben in Rust.
Schlichtes Liquid-Glass-Design, standardmäßig schwarz, umschaltbar auf hell.

![Hauptfenster](docs/hauptfenster.png)

## Was es kann

- **Szenen und Quellen:** Bildschirm, einzelne Fenster, Webcam, Bild, Text, Farbfläche, Testbild.
  Quellen in der Vorschau mit der Maus verschieben und skalieren (mit Einrasten an Rändern und Mitte),
  zuschneiden, Deckkraft, sperren, ausblenden. Weiche Überblendung beim Szenenwechsel.
- **Aufnahme** mit dem Hardware-Encoder von Windows (H.264 oder HEVC, MP4), ohne Zusatzprogramm.
- **Livestream** über RTMP, RTMPS, SRT, RIST, UDP oder WHIP, mit Vorlagen für Twitch, YouTube,
  Kick und Facebook. **Multistream:** beliebig viele Ziele gleichzeitig, kodiert wird nur einmal.
  Der schnellste Encoder wird automatisch gewählt (NVIDIA, AMD, Intel, sonst CPU).
- **Audio-Mixer** mit Pegelanzeige, Fader, Stummschalten, Mithören und Geräteauswahl, beliebig viele Spuren
  (Mikrofone und Systemton).
- **Effekte pro Spur, live:** Rauschunterdrückung (RNNoise), Noise-Gate, Tonhöhe, Stimm-Charakter,
  3-Band-Equalizer mit Kurve, Kompressor, Echo, Hall, Spektrum-Anzeige.
- **Voice-Changer:** Studio-Stimme, Roboter, Monster, Mickymaus, Funkgerät, Telefon, Alien, Dämon,
  Echo-Halle, Kathedrale, Retro-Konsole.
- **Andockbare Panels:** Jeder Reiter lässt sich an den linken, rechten, oberen oder unteren Rand ziehen.
  Das Layout wird gespeichert, unter „Ansicht“ lässt es sich zurücksetzen.
- **Export als OBS-Szenensammlung** (Datei → Als OBS-Szenensammlung exportieren). In OBS über
  „Szenensammlung → Importieren“ öffnen. Szenen, Quellen, Positionen, Audiogeräte und die Filter
  Rauschunterdrückung, Noise-Gate, Equalizer, Kompressor und Lautstärke werden übernommen. Tonhöhe,
  Stimm-Charakter, Echo und Hall gibt es in OBS ohne Plugins nicht; Klarsicht sagt beim Export, was fehlt.
- **Szenen teilen:** alle oder ausgewählte Szenen (auf Wunsch mit Audiospuren und Effekten) als
  `.klarsicht`-Datei speichern oder direkt an verbundene Geräte schicken. Bilder werden mitgeschickt.
  Die andere Person importiert mit einem Klick.
- **Zusammenarbeit über LAN oder Internet:** Ein Gerät startet eine Sitzung, die anderen treten mit
  Adresse und Raumcode bei. Danach können alle gleichzeitig Szenen wechseln und Quellen bearbeiten.
  Audio, Einstellungen und Streamschlüssel bleiben auf jedem Gerät. Übers Internet den Port (Standard
  47800) im Router weiterleiten oder ein VPN wie Tailscale nutzen. Die Verbindung ist nicht verschlüsselt.
- **Design:** standardmäßig schwarz, oben mit „Hell“ oder in den Einstellungen umschaltbar.
- **Sparsam:** Quellen von Szenen, die nicht laufen, werden angehalten. Der belegte Arbeitsspeicher steht
  oben rechts.

- **ON AIR:** Regie-Ansicht nur zum Schalten, als Reiter oder eigenes Fenster (Strg+O, F11 Vollbild,
  z. B. auf einem zweiten Bildschirm). Links die Vorschau, rechts das Programm, das gerade gesendet
  wird, darunter alle Szenen als Kacheln. Klick legt eine Szene in die Vorschau, Leertaste schaltet sie
  mit Schnitt, Überblenden, Schieben oder Wischen live. Doppelklick oder „Direkt schalten“ schaltet sofort.
- **Zoom in der Vorschau:** Strg + Mausrad, Verschieben mit der mittleren Maustaste oder Leertaste + Ziehen.
  Nur für dich, Aufnahme und Zuschauer sehen weiter das ganze Bild.
- **Einführung** beim Start, mit „Ich weiß, was ich tue“ zum Überspringen und „Nicht mehr anzeigen“.
  Wieder aufrufbar unter Hilfe → Einführung.
- **Rückgängig und Wiederholen** (Strg+Z, Strg+Y) für Szenen und Quellen.

### Tastenkürzel (angelehnt an OBS, F1 zeigt alle)

| Kürzel | Wirkung |
|---|---|
| F9 / F10 | Aufnahme / Stream starten und beenden |
| Strg+1 … 9 | Szene sofort live schalten |
| 1 … 9, Leertaste | Szene in die Vorschau legen, Übergang ausführen (ON AIR) |
| Strg+M | Erstes Mikrofon stumm |
| Strg+Umschalt+S | Bildschirmfoto der Ausgabe |
| Strg+C / V / D | Quelle kopieren / einfügen / duplizieren |
| Strg+F / S / R / E | Anpassen / Strecken / Zurücksetzen / Eigenschaften |
| Strg+Z / Y | Rückgängig / Wiederholen |
| Strg+O, F11 | ON-AIR-Fenster, Vollbild |
| Strg+0 | Zoom zurücksetzen |

![ON AIR](docs/on-air.png)

![Effekte](docs/effekte.png)

![Helles Design](docs/hell.png)

## Starten

[`release/mlgrt-Broadcast v5.exe`](release/) herunterladen und starten, eine Installation ist nicht
nötig. Für den Livestream muss `ffmpeg.exe` neben `Klarsicht.exe` liegen, oder du trägst den Pfad in den
Einstellungen ein. Aufnahmen funktionieren auch ohne ffmpeg.

Projekt und Layout liegen unter `%APPDATA%\Klarsicht`.

## Selbst bauen

Mit Rust 1.95 oder neuer, unter Windows:

```bash
cargo build --release
```

Von Linux aus für Windows (MinGW):

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

Tests: `cargo test`
