# Contributing to ZECapturator

## Build it

You need Windows 11 (x64), stable [Rust](https://rustup.rs) and the Windows SDK.

```powershell
git clone https://github.com/Tonttis/ZECapturator.git
cd Rewarp
cargo build --release --bin ZECapturator --bin ZECapturator-Recorder
powershell -ExecutionPolicy Bypass -File tools/check.ps1
```

## Change it

`tools/check.ps1` has to pass before every commit. [AGENTS.md](AGENTS.md) has
the rules for code and design, [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
shows how the parts fit together.

- One topic per pull request, with a test for anything that is easy to break.
- Never read or write a game's memory, load code into it, hook its graphics or
  send it made-up input. ZECapturator must stay safe for every anti-cheat.
