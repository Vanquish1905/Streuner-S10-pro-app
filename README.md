# S10 Studio

Fast, friendly control software for the **Streonor S10 Pro** stream deck on Windows and Linux.

![S10 Studio](docs/screenshot.png)

> **Status:** the device protocol comes from public sources for this deck family and is tested against a simulated deck.
> It has not been confirmed on a real S10 Pro yet. Start with **Settings > Test the deck**.

## What it does

- **88 actions**: open apps, websites and files, shortcuts, text, mouse, media, sound, microphone, Discord, OBS Studio, system,
  live displays (clock, volume, CPU, memory), timers, sounds, web requests and multi-step actions
- **Everything on the deck is usable**: 10 keys (press and hold), 4 touch fields, swiping, and 4 knobs (left, right, press)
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
on your own PC with `npm run tauri build` and upload the installers to a new release named like `v0.2.0`.

## Discord and OBS

**Settings > Discord** and **Settings > OBS Studio** show the few steps each needs. Without a Discord connection, a Discord
key can press a backup shortcut that you also set in Discord.

## Startup picture

This is the only function that writes to the deck's permanent memory. The app checks the picture's format strictly before it
writes, but the manufacturer warns that a failed write can damage a deck. The other pictures are only sent to the display.

## Known limits

- Linux on Wayland: switching profiles by program doesn't work, because Wayland doesn't tell which window is in front.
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
| What actions do | `src-tauri/src/actions.rs`, `platform/` |
| Interface | `src/` |

## Credits

Protocol knowledge comes from the public work on this deck family: mirajazz, opendeck-akp05, the StreamDock Device SDK and the
AKP05E firmware notes. [OpenDeck](https://github.com/nekename/OpenDeck) was an inspiration.
Icons: [Lucide](https://lucide.dev) (ISC) and [Simple Icons](https://simpleicons.org) (CC0).
Font: [Inter](https://rsms.me/inter/) (OFL). Logos belong to their owners. This project isn't affiliated with Streonor.

Licence: [GPL-3.0](LICENSE)
