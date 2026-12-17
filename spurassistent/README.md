# Spurassistent: a lane assistant for Euro Truck Simulator 2

Keeps your truck in the middle of the lane, in bends too. It knows the lanes from the map files of the game.
"Spurassistent" is German for lane assistant.

**Careful:** version 0.1.2 was recorded on one short trip in the game. It steered in the right direction, but often handed
over or switched off without a reason. Version 0.1.3 fixes that and has been checked against this recording and in the
simulation, **but not in the game itself yet**. Do the first trip alone, on an empty motorway and with your hands on the
steering wheel.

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
- If you steer, indicate or brake, it hands over. Its steering is completely gone after about half a second. After about a
  second of calm it takes over again by itself.
- A released steering wheel may stand a little beside the centre and turn against the bend because of its force feedback.
  The assistant compensates that.
- Before junctions and unclear forks it warns about three seconds ahead and then hands over.
- Throttle, brake and changing lanes stay with you. It only tells you if you are too fast for the next bend.

**Important in bends:** your steering wheel is centred while it steers. If you indicate or brake in a bend, you have to
steer yourself at once. Otherwise the truck was at the line after about 2 seconds at 80 km/h in the simulation.

## Limits

- It does not see other vehicles and never brakes.
- It does not know random road works, accidents and detours. Steer yourself there.
- It does not read map mods such as ProMods. Do not use it on such roads.
- In very tight bends it can drift more than 1 m from the middle, the trailer even further. If you are too fast there, it
  warns, and hands over with a sound if it does not make the bend. You should steer hairpins with a radius of about 10 m
  and less yourself, for example on access roads.
- **TruckersMP:** the rules forbid tools that change the gameplay, with bans from six months. Do not use it there, or ask
  the support first. It is safest to take both files out before, or to switch the plugin off in the manager.

## Test results

Simulated with 1000 random trips on the real roads of the game, with different trucks, crosswind, a crooked start and a
released steering wheel that behaves like in the recorded trip. The
first six seconds after the crooked start do not count. For comparison: there is about 1 m of room until the wheels touch
the line.

| Distance from the lane centre | Motorway (974 km) | Country road (384 km) |
|---|---|---|
| typical | 3 cm | 4 cm |
| 99 % of the time below | 29 cm | 52 cm |
| largest value | 87 cm | 1.95 m |

On the motorway it stayed in the lane on every trip. On country roads it was more than 1 m off in 6 of 500 trips, and three
trips ended because it was too far from the middle. The trailer was below 28 cm on the motorway and below 81 cm on country
roads for 99 % of the time.

In none of the 1000 trips did it take the released steering wheel for a person or switch off by mistake. With the same
steering wheel, version 0.1.2 did one or the other in 195 of 400 trips.

In addition, a test run loads the finished DLL the way the game does and checks registering, steering, indicating, braking,
steering against it, a released steering wheel with force feedback, keys and pause. All passed. The single values are in [simulation.md](results/simulation.md) and
[test_run.txt](results/test_run.txt).

The real game (1.62.3.3 and 1.62.4.2) has loaded version 0.1.2 without errors.

## Not checked in the game yet

- version 0.1.3 itself
- steering wheels other than a Logitech G923. If it takes yours for your intervention, set `takeover` to 2 in
  `spurassistent.ini`.
- the button on the steering wheel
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

- **0.1.3:** fixes found with a recorded trip in the game:
  - It switched off by mistake with "the game does not accept the steering" when the released steering wheel stood a little
    beside the centre.
  - In bends it took the force feedback of the steering wheel for your intervention and handed over in the middle of the bend.
  - It took over while the truck was far beside the lane centre or just leaving the lane, and shortly before junctions.
  - It turned into tight bends too early and cut them.
  - The warning "too fast for the next bend" was sometimes missing.
- **0.1.2:** all texts in English, English names in the settings file. The recording is now called
  `spurassistent_trip.csv`. The driving has not changed.
- **0.1.1:** Ctrl+F8 with Ctrl released first switched the assistant by mistake. The same happened if F8 was still held
  while changing back to the game. Both are fixed.
- **0.1.0:** first version
