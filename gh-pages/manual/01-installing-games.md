---
title: Installing games
description: Add Windows games to Local Desktop Arcade from a file, another app or a PC, and see how it finds the program that starts a game.
---

## Add a game

Tap **+** and choose the file. From another app, share the file to **Arcade**.

| File | What happens |
|---|---|
| `.zip`, `.rar`, `.7z` | It is unpacked, and the game or the installer in it is found |
| `.exe` | It is the game, or its installer |
| `.msi` | It is installed |
| `.iso` | It is unpacked, and the installer of the disc runs |

- **An installer in several files**, such as `setup.exe` and `setup-1.bin`: choose all of them at once.
- **Questions:** most installers run without any. The others open on the screen, and you tap through them.
- **Remove a game:** hold its cover and tap the bin.

## From a PC

A game that already runs on your PC often needs no installer:

1. Right-click the folder of the game on the PC and compress it to a ZIP file.
2. Send the ZIP file to your phone, with a USB cable, a cloud drive or [Quick Share](https://www.android.com/better-together/quick-share-app/).
3. In **Local Desktop Arcade**, tap **+** and choose it.

Games that need their store's app, such as Steam, don't start this way.

## How it finds the game

A game is a folder of files, and one of them starts it. Try some:

<Finder>

1. **Helpers are left out:** uninstallers, crash reporters, `redist`, `dxsetup`, `autorun` and `readme`.
2. **The nearest to the top wins,** and the largest one among those in the same folder.
3. **An installer runs first** if it is as large as the game and in the same folder or above. On a disc with an `autorun.inf`, it always runs first.
4. **After an installer,** the game is what its shortcut on the desktop or in the start menu starts. Shortcuts for settings, help and uninstalling don't count.
5. **Without a shortcut,** the only program that the installer added is the game. If there are more, you choose.

</Finder>

### The cover has a question mark

It isn't clear which program is the game. Tap the cover and choose it.

![Which one starts the game?](/img/choose.webp#boxed)

### It starts the wrong program

Hold the cover, tap the folder and choose another one.

### It finds no program

The file has no Windows program in it, or only one inside another archive. Unpack that one first and add it.
