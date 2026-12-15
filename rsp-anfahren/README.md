# RSP Anfahren

Version 0.3 for ETS2 1.62. The clutch grips less while it is slipping. Fully engaged, on the other hand, the
connection is firmer. Made for a clutch pedal and an H-shifter. "Anfahren" is German for pulling away.

**Test version:** according to the guide in the package, loading and driving behaviour still have to be
checked.

## Installing

In the [ETS 2 Manager](https://github.com/h7sd/ets2-manager), click "Install" in the "Online mods" tab and
then switch the mod on in the "Mods" tab. Or download
[the file](https://github.com/h7sd/ets2-mods/releases/download/mods/RSP_Anfahren_0.3.scs) and put it into
`Documents\Euro Truck Simulator 2\mod`.

## What changes

Two values in `def/vehicle/physics.sii`:

| Value | Game | Mod |
| --- | --- | --- |
| `manual_clutch_viscosity_factor` | 0.5 | 0.10 |
| `manual_clutch_connected_viscosity_factor` | 10.0 | 20.0 |

## Good to know

- The mod applies to all trucks with a clutch pedal.
- Other mods that change `physics.sii` do not work together with it. That includes the older clutch test 0.2.
- [Realistic Start & Clutch Physics](../realistic-start-physics) can be on at the same time.
- Stalling the engine is not part of this mod but of a separate program. That one is not included here.

The original physics data is by SCS Software.
