# Spurassistent: a lane assistant for Euro Truck Simulator 2

Keeps your truck in the middle of the lane, in bends too. It knows the lanes from the map files of the game.
"Spurassistent" is German for lane assistant.

**Careful: the steering has not been checked in the game itself yet**, only in a simulation on the real roads of the map.
Do the first trip alone, on an empty motorway and with your hands on the steering wheel.

## Installing

The easiest way is the [ETS 2 Manager](https://github.com/h7sd/ets2-manager): quit the game, open the "Online mods" tab
and click "Install" next to Spurassistent.

By hand:

1. Quit the game.
2. In the game folder under `bin\win_x64`, create a folder `plugins` if it is missing. You find the game folder in Steam:
   right-click the game, "Manage", "Browse local files".
3. Download [spurassistent.dll](https://github.com/h7sd/ets2-mods/releases/download/mods/spurassistent.dll) and put it
   there.

After that, for both ways:

1. Start the game. If it asks about advanced SDK features, confirm with OK.
2. Switch off the built-in lane keeping assistant in the game options, otherwise both of them steer.

**Settings:** without another file the defaults apply. If you want to change something, download
[spurassistent.ini](https://github.com/h7sd/ets2-mods/releases/download/mods/spurassistent.ini), put it next to the DLL and
open it with Notepad. Changes apply from the next start of the game. A new version only replaces the DLL, your settings
stay. Files from versions up to 0.1.1 with German names such as `taste` and `uebernahme` still work.

To remove it, delete both files again. "Remove" in the manager takes out the DLL, a leftover `spurassistent.ini` does no
harm.

## Driving

- **F8** switches it on and off, but only when pressed alone. Ctrl+F8, for example for the menu of CabPlay, does not switch
  it. You can set another key or a button on the steering wheel in `spurassistent.ini`.
- It takes over from 20 km/h as soon as you are driving roughly in the middle of the lane. You then hear a short sound. Only
  after that let go of the steering wheel slowly.
- If you steer, indicate or brake, it hands over. Its steering is completely gone after about half a second. After about 1.5
  seconds of calm it takes over again by itself.
- Before junctions and unclear forks it warns about three seconds ahead and then hands over.
- Throttle, brake and changing lanes stay with you. It only tells you if you are too fast for the next bend.

**Important in bends:** your steering wheel is centred while it steers. If you indicate or brake in a bend, you have to
steer yourself at once. Otherwise the truck was at the line after about 2 seconds at 80 km/h in the simulation.

## Limits

- It does not see other vehicles and never brakes.
- It does not know random road works, accidents and detours. Steer yourself there.
- It does not read map mods such as ProMods. Do not use it on such roads.
- In very tight hairpins it can drift more than 1 m from the middle, the trailer even further. You should steer hairpins
  with a radius of about 10 m and less yourself, for example on access roads.
- **TruckersMP:** the rules forbid tools that change the gameplay, with bans from six months. Do not use it there, or ask
  the support first. It is safest to take both files out before, or to switch the plugin off in the manager.

## Test results

Simulated with 1000 random trips on the real roads of the game, with different trucks, crosswind and a crooked start. The
first six seconds after the crooked start do not count. For comparison: there is about 1 m of room until the wheels touch
the line.

| Distance from the lane centre | Motorway (971 km) | Country road (369 km) |
|---|---|---|
| typical | 3 cm | 4 cm |
| 99 % of the time below | 28 cm | 52 cm |
| largest value | 72 cm | 1.38 m |

On the motorway it stayed in the lane on every trip. On country roads it was more than 1 m off in 4 of 500 trips, and one
trip ended because it was too far from the middle. The trailer was below 29 cm on the motorway and below 1.10 m on country
roads for 99 % of the time.

An earlier run with version 0.1.1 on a larger map (1004 km and 401 km) gave similar values: at most 80 cm on the motorway
and 1.66 m on country roads.

In addition, a test run loads the finished DLL the way the game does and checks registering, steering, indicating, braking,
steering against it, keys and pause. All passed. The single values are in [simulation.md](results/simulation.md) and
[test_run.txt](results/test_run.txt).

The real game (1.62.4.2) has loaded version 0.1.0 without errors.

## Not checked in the game yet

- whether direction and strength of the steering are right. It measures the strength itself while driving.
- whether the force feedback turns the released steering wheel along and it takes that for your intervention. In that case
  set `takeover` to 2 in `spurassistent.ini`.
- the button on the steering wheel, the sounds and reading the key
- how it behaves in a convoy

If the truck pulls in the wrong direction when you switch it on for the first time: steer against it, press F8 and open an
[issue](https://github.com/h7sd/ets2-mods/issues). To look into the problem, set `recording = 1` and drive once. Then
`spurassistent.log` and `spurassistent_trip.csv` next to the DLL help.

## Building it yourself

With Rust (windows-gnu), in the folder `spurassistent`:

```powershell
powershell -ExecutionPolicy Bypass -File .\build.ps1
```

The finished files are then in the folder `dist`. With `-Test` all tests run as well. How it works and why it is done this
way is explained in [FEASIBILITY.md](FEASIBILITY.md).

The assistant uses the official plugin interface of the game (SCS SDK, © SCS Software, MIT licence). To read the map it
uses the package [miniz_oxide](https://crates.io/crates/miniz_oxide) and a reimplementation of
[CityHash](https://github.com/google/cityhash) (© Google, MIT licence). It does not change any game files.

## Changes

- **0.1.2:** all texts in English, English names in the settings file. The recording is now called
  `spurassistent_trip.csv`. The driving has not changed.
- **0.1.1:** Ctrl+F8 with Ctrl released first switched the assistant by mistake. The same happened if F8 was still held
  while changing back to the game. Both are fixed.
- **0.1.0:** first version
