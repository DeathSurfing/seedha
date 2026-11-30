# Detection hill-climb

The detector is measured on a frozen, labelled boundary set before it touches
the live call. The live call only confirms the frozen result.

## The frozen set

`fixtures/manifest.json` lists 44 segments in 16 conditions. Each segment's true
speech and music intervals are known exactly because the audio was built by
concatenation. `fixtures/hashes.json` freezes all 44 files before a measurement
starts; verify them before trusting a score.

- 12 generated TTS clips (Neha, Priya, Suresh's two halves, the caller's
  issue/mobile/credit/thanks, a barge-in line, Priya's line test, a vocal line,
  and a backchannel).
- The recorded root and technical IVR.
- The hold music bed (from 00:05, where the spoken hold message ends).
- Plain silence, short silence, two noise levels, 50 Hz hum, and a 200 ms DTMF
  tone.
- Two-turn boundaries at 600 ms and 1200 ms.
- The human mid-turn pause: an 800 ms gap between Suresh's two greeting halves.
- Hold-to-speech, speech-to-hold, two hold runs, and speech over low noise.
- A far-end barge-in over a near-end line.
- The 12 hard conditions: speech over hold music, music with vocals, speech at
  about -18 dBFS, clipped speech, a 300 ms backchannel followed by a
  continuation, human pauses at 600/900/1200 ms, DTMF, a 200 ms
  music-to-speech crossfade, a noise burst, and a second barge-in.

`build_set.py` rebuilds the set from the TTS sidecar and the fixed assets; do
not tune the set after a measurement starts. The frozen set was built once,
hashed, and then measured.

## Run

```powershell
# from the repository root
tools/system1/.venv/Scripts/python.exe tools/detection/build_set.py
tools/system1/.venv/Scripts/python.exe tools/detection/eval.py --json-out .audit/detection/eval.json
tools/system1/.venv/Scripts/python.exe tools/detection/hillclimb.py
```

`eval.py` returns exit 0 only when every gate line is met: fixture accuracy
100%, segment classification 100%, false-early 0%, overlaps 0, turn F1 >= 0.95,
decision p95 < 300 ms, hold start p95 < 2 s, and hold end p95 < 2 s. An unmet
target exits 1.

`hillclimb.py` runs the baseline and 11 one-knob iterations, writes
`.audit/detection/decision.tsv`, keeps only the iterations that improve the
target/score, and writes the accepted config to `tools/detection/config.json`.

## Final result

The final config is `config.json`:

```json
{
  "vad_threshold": 0.5,
  "min_speech_ms": 120,
  "min_silence_ms": 200,
  "music_confidence": 0.2,
  "music_windows": 2,
  "hop_ms": 240,
  "ai_gap_ms": 650,
  "human_gap_ms": 1050,
  "reprompt_ms": 6000,
  "close_ms": 12000
}
```

| Metric | Target | Final |
|---|---|---|
| Fixture accuracy | 100% | 100% (6/6) |
| Segment classification | 100% | 100% (44/44) |
| Turn-decision F1 | >= 0.95 | 1.000 (27 tp) |
| False-early rate | 0 | 0% |
| Near/far overlaps | 0 | 0 |
| Decision latency p95 after the speech end | < 300 ms | 20 ms |
| Hold start latency p95 | < 2 s | 1200 ms |
| Hold end latency p95 | < 2 s | 785 ms |
| Per-frame inference p95 | report | 0.82 ms |
| Per-window inference p95 | report | 3.37 ms |

Per condition:

| Condition | Segments | Correct | Turns | Early | Overlaps |
|---|---|---|---|---|---|
| speech | 19 | 19 | 19/19 | 0 | 0 |
| hold | 7 | 7 | - | 0 | 0 |
| silence | 5 | 5 | - | 0 | 0 |
| speech-over-music | 1 | 1 | 1/1 | 0 | 0 |
| music-vocals | 1 | 1 | - | 0 | 0 |
| quiet-18db | 1 | 1 | 1/1 | 0 | 0 |
| clipped | 1 | 1 | 1/1 | 0 | 0 |
| backchannel-300 | 1 | 1 | 1/1 | 0 | 0 |
| human-pause-600 | 1 | 1 | 1/1 | 0 | 0 |
| human-pause-900 | 1 | 1 | 1/1 | 0 | 0 |
| human-pause-1200 | 1 | 1 | 1/1 | 0 | 0 |
| dtmf | 1 | 1 | - | 0 | 0 |
| crossfade-200 | 1 | 1 | 1/1 | 0 | 0 |
| noise-burst | 1 | 1 | - | 0 | 0 |
| barge-in | 1 | 1 | - | 0 | 0 |
| barge-in-2 | 1 | 1 | - | 0 | 0 |

The curve, one row per attempt (hold start / hold end, milliseconds):

1. Baseline (music 0.2, two windows, VAD 0.5, 480 ms hop, gaps 600/1000):
   F1 1.0, hold start 3360, hold end 900. The target failed because the hold
   start exceeded 2 s.
2. 360 ms hop: kept; hold start 1320, hold end 900.
3. 240 ms hop: kept; hold start 1200, hold end 785.
4. Music 0.25: reverted; hold start 2880, target failed.
5. Music 0.15: reverted; numerically identical (1200/785).
6. VAD 0.55: reverted; numerically identical.
7. VAD 0.45: reverted; numerically identical.
8. Min silence 150 ms: reverted; numerically identical.
9. Min silence 250 ms: reverted; numerically identical.
10. Gap margin (AI 650 ms, human 1050 ms): kept; same latency, more safety
    inside the allowed range.
11. Min speech 100 ms: reverted; numerically identical.
12. Three music windows: reverted; hold start 6480, target failed.

The 0.24 s hop was chosen instead of the two-stage energy/spectral gate; it cut
the hold start from 3360 ms to 1200 ms without a false hold on the hard set.

`decision.tsv` is the full log with the change, before/after, score, and
verdict. The `.audit` directory is local and gitignored.

## Live assertions

`tools/detection/assert_run.py --timeline <timeline.json>` checks a live run:

- The prober's first line after each hold starts after the far-end greeting's
  VAD speech end plus the chosen turn gap.
- Zero prober lines while far-end speech is active, and zero overlaps.
- The HOLD state covers at least 29 s of the 30 s hold and 89 s of the 90 s
  hold.
- Hold start and end latency are under 2 s.
- The line log uses only `audio`, `transcript`, `dtmf`, `state`, `connect`,
  `turn`, and `interrupt`.
- The call makes two transfers and a 120 s wait.

The `a`, `b`, and `c` modes check the three negative controls.
