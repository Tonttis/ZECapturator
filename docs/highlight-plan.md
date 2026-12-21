# Highlight plan — event timeline and AI selection

The order below is the order of work. Everything is passive: ZECapturator only
listens to Counter-Strike 2's Game State Integration (GSI) and analyses its own
recorded files. Nothing reads game memory, hooks graphics, injects or sends fake
input.

## What GSI actually gives us (the ceiling)

`player_state` (we already ask for it): `health`, `flashed`, `smoked`, `burning`,
`round_kills`, `round_killhs`. `player_match_stats`: `kills`, `deaths`, `assists`,
`mvps`, `score`. `map`: `name`, `round` (rounds finished), `phase`, team scores.
`round`: `phase` (`freezetime`/`live`/`over`), `bomb` (planted/exploded),
`win_team`. `player_weapons`: the active weapon (e.g. `weapon_awp`).

Not available to a playing client: `all_players` (alive counts — observer only),
per-kill detail (weapon, headshot, penetration, victim flash) — those live in CS2
game events / demos, not GSI.

## Phase 1 — the player event timeline  (done in 2.7.0)

Goal: the player shows duration + playback (already there) and, under it, a
timeline with a simple icon per event — kill, death, flashed — click to seek.

- [x] Detect **flash**: `player_state.flashed` (0–255, jumps when a flashbang
      hits, decays after) rising above a threshold between two pushes is a
      flash. `flashed` already arrives (the cfg asks `player_state`).
- [x] An event model: `ClipEvent { kind, at_ms }` in `src/clip_event.rs`; kinds
      `kill`, `death`, `flash` travel as words, so a newer kind never breaks an
      older read.
- [x] Record events per clip: the engine marks every kill (when its rule is on),
      every death and every flash with its time; the recorder keeps them for 300
      s; the trim stamps the ones that land in the kept footage into the clip.
- [x] Store them: the library `events` column and the clip file's tag carry
      them; manual bookmarks stay as they are.
- [x] Player UI: the progress line carries an icon per moment (crosshair = kill,
      skull = death, light burst = flash) on a dark dot, the name above the
      line on hover, click snaps to it. Icons by name from `ui_kit`, theme
      tokens only.
- [x] i18n (DE + EL) for every new string.

Not yet: events on manual clips and recordings (only trigger clips carry them),
and events following an edit (a cut shifts times; bookmarks do, events not yet).

## Phase 2 — the event list  (what is possible)

| Want | How | Status |
|---|---|---|
| **MVP** | `match_stats.mvps` going up | ✅ |
| **Headshot** | `player_state.round_killhs` going up (per round) | ✅ |
| **Ace** | 5 kills in one round (we count round kills) | ✅ |
| **Sniper kill** | the active weapon is AWP/SSG at the kill (`player_weapons`) | ✅ — a precise *flick* (quick-scope timing) is not measurable from GSI; marked as a sniper kill |
| **Flash/smoke kill** | *your* `flashed`/`smoked` state at the kill | ✅ "you killed while flashed/smoked". Killing a *flashed enemy* or *through smoke* needs the `player_death` game event — not in GSI ❌ |
| **Bomb planted/exploded** | `round.bomb` | ✅ as a round marker |
| **Bomb clutch** | kills while `round.bomb == planted` | ✅ partial — "last alive" needs alive counts ❌ |
| **1vX clutch** | visible-enemy count from the video (Phase 3), or alive counts ❌ | ⚠️ GSI hides `all_players` from players; the camera can estimate enemies on screen |
| **Wallbang** | `player_death.penetrated` game event | ❌ not in GSI (needs demo/game-event parsing) |
| **Configurable pre-roll / post-roll** | we already trim around kills | ✅ expose as settings |
| **Match & round organization** | `map.name` + `map.round` + date | ✅ folders/naming |
| **Highlight scoring** | derive a score from the events above | ✅ |

Not done (would need demo parsing or live game traffic — outside the passive
rule): wallbang, enemy-flash / thru-smoke kills, true 1vX alive counts. Demo
parsing is a possible later phase if you want them; it is heavy (289 game events).

### Shipped in 2.8.0

- [x] **Headshot**: `player_state.round_killhs` going up (per round; a lower
      value is the round reset, not headshots).
- [x] **MVP**: `match_stats.mvps` going up.
- [x] **Ace**: `round_kills` crossing 5 in one round.
- [x] **Sniper kill**: the active weapon (`player_weapons`, `state: active`)
      named awp / ssg / scar / g3sg — matched by name because the weapon type
      is not always sent. A precise *flick* is not measurable from GSI.
- [x] **Flash / smoke kill**: your `flashed` / `smoked` level above the bar at
      the kill.
- [x] **Bomb planted / exploded**: `round.bomb`; read even while spectating,
      because the round section belongs to the match.
- [x] **Configurable pre-roll / post-roll**: Settings → Triggers, seconds kept
      before and after every kill (defaults 5 / 3, as before).
- [x] The cfg now asks `round` and `player_weapons` — CS2 must be restarted
      once so it reads the fresh cfg.

Kill-derived marks (headshot, ace, sniper, flashed/smoked kill) only appear
when the kill rule is on; deaths, flashes, MVP and bombs always mark.

Still open in this phase: match & round organization (folders/naming) and
highlight scoring.

## Phase 3 — AI-assisted highlight selection

Structured events say *what* happened; the footage says *how good it looked*. A
vision model scores each clip's footage (impressiveness, enemies visible, flick),
blended with the event score, to pick and rank highlights.

- [ ] Settings: **endpoint URL, API key, model** — all the user's own. Not local
      by default; the user decides (cloud or self-hosted).
- [ ] We send the clip's event list + timing + map/round (+ optionally a few
      thumbnail frames) to the endpoint; it returns selections/scores/tags.
- [ ] Only clip metadata/frames ever leave; the key stays local. Runs on a
      background thread, never during capture.

### Model recommendations (2026)

The endpoint is any **OpenAI-compatible** chat-completions API (base URL + key +
model), so the choice is open:

- **Qwen4-Max** (Alibaba, Dec 2026) — flagship multimodal MoE, *native video*,
  1M context, OpenAI/Anthropic/DashScope-compatible. Model ID `qwen4-max`.
- **Qwen4-35B-A3B** (Dec 2026, open) — 35B MoE / 3B active, native video, 1M
  context; self-host or via API.
- **Qwen3-VL** (Apache-2.0) — the leading open-weight VLM, native video + OCR,
  sizes 2B–235B; self-host with Ollama/vLLM/llama.cpp.
- **Gemini 3.x / 4** — native video *and* audio, 1M context; the best managed
  long-video option via API.
- **GPT-5.5 / 6.x, Claude** — images only (no native video); use the
  frame-extraction path (we already extract frames for the scrubber/thumbnails).

For a local model (if ever wanted): Ollama with `qwen3-vl` / `qwen4-35b-a3b` /
`llava`. VLMs judge "impressive" as a heuristic, not ground truth — rank, don't
trust blindly.

## Order of work

1. Phase 1 — timeline (kill / death / flash) + storage + player UI.
2. Phase 2 — MVP, headshot, ace, sniper kill, flash/smoke kill, bomb, pre/post
   roll, organization, scoring.
3. Phase 3 — AI selection with the configurable endpoint + model recommendations.