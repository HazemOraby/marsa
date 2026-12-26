<p align="center">
  <img src="assets/logo/marsa.png" width="160" alt="Marsa logo">
</p>

<h1 align="center">Marsa</h1>

<p align="center">
  A light glass dock and desktop shell for Windows 11, written in Rust.<br>
  <em>Marsa (مرسى) is Arabic for a place where ships dock.</em>
</p>

<p align="center">
  <img src="docs/demo.gif" width="900" alt="Icons in the dock grow under the mouse, all windows spread out side by side, a window glides to half and a quarter of the screen, and a click in Settings changes the colour of everything">
</p>
<p align="center"><sub>An animation of the main features, not a screen recording. <a href="docs/marsa.mp4">In better quality (MP4)</a></sub></p>

- **Light.** One 2 MB program without a browser engine inside. About 40 MB of memory with
  everything running and under 0.5% of one processor core at rest, measured on a laptop with
  Intel HD Graphics 630.
- **Real glass.** The dock bends the wallpaper behind it like a lens, also in battery saver.
- **Leaves Windows alone.** Your taskbar and mouse pointer come back when you quit.

## What it does

| | |
|---|---|
| **Dock** | Icons grow under the mouse, live window previews, numbers for new messages, Downloads and the Recycle Bin, drop files on anything |
| **Overview** | All windows side by side: `Win+Tab`, or the mouse in the upper left corner |
| **Search** | `Alt+Space`: apps, sums and units, commands, copied text, the web |
| **Control Center** | Wi-Fi and Bluetooth with their devices, brightness, volume, media, dark mode |
| **Windows** | `Win+arrows` for halves, thirds and quarters, `Alt+Tab` with live previews |
| **Top bar** | Clock, battery, network, and a pill for music and volume |
| **Beside the dock** | Processor, memory and network, and your signature |
| **Settings** | Colours, sizes, themes, corners of the screen and a list of all shortcuts |

<p align="center">
  <img src="docs/settings.png" width="640" alt="The settings window">
</p>

## Install

Requires Windows 11 23H2 or newer, 64-bit.

1. Download `marsa-windows-x64.zip` from the [Releases page](https://github.com/HazemOraby/marsa/releases) and unpack it anywhere.
2. Start `marsa.exe`. The program is not signed, so Windows SmartScreen may warn about it.
   Choose *More info*, then *Run anyway*, or build it yourself as described below.

To remove it, open Settings with the gear in the top bar, choose *Quit Marsa*, and delete the
folder. If you had switched on *Start with Windows*, switch it off first.

## Good to know

- Right-click an icon for its windows, recent files and more. Right-click between two
  icons for Settings and Quit.
- While it runs, the taskbar of Windows is gone, together with the small icons beside its
  clock. Settings can bring it back at the edge of the screen or for good. The Windows key
  still opens Start.
- `Alt+Tab`, `Win+Tab` and `Win+arrows` are Marsa's. Settings gives any of them back.
- With several monitors, each has a top bar. Hold the mouse at the lower edge of another
  monitor to bring the dock there. This has had little testing so far.
- Windows of programs that run as administrator cannot be moved, and in front of them the
  shortcuts of Windows apply.
- If Marsa is ended by force, the taskbar and the mouse pointer of Windows come back at the
  next start of Marsa or the next sign-in.
- Pairing a device that shows a code continues on Windows' own Bluetooth page.

## Privacy

Marsa has no account, sends nothing and collects nothing. It goes online only when you choose
a web search, which opens your browser. The last 20 copied texts are kept in memory for the
search and never written to disk; texts that password managers mark as private are skipped.
For the numbers on the icons it reads which app sent a notification and when, not what it
says.

## Files

Everything in Settings is stored in `config.toml` (behaviour) and `theme.toml` (look), in the
folder `config` beside the program or in `%APPDATA%\Marsa`. Changes to them show at once.
After a mistake the last good look stays, the rim of the dock turns red, and right-clicking
the glass names the line to fix.

## Build

`cargo build --release` with Rust 1.91 or newer and the Visual Studio C++ Build Tools.
Do not use the target `x86_64-pc-windows-gnu`, whose programs crashed at the start on
Windows build 26300; `x86_64-pc-windows-gnullvm` works.

| Crate | Role |
|---|---|
| `marsa-core` | Geometry, glass, springs, search. No Windows code, no `unsafe` |
| `marsa-config` | The settings files, themes and file watching. No `unsafe` |
| `marsa-platform` | Windows system APIs |
| `marsa-ui` | Direct2D and Windows.UI.Composition |
| `marsa` | The program and its self-tests. No `unsafe` |

`cargo test -p marsa-core -p marsa-config` runs on any system. `bin\run-selftest.cmd` tests
the real thing: put `marsa.exe` next to it, start it, and leave the mouse alone for three
minutes. It changes volume, brightness, dark mode and Bluetooth for a moment and puts them
back.

## Licence

Copyright (C) 2026 Hazem Oraby. Marsa is free software under the
[GNU General Public License 3.0](LICENSE): you may use, change and share it, and whoever
gives out a changed version has to share its source code under the same licence. There is no
warranty.

The libraries inside are listed in [THIRD-PARTY.md](THIRD-PARTY.md).

Marsa is not connected to Apple or Microsoft. All product names belong to their owners.
