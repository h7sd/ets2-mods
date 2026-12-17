# ETS2 mods

Mods for Euro Truck Simulator 2. The [ETS 2 Manager](https://github.com/h7sd/ets2-manager) lists them in its
"Online mods" tab and installs them in the right place with one click.

| Mod | What it does | Status |
| --- | --- | --- |
| [Navi-Blick](navi-blick) | One key moves the camera smoothly to the sat nav display and back. | 0.1.2, loads in the real game, camera not yet checked there |
| [Spurassistent](spurassistent) | Lane assistant that keeps the truck in the middle of the lane. Not for TruckersMP. | 0.1.3, fixed with the help of a recorded trip, this version not yet driven in the real game |
| [Realistic Start & Clutch Physics](realistic-start-physics) | Less torque at low revs, for a harder start. | 0.1.0-alpha, test version |
| [RSP Anfahren](rsp-anfahren) | The clutch grips less while slipping. | 0.3, test version |
| [CabPlay](https://github.com/Ku3rb1s/CabPlay) | Puts Spotify, radio and navigation on the display in the truck. | By Ku3rb1s. Only the link is here. |

The finished files are under [Releases](https://github.com/h7sd/ets2-mods/releases/tag/mods).

## Adding a mod

1. Upload the file to the release `mods`. Its name may only contain letters without accents, digits, dots,
   hyphens and underscores.
2. Add an entry to [katalog.txt](katalog.txt), the list that the manager reads.

```ini
[my-mod]
name = My mod
version = 1.0
art = mod
datei = my_mod.scs
sha256 = …
seite = https://github.com/h7sd/ets2-mods
text.en = What the mod does.
text.de = Was der Mod macht.
```

The names of the fields are German, because every version of the manager reads them that way:

- `art` (kind): `mod` goes into the mod folder (`.scs` or `.zip`), `plugin` into the game (`.dll`), `seite`
  (page) is only a link to a mod that is hosted elsewhere.
- `datei` (file): name of the file in the release.
- `sha256`: checksum of the file. GitHub shows it next to the file in the release. If it does not match, the
  manager does not install the file.
- `seite` (page): page with more information.
- `text.…`: description for each language. If a language is missing, the manager uses English.

A new version keeps the same file name. Then adjust `version` and `sha256`, and the manager offers the update.
Changes to the list are visible everywhere after five minutes at most.

Only upload mods that you made yourself or are allowed to pass on.
