# S10 Studio

Fast, friendly control software for the **Streonor S10 Pro** stream deck on Windows and Linux.

![S10 Studio](docs/screenshot.png)

> **Status:** the device protocol comes from public sources for this deck family and is tested against a simulated deck.
> It has not been confirmed on a real S10 Pro yet. Start with **Settings > Test the deck**.

## What it does

- **184 actions**: apps, websites, files, shortcuts, text, mouse, media, sound, microphone, Discord, OBS Studio, system, timers,
  web requests and multi-step actions
- **Macros**: record keys with their timing, or build a list of keys, clicks, text and pauses. Run once, several times, while
  held, or until the next press
- **Mouse**: move to a point, click there, drag, hold a button, or move along the X or Y axis with a knob
- **Own keys for games**: give the game new keys that no keyboard has, such as "Map", and see their names in Minecraft's controls
- **Games**: keys are held for as long as you hold the deck key. Ready-made keys for Minecraft and other games, your own keys
  for abilities and ults, mute, and a knob for the sound of the game in front
- **Clips**: Medal, FTHR Clips, OBS replay, Xbox Game Bar, NVIDIA, Discord and others
- **Drawing and editing**: Photoshop, GIMP, Krita and Paint with brush size, opacity, zoom and undo on the knobs; video editors too
- **Proton VPN**: connect, disconnect, and see whether you are protected. On Linux also by country, city or server
- **Home Assistant**: lights, colors, scenes, sockets, blinds, heating, speakers and sensors, with their state on the key
- **Soundboard**: 72 ready-made sounds and memes, your own files, and the sound of any link. Cut them, change their volume,
  put them on keys, and let others hear them in Discord or games
- **Off button**: display and light off with one press, from the deck, the app or its tray icon. Any key, knob or touch turns
  the deck on again
- **Volume mixer**: the volume of any app live on the screen, with its icon and a bar that moves with its sound. Finds the
  programs that play sound by itself; turn the knob below to change one, press to mute it
- **Live display**: clock with digits or hands, date, weather, album cover, song progress, graphs, rings, moon, picture
  frame, countdown, focus timer, public address, CPU, GPU, memory, disk, internet speed, ping, battery, sensors, or the
  output of your own command
- **Knobs**: turn, press, hold, and hold and turn. Each knob can have several functions to switch between, its own speed, and
  shows its value on the strip above it
- **Ready-made profiles**: open the profile menu and choose **Ready-made profiles**
- **Apps**: finds every app on the PC, suggests some, and is searchable. Opened programs come to the front. The key gets the app's own icon and name
- **Websites**: open in any of your browsers, normally or in a private window. The key gets the site's logo. You can always choose another icon
- **Icons**: over 2,000 symbols and logos, your own pictures, app icons and website logos
- **Pictures for the whole deck**: startup screen, PC locked, deck not in use, and behind the keys of any page
- **Move and zoom**: put any of these pictures and videos exactly where you want them, with the keys drawn on top
- **Background videos**: a video or GIF behind the keys, on the lock screen or when the deck isn't in use, with the FPS you set
- **Profiles, pages and folders**, with automatic switching by program, undo, copy and paste, import and export
- **Light**: the window is only loaded while it is open; in the background only the small Rust engine works

## Install

These links always lead to the newest version:

