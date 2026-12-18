# Klarsicht

Schlankes Studio zum Aufnehmen und Streamen für Windows, geschrieben in Rust.
Schlichtes Liquid-Glass-Design, standardmäßig schwarz, umschaltbar auf hell.

![Hauptfenster](docs/hauptfenster.png)

## Was es kann

- **Szenen und Quellen:** Bildschirm, einzelne Fenster, Webcam, Bild, Text, Farbfläche, Testbild.
  Quellen in der Vorschau mit der Maus verschieben und skalieren (mit Einrasten an Rändern und Mitte),
  zuschneiden, Deckkraft, sperren, ausblenden. Weiche Überblendung beim Szenenwechsel.
- **Aufnahme** mit dem Hardware-Encoder von Windows (H.264 oder HEVC, MP4), ohne Zusatzprogramm.
- **Livestream** zu Twitch, YouTube, Kick oder einem eigenen RTMP-Server, über ffmpeg.
  Der schnellste Encoder wird automatisch gewählt (NVIDIA, AMD, Intel, sonst CPU).
- **Audio-Mixer** mit Pegelanzeige, Fader, Stummschalten, Mithören und Geräteauswahl, beliebig viele Spuren
  (Mikrofone und Systemton).
- **Effekte pro Spur, live:** Rauschunterdrückung (RNNoise), Noise-Gate, Tonhöhe, Stimm-Charakter,
  3-Band-Equalizer mit Kurve, Kompressor, Echo, Hall, Spektrum-Anzeige.
- **Voice-Changer:** Studio-Stimme, Roboter, Monster, Mickymaus, Funkgerät, Telefon, Alien, Dämon,
  Echo-Halle, Kathedrale, Retro-Konsole.
- **Andockbare Panels:** Jeder Reiter lässt sich an den linken, rechten, oberen oder unteren Rand ziehen.
  Das Layout wird gespeichert, unter „Ansicht“ lässt es sich zurücksetzen.
- **Sparsam:** Quellen von Szenen, die nicht laufen, werden angehalten. Der belegte Arbeitsspeicher steht
  oben rechts.

Tastenkürzel: F9 Aufnahme, F10 Stream, Strg+1 bis 9 Szene wechseln.

![Effekte](docs/effekte.png)

## Starten

`Klarsicht.exe` aus den [Releases](../../releases) herunterladen und starten, eine Installation ist nicht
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
