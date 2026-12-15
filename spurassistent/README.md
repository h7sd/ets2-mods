# Spurassistent für Euro Truck Simulator 2

Hält deinen LKW in der Mitte der Spur, auch in Kurven. Er kennt die Fahrspuren aus den Kartendateien des Spiels.

**Achtung: Im Spiel selbst ist er noch nicht getestet**, nur in einer Simulation auf den echten Straßen der Karte. Mach die erste Fahrt allein, auf einer leeren Autobahn und mit den Händen am Lenkrad.

## Einbauen

Am einfachsten geht es im [ETS2 Save Manager](https://github.com/h7sd/ets2-save-manager): Spiel beenden, Reiter „Online-Mods“ öffnen, beim Spurassistenten auf „Installieren“ klicken.

Von Hand:

1. Spiel beenden.
2. Im Spielordner unter `bin\win_x64` einen Ordner `plugins` anlegen, falls er fehlt. Den Spielordner findest du in Steam: Rechtsklick auf das Spiel, „Verwalten“, „Lokale Dateien durchsuchen“.
3. [spurassistent.dll](https://github.com/h7sd/ets2-mods/releases/download/mods/spurassistent.dll) herunterladen und dort hineinlegen.

Danach auf beiden Wegen:

1. Spiel starten. Fragt es nach erweiterten SDK-Funktionen, mit OK bestätigen.
2. Den eingebauten Spurhalteassistenten in den Spieloptionen ausschalten, sonst lenken beide.

**Einstellungen:** Ohne weitere Datei gelten die Vorgaben. Willst du etwas ändern, lade [spurassistent.ini](https://github.com/h7sd/ets2-mods/releases/download/mods/spurassistent.ini) herunter, leg sie neben die DLL und öffne sie mit dem Editor. Änderungen gelten ab dem nächsten Spielstart. Bei einer neuen Fassung wird nur die DLL ersetzt, deine Einstellungen bleiben.

Zum Entfernen löschst du beide Dateien wieder. „Entfernen“ im Manager nimmt die DLL heraus, eine übrige `spurassistent.ini` stört nicht.

## Fahren

- **F8** schaltet ein und aus, aber nur allein gedrückt. Strg+F8, zum Beispiel für das Menü von CabPlay, schaltet ihn nicht um. Eine andere Taste oder einen Knopf am Lenkrad stellst du in `spurassistent.ini` ein.
- Er übernimmt ab 20 km/h, sobald du ungefähr in der Spurmitte fährst. Dann hörst du einen kurzen Ton. Lass das Lenkrad erst danach langsam los.
- Lenkst, blinkst oder bremst du, gibt er ab. Seine Lenkung ist nach höchstens einer halben Sekunde ganz weg. Nach ungefähr 1,5 Sekunden Ruhe übernimmt er von selbst wieder.
- Vor Kreuzungen und unklaren Abzweigungen warnt er gut drei Sekunden vorher und gibt dann ab.
- Gas, Bremse und Spurwechsel bleiben bei dir. Er sagt nur Bescheid, wenn du für die nächste Kurve zu schnell bist.

**Wichtig in Kurven:** Dein Lenkrad steht in der Mitte, während er lenkt. Blinkst oder bremst du in einer Kurve, musst du sofort selbst einlenken. In der Simulation war der LKW bei 80 km/h sonst nach gut 2 Sekunden an der Linie.

## Grenzen

- Er sieht keine anderen Fahrzeuge und bremst nie.
- Zufällige Baustellen, Unfälle und Umleitungen kennt er nicht. Dort selbst lenken.
- Karten-Mods wie ProMods liest er nicht. Auf solchen Straßen nicht benutzen.
- In sehr engen Kehren weicht er bis etwa 1 m von der Mitte ab, der Auflieger noch etwas mehr. Kehren um 10 m Radius und enger, zum Beispiel auf Zufahrten, solltest du selbst lenken.
- **TruckersMP:** Die Regeln verbieten Werkzeuge, die das Spielen verändern, mit Sperren ab sechs Monaten. Dort nicht benutzen oder vorher den Support fragen. Am sichersten nimmst du die beiden Dateien vorher heraus.

## Testergebnisse

Simuliert mit 1000 zufälligen Fahrten auf den echten Straßen des Spiels, mit verschiedenen LKW, Seitenwind und schiefem Start. Die ersten sechs Sekunden nach dem schiefen Start zählen nicht mit. Zum Vergleich: Bis die Räder die Linie berühren, ist etwa 1 m Platz.

| Abstand von der Spurmitte | Autobahn (1004 km) | Landstraße (401 km) |
|---|---|---|
| typisch | 3 cm | 4 cm |
| in 99 % der Zeit unter | 27 cm | 47 cm |
| größter Wert | 80 cm | 1,66 m |

Auf der Autobahn blieb er in jeder Fahrt in der Spur. Auf der Landstraße lag er in 4 von 500 Fahrten über 1 m, immer in Kehren mit 7 bis 14 m Radius. In der engsten gab er ab.

Außerdem lädt ein Probelauf die fertige DLL wie das Spiel und prüft Anmelden, Lenken, Blinken, Bremsen, Gegenlenken, Tasten und Pause. Alles bestanden. Einzelwerte stehen in [ergebnis.md](ergebnisse/ergebnis.md) und [probelauf.txt](ergebnisse/probelauf.txt).

## Noch nicht im Spiel geprüft

- ob Richtung und Stärke der Lenkung stimmen. Die Stärke misst er beim Fahren selbst nach.
- ob die Kraftrückmeldung das losgelassene Lenkrad mitdreht und er das für deinen Eingriff hält. Dann in der `spurassistent.ini` den Wert `uebernahme` auf 2 setzen.
- Lenkradknopf, Töne und die Abfrage der Taste
- Verhalten im Konvoi

Zieht der LKW beim ersten Einschalten in die falsche Richtung: gegenlenken, F8 drücken und Bescheid geben. Für die Fehlersuche `aufzeichnung = 1` setzen und einmal fahren. Dann helfen `spurassistent.log` und `spurassistent_fahrt.csv` neben der DLL weiter.

## Selbst bauen

Mit Rust (windows-gnu), im Ordner `spurassistent`:

```powershell
powershell -ExecutionPolicy Bypass -File .\bauen.ps1
```

Die fertigen Dateien liegen danach im Ordner `fertig`. Mit `-Testen` laufen auch alle Tests. Wie er arbeitet und warum dieser Weg, steht in [MACHBARKEIT.md](MACHBARKEIT.md).

Der Assistent nutzt die offizielle Plugin-Schnittstelle des Spiels (SCS SDK, © SCS Software, MIT-Lizenz). Zum Lesen der Karte verwendet er das Paket [miniz_oxide](https://crates.io/crates/miniz_oxide) und einen Nachbau von [CityHash](https://github.com/google/cityhash) (© Google, MIT-Lizenz). Er ändert keine Spieldateien.

## Änderungen

- **0.1.1:** Strg+F8 mit zuerst losgelassenem Strg schaltete den Assistenten ungewollt um. Dasselbe passierte, wenn F8 beim Zurückwechseln ins Spiel noch unten war. Beides ist behoben.
- **0.1.0:** erste Fassung
