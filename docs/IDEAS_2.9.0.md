# ZECapturator 2.9.0 Ideas

## AI Beat-Sync Editor

### Goal
Select clips + a song, then match kills by icon timestamp to the beat of the song, with manual adjustment possible.

### Current Capabilities
1. **Timeline marks**: Clips store events (kill, headshot, mvp, noscope, wallbang, etc.) with millisecond timestamps
2. **Editor**: Timeline with video/audio tracks, zoom, scrolling, playhead
3. **Projects**: Can save/load clip arrangements
4. **AI ready**: 2.9.0 plan mentions configurable endpoint/key/model (not local by default)

### Approach: Hybrid (External AI + Manual Fallback)

#### Primary: External AI Beat Detection
- User selects song from library or imports one
- Send to beat-detection API (configurable endpoint per 2.9.0 plan)
- API returns BPM + beat timestamps
- Auto-align kills to beats with offset slider

#### Fallback: Manual Beat Marking
- User clicks beats on music waveform
- AI suggests corrections or auto-syncs to user-marked beats
- Essential for privacy/offline use

#### Manual Adjustment
- Global offset slider for all kills
- Click individual kill marks to adjust timing
- Preview button to play synced video + music

### Implementation

**New modules**:
1. `src/beat_sync.rs` — beat detection client (HTTP to configurable endpoint)
2. `src/ui/editor/beat_lane.rs` — music waveform + beat markers on timeline
3. `src/ui/editor/sync_dialog.rs` — song picker, offset slider, auto-sync button

**Editor changes**:
- Add "Music" track below video track
- Display waveform + beat markers
- "Sync kills to beats" button
- Offset slider for global adjustment
- Click kill marks to adjust

**Settings**:
- "AI Beat Sync" section with endpoint/key/model
- "Upload songs to AI service" toggle (privacy)

**Data**:
- Store beat timestamps in project file
- Store sync offset per project

### Effort Estimate
- Beat detection client: 1-2 days
- Music waveform + beat lane UI: 2-3 days
- Sync dialog + offset slider: 1 day
- Preview playback: 1-2 days
- Settings + privacy toggle: 0.5 days
- Testing + polish: 1-2 days

**Total**: ~6-9 days

### Risks
1. **API availability**: Rate limits, costs, availability issues
2. **Accuracy**: Auto-sync may not be perfect → manual adjustment essential
3. **Privacy**: Users may not want to upload songs → provide local/manual option
4. **Performance**: Waveform rendering + detection may be slow for long songs

### Recommendation
Build with hybrid approach:
- External AI beat detection (configurable, per plan)
- Manual beat marking fallback (privacy/offline)
- Manual adjustment of kills + global offset
- Clear privacy toggle for song uploads

This gives users a powerful, flexible tool while respecting the 2.9.0 AI integration plan.