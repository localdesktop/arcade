---
title: Games in the app
description: The free games that come with Local Desktop Arcade, and the licences of everything in it.
---

They need no download and no account, and you can remove them.

| Game | What it is | Licence |
|---|---|---|
| [Frozen Bubble](https://github.com/dchau360/frozen-bubble-sdl3) | Shoot bubbles of the same colour together | GPL-2.0 |
| [LBreakoutHD](https://lgames.sourceforge.io/LBreakoutHD/) | Break all bricks with a ball | GPL-3.0 |
| [OpenTTD](https://www.openttd.org) | Build railways, roads and airports, and run a transport company | GPL-2.0 |

![Frozen Bubble](/img/frozen-bubble.webp#boxed)

![LBreakoutHD](/img/lbreakouthd.webp#boxed)

![OpenTTD](/img/openttd.webp#boxed)

OpenTTD plays with the free graphics of [OpenGFX](https://github.com/OpenTTD/OpenGFX) (GPL-2.0) and the sounds of [OpenSFX](https://github.com/OpenTTD/OpenSFX) (CC BY-SA 3.0).

## What runs your games

| Part | What it does | Licence |
|---|---|---|
| [Wine](https://www.winehq.org) and [Hangover](https://github.com/AndreRH/hangover) | Do what Windows does for a game | LGPL-2.1 |
| [Box64](https://box86.org) and [FEX](https://fex-emu.com) | Translate PC code for the chip of your phone | MIT |
| [Debian](https://www.debian.org) | The Linux below Wine | [Many](https://www.debian.org/legal/licenses/) |
| [Local Desktop Arcade](https://github.com/localdesktop/arcade) | The library, the screen, the sound and the installer | GPL-3.0 |

The exact versions are in [`linux.lock`](https://github.com/localdesktop/arcade/blob/main/src/bin/linux.lock) and [`games/lock`](https://github.com/localdesktop/arcade/blob/main/games/lock). To get the source code of any of them, [write to us](https://github.com/localdesktop/arcade/issues).