| System | File |
| --- | --- |
| Windows 10/11 | [S10-Studio-setup.exe](https://github.com/Vanquish1905/Streuner-S10-pro-app/releases/latest/download/S10-Studio-setup.exe) |
| Ubuntu, Debian, Mint | [S10-Studio.deb](https://github.com/Vanquish1905/Streuner-S10-pro-app/releases/latest/download/S10-Studio.deb) |
| Fedora, openSUSE | [S10-Studio.rpm](https://github.com/Vanquish1905/Streuner-S10-pro-app/releases/latest/download/S10-Studio.rpm) |
| Other Linux | [S10-Studio.AppImage](https://github.com/Vanquish1905/Streuner-S10-pro-app/releases/latest/download/S10-Studio.AppImage) (click **Set up access** in the app once) |

On Linux, this finds the right file, checks it and installs it:

```bash
curl -fsSL https://raw.githubusercontent.com/Vanquish1905/Streuner-S10-pro-app/main/install.sh | sh
```

An older Windows installer (0.4.0 or later) looks for the newest version by itself and installs that one. Without internet it
installs its own version, and the app offers the update later.

Close other stream deck programs first, because only one can use the deck. Windows may show a SmartScreen notice, as the
installer isn't signed: choose **More info > Run anyway**.

Turn on **Settings > Start with my PC** to have your keys ready after every start.

## Updates

**Update now** installs what is on the `main` branch. The app tells you when there is something new. The download is checked against GitHub's
checksum and replaces the installed version, without leaving old files behind. Your keys and settings stay.

### Branches

- **`main`** is what everyone gets. Every push is tested, built and published by GitHub Actions, usually within half an hour. If
  the version in `src-tauri/Cargo.toml` is already published, the next free number is used. Changes to texts only don't build.
- **`experimental`** is for work that isn't ready. It is never built or published by itself. Merge it into `main` to publish it.

If a test fails, nothing is published and everyone keeps the version they have.

## Discord

There is no login and no token. The deck presses special keys that no keyboard has, and you tell Discord once what they mean:

1. In Discord, open **User Settings > Keybinds > Add a Keybind** and choose the action, such as **Toggle Mute**.
2. Click **Record Keybind** and press the deck key. **Settings > Discord** in the app can also press it for you.

| Function | Key |
| --- | --- |
| Toggle Mute | F19 |
| Toggle Deafen | F18 |
| Push to Talk | F24 |
| Push to Mute | F17 |
| Toggle VAD | Ctrl+Shift+F17 |
| Toggle Streamer Mode | Ctrl+Shift+F18 |
| Toggle Overlay | Ctrl+Shift+F19 |
| Any other | Ctrl+Shift+F24 |

Discord's own volume and opening channels need no setup. Discord doesn't tell other programs whether you are muted, so its keys
can't show that. **Microphone > Mute** can: it mutes your mic for every program.

## OBS Studio

**Settings > OBS Studio** shows the few steps.

## Background videos

Click **… > Picture or video behind the whole page** above the deck and choose a video. It is cut into pictures once, so
playing it needs little power. Set the **pictures per second** (FPS) from 1 to 30 and how dark it is behind keys right below
it; the app shows how many pictures your deck really manages. Videos play without sound, in full
length, and start over at the end. Videos over 2 minutes are kept with the FPS set when you add them (at least 15),
because they need space: roughly 25 to 40 MB per minute at 15 FPS. A page can have several backgrounds.

Paste a link to play a video or live stream **straight from a website**, such as YouTube or Twitch, or any page or file
address [yt-dlp](https://github.com/yt-dlp/yt-dlp) understands. The app offers to download what it needs for that (yt-dlp, FFmpeg and, for YouTube,
Deno; checksums are verified). Nothing is stored, and it only loads while you can see it. Sites with copy protection
(DRM), such as Netflix, can't be shown.

 The knob setup
**Background video** jumps back and forth in the video, pauses it when pressed, and goes to the next or previous
background when turned while held down.

On Windows this works with every video that Windows can play, and with all others if FFmpeg is installed. On Linux, install
FFmpeg (`sudo apt install ffmpeg`); the .deb package suggests it by itself.

## Soundboard

Click **Soundboard** at the top. Click a sound to hear it, then click a key on the right to put it there, or make whole
pages from a list. **Add files** takes sounds and videos; a pasted link adds only its sound (up to 10 minutes, starting at
the link's time, such as `?t=90`). Your own sounds can be cut, renamed and made louder or quieter.

**Let others hear** sends the sounds to a voice chat as well. On Linux, the app makes a microphone with your voice and the
sounds. Windows needs a virtual cable for that, such as the free [VB-CABLE](https://vb-audio.com/Cable/).

The ready-made sounds aren't taken from anywhere: [make.py](packaging/sounds/make.py) computes the effects, plays our own
arrangements of melodies in the public domain, and lets a robot voice speak. You may use them in videos and streams.
Sounds from links usually belong to someone, so check before you publish them.

## Proton VPN

Install Proton VPN and sign in there once. S10 Studio never sees your password.

- **Linux**: needs Proton's official [command line app](https://protonvpn.com/support/linux-cli) (`protonvpn signin`). It can't
  connect while Proton's normal window app is running.
- **Windows**: Proton offers no way for other programs to control it, so S10 Studio opens Proton's window and presses its
  **Connect** or **Disconnect** button for you. Choose where to connect in Proton's app as the **default connection**.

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

- Linux on Wayland: Discord may not hear keybinds while another window is in front.
- Linux on Wayland: switching profiles by program doesn't work, because Wayland doesn't tell which window is in front.
- Linux on Wayland: programs opened with a key may still start behind other windows, because only the desktop decides that there.
- Linux on Wayland: the app can't read the mouse position there, so enter points yourself.
- The brush drag for Photoshop works on Windows only. GPU load works with NVIDIA cards, and on Linux also with AMD.
- If a website doesn't hand out its logo, DuckDuckGo's and then Google's logo service is asked for it. Only the site's name is sent.
- The weather tile asks open-meteo.com for the place you enter. Nothing is sent if you don't use it.
- Moving GIFs as key icons run with up to 10 pictures a second and 120 pictures.
- How many pictures a second of a background video a real S10 Pro shows is not known yet. It skips pictures it can't keep up with.
- The public address tile asks cloudflare.com every 5 minutes. Nothing is sent if you don't use it.
- The microphone meter on Windows only moves while a program uses the microphone. The Lock keys tile on Linux needs a keyboard
  that reports its lights.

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
| What actions do | `src-tauri/src/actions.rs`, `macros.rs`, `meters.rs`, `vpn.rs`, `ha.rs`, `mc.rs`, `feeds.rs`, `platform/` |
| Knob presets and ready-made profiles | `shared/presets.json` |
| Interface | `src/` |

## Credits

Made by [Vanquish1905](https://github.com/Vanquish1905) and Claude.

Protocol knowledge comes from the public work on this deck family: mirajazz, opendeck-akp05, the StreamDock Device SDK and the
AKP05E firmware notes. [OpenDeck](https://github.com/nekename/OpenDeck) was an inspiration.
Icons: [Lucide](https://lucide.dev) (ISC) and [Simple Icons](https://simpleicons.org) (CC0).
Font: [Inter](https://rsms.me/inter/) (OFL). Logos belong to their owners. This project isn't affiliated with Streonor.

Licence: [GPL-3.0](LICENSE). The instruments in the ready-made sounds are from [FluidR3](packaging/sounds/FLUIDR3-LICENSE.txt) by Frank Wen (MIT).
