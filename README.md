<div align="center">

<p><img src="docs/images/banner.png" alt="Rewind: clip your games, cut them, share them" width="100%" /></p>

<a href="https://github.com/reqonn/Rewind/releases/latest"><img src="https://img.shields.io/github/v/release/reqonn/Rewind?style=for-the-badge&labelColor=1c1c1f&label=Download&color=b6f03c" alt="Download the latest version" height="30" /></a>
<a href="https://discord.gg/jTRsPrsqxh"><img src="https://img.shields.io/badge/Discord-Join-5865F2?style=for-the-badge&labelColor=1c1c1f&logo=discord&logoColor=white" alt="Join the Discord" height="30" /></a>
<a href="https://github.com/reqonn/Rewind"><img src="https://img.shields.io/github/stars/reqonn/Rewind?style=for-the-badge&labelColor=1c1c1f&label=Stars&color=3a3a40&logo=github&logoColor=white" alt="Stars on GitHub" height="30" /></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL%20v3-3a3a40?style=for-the-badge&labelColor=1c1c1f" alt="License: GPL v3" height="30" /></a>

**A fast, lightweight game clipper for Windows, written in Rust.**<br />
No account. No ads. No uploads.

</div>

## Features

- **Instant clips:** save the last 15 seconds to 30 minutes, or record a whole session
- **Any game:** full screen, borderless or windowed
- **Light:** closing the window frees its memory. Only a small recorder stays, and your graphics card does the recording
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

## Rewind vs other clipping apps

| | Rewind | Medal | Insights | Outplayed | NVIDIA App | OBS |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| No ads | ✅ | ❌ | ❌ | ❌ | ✅ | ✅ |
| No paid plan | ✅ | ❌ | ❌ | ❌ | ✅ | ✅ |
| No account needed | ✅ | ❌ | ❌ | ❌ | ✅ | ✅ |
| No watermark on shared clips | ✅ | ❌ | ✅ | Can be turned off | ✅ | ✅ |
| Open source | ✅ | ❌ | ❌ | ❌ | ❌ | ✅ |
| Any graphics card | ✅ | ✅ | ✅ | ✅ | ❌ | ✅ |
| Clip library | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Editor with several tracks | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ |

<sub>The free versions, as of December 2026.</sub>

## Rebuilt from the ground up

<img src="docs/images/rebuilt.png" alt="Rebuilt from the ground up: 87% of the code is new or rewritten, 13% is from the original" width="100%" />

Rewind began as [BioBuch's Rewind](https://github.com/BioBuch/Rewind). Since
then almost everything has been redesigned and rewritten.

<div align="center">

## Comparison to Rewind V1 by BioBuch

Same clips in both apps. Left is V1 (1.6.1), right is ours.

<img src="docs/images/v1-home.png" alt="Home page: Rewind V1 by BioBuch on the left, our Rewind on the right" width="100%" />

<details>
<summary><b>Show the player, the editor and everything new</b></summary>
<br />

### Player

<img src="docs/images/v1-player.png" alt="Clip player: Rewind V1 by BioBuch on the left, our Rewind on the right" width="100%" />

### Editor

<img src="docs/images/v1-editor.png" alt="Editor: Rewind V1 by BioBuch on the left, our Rewind on the right" width="100%" />

### What V1 does not have

<img src="docs/images/v1-new-editor.png" alt="New: a video editor with text, music, speed, colors and several tracks" width="100%" />

<img src="docs/images/v1-new.png" alt="New: projects, upright videos with blurred sides, a Trash, folders inside folders, settings for each game, noise reduction and push to talk" width="100%" />

### Side by side

| | V1 by BioBuch | Ours |
| --- | :---: | :---: |
| **Longest clip** | 5 minutes | 30 minutes |
| **Cut a clip** | ✅ | ✅ |
| **Text, music and pictures** | ❌ | ✅ |
| **Speed, colors and fades** | ❌ | ✅ |
| **Several clips in one video** | ❌ | ✅ |
| **Projects** | ❌ | ✅ |
| **Upright videos** | Cropped | Cropped or with blurred sides |
| **Square videos** | ❌ | ✅ |
| **Pictures on the timeline** | ❌ | ✅ |
| **Folders inside folders** | ❌ | ✅ |
| **Deleted clips** | 8 seconds to undo, then the Recycle Bin | Trash inside the app |
| **Game icons** | Need an API key | Automatic |
| **Settings for each game** | ❌ | ✅ |
| **Noise reduction** | ❌ | ✅ |
| **Push to talk** | ❌ | ✅ |
| **Screenshots** | ❌ | ✅ |
| **Backups** | ❌ | ✅ |
| **Recording survives a crash** | ❌ | ✅ |

</details>

</div>

## Made with AI

Rewind was made by [reqonn](https://github.com/reqonn) together with AI coding
tools. The ideas, the design choices and the testing in real games are human;
much of the code was written by AI.

## FAQ

**Is it a good alternative to Medal, ShadowPlay or Outplayed?**<br />
Yes, if you want your clips on your own PC. Rewind is a free and open source
instant replay app for Windows 11. Medal is the better choice if you want a
social feed and online hosting.

**Can I get banned for using it?**<br />
Rewind only records the picture Windows shows and never touches the game. Every
anti-cheat makes its own decisions though, so nobody can promise it for every game.

**Where are my clips?**<br />
In a normal folder on your PC, as normal video files. You choose the folder.

**Can I build it myself?**<br />
Yes, [here is how](CONTRIBUTING.md#build-it).

<div align="center">
<br />
<sub><a href="https://discord.gg/jTRsPrsqxh">Discord</a> · <a href="docs/PRIVACY.md">Privacy</a> · <a href="docs/CODE_SIGNING.md">Code signing policy</a></sub>
<br />
<sub>Open source under the <a href="LICENSE">GPL v3</a>. Rebuilt in December 2026 from an early version of <a href="https://github.com/BioBuch/Rewind">BioBuch/Rewind</a>.</sub>
</div>
