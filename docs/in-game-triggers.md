# In-game triggers — status

Phase 1 of "the game tells Rewarp when something worth clipping happens".
Branch `feat/in-game-triggers`, version 2.2.0. Detection is passive: nothing is
read from the game, hooked, injected or sent back — Rewarp only listens and saves.

## What is done

### Detection (lib `src/triggers/`)
- `gsi.rs` — Game State Integration. Parses a CS2 push and diffs your own
  `match_stats.kills` / `match_stats.deaths` and `state.health`; a counter going
  up is a Kill, a death count going up (or health hitting 0) is a Death. The
  first push of a session and of a new map only seeds the counters, so joining
  mid-match never fires. Also holds the cfg contents, CS2 folder discovery
  (Steam registry → `libraryfolders.vdf` → `appmanifest_730.acf`), and cfg
  write/remove.
- `markers.rs` — sound markers. A slice of a clip's audio becomes a template of
  band energies (Goertzel, 24 log-spaced bands, Hann window, unit-normalised so
  pictures compare by direction). Stored as TOML under `%APPDATA%\Rewarp\markers`.
- `engine.rs` — ties it together: per-game rules, a cooldown gate, marker
  matching against the captured audio, and the marker store.
- `mod.rs` — `TriggerRule`, `TriggerGate`, `TriggerEvent`, `CS2_GAME`, `GSI_PORT`.

### Recorder (daemon `src/bin/rewarp_recorder/triggers.rs`)
- A localhost HTTP listener on port 3000 reads GSI pushes (hand-rolled TCP + HTTP,
  no new dependency), answers every push with 200, and dispatches hits into the
  existing clip-save path via `trigger_save_clip_post` (trigger post-buffer).
- The audio-capture loop (`audio_loop.rs`) taps captured game sound into the
  markers; a marker that hears its sound saves a clip.

### Settings page (`src/ui/clean/settings/triggers.rs`)
- Settings → *Games* → **Triggers**: CS2 kill/death toggles, an **Install**
  button that writes the CS2 cfg behind a `ConfirmDialog`, post-buffer + cooldown
  dropdowns, and a sound-markers list with a pick-a-clip dialog.

### Wiring
- `AppConfig`: `trigger_rules`, `trigger_post_buffer_secs`, `trigger_cooldown_secs`
  (normalised and clamped in `normalize_loaded_config`).
- IPC: `TriggerAddMarker`, `TriggerRemoveMarker`, `TriggerInstallCfg`,
  `TriggerRemoveCfg`. The marker list rides along in every snapshot.
- i18n: every new string has a DE and an EL entry.

## What is verified
- `tools/check.ps1` green: `cargo check --all-targets` with `-Dwarnings`, then
  `cargo test --workspace --locked` — 218 tests, 17 of them new for triggers
  (watcher diffing, gate/cooldown, marker match + refractory, HTTP parsing,
  engine rules).
- The listener's HTTP parsing and all detection logic are unit-tested.

## What is left
- **Visual check** — the Triggers page has not been seen rendered yet.
- **Live CS2 test** — install the cfg, play a round, confirm a real kill saves a
  clip. The payload shape is confirmed from the `cs2-gsi` crate; a real push is
  the only remaining unknown.
- **Phase 2 sources** — LoL Live Client Data (port 2999), Dota 2 GSI, and
  screen-template matching.
- **Marker creation UX** — the pick-a-clip + typed start-seconds dialog works but
  could be nicer (scrub the clip and pick the moment visually).
- **Release binaries** — `target\release` is locked by a leftover elevated
  recorder (PID varies); stop it (Task Manager as admin, or reboot) and rebuild
  to refresh `rewarp.exe` / `rewarp-recorder.exe` / the installer.

## Testing without the game
The listener answers any HTTP POST on port 3000. With the recorder running and a
CS2 rule switched on, seed it once, then send a higher kill count to fire:

```powershell
$seed = '{"map":{"name":"de_mirage"},"player":{"state":{"health":100},"match_stats":{"kills":1,"deaths":0}}}'
Invoke-RestMethod -Method Post -Uri http://localhost:3000/ -Body $seed -ContentType "application/json"
$kill = '{"map":{"name":"de_mirage"},"player":{"state":{"health":100},"match_stats":{"kills":2,"deaths":0}}}'
Invoke-RestMethod -Method Post -Uri http://localhost:3000/ -Body $kill -ContentType "application/json"
```

The first push only seeds; the second (kills 1 → 2) fires a Kill clip. The
cooldown then holds further clips for its duration.