<div align="center">

<p><img src="docs/images/banner.png" alt="ZECapturator: clip your games. Cut them. Share them. All on your own PC." width="100%" /></p>

<a href="https://github.com/Tonttis/ZECapturator/releases/latest"><img src="https://img.shields.io/github/v/release/Tonttis/ZECapturator?style=for-the-badge&labelColor=1c1c1f&label=Download&color=8b5cf6" alt="Download the latest version" height="30" /></a>
<a href="https://github.com/Tonttis/ZECapturator"><img src="https://img.shields.io/github/stars/Tonttis/ZECapturator?style=for-the-badge&labelColor=1c1c1f&label=Star%20on%20GitHub&color=3a3a40&logo=github&logoColor=white" alt="Star on GitHub" height="30" /></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL%20v3-3a3a40?style=for-the-badge&labelColor=1c1c1f" alt="License: GPL v3" height="30" /></a>

**ZECapturator (a.k.a. ZEC) — clip your games. Cut them. Share them. All on your own PC.**<br />
A fast, lightweight game clipper for Windows, written in Rust.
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
- **In-game triggers:** Counter-Strike 2 kills and deaths save clips on their own, named Kill, 2K, 3K, 4K, Ace
- **Your own sharing:** upload clips to your own Fireshare library

## Install

Download **[ZECapturator-Setup-x64.exe](https://github.com/Tonttis/ZECapturator/releases/latest/download/ZECapturator-Setup-x64.exe)**
and run it. You need Windows 11 and a graphics card from NVIDIA, AMD or Intel.

> [!NOTE]
> ZECapturator is not signed yet, so Windows may show a warning: choose **More info**,
> then **Run anyway**. It also asks for permission once, so that your hotkeys
> work in every game. Every [release](https://github.com/Tonttis/ZECapturator/releases/latest)
> is built from the source in this repository.

## Keys

| Key | What it does |
| :---: | --- |
| <kbd>F8</kbd> | Save a clip |
| <kbd>F9</kbd> | Mark a moment |
| <kbd>F10</kbd> | Start or stop recording |
| <kbd>Ctrl</kbd> + <kbd>M</kbd> | Microphone on or off |

All of them can be changed in the settings.

## ZECapturator vs other clipping apps

| | ZECapturator | Medal | Insights | Outplayed | NVIDIA App | OBS |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| No ads | ✅ | ❌ | ❌ | ❌ | ✅ | ✅ |
| No paid plan | ✅ | ❌ | ❌ | ❌ | ✅ | ✅ |
| No account needed | ✅ | ❌ | ❌ | ❌ | ✅ | ✅ |
| Share without a watermark | ✅ | ❌ | ✅ | ✅ | ✅ | ✅ |
| Open source | ✅ | ❌ | ❌ | ❌ | ❌ | ✅ |
| Any graphics card | ✅ | ✅ | ✅ | ✅ | ❌ | ✅ |
| Clip library | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Editor with several tracks | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ |

<sub>The free versions, as of December 2026.</sub>

## FAQ

<details>
<summary><b>Is it a good alternative to Medal, ShadowPlay or Outplayed?</b></summary>
<br />

Yes, if you want your clips on your own PC. ZECapturator is a free and open source
instant replay app for Windows 11. Medal is the better choice if you want a
social feed and online hosting.

</details>

<details>
<summary><b>Can I get banned for using it?</b></summary>
<br />

ZECapturator only records the picture Windows shows and never touches the game. Every
anti-cheat makes its own decisions though, so nobody can promise it for every game.

</details>

<details>
<summary><b>Will it slow down my game?</b></summary>
<br />

Your graphics card has its own part for making videos, and ZECapturator uses that. When
you close the window, only a small recorder keeps running.

</details>

<details>
<summary><b>Where are my clips?</b></summary>
<br />

In a normal folder on your PC, as normal video files. You choose the folder.

</details>

<details>
<summary><b>Can I build it myself?</b></summary>
<br />

Yes, [here is how](CONTRIBUTING.md#build-it).

</details>

## Made with AI

This version of ZECapturator is kept by [Tonttis](https://github.com/Tonttis) together
with AI coding tools. The ideas, the design choices and the testing in real games
are human; much of the code was written by AI.

<div align="center">
<br />

Like ZECapturator? A ⭐ helps others find it.

<a href="docs/PRIVACY.md"><img src="https://img.shields.io/badge/Privacy-1c1c1f?style=for-the-badge" alt="Privacy" height="30" /></a>

<sub>Open source under the <a href="LICENSE">GPL v3</a> with <a href="NOTICE.md">extra terms</a>: keep the credit, use your own name and logo. A fork of <a href="https://github.com/reqonn/Rewarp">reqonn/Rewarp</a>.</sub>

</div>