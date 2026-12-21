# In-game triggers — status

Phase 1 of "the game tells ZECapturator when something worth clipping happens", plus
logical clip naming and multikill merging (version 2.3.0). Detection is passive:
nothing is read from the game, hooked, injected or sent back — ZECapturator only
listens and saves.

## What is done

### Detection (lib `src/triggers/`)
- `gsi.rs` — Game State Integration. Parses a CS2 push and diffs your own
  `match_stats.kills` / `match_stats.deaths` and `state.health`; a counter going
  up is a Kill, a death count going up (or health hitting 0) is a Death. The
  round is `map.round` (rounds already finished; it goes up when a round ends),
  because CS2's `round` section carries no number. After your death CS2 fills the
  `player` block with the teammate you spectate — `provider.steamid` (always you)
  is compared with `player.steamid`, and a spectated block is ignored, so the
  teammate's kills are never yours; the switch to spectating is the death that
  ends the round's kills. The first push of a session and of a new map only seeds
  the counters, so joining mid-match never fires. Also holds the cfg contents,
  CS2 folder discovery (Steam registry → `libraryfolders.vdf` →
  `appmanifest_730.acf`), and cfg write/remove.
- `markers.rs` — sound markers. A slice of a clip's audio becomes a template of
  band energies (Goertzel, 24 log-spaced bands, Hann window, unit-normalised so
  pictures compare by direction). Stored as TOML under `%APPDATA%\Rewarp\markers`.
- `engine.rs` — ties it together: per-game rules, marker matching against the
  captured audio, and the marker store. Every kill or death that passes its rule
  comes out as a `Hit` (game, name, `HitKind`); there is no per-event cooldown
  any more — close hits are merged on the recorder instead.
- `mod.rs` — `TriggerRule`, `TriggerEvent`, `CS2_GAME`, `GSI_PORT`,
  `multikill_name` (1 → Kill, 2 → 2K, 3 → 3K, 4 → 4K, 5+ → Ace).

### Recorder (daemon `src/bin/rewarp_recorder/triggers.rs`)
- A localhost HTTP listener on port 3000 reads GSI pushes (hand-rolled TCP + HTTP,
  no new dependency), answers every push with 200, and hands hits to a queue.
- **Multikill merge:** hits queue as batches. A kill joins any kill batch of the
  same round already waiting (up to 60 s apart, at most an Ace) — a loud-mic clip
  between two kills does not split the round. The batch is named by its count
  (`Kill`, `2K`, `3K`, `4K`, `Ace`) with the map in the name (`2K (de_mirage)`).
  A batch without round info saves once the action goes quiet. A round batch
  **waits for the round**: it saves when `map.round` goes up (the round ended),
  when the player dies (health to zero or the spectate switch, even with the
  death rule off), or at the limits (60 s of silence, or 210 s of age so the
  kills never leave the replay buffer). Kills are never held by the wait between
  clips; deaths and markers still are.
- **Idle cut:** a trigger clip keeps a window around every kill (5 s before,
  3 s after, plus the post tail) and cuts the idle between them, joined
  straight back into one clip. The replay buffer keeps at least four minutes
  while CS2 triggers are armed, so a whole round fits (Premier and Competitive
  rounds end near three minutes, Casual near four; Wingman is shorter). Other
  saves (manual, death, mic, markers) take the clip length that is set, not the
  extended window.
- **Timeline:** every kill (when its rule is on), death and flash is marked
  with its time; the recorder keeps the marks for 300 s and the trim stamps the
  ones that land in the kept footage into the clip. A flash is
  `player_state.flashed` (0–255) jumping up between two pushes — it decays
  after, so only a rise counts. The marks live in the library and in the clip
  file's tag, and the player shows them as icons on the progress line
  (crosshair, skull, light burst); clicking one seeks to it. Manual clips and
  recordings carry no marks yet.
- **More marks (2.8.0):** headshot (`round_killhs` up), MVP (`mvps` up), ace
  (`round_kills` crossing 5), sniper kill (active weapon is an awp/ssg/scar/
  g3sg), kill made while flashed or in a smoke (your level at the kill), and
  the bomb planted / exploded (`round.bomb` — read even while spectating, since
  the round section belongs to the match). Kill-derived marks need the kill
  rule; the rest always mark. The cfg now asks `round` and `player_weapons`,
  so CS2 must be restarted once after the update.
- **Pre/post-roll (2.8.0):** Settings → Triggers chooses the seconds kept
  before and after every kill in a trigger clip (defaults 5 and 3).
- **cfg refresh:** the recorder rewrites an installed CS2 cfg on start, so the
  heartbeat (2 s, one push can carry several kills — each counts) and the
  `map` / `round` sections stay current.
- `run_trigger_queue` (its own supervised thread) saves one batch at a time, so
  clips never collide; each save plays the event's chime.
- **Loud mic** (2.4.1): the captured mic audio is watched for a peak that jumps
  far above its two-second average (`src/triggers/mic.rs`); a shout saves a
  "Loud mic" clip, gated by the same wait between clips. Toggle in
  Settings → Triggers → "Save a clip when your mic gets loud".

### Clip naming
- Trigger clips are named after what happened: **Kill**, **2K**, **3K**, **4K**,
  **Ace**, **Death**, or the marker's name.
- Every other clip (manual, recordings) is named after the game and the time:
  **Counter-Strike 2 2026-12-21 14:32**.
- The file on disk keeps the full date-time (`Counter-Strike 2 2026-12-21
  14-32-05.mp4`), so nothing is ever overwritten; the library title is the
  logical name above.
- Each event type has its own sound (`Chime::TriggerKill`, `TriggerDeath`,
  `TriggerMulti`, `TriggerAce`, `TriggerMarker`), switched together under
  Settings → Sounds → **In-game trigger**.

### Settings page (`src/ui/clean/settings/triggers.rs`)
- Settings → *Games* → **Triggers**: CS2 kill/death toggles, an **Install**
  button that writes the CS2 cfg behind a `ConfirmDialog`, post-buffer + wait
  dropdowns, and a sound-markers list with a pick-a-clip dialog.

### Wiring
- `AppConfig`: `trigger_rules`, `trigger_post_buffer_secs`, `trigger_cooldown_secs`
  (normalised and clamped in `normalize_loaded_config`).
- IPC: `TriggerAddMarker`, `TriggerRemoveMarker`, `TriggerInstallCfg`,
  `TriggerRemoveCfg`. The marker list rides along in every snapshot.
- i18n: every new string has a DE and an EL entry.
- The updater checks `Tonttis/ZECapturator` releases, so updates come from this build's
  own GitHub.

## What is verified
- `tools/check.ps1` green: `cargo check --all-targets` with `-Dwarnings`, then
  `cargo test --workspace --locked`.
- The listener's HTTP parsing, the merge rules (close kills join, a death does
  not, the wait holds new clips), kill naming and all detection logic are
  unit-tested.

## What is left
- **Live CS2 test** of the new naming: play a round, confirm a kill saves a clip
  named "Kill", two close kills save one named "2K", and the event chimes play.
- **Phase 2 sources** — LoL Live Client Data (port 2999), Dota 2 GSI, and
  screen-template matching.
- **Marker creation UX** — the pick-a-clip + typed start-seconds dialog works but
  could be nicer (scrub the clip and pick the moment visually).

## Testing without the game
The listener answers any HTTP POST on port 3000. With the recorder running and a
CS2 rule switched on, seed it once, then send a higher kill count to fire:

```powershell
$seed = '{"map":{"name":"de_mirage"},"player":{"state":{"health":100},"match_stats":{"kills":1,"deaths":0}}}'
Invoke-RestMethod -Method Post -Uri http://localhost:3000/ -Body $seed -ContentType "application/json"
$kill = '{"map":{"name":"de_mirage"},"player":{"state":{"health":100},"match_stats":{"kills":2,"deaths":0}}}'
Invoke-RestMethod -Method Post -Uri http://localhost:3000/ -Body $kill -ContentType "application/json"
```

The first push only seeds; the second (kills 1 → 2) fires a Kill clip. Send a
third push with kills 3 within the post-buffer (a few seconds later) and the two
merge into one clip named "2K". The wait between clips then holds further clips
for its duration.