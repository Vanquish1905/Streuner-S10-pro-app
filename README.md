# S10 Studio

Fast, friendly control software for the **Streonor S10 Pro** stream deck on Windows and Linux.

![S10 Studio](docs/screenshot.png)

> **Status:** the device protocol comes from public sources for this deck family and is tested against a simulated deck.
> It has not been confirmed on a real S10 Pro yet. Start with **Settings > Test the deck**.

## What it does

- **161 actions**: apps, websites, files, shortcuts, text, mouse, media, sound, microphone, Discord, OBS Studio, system, timers,
  web requests and multi-step actions
- **Macros**: record keys with their timing, or build a list of keys, clicks, text and pauses. Run once, several times, while
  held, or until the next press
- **Mouse**: move to a point, click there, drag, hold a button, or move along the X or Y axis with a knob
- **Own keys for games**: give the game new keys that no keyboard has, such as "Map", and see their names in Minecraft's controls
- **Games**: keys are held for as long as you hold the deck key. Ready-made keys for Minecraft and other games, your own keys
  for abilities and ults, mute, and a knob for the sound of the game in front
- **Clips**: Medal, FTHR Clips, OBS replay, Xbox Game Bar, NVIDIA, Discord and others
- **Drawing and editing**: Photoshop, GIMP, Krita and Paint with brush size, opacity, zoom and undo on the knobs; video editors too
- **Home Assistant**: lights, colors, scenes, sockets, blinds, heating, speakers and sensors, with their state on the key
- **Live display**: clock, date, weather, music, countdown, CPU, GPU, memory, disk, internet speed, ping, battery, sensors, or the
  output of your own command
- **Knobs**: turn, press, hold, and hold and turn. Each knob can have several functions to switch between, its own speed, and
  shows its value on the strip above it
- **Ready-made profiles**: open the profile menu and choose **Ready-made profiles**
- **Apps**: finds every app on the PC, suggests some, and is searchable. The key gets the app's own icon and name
- **Websites**: the key gets the site's logo. You can always choose another icon
- **Icons**: over 2,000 symbols and logos, your own pictures, app icons and website logos
- **Pictures for the whole deck**: startup screen, PC locked, deck not in use, and behind the keys of any page
- **Profiles, pages and folders**, with automatic switching by program, undo, copy and paste, import and export
- **Light**: the window is only loaded while it is open; in the background only the small Rust engine works

## Install

Download the file for your system from **Releases**:

| System | File |
| --- | --- |
| Windows 10/11 | `...-setup.exe` |
| Ubuntu, Debian, Mint | `...amd64.deb` |
| Fedora, openSUSE | `...x86_64.rpm` |
| Other Linux | `...AppImage` (click **Set up access** in the app once) |

Close other stream deck programs first, because only one can use the deck. Windows may show a SmartScreen notice, as the
installer isn't signed: choose **More info > Run anyway**.

Turn on **Settings > Start with my PC** to have your keys ready after every start.

## Updates

The app tells you when there is a new version, and **Update now** does the rest. The download is checked against GitHub's
checksum and replaces the installed version, without leaving old files behind. Your keys and settings stay.

This needs the repository to be public. While it is private, add a read-only token under
**Settings > Updates > Private repository**.

### Publishing a new version

1. Raise `version` in `src-tauri/Cargo.toml` and push to `main`.
2. Start **Actions > Build > Run workflow** on `main`. It builds all installers and publishes them as a release.

Nothing is built automatically, because builds of private repositories use up GitHub Actions minutes. You can also build
on your own PC with `npm run tauri build` and upload the installers to a new release named like `v0.3.0`.

## Discord and OBS

**Settings > Discord** and **Settings > OBS Studio** show the few steps each needs. Without a Discord connection, a Discord
key can press a backup shortcut that you also set in Discord.

## Home Assistant

1. In Home Assistant, click your name, choose **Security**, and create a **long-lived access token**.
2. In S10 Studio, enter the address and the token in **Settings > Home Assistant** and click **Connect**.
3. Put a Home Assistant action on a key or knob and choose the device from the list.

The token stays on your PC and is only sent to your Home Assistant.

## Medal, FTHR Clips and other programs

These are controlled through their shortcuts. If you changed a shortcut in the program, enter yours under **My own keys** on the
deck key. For FTHR Clips, set a shortcut in FTHR Clips and enter the same one in S10 Studio.

## Games

### Own keys

Put **Own key for a game** on a deck key and type a title, such as Map. In the game's controls, click the function and press the
deck key. The game gets a new key (F13 to F24, then eight extra ones), so nothing on your keyboard is taken.

Minecraft would show "F14" for it. Click **Show my names in Minecraft**, then turn on the resource pack **S10 Studio** once under
**Options > Resource Packs**, and it shows "Map". This works with Minecraft Java 1.13 and newer, also in Prism, Modrinth and
CurseForge. After renaming a key, press F3 + T in the game.

Not every game accepts keys above F12. For those, use **Game key** with a key you don't need.

### Anti-cheat

The deck presses normal keyboard keys. Some games with anti-cheat ignore or forbid simulated keys and macros, so check the rules
of the game before you use macros online.

## Startup picture

This is the only function that writes to the deck's permanent memory. The app checks the picture's format strictly before it
writes, but the manufacturer warns that a failed write can damage a deck. The other pictures are only sent to the display.

## Known limits

- Linux on Wayland: switching profiles by program doesn't work, because Wayland doesn't tell which window is in front.
- Linux on Wayland: the app can't read the mouse position there, so enter points yourself.
- The brush drag for Photoshop works on Windows only. GPU load works with NVIDIA cards, and on Linux also with AMD.
- The weather tile asks open-meteo.com for the place you enter. Nothing is sent if you don't use it.
- Animated GIFs show their first frame.

## Development

Needs Node 22+, Rust 1.85+ and [Tauri's system packages](https://tauri.app/start/prerequisites/).

```bash
npm ci
npm run tauri dev
```

`S10_SIMULATE=1` starts with a virtual deck. `npm run check` and `cargo test` (in `src-tauri`) run the checks.

| Part | Where |
| --- | --- |
| Actions shown in the app | `shared/actions.json` |
| Device protocol | `src-tauri/src/protocol.rs`, `device.rs` |
| What actions do | `src-tauri/src/actions.rs`, `macros.rs`, `ha.rs`, `mc.rs`, `feeds.rs`, `platform/` |
| Knob presets and ready-made profiles | `shared/presets.json` |
| Interface | `src/` |

## Credits

Made by [Vanquish1905](https://github.com/Vanquish1905) and Claude.

Protocol knowledge comes from the public work on this deck family: mirajazz, opendeck-akp05, the StreamDock Device SDK and the
AKP05E firmware notes. [OpenDeck](https://github.com/nekename/OpenDeck) was an inspiration.
Icons: [Lucide](https://lucide.dev) (ISC) and [Simple Icons](https://simpleicons.org) (CC0).
Font: [Inter](https://rsms.me/inter/) (OFL). Logos belong to their owners. This project isn't affiliated with Streonor.

Licence: [GPL-3.0](LICENSE)
