# Local Desktop Arcade

Windows games on Android, from the makers of [Local Desktop](https://localdesktop.github.io). The [user manual](https://localdesktop.github.io/arcade/) is on the website and in the app.

![Alice Greenfingers 2, with the bar of Local Desktop Arcade at its right](docs/alice-greenfingers-2.webp)

<img src="gh-pages/static/img/library.webp" width="32.8%" alt="The library"> <img src="gh-pages/static/img/buttons.webp" width="32.8%" alt="Arranging the buttons of a game"> <img src="gh-pages/static/img/openttd.webp" width="32.8%" alt="OpenTTD">

Tap **+** and choose a game, or open or share its file in another app. It gets a cover on the wall. Tap the cover to play.

| File | What happens |
|---|---|
| `.exe` | It is the game, or its installer |
| `.msi` | It is installed |
| `.zip`, `.rar`, `.7z` | It is unpacked, and the game or the installer in it is found |
| `.iso` | The same, but the installer of the disc comes first |

When it isn't clear which program is the game, the cover has a **?**. Tap it to choose. To choose another one later, hold the cover and tap the folder.

Games that need keys get buttons and sticks on the screen, which you arrange for each game. Controllers, mice, keyboards and monitors work as well.

Under it is [Wine](https://www.winehq.org) for arm64 ([Hangover](https://github.com/AndreRH/hangover)), which translates only the game's own x86 code. The rest is Rust: running Linux without root, the display server for Wine, its sound, and the library.

- Android 8 or newer, on arm64.
- Linux, Wine and three free games are in the app, about 190 MB. It downloads nothing.
- Direct3D and OpenGL are drawn by the processor, so 2D and older 3D games are what works well.

## What doesn't work yet

- Music and movies that a game plays through DirectShow (MP3, AVI, MPEG), as that needs GStreamer. Games that bring their own player are not affected.
- Text of games for other code pages than the Western one, such as the Japanese original of Cave Story.
- Games that look for their disc while they run, archives with a password or in several parts, and old `.rar` files that are "solid".

## Games

[Frozen Bubble](https://github.com/dchau360/frozen-bubble-sdl3), [LBreakoutHD](https://lgames.sourceforge.io/LBreakoutHD/) and [OpenTTD](https://www.openttd.org) come with the app. `games/list.json` lists them, `games/lock` pins their files, and `games/1` to `games/3` are laid over what is in those, for our settings.

## Build

Needs Rust with the `aarch64-linux-android` target, and the Android NDK.

```sh
cargo apk        # target/apk/debug/localarcade.apk
cargo apk run    # also installs and starts it
cargo apk --release --aab  # the bundle for Google Play
cargo test --lib
```

Before the first build, `src/bin/pack.rs` downloads Linux, Wine and the games, and packs them into `.runtime/assets`, with the manual from `gh-pages`. That needs `7z` and `pnpm`, and takes some minutes. `src/bin/linux.lock` pins every package of Linux and Wine by its checksum. To update it, change the constants in `pack.rs` and run `cargo run --release --bin pack lock`. See [ARCHITECTURE.md](ARCHITECTURE.md).

## Website

`gh-pages` has the website with the user manual (`manual/`) and the privacy policy. A push to `main` publishes it.

```sh
cd gh-pages
pnpm install
pnpm start
```

GPL-3.0-or-later.
