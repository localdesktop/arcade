# Architecture

Local Desktop Arcade runs Windows games on arm64 Android. One process of the app, all in Rust, plus Linux
processes that it starts.

```
app (Rust, NativeActivity)                     inside PRoot, a small Debian
  library    covers, adding games       start    wine game.exe
  compositor Wayland server, GLES   <---------   winewayland.drv   (pictures, input)
  sound      PulseAudio server, AAudio <------   winepulse.drv     (sound)
                                                 wowbox64.dll      (x86 to arm64)
```

| Path | What |
|---|---|
| `apk/`, `proot/` | From Local Desktop: `cargo apk`, and running Linux without root |
| `src/core/` | What also builds on a computer: `runtime.rs` unpacks what the app brings, `pe.rs` and `shortcut.rs` read `.exe` and `.lnk` files, `sound/` is the PulseAudio server with its mixer |
| `src/android/mod.rs` | `android_main` and the main loop: windows, input, drawing |
| `src/android/games.rs` | The games that were added: installing, starting, removing. Saved in `games.json`. `bsdtar` in Linux opens archives and discs |
| `src/android/linux.rs` | The command line of PRoot and Wine, and paths of Windows |
| `src/android/compositor/` | The Wayland server for Wine: one game, fitted to the screen |
| `src/android/library/` | The screen with the games, and the bar in a game, in egui |
| `src/android/sound/` | Plays the mixer's sound with AAudio |
| `src/android/screen.rs`, `monitor.rs` | EGL: the context, the surface of the window, and that of an external display |
| `src/android/keys.rs`, `trackpad.rs` | Android's keys as Linux's, and fingers that move the mouse |
| `src/core/pad.rs`, `src/android/library/pad.rs` | The buttons and sticks over a game: what fingers press, and how they look and are changed |
| `src/android/controllers.rs`, `proot/src/ext/controller.rs` | Controllers. For Wine each is an Xbox 360 pad in `/dev/input` |
| `src/core/controls.rs`, `src/android/library/pad/controller.rs` | What the parts of a controller do in a game, and the picture to change it. Keys and the mouse go the way of the buttons over the game (`Held`) |
| `src/android/system.rs`, `java/` | What only Java can ask of Android: files that are chosen, opened or shared, the manual, the keyboard, the mouse, insets. `cargo apk dex` rebuilds the committed `dex/` |
| `src/bin/pack.rs` | Runs before each build: puts Linux, Wine and the games together from the packages in `linux.lock` and `games/lock`, and builds the manual from `gh-pages`, if one of them changed. `pack lock` pins the packages |
| `games/` | The games in the app, and our settings for them |
| `src/bin/inspect.rs` | `inspect FILE.exe` says what the app would make of a file |
| `tools/wayland-test/` | A small Wayland client to test the compositor without Wine |

Everything on the screen is drawn by the main thread with one GLES context. Installing and playing have threads of their own, and only one of them uses Linux at a time (`Games::turn`).

## What is easy to break

- **Android doesn't run code of a file that was changed in memory** (SELinux's `execmod`), and Wine does that with each DLL that it moves. PRoot refuses to map those, and Wine reads them instead: `proot/src/ext/kompat.rs`.
- **It doesn't run code from the stack either,** and the kernel makes one mapping of the stack and what Mesa compiled next to it. Mesa ignores the refusal, and the game dies without a word. PRoot answers `mprotect` in `proot/src/fast/inside.rs`, on a stack of its own.
- **Every start of Wine ends with `wineserver -w`.** PRoot takes all programs with it, and the registry would be lost.
- **Box64 needs `STRONGMEM=3`.** Without it, Direct3D's thread reads commands that aren't there yet, and the game hangs at a random place. `linux.rs` also turns that thread off, as it keeps a core busy.
- **Phones with ARMv9 often have SVE turned off,** and Mesa's LLVM goes by the name of the processor and uses it anyway: the game dies with `Exception frame is not in stack limits`. Linux sees a Cortex-A78 there (`processor.rs`). An emulator has no such name, so copy `/proc/cpuinfo` of a phone to try it.
- **Google Play allows no code from elsewhere,** so Linux and Wine have to be in the app. In the bundle they are an asset pack that is installed with it.
- **An update of the app replaces `usr` of Linux and nothing else.** Next to it are the sockets that games connect to, and the Windows with all games.
- **A game that hides the mouse gets it locked,** and Wine then ignores where the pointer is. Only when it comes back to the window does Wine look, so each touch lets it leave and come back (`follow` in `seat.rs`).
- **Old games look at the mouse once per picture.** A tap shorter than that would be missed, so the end of each is held back (`TAP` in `mod.rs`).
- **Wine writes paths in shortcuts in code page 1252**, with a `?` for all other letters.

- **Controllers are folders.** `controllers/eventN` is `/dev/input/eventN` in there, and `.eventN` one that isn't connected. PRoot makes a FIFO in it for each program that opens it. Wine finds them with inotify only while `DisableUdevd` is set in its registry, which the setup does.
- **While the buttons are changed, all programs of the game are stopped** with `SIGSTOP` (`Play::pause`), so nothing may wait for them.

## For developers

In debug builds, lines of `NAME=value` in the app's `files/env` become variables of Wine, such as `WINEDEBUG=+seh`. What the game writes is in `files/game.log`. The log of Android has the pictures per second. `files/runtime` has the `linux.id` of the Linux that is installed. Another one in the app is unpacked at the next start.
