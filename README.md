<p align="center"><img src="icons/128x128@2x.png" width="112" alt=""></p>

<h1 align="center">Ryze</h1>

<p align="center">
  Your Wyze cameras, live on your desktop.<br>
  For Windows, macOS and Linux.
</p>

<p align="center">
  <a href="../../releases/latest">Download</a> ·
  <a href="#sign-in">Sign in</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#build-it-yourself">Build</a> ·
  <a href="#contributing">Contribute</a> ·
  <a href="#legal">Legal</a>
</p>

![All cameras in a grid](docs/cameras.webp)

<p align="center"><sub>The app as it is, with made-up camera pictures.</sub></p>

Ryze plays your cameras directly over your own network, so live video does not go through the cloud. It is a native app written in Rust, free and open source.

> [!IMPORTANT]
> Ryze is an independent, unofficial project. It is not made, endorsed or supported by Wyze Labs, Inc. Please read [Legal](#legal) before you use it.

## What it does

**Watch**
- See all cameras at once, or four, three, two or one at a time.
- Save your own views, and let cameras take turns on screen.
- Scroll to zoom in up to 8×. A small map shows which part you are looking at.
- Keep a video on top of other windows with picture in picture.

**Record**
- Record any camera, or take a screenshot.
- Save the last 10, 30 or 60 seconds after something has happened. Ryze asks after your first sign-in if you want this.
- Find, play and trim your recordings in the library.
- Limit the space or age of recordings. Old files go to the trash.

**Look back**
- Play a camera's SD card on a timeline, and save the part you need.
- Browse cloud events, such as people, motion, sounds and alarms. Some cameras keep event videos in a form that Ryze cannot play. You then see only the picture.

**Stay informed**
- Get desktop notifications, with quiet hours and a switch for each camera.
- Talk through cameras that support it.
- Find out why a camera shows no picture.

**Make it yours**
- Choose from light and dark themes, and an accent colour.
- Use the keyboard for almost everything. All keys are listed under *Settings, Keyboard shortcuts*.

What works depends on the camera: not every model can talk, play its SD card or has every setting.

| | |
| --- | --- |
| ![One camera, zoomed in, with a small map in the corner](docs/camera.webp) | ![Playing the SD card of a camera on a timeline](docs/sdcard.webp) |
| **One camera.** Zoom in, record, and see what happened. | **SD card.** Go through the day and save a part. |

![Making a view from four cameras](docs/view-editor.webp)

## Install

Download the file for your system from [Releases](../../releases/latest):

| System | File |
| --- | --- |
| Windows 10 and 11 | `..._windows_x64-setup.exe` |
| Mac with Apple silicon, macOS 12 or later | `..._macos_apple-silicon.dmg` |
| Mac with Intel, macOS 12 or later | `..._macos_intel.dmg` |
| Linux | `..._linux_x64.AppImage`, or `.deb` for Debian and Ubuntu |

The installers have no paid certificate, so your system warns you the first time:

- **Windows:** choose *More info*, then *Run anyway*.
- **macOS:** open Ryze once, then go to *System Settings, Privacy & Security* and choose *Open Anyway*.

Ryze tells you when there is a new version and installs it only when you say so. Each update is checked against a signing key built into the app.

## Sign in

You need your Wyze account and an API key of your own.

1. Create a key in the [Wyze developer console](https://developer-api-console.wyze.com/#/apikey/view). The *Get an API key* button in Ryze opens the same page.
2. In Ryze, enter your Wyze email address and password, the Key ID and the API key.
3. If your account uses two-step verification, enter the code.

**Good to know**
- An account made through Google or Apple may need a Wyze password first.
- A key is valid for one year.
- After about a month without opening Ryze, you have to sign in again.
- Keep the key to yourself, like a password.

## Privacy

- **Live video** comes straight from the camera to your computer.
- **Your password and API key** are sent only to Wyze, to sign you in. Ryze does not store them. It stores the session it gets back.
- **The session and camera keys** stay on your computer. On macOS and Linux only your user can read those files. On Windows the camera keys are also encrypted.
- **Recordings and screenshots** are saved in a folder on your computer.
- **The internet** is used to sign in, get the camera list, load cloud events and look for updates on GitHub.
- **Analytics:** there are none, and Ryze has no server of its own.

Turn on *Local network only* to keep Ryze off the internet. Cloud events and updates are then not available.

## Build it yourself

You need [Rust](https://rustup.rs), [PowerShell](https://github.com/PowerShell/PowerShell) and the [Tauri requirements](https://tauri.app/start/prerequisites/) for your system.

```sh
tools/build-ffmpeg.sh linux-x86_64     # once; the script lists the other systems
pwsh ui/build.ps1                      # the interface, into dist/
cargo build --release                  # the app, target/release/ryze
cargo test --release                   # needs a complete ffmpeg on the path
```

After changing only the interface, touch `build.rs` so that it is packed again. Tests named `probe_*` talk to real cameras and are skipped by default.

| Folder | What is in it |
| --- | --- |
| `src/` | The app (Tauri): connections, recording, events, settings and updates |
| `src/platform/` | What differs between Windows, macOS and Linux |
| `ui/` | The interface (Leptos, compiled to WebAssembly). Start with `ui/GUIDE.md` |
| `p2p/` | The camera library: transport, encryption, commands and MP4 writer |
| `harness/` | Interface tests in a browser, with made-up cameras |
| `tools/` | The script that builds the small ffmpeg inside Ryze |

## Contributing

Contributions are welcome: bug reports, ideas, fixes and new features.

- **Found a problem?** [Open an issue](../../issues) with your camera model, your system and what happened. Leave out passwords, API keys and pictures you want to keep private.
- **Want to change something?** Open a pull request. For bigger changes, open an issue first so we can talk about it.
- **Have a camera model that doesn't work well?** Reports and tests with real cameras help a lot.

Run the tests before you send a change. What you contribute is shared under the same [licence](#licence) as Ryze.

## Legal

**Not affiliated with Wyze.** Ryze is an independent project. It is not made, endorsed, sponsored or supported by Wyze Labs, Inc. "Wyze" and the names of its products are trademarks of Wyze Labs, Inc. They are used here only to say which cameras Ryze works with.

**Wyze's terms apply to you.** Your use of Wyze cameras, accounts and API keys is covered by the [Wyze Terms of Service](https://www.wyze.com/policies/terms-of-service). Those terms restrict the use of apps that Wyze did not provide, unless Wyze has agreed in writing, and they do not allow reverse engineering. Read them and decide for yourself. Wyze could limit or close accounts, or change its service so that Ryze stops working.

**How Ryze talks to Wyze.** For your account, camera list, events, power and restart, Ryze uses your own API key sign-in and identifies itself as Ryze. It contains no Wyze software, app secrets or artwork. Wyze has not published how its cameras talk on the local network. That part builds on the open source projects below.

**Use it lawfully.** Only use Ryze with cameras and accounts that are yours or that you have permission to use. The law where you live may limit filming and recording other people, sound in particular.

**No warranty.** Ryze is provided as is, without warranty of any kind. To the extent the law allows, its authors are not liable for damage or loss that comes from using it. Do not rely on it as your only security, smoke or safety alarm.

### Licence

Copyright (C) 2026 ar-nadeem.

Ryze is free software under the [GNU Affero General Public License, version 3](LICENSE) (AGPL-3.0-only). In short:

- You may use, study, change and share it, also for money.
- If you share Ryze or a changed version, you must also offer its full source code under the same licence. The same goes if you let people use a changed version over a network.
- Keep the copyright and licence notices.

Only the [licence text](LICENSE) itself is binding. The parts below keep their own licences. The licence covers the code. It gives no rights to Wyze's names or services.

### Third-party software

The full notices are in [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md).

- The camera library is in large part a Rust version of code from [go2rtc](https://github.com/AlexxIT/go2rtc), and also follows [wyzecam](https://github.com/kroo/wyzecam) and [Pion DTLS](https://github.com/pion/dtls). All three are under the MIT licence.
- The camera settings follow the list of commands in [docker-wyze-bridge](https://github.com/mrlt8/docker-wyze-bridge), which is under the AGPL 3.0.
- [FFmpeg](https://ffmpeg.org) 8.1.4 is included as a separate program, under the LGPL 2.1 or later. The exact source and build options are in [`tools/build-ffmpeg.sh`](tools/build-ffmpeg.sh).
- [Phosphor](https://phosphoricons.com) icons are under the MIT licence.
- The fonts Bricolage Grotesque, Figtree and Geist Mono are under the SIL Open Font License. The licence texts are in [`ui/static/fonts`](ui/static/fonts).
- Ryze also uses open source Rust libraries, listed in the `Cargo.toml` files, each under its own licence.
