# Navi-Blick

Eine Taste fährt die Kamera in Euro Truck Simulator 2 weich aufs Navi-Display und zoomt heran.
Noch einmal drücken, und sie fährt dorthin zurück, wo du vorher hingeschaut hast. Am Display ist
die Maus frei, du kannst es also anklicken.

Navi-Blick bewegt nur die Kamera. Spotify bringt die Mod
[CabPlay](https://github.com/Ku3rb1s/CabPlay) aufs Display.

## Einbauen

Am einfachsten geht es im [ETS2 Save Manager](https://github.com/h7sd/ets2-save-manager): Spiel
beenden, Reiter „Online-Mods“ öffnen, bei Navi-Blick auf „Installieren“ klicken.

Von Hand:

1. Spiel beenden.
2. [navi_blick.dll](https://github.com/h7sd/ets2-mods/releases/download/mods/navi_blick.dll)
   herunterladen und in diesen Ordner legen. Fehlt der Ordner `plugins`, leg ihn an.

   `Steam\steamapps\common\Euro Truck Simulator 2\bin\win_x64\plugins`

Beim nächsten Start meldet das Spiel, dass erweiterte SDK-Funktionen benutzt werden. Mit OK
bestätigen. Zum Entfernen löschst du die DLL wieder oder klickst im Manager auf „Entfernen“.

## Benutzen

| Taste | Was passiert |
| --- | --- |
| **P** | Zum Display, beim nächsten Druck zurück. Während der Fahrt kehrt die Kamera um. |
| **Alt+P** | Speichert den jetzigen Blick als Display-Blick für diesen LKW. |

Beim ersten Mal in einem LKW:

1. **P** drücken. Die Kamera fährt ungefähr dorthin, wo das Navi meistens sitzt.
2. Mit gedrückter rechter Maustaste genau aufs Display schauen.
3. **Alt+P** drücken. Ein Ton bestätigt das Speichern.

Falls du in CabPlay die Ecken des Displays einrichten musst: erst **P** drücken, dann einrichten.
So passt beides zusammen.

Schaust du mit der Maus weit vom Display weg, geht der Zoom von selbst aus.

## Einstellen

Beim ersten Start legt das Plugin diese Datei an:

`Dokumente\Euro Truck Simulator 2\navi-blick.ini`

Du kannst sie mit dem Editor öffnen. Änderungen gelten etwa eine Sekunde nach dem Speichern, auch
während das Spiel läuft.

- `taste`: die Taste für die Fahrt, zum Beispiel `P`, `Ö`, `F8`, `Num5` oder `Maus4`
- `speichern`: die Taste zum Speichern des Blicks
- `dauer`: Länge der Fahrt in Sekunden
- `zoom`: `ja` oder `nein`

Nimm keine Taste, die im Spiel schon etwas tut. Das Spiel bekommt den Tastendruck trotzdem mit.
**Ö** ist auf deutschen Tastaturen meist schon mit „Retarder erhöhen“ belegt.

Es zählt nur genau die eingestellte Kombination. Mit **Strg+Alt+P** pausierst du in CabPlay die
Musik, die Kamera und dein gespeicherter Blick bleiben dabei, wie sie sind. Für **Alt+P** nimmst du
die linke Alt-Taste, denn AltGr ist auf deutschen Tastaturen dasselbe wie Strg+Alt.

Liegt eine `navi-blick.ini` neben der DLL, gilt diese.

## Wenn etwas nicht klappt

Das Plugin schreibt in `Dokumente\Euro Truck Simulator 2\game.log.txt`. Such dort nach
`navi-blick`.

- **Nichts passiert:** Es geht nur in der Innenansicht (Taste 1) und nicht bei angehaltenem Spiel.
- **Der Zoom bleibt an:** In den Spieleinstellungen darf der Innenzoom nur wirken, solange die Taste
  gehalten wird. So ist es ab Werk.
- **Die Kamera fährt beim Schreiben im Chat los:** Das Plugin erkennt den Chat nicht. Nimm dann
  eine Taste, die du beim Schreiben nicht brauchst.

## Was getestet ist

- Die Dreh- und Zoomrechnung stammt aus der Spielversion 1.62.3.3.
- Ein Testprogramm (`examples/probefahrt.rs`) lädt die fertige DLL und verhält sich wie das Spiel.
  Hin, zurück, Umkehren, Pause, Außenansicht, LKW-Wechsel, Tastenwechsel und fremde
  Tastenkombinationen laufen dort bei 30, 60 und 165 Bildern pro Sekunde durch.
- **Im echten Spiel ist es noch nicht gelaufen**, auch nicht zusammen mit CabPlay oder in TruckersMP.

## Selbst bauen

Mit [Rust](https://rustup.rs):

```powershell
cargo build --release
```

```powershell
cargo test --lib
```

Das Plugin nutzt nur die offizielle Plugin-Schnittstelle des Spiels (SCS SDK, © SCS Software,
MIT-Lizenz) und keine fremden Pakete. Es ändert keine Spieldateien und greift nicht in den Speicher
des Spiels ein.
