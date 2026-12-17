# Feasibility and evidence

As of game version 1.62.3.3 and SCS SDK 1.17. Everything here comes from the game files (only read), the official SDK or
the pages given.

## Result

| Question | Answer |
|---|---|
| Can the built-in assistant be tuned better? | No, there are no values for it |
| Is a plugin allowed to steer? | Yes, officially intended |
| Does a plugin know the lane? | Not from SCS. But it can be calculated exactly from the map files |
| Does a plugin see random road works and detours? | No |

## The built-in assistant

- There is only: on/off (`g_lane_assistant`), two modes and the keys for them. `def.scs`, `base.scs`, `core.scs`,
  `base_share.scs`, `base_cfg.scs` and `version.scs` contain no value for strength, distance or lane centre.
- According to the help text in the game it only intervenes above 55 km/h and only steers when the truck is about to leave
  the lane. So it does not drive in the lane centre.
- The only related slider is the strength of the force feedback for assisted steering (`c_ff_assist`). It only changes how
  the steering wheel feels.

## Steering from a plugin

- The [SCS SDK 1.17](https://download.eurotrucksimulator2.com/scs_sdk_1_17.zip) (linked in the modding wiki of SCS) has two
  parts: telemetry (reading values) and input (registering devices). Plugins are DLL files in `bin\win_x64\plugins`.
- A device of the kind "semantical" acts directly on a game function, without any key binding. The SDK says about this: if
  a fresh `controls.sii` contains `semantical.<name>?0`, the function is probably supported.
- In the `controls.sii` of the profile, `steering` has exactly that: `… - semantical.steering?0`. So the value is **added**
  to the steering wheel. The person can steer against it at any time.
- Confirmed by a trip recorded in the game on 15 December 2026: the truck steers in the right direction, and
  `truck.input.steering` contains the steering wheel plus the share of the plugin.
- Signs: in the steering input, right is positive, in the telemetry left is. The plugin converts that.

## The lane

The telemetry provides position, heading and speed of the truck, but no lane. That is why the plugin reads the map
directly from the `.scs` archives when the game starts. This takes about two seconds and runs in the background. After a
game update it automatically reads the new map.

| Check | Result |
|---|---|
| Roads and junctions read | 257,936 and 74,580, no entry without an assignment |
| Shape of bends against the stored length (6,000 roads) | 99 % with an error below 0.1 % |
| Junctions at their map points | 99 % accurate to 3.4 cm |
| Calculated lanes against the drive lines of the game's traffic (343,557 connections) | 97.8 % accurate to 15 cm, 1.8 % are left-hand traffic and are handled separately |

**Changes in width:** where the central reservation gets wider or narrower, the lane jumps by up to 3 m in the data. The
SCS wiki does not say how the game draws this. The traffic signs on the map give it away: normally they stand 4.5 to 5 m
beside the carriageway. At the beginning of the new road this distance is shifted by 3 m, at the end it is normal again.
What fits best is a smooth transition over the whole length of the new road. That is how the plugin calculates it now.

## TruckersMP

The [rules](https://truckersmp.com/rules) do not explicitly mention plugins and lane assistants. But §2.1 forbids any kind
of tool that changes the gameplay, with bans from six months to permanent. If something is unclear, the management decides
(§1.11). So do not use it there, or ask the support first. For the built-in convoy mode of SCS I found no ban, but no
explicit permission either.

## How it works

1. Find the lane: position and heading have to fit a lane, otherwise it stays off. If the truck is drifting out of the lane
   and taking over would come too late, it does not take over either.
2. Put together and smooth the next 60 to 160 m of the lane.
3. Calculate the steering in advance from the curvature and gently reduce the deviation from the centre. While driving it
   measures how strongly the truck reacts to steering and how far it slides to the outside in bends.
4. Work out the share of the person from the steering input. If the person steers, it hands over. A released steering
   wheel with force feedback turns against the steering in bends, in the recording (Logitech G923, 55 to 60 km/h) by up to
   56 % of it. Up to 70 % counts as force feedback and is compensated, unless it leads a truck that is
   far off back to the lane centre.
5. If the lane ends or a fork is not clear, it warns about three seconds before and then hands over.
