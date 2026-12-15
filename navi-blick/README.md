# Navi-Blick

One key moves the camera in Euro Truck Simulator 2 smoothly to the sat nav display and zooms in. Press it
again and the camera goes back to where you were looking before. At the display the mouse is free, so you
can click on it. The name is German and means "a look at the sat nav".

Navi-Blick only moves the camera. The mod [CabPlay](https://github.com/Ku3rb1s/CabPlay) puts Spotify on the
display.

## Installing

The easiest way is the [ETS 2 Manager](https://github.com/h7sd/ets2-manager): quit the game, open the
"Online mods" tab and click "Install" next to Navi-Blick.

By hand:

1. Quit the game.
2. Download [navi_blick.dll](https://github.com/h7sd/ets2-mods/releases/download/mods/navi_blick.dll) and put
   it into this folder. If the folder `plugins` is missing, create it.

   `Steam\steamapps\common\Euro Truck Simulator 2\bin\win_x64\plugins`

On the next start the game reports that advanced SDK features are in use. Confirm with OK. To remove it,
delete the DLL again or click "Remove" in the manager.

## Using it

| Key | What happens |
| --- | --- |
| **P** | To the display, and back on the next press. During the move the camera turns round. |
| **Alt+P** | Saves the current view as the display view for this truck. |

The first time in a truck:

1. Press **P**. The camera moves roughly to where the sat nav usually is.
2. Hold the right mouse button and look exactly at the display.
3. Press **Alt+P**. A sound confirms that it was saved.

If you have to set up the corners of the display in CabPlay: press **P** first, then set them up. That way
both fit together.

If you look far away from the display with the mouse, the zoom switches off by itself.

## Settings

On the first start the plugin creates this file:

`Documents\Euro Truck Simulator 2\navi-blick.ini`

You can open it with Notepad. Changes apply about one second after saving, even while the game is running.

- `key`: the key for the move, for example `P`, `Ö`, `F8`, `Num5` or `Mouse4`
- `save`: the key for saving the view
- `duration`: length of the move in seconds
- `zoom`: `yes` or `no`

Files from versions up to 0.1.1 use the German names `taste`, `speichern` and `dauer`. They still work.

Do not use a key that already does something in the game. The game still gets the key press. On German
keyboards **Ö** is usually already assigned to "increase retarder".

Only exactly the configured combination counts. With **Ctrl+Alt+P** you pause the music in CabPlay, the camera
and your saved view stay as they are. For **Alt+P** use the left Alt key, because on many keyboards AltGr is
the same as Ctrl+Alt.

If there is a `navi-blick.ini` next to the DLL, that one applies.

## If something does not work

The plugin writes to `Documents\Euro Truck Simulator 2\game.log.txt`. Search for `navi-blick` there.

- **Nothing happens:** it only works in the interior view (key 1) and not while the game is paused.
- **The zoom stays on:** in the game settings the interior zoom has to work only while the key is held. That is
  the default.
- **The camera moves while you are typing in the chat:** the plugin does not recognise the chat. In that case
  use a key that you do not need for typing.

## What has been tested

- The calculation for turning and zooming comes from game version 1.62.3.3.
- A test program (`examples/test_drive.rs`) loads the finished DLL and behaves like the game. There, back,
  turning round, pause, outside view, changing the truck, changing the key and other programs' key combinations
  all pass at 30, 60 and 165 frames per second.
- The real game (1.62.4.2) has loaded version 0.1.0 without errors, together with CabPlay. **How the camera
  moves there has not been checked yet**, and neither has TruckersMP.

## Building it yourself

With [Rust](https://rustup.rs):

```powershell
cargo build --release
```

```powershell
cargo test --lib
```

The plugin only uses the official plugin interface of the game (SCS SDK, © SCS Software, MIT licence) and no
third-party packages. It does not change any game files and does not touch the memory of the game.

## Changes

- **0.1.2:** all texts in English, English names in the settings file. Nothing else has changed.
- **0.1.1:** key combinations of other programs, such as Ctrl+Alt+P in CabPlay, are ignored.
- **0.1.0:** first version
