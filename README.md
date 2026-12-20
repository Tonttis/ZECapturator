<img src="docs/images/banner.png" alt="Rewind: clip your games, cut them, share them" width="100%" />

Something great just happened in your game? Press one key and it is saved.
Rewind is a small, fast clipping app for Windows with a library and a real
video editor built in.

No account. No ads. No uploads.

## Features

### Everything in one place

Your latest clip is waiting when you open Rewind, with the others right below
it. Hold the mouse over a clip and it plays. Everything is sorted by game, with
folders, favorites and search.

### A real video editor

Put clips together, split them, change the speed and colors, and add text, music
and pictures. One click makes a clip upright for TikTok and Shorts. Your
original clip always stays as it is.

<img src="docs/images/editor.png" alt="The video editor" width="100%" />

### Quick cuts and small files

Drag the ends to trim. Too big to send? Choose a size and Rewind makes it fit.

<img src="docs/images/viewer.png" alt="Watching and trimming a clip" width="100%" />

### And also

- **Clips from 15 seconds to 30 minutes**, or record for as long as you like
- **Full screen, borderless and windowed** games
- **Separate sound tracks** for the game, your microphone and other apps
- **A Trash**, so a deleted clip can come back
- **Automatic backups** of your library after every change
- **Recordings that survive a crash**
- **English, German and Greek**

## Install

1. Download **`Rewind-Setup-x64.exe`** from the [latest release](https://github.com/reqonn/Rewind/releases/latest).
2. Open it and choose **Install**.
3. Answer a few quick questions, and you are ready.

Windows asks for permission once. Choose **Yes**, so that your keys also work
in games that run as administrator.

> [!NOTE]
> Windows may say it does not know this app, because it is not signed yet.
> Choose **More info**, then **Run anyway**.

You need Windows 11 and a graphics card from NVIDIA, AMD or Intel.

## Keys

| Key | What it does |
| :---: | --- |
| <kbd>F8</kbd> | Save a clip |
| <kbd>F9</kbd> | Mark a moment |
| <kbd>F10</kbd> | Start or stop recording |
| <kbd>Ctrl</kbd> + <kbd>M</kbd> | Microphone on or off |

You can change all of them in the settings.

## How it compares

| | Rewind | Medal | NVIDIA App | OBS |
| --- | :---: | :---: | :---: | :---: |
| Saves the last moments | ✅ | ✅ | ✅ | ✅ |
| Works without an account | ✅ | ❌ | ✅ | ✅ |
| No ads | ✅ | ❌ | ✅ | ✅ |
| Any graphics card | ✅ | ✅ | ❌ | ✅ |
| Clip library | ✅ | ✅ | ✅ | ❌ |
| Editor with several tracks | ✅ | ✅ | ❌ | ❌ |
| Open source | ✅ | ❌ | ❌ | ✅ |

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
| **Backups** | ❌ | Automatic |
| **Noise reduction** | ❌ | ✅ |
| **Push to talk** | ❌ | ✅ |
| **Settings for each game** | ❌ | ✅ |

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
cargo build --release --bin rewind --bin rewind-daemon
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
<sub>Open source under the <a href="LICENSE">GPL v3</a>. Rebuilt in December 2026 from an early version of <a href="https://github.com/BioBuch/Rewind">BioBuch/Rewind</a>.</sub>
</div>
