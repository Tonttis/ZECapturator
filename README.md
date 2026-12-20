<div align="center">

<img src="docs/images/banner.png" alt="Rewind: clip your games, cut them, share them" width="100%" />

<br /><br />

**A fast, lightweight game clipper for Windows, written in Rust.**<br />
No account. No ads. No uploads.

<a href="https://github.com/reqonn/Rewind/releases/latest"><img src="https://img.shields.io/github/v/release/reqonn/Rewind?style=for-the-badge&labelColor=1c1c1f&label=Download&color=b6f03c" alt="Download the latest version" height="30" /></a>
<a href="https://discord.gg/jTRsPrsqxh"><img src="https://img.shields.io/badge/Discord-Join-5865F2?style=for-the-badge&labelColor=1c1c1f&logo=discord&logoColor=white" alt="Join the Discord" height="30" /></a>
<a href="https://github.com/reqonn/Rewind"><img src="https://img.shields.io/github/stars/reqonn/Rewind?style=for-the-badge&labelColor=1c1c1f&label=Stars&color=3a3a40&logo=github&logoColor=white" alt="Stars on GitHub" height="30" /></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL%20v3-3a3a40?style=for-the-badge&labelColor=1c1c1f" alt="License: GPL v3" height="30" /></a>

</div>

## Features

- **Instant clips:** save the last 15 seconds to 30 minutes, or record a whole session
- **Any game:** full screen, borderless or windowed
- **Library:** sorted by game, with folders, favorites and search
- **Separate sound tracks:** game, microphone and other apps
- **Small files:** choose a size and the clip fits
- **Safe:** Trash, automatic backups and crash recovery

### Video editor

Several tracks, text, music, pictures, speed and colors. Upright videos for
TikTok and Shorts in one click.

<img src="docs/images/editor.png" alt="The video editor" width="100%" />

### Viewer

Watch, trim and share.

<img src="docs/images/viewer.png" alt="Watching and trimming a clip" width="100%" />

## Install

Download **[Rewind-Setup-x64.exe](https://github.com/reqonn/Rewind/releases/latest/download/Rewind-Setup-x64.exe)**
and run it. You need Windows 11 and a graphics card from NVIDIA, AMD or Intel.

> [!NOTE]
> Rewind is not signed yet, so Windows may show a warning: choose **More info**,
> then **Run anyway**. It also asks for permission once, so that your hotkeys
> work in every game. Every [release](https://github.com/reqonn/Rewind/releases/latest)
> has a VirusTotal scan you can check.

## Keys

| Key | What it does |
| :---: | --- |
| <kbd>F8</kbd> | Save a clip |
| <kbd>F9</kbd> | Mark a moment |
| <kbd>F10</kbd> | Start or stop recording |
| <kbd>Ctrl</kbd> + <kbd>M</kbd> | Microphone on or off |

All of them can be changed in the settings.

## How it compares

| | Rewind | Medal | NVIDIA App | OBS |
| --- | :---: | :---: | :---: | :---: |
| Saves the last moments | Yes | Yes | Yes | Yes |
| Works without an account | Yes | No | Yes | Yes |
| No ads | Yes | No | Yes | Yes |
| Any graphics card | Yes | Yes | No | Yes |
| Clip library | Yes | Yes | Yes | No |
| Editor with several tracks | Yes | Yes | No | No |
| Open source | Yes | No | No | Yes |

<sub>The free versions, as of December 2026.</sub>

## Rebuilt from the ground up

<img src="docs/images/rebuilt.png" alt="Rebuilt from the ground up: 87% of the code is new or rewritten, 13% is from the original" width="100%" />

Rewind began as [BioBuch's Rewind](https://github.com/BioBuch/Rewind). Since
then almost everything has been redesigned and rewritten.

| | Original | Now |
| --- | --- | --- |
| **Editor** | Basic cuts | Full video editor |
| **Clip length** | 5 minutes | 30 minutes |
| **Deleted clips** | 8 seconds to undo | Trash |
| **Backups** | No | Automatic |
| **Noise reduction** | No | Yes |
| **Push to talk** | No | Yes |
| **Settings for each game** | No | Yes |

<sub>Compared with version 1.6.1.</sub>

## Questions

<details>
<summary><b>Can I get banned for using it?</b></summary>
<br />

Rewind only records the picture Windows shows. It never touches the game: no
reading its memory, nothing put inside it and no overlay. Every anti-cheat makes
its own decisions though, so nobody can promise it for every game.

</details>

<details>
<summary><b>Will it slow down my game?</b></summary>
<br />

The graphics card has its own part for making videos, and Rewind uses that. When
you close the window, only a small recorder keeps running.

</details>

<details>
<summary><b>Where are my clips?</b></summary>
<br />

In a normal folder on your PC, as normal video files. You choose the folder.

</details>

<details>
<summary><b>How do I build it myself?</b></summary>
<br />

Install [Rust](https://rustup.rs) and the Windows SDK, then:

```powershell
git clone https://github.com/reqonn/Rewind.git
cd Rewind
cargo build --release --bin rewind --bin rewind-recorder
cargo build --release --bin Rewind-Setup
```

[How it is put together](docs/ARCHITECTURE.md) ·
[How to help](CONTRIBUTING.md)

</details>

## Made with AI

Rewind was made by [reqonn](https://github.com/reqonn) together with AI coding
tools. The ideas, the design choices and the testing in real games are human;
much of the code was written by AI.

<div align="center">
<br />
<sub><a href="https://discord.gg/jTRsPrsqxh">Discord</a> · <a href="docs/PRIVACY.md">Privacy</a> · <a href="docs/CODE_SIGNING.md">Code signing policy</a></sub>
<br />
<sub>Open source under the <a href="LICENSE">GPL v3</a>. Rebuilt in December 2026 from an early version of <a href="https://github.com/BioBuch/Rewind">BioBuch/Rewind</a>.</sub>
</div>
