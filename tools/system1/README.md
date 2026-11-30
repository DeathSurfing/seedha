# System 1 audio detector

A free, local audio layer for the line broker on `127.0.0.1:11502`. It answers
two questions per 20 ms frame: is someone speaking, and is the line playing
music.

## What actually ran

| Layer | Model | Licence | Size | Offline |
|---|---|---|---|---|
| Speech | Silero VAD 6.3 (`silero-vad` pip package) | MIT | ~2 MB | yes, the JIT model is in the venv |
| Music | YAMNet (AudioSet) via TensorFlow Hub | Apache-2.0 (AudioSet) | 4.0 MB model | yes, after the first TF Hub cache |

YAMNet is the primary model and the one used in every measurement in this
build. PANNs CNN14 (Apache-2.0, ~320 MB) is the intended fallback. Its Python
package expects a `wget` helper and downloads its labels and checkpoint from
Google Storage and Zenodo; the package import failed on this Windows machine
before any inference, so no PANNs number is claimed. The energy/spectral
heuristic is not used.

YAMNet runs at a 960 ms window with a 480 ms hop, so a music decision needs
about 1.0 s to 1.5 s of audio. The broker requires two consecutive windows
above the music threshold before it reports HOLD. The sidecar defaults to a
0.2 confidence and two windows; the hill-climb in `tools/detection` kept those.
Silero runs on 512-sample (32 ms) blocks and its probability is mapped to the
20 ms frames.

TensorFlow is a large runtime (about 250 MB in the venv). The model itself is
4.0 MB. The runtime is CPU only; the detector does not need the GPU.

## Install

Use a separate venv so the Chatterbox env on 11500 is untouched:

```powershell
uv venv --python 3.11 tools/system1/.venv
uv pip install --python tools/system1/.venv/Scripts/python.exe torch torchaudio --index-url https://download.pytorch.org/whl/cpu
uv pip install --python tools/system1/.venv/Scripts/python.exe -r tools/system1/requirements.txt
```

The first `YAMNet` load downloads the TF Hub model into
`%TEMP%\tfhub_modules`. After that the sidecar runs with the network
disconnected.

## Run

```powershell
tools/system1/run.ps1 --port 11502
```

`GET /health` returns the model, licence, size, sample rate, frame/window/hop,
the music threshold, and the window count.

`POST /ingest?stream=<id>&start_ms=<ms>` takes raw 16 kHz mono int16 PCM and
returns:

```json
{
  "frames": [{"t_ms": 0, "speech": 0.0, "music": 0.2, "silence": 0.0, "energy": 0.01}],
  "windows": [{"start_ms": 0, "end_ms": 960, "music": 0.23, "model": "YAMNet"}],
  "music_confirmed": false,
  "music_start_ms": null,
  "frame_latency_ms": 0.18,
  "window_latency_ms": 3.2
}
```

`POST /reset?stream=<id>` clears a stream. The timestamps are call-relative;
the broker starts a new stream for each hold so one hold's music cannot
backdate the next.

The knobs are environment variables read at startup:
`SYSTEM1_MUSIC_CONFIDENCE` (0.2), `SYSTEM1_MUSIC_WINDOWS` (2), and
`SYSTEM1_VAD_THRESHOLD` (0.5). `tools/detection/config.json` is the frozen
final configuration.

## Measure

`tools/detection/build_set.py` builds the 32-segment frozen set from generated
TTS, the recorded IVR, the hold music bed, silence, noise, a human-style
mid-turn pause, and a barge-in. `tools/detection/eval.py` scores it. See
`tools/detection/README.md` for the metrics and the hill-climb.
