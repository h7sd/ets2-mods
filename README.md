# ETS2-Mods

Mods für Euro Truck Simulator 2. Der
[ETS2 Save Manager](https://github.com/h7sd/ets2-save-manager) zeigt sie ab Version 0.3.0 im Reiter
„Online-Mods“ und baut sie mit einem Klick an der richtigen Stelle ein.

| Mod | Was er macht | Stand |
| --- | --- | --- |
| [Navi-Blick](navi-blick) | Eine Taste fährt die Kamera weich aufs Navi-Display und wieder zurück. | 0.1.1, im echten Spiel noch nicht getestet |
| [Spurassistent](spurassistent) | Hält den LKW in der Spurmitte. Nicht für TruckersMP. | 0.1.1, im echten Spiel noch nicht getestet |
| [Realistic Start & Clutch Physics](realistic-start-physics) | Weniger Drehmoment bei niedriger Drehzahl, für ein schwereres Anfahren. | 0.1.0-alpha, Testversion |
| [RSP Anfahren](rsp-anfahren) | Die Kupplung greift beim Schleifen schwächer. | 0.3, Testversion |
| [CabPlay](https://github.com/Ku3rb1s/CabPlay) | Bringt Spotify, Radio und Navigation auf das Display im LKW. | Von Ku3rb1s. Hier steht nur der Link. |

Die fertigen Dateien liegen unter [Releases](https://github.com/h7sd/ets2-mods/releases/tag/mods).

## Einen Mod dazustellen

1. Die Datei beim Release `mods` hochladen. Der Name darf nur aus Buchstaben ohne Umlaute, Ziffern,
   Punkt, Binde- und Unterstrich bestehen.
2. In [katalog.txt](katalog.txt) einen Abschnitt ergänzen.

```ini
[mein-mod]
name = Mein Mod
version = 1.0
art = mod
datei = mein_mod.scs
sha256 = …
seite = https://github.com/h7sd/ets2-mods
text.de = Was der Mod macht.
text.en = What the mod does.
```

- `art`: `mod` kommt in den Mod-Ordner (`.scs` oder `.zip`), `plugin` ins Spiel (`.dll`), `seite` ist
  nur ein Link auf einen Mod, der woanders liegt.
- `sha256`: Prüfsumme der Datei. GitHub zeigt sie beim Release neben der Datei an. Stimmt sie nicht,
  installiert der Manager die Datei nicht.
- `text.…`: Beschreibung je Sprache. Fehlt eine Sprache, nimmt der Manager Englisch.

Eine neue Fassung bekommt denselben Dateinamen. Danach `version` und `sha256` anpassen, dann bietet
der Manager das Update an. Änderungen an der Liste sind nach höchstens fünf Minuten überall zu sehen.

Lade nur Mods hoch, die du selbst gemacht hast oder weitergeben darfst.
