# RSP Anfahren

Version 0.3 für ETS2 1.62. Die Kupplung greift beim Schleifen schwächer. Voll eingekuppelt ist sie
dafür fester verbunden. Gedacht für Kupplungspedal und H-Schaltung.

**Testversion:** Laut der Anleitung im Paket sind Laden und Fahrverhalten noch zu prüfen.

## Einbauen

Im [ETS2 Save Manager](https://github.com/h7sd/ets2-save-manager) im Reiter „Online-Mods“ auf
„Installieren“ klicken und den Mod danach im Reiter „Mods“ einschalten. Oder
[die Datei](https://github.com/h7sd/ets2-mods/releases/download/mods/RSP_Anfahren_0.3.scs)
herunterladen und nach `Dokumente\Euro Truck Simulator 2\mod` legen.

## Was sich ändert

Zwei Werte in `def/vehicle/physics.sii`:

| Wert | Spiel | Mod |
| --- | --- | --- |
| `manual_clutch_viscosity_factor` | 0.5 | 0.10 |
| `manual_clutch_connected_viscosity_factor` | 10.0 | 20.0 |

## Gut zu wissen

- Der Mod gilt für alle LKW mit Kupplungspedal.
- Andere Mods, die `physics.sii` ändern, vertragen sich nicht damit. Das gilt auch für den älteren
  Kupplungstest 0.2.
- [Realistic Start & Clutch Physics](../realistic-start-physics) kann gleichzeitig an sein.
- Das Abwürgen des Motors steckt nicht in diesem Mod, sondern in einem eigenen Programm. Das liegt hier
  nicht dabei.

Die ursprünglichen Physikdaten stammen von SCS Software.
