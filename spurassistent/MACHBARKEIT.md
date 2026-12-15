# Machbarkeit und Belege

Stand: Spielversion 1.62.3.3, SCS SDK 1.17. Alles hier stammt aus den Spieldateien (nur gelesen), dem offiziellen SDK oder den angegebenen Seiten.

## Ergebnis

| Frage | Antwort |
|---|---|
| Kann man den eingebauten Assistenten besser einstellen? | Nein, es gibt keine Werte dafür |
| Darf ein Plugin lenken? | Ja, offiziell vorgesehen |
| Kennt ein Plugin die Fahrspur? | Nicht von SCS. Sie lässt sich aber genau aus den Kartendateien berechnen |
| Sieht ein Plugin zufällige Baustellen und Umleitungen? | Nein |

## Der eingebaute Assistent

- Es gibt nur: an/aus (`g_lane_assistant`), zwei Modi und die Tasten dafür. In `def.scs`, `base.scs`, `core.scs`, `base_share.scs`, `base_cfg.scs` und `version.scs` steht kein Wert für Stärke, Abstand oder Spurmitte.
- Laut dem Hilfetext im Spiel greift er nur über 55 km/h ein und lenkt erst, wenn der LKW die Spur zu verlassen droht. Er fährt also nicht in der Spurmitte.
- Der einzige verwandte Regler ist die Stärke der Kraftrückmeldung beim unterstützten Lenken (`c_ff_assist`). Er ändert nur das Gefühl am Lenkrad.

## Lenken per Plugin

- Das [SCS SDK 1.17](https://download.eurotrucksimulator2.com/scs_sdk_1_17.zip) (verlinkt im Modding-Wiki von SCS) hat zwei Teile: Telemetrie (Werte lesen) und Eingabe (Geräte anmelden). Plugins liegen als DLL in `bin\win_x64\plugins`.
- Ein Gerät der Art „semantical“ wirkt direkt auf eine Spielfunktion, ohne Tastenbelegung. Das SDK schreibt dazu: Steht in einer frischen `controls.sii` `semantical.<name>?0`, ist die Funktion wahrscheinlich unterstützt.
- In der `controls.sii` des Profils steht bei `steering` genau das: `… - semantical.steering?0`. Der Wert wird also zum Lenkrad **addiert**. Die Person kann jederzeit dagegenlenken.
- Vorzeichen: Im Lenkeingang ist rechts positiv, in der Telemetrie links. Das Plugin dreht das um.

## Die Fahrspur

Die Telemetrie liefert Ort, Richtung und Geschwindigkeit des LKW, aber keine Spur. Deshalb liest das Plugin beim Spielstart die Karte direkt aus den `.scs`-Archiven. Das dauert rund zwei Sekunden und läuft im Hintergrund. Nach einem Spielupdate liest es automatisch die neue Karte.

| Prüfung | Ergebnis |
|---|---|
| Straßen und Kreuzungen gelesen | 257.936 und 74.580, kein Eintrag ohne Zuordnung |
| Kurvenform gegen die gespeicherte Länge (6.000 Straßen) | 99 % mit weniger als 0,1 % Fehler |
| Kreuzungen an ihren Kartenpunkten | 99 % auf 3,4 cm genau |
| Berechnete Spuren gegen die Fahrlinien des Verkehrs im Spiel (343.557 Anschlüsse) | 97,8 % auf 15 cm genau, 1,8 % sind Linksverkehr und werden eigens behandelt |

**Breitenwechsel:** Wo der Mittelstreifen breiter oder schmaler wird, springt die Spur in den Daten um bis zu 3 m. Wie das Spiel das zeichnet, steht im SCS-Wiki nicht. Die Verkehrsschilder in der Karte verraten es: Sie stehen sonst 4,5 bis 5 m neben der Fahrbahn. Am Anfang der neuen Straße ist dieser Abstand um 3 m verschoben, am Ende wieder normal. Am besten passt ein weicher Übergang über die ganze Länge der neuen Straße. So rechnet das Plugin jetzt.

## TruckersMP

Die [Regeln](https://truckersmp.com/rules) nennen Plugins und Spurassistenten nicht ausdrücklich. §2.1 verbietet aber jede Art von Werkzeug, das das Spielen verändert, mit Sperren von sechs Monaten bis dauerhaft. Bei Unklarheiten entscheidet die Leitung (§1.11). Deshalb dort nicht benutzen, oder vorher den Support fragen. Für den eingebauten Konvoi-Modus von SCS habe ich kein Verbot gefunden, es gibt aber auch keine ausdrückliche Erlaubnis.

## So arbeitet er

1. Spur suchen: Ort und Richtung müssen zu einer Spur passen, sonst bleibt er aus. Er übernimmt auch nicht, während der LKW gerade aus der Spur driftet.
2. Die nächsten 60 bis 160 m Spur zusammensetzen und glätten.
3. Lenkeinschlag aus der Krümmung voraus berechnen und die Abweichung von der Mitte sanft zurückführen. Gemessen wird dabei, wie stark der LKW auf Lenkung reagiert und wie weit er in Kurven nach außen schiebt.
4. Den Anteil der Person aus der Lenkeingabe herausrechnen. Lenkt sie selbst, gibt er ab.
5. Endet die Spur oder ist eine Abzweigung nicht eindeutig, warnt er etwa drei Sekunden vorher und gibt dann ab.
