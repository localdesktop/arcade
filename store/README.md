# Google Play

What the Play Console asks for, in its order. The pictures are next to this file.

## Create the app

| Field | Answer |
|---|---|
| App name | Local Desktop Arcade: PC Games |
| Default language | English (United States) |
| App or game | App |
| Free or paid | Free (a free app can't become paid later) |
| Package name | `io.github.localdesktop.arcade` (final after the first upload) |

## Store listing

**Short description** (80 characters at most)

> Play Windows games on Android, on phones and tablets. Three games are included.

**Full description**

> Play the Windows games you own on Android.
>
> Tap + and choose the game: its installer, its folder as a ZIP file, or the image of its disc. Local Desktop Arcade installs it and finds the program that starts it. Then the game is a cover in your library, one tap away.
>
> • Opens EXE, MSI, ZIP, RAR, 7Z and ISO files
> • Play by touch, or put buttons and sticks over the game, your own for each game
> • Works with controllers, mice and keyboards
> • Shows the game on a monitor or TV, with your phone as the controls
> • Works offline. No account, no ads, no tracking
> • Free and open source
>
> Three free games are ready to play:
> • Frozen Bubble: shoot bubbles of the same colour together
> • LBreakoutHD: break all bricks with a ball
> • OpenTTD: build railways, roads and airports
>
> What to expect: 2D games and old 3D games run well. Recent 3D games are too slow. Games that need Steam or another store, a disc in the drive, or an anti-cheat program don't start.
>
> The user manual is at https://localdesktop.github.io/arcade/
>
> Local Desktop Arcade is made with Wine and is not affiliated with Microsoft. Windows is a trademark of Microsoft Corporation.

| Field | Answer |
|---|---|
| App icon | `icon.png`, drawn in `icon.svg` |
| Feature graphic | `feature.png` |
| Phone screenshots | `phone-1.jpg` to `phone-5.jpg` |
| 7-inch and 10-inch tablet screenshots | `tablet-1.jpg` to `tablet-4.jpg` |
| AI asset declaration | The icon and the feature graphic are made with AI, the screenshots are not |
| Category | Entertainment |
| Website | https://localdesktop.github.io/arcade/ |

## App content

| Declaration | Answer |
|---|---|
| Privacy policy | https://localdesktop.github.io/arcade/privacy/, also behind "Privacy" in the app |
| Ads | No |
| App access | Everything works without an account |
| Content rating | Category "All other app types". No violence, sex, drugs, gambling or bad language. Users interact: **Yes**, as OpenTTD can be played with others over the internet, with chat |
| Target audience | 13 and older |
| Data safety | Collects no data, shares no data |
| Advertising ID | Not used |
| Government, financial and health features | None |

## Upload

1. Build it with the upload key. Google Play refuses the debug key.

   ```sh
   ANDROID_KEYSTORE_PASSWORD=… ANDROID_KEY_ALIAS=… cargo apk --release --aab --keystore PATH
   ```

2. Upload `target/apk/release/localarcade.aab` under **Test and release**, **Internal testing**. Install it from there on a phone.
3. Promote that release to **Production** and send it for review.
4. Once it is in the store, make the button in `gh-pages/src/pages/index.tsx` a link to it.

A note for the reviewer:

> The app contains Wine and three free games as an install-time asset pack. It downloads no code. The games of users are files that they choose on their device. They run in Wine, and their x86 code is translated, so they have no access to Android's APIs.

For each update, raise `version` in `Cargo.toml`.
