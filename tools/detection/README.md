# Detection hill-climb

The detector is measured on a frozen, labelled boundary set before it touches
the live call. The live call only confirms the frozen result.

## The frozen set

`fixtures/manifest.json` lists 32 segments. Each segment's true speech and
music intervals are known exactly because the audio was built by
concatenation:

- 10 generated TTS clips (Neha, Priya, Suresh's two halves, the caller's
  issue/mobile/credit/thanks, a barge-in line, and Priya's line test).
- The recorded root and technical IVR.
- The hold music bed (from 00:05, where the spoken hold message ends).
- Plain silence, short silence, two noise levels, and 50 Hz hum.
- Two-turn boundaries at 600 ms and 1200 ms.
- The human mid-turn pause: an 800 ms gap between Suresh's two greeting
  halves.
- Hold-to-speech, speech-to-hold, two hold runs, and speech over low noise.
- A far-end barge-in over a near-end line.

The set is frozen by `fixtures/hashes.json`. `build_set.py` rebuilds it from
the TTS sidecar and the fixed assets; do not tune the set after a measurement
starts.

## Run

```powershell
# from the repository root
tools/system1/.venv/Scripts/python.exe tools/detection/build_set.py
tools/system1/.venv/Scripts/python.exe tools/detection/eval.py --json-out .audit/detection/eval.json
tools/system1/.venv/Scripts/python.exe tools/detection/hillclimb.py
```

`hillclimb.py` runs the baseline and eight one-knob iterations, writes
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
  "ai_gap_ms": 650,
  "human_gap_ms": 1050,
  "reprompt_ms": 6000,
  "close_ms": 12000
}
```

| Metric | Target | Final |
|---|---|---|
| Fixture accuracy | 100% | 100% (6/6) |
| Segment classification | 100% | 100% (32/32) |
| Turn-decision F1 | >= 0.95 | 1.000 |
| False-early rate | 0 | 0% |
| Near/far overlaps | 0 | 0 |
| Decision latency p95 after the speech end | < 300 ms | 11 ms |
| Hold start latency p95 | < 2 s | 1749 ms |
| Hold end latency p95 | < 2 s | 900 ms |
| Per-frame inference p95 | report | 0.80 ms |
| Per-window inference p95 | report | 3.78 ms |

The curve, one row per attempt:

1. Baseline (music 0.2, two windows, VAD 0.5, gaps 600/1000): F1 1.0, hold
   start 1749 ms, hold end 900 ms.
2. Music 0.25: reverted, hold start 1920 ms and score lower.
3. Three music windows: reverted, hold start 2229 ms and the target failed.
4. VAD 0.55, VAD 0.45, min silence 150 ms, min silence 250 ms: reverted,
   numerically identical on this set.
5. Gap margin (AI 650 ms, human 1050 ms): kept; same latency, more safety
   inside the allowed range.
6. Min speech 100 ms: reverted, no change.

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
