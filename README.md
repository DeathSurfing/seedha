# Seedha

Seedha is a paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

## Status

The offline recorded demo runs end to end with a local llama.cpp model, and falls back to a scripted, tool-free model when llama.cpp is not running. The workspace suite passes without a database or a model; 8 tests are ignored by default: seven Postgres integration tests and the live model test. Clippy with `-D warnings` and `cargo fmt --all -- --check` are clean.

- `seedha-core` has 184 passing tests across routing, menu parsing, the turn classifier, the leg state machine, the human detector, the call belief, the plan, the guard, the fast path, the ask registry, the brief, outcome extraction, consent, department verification, and the deterministic support tools.
- `seedha-adapters` and `seedha-worker` have 40 passing tests across the telephony and speech contracts, the Twilio and Sarvam adapters, the leg runner, the supervisor, the event writer, and the trace replay. The replay reports 3 legs, 2 humans, first human at 90 s, one transfer, and zero wrong departments.
- `seedha-api` has 12 passing tests. Nine are route integration tests: consent gating, request creation, the live request view, SSE resume, cancel, and graph list and update.
- The live view is one offline HTML page served by the API. It has the request form with consent, the plan, three leg cards fed by SSE, the human panel that changes from verification pending to verified, the brief, the outcome card, the event log, and the graph admin.
- The API flow verifies the department in a real exchange, bridges the user only after confirmation, plays the brief, and captures the complaint id and promise date. A wrong department gets one transfer, then an escalation.
- The core agent is pure. It owns the belief and returns a decision, a question, or done. The async model call stays in the worker.
- `seedha-demo` has 43 unit tests plus the ignored live e2e. The model client speaks the OpenAI-compatible API, constrains the menu digit with a JSON schema, and checks it against the menu. Its live demo runs a three-agent Airtel transfer call with native OpenAI function calls, and its live end-to-end test stays the two-agent no-transfer reference and runs the same two independent tool-using histories against the fast 4B. The demo serves four fixed clips from `GET /audio/{file}` and generated replies from `GET /audio/generated/{file}`, with flat `.wav` checks on both. The view opens on a request intake with one Connect action. The stage keeps five pieces of persistent chrome: the SEEDHA brand, the call-state pill, Mute, a one-line synthetic-demo disclosure, and Transcript. The IVR keypad is a compact 1-9 grid with no `* 0 #` and no dead keys. The transcript drawer is a readable record of the turns, tool calls, and transfer lines, without meta chips, an IVR path, or a note. The history strip, the topbar subtitle, the line counter, Start, the separate IVR pill, the long footer note, the result eyebrow, and the intake eyebrow, sub, and note are gone. The orbs carry the current speaker; the status pill carries the call state and the two transfer holds, not the agent name. A visually hidden caption speaker stays for assistive tech and the browser checks. The speaking side is a WebGL ring that wobbles with the voice; the listening side becomes three long dots. `tools/realism_eval.py` scores a call from 0 to 100 across prompt naturalness, flow, holds, IVR options, and transfer lines.
- The orb is a vanilla WebGL2 port of the React Bits Orb (MIT), inlined in `ui.html`. The page still has no React, bundler, or CDN. If WebGL2 is unavailable, the previous CSS orb remains as the fallback.
- The technical leg has four fixed Piper clips: the disclosure, a synthetic Airtel-style root IVR with options 1-9, a synthetic Airtel-style technical IVR with options 1-9, and the hold. The transfer call is generated locally with `qwen3.5-4b` on `127.0.0.1:11435` and spoken with Chatterbox 0.5B, cloned from four synthetic Piper reference clips, with Orpheus 3B as an optional mode and Piper as the fallback. Each care agent keeps its own message history: its own lines as `assistant`, the caller's lines as `user`, and its own tool calls and tool results. The prober's single history spans all three agents. A new care agent starts from a transfer brief built only from what was said on the call, never from the intake request. Neha in Airtel front office opens after the hold with a greeting, her name, her AI disclosure, and a question about how she can help. The prober's first line states the customer's outage with the request's own duration words and the red light, then asks to get it fixed. It never asks whether an agent is an AI or a human, and it never asks for a transfer. Neha calls `transfer_to_technical`. Priya in broadband technical greets the transferred caller and asks for the registered mobile and the restart, calls `lookup_account` and `run_line_test`, offers the engineer visit, and after agreement calls `create_complaint` and `book_visit`. She does not issue the credit. She calls `transfer_to_billing`. Suresh in billing and retention calls `issue_credit` and gives the credit reference. The prober calls `lookup_customer` before its first line and `check_complaint` after Suresh gives the credit reference. The care tools are offered by phase: front office has only `transfer_to_technical`, technical has the account, line test, complaint, visit, and `transfer_to_billing`, and billing has `issue_credit`. `transfer_to_human` is offered only when the caller asks for a human after the line test. The demo's transfer tools are not in the e2e's `care_tools`. A tool-using turn allows up to three tool rounds; the fixed complaint ID, visit date, and credit come from the tool results, not the prompts. The demo samples the conversation at temperature 0.3 so the wording varies between runs; the live e2e test stays at 0 for its assertions. The recorded IVR offers no human or agent option: the root repeats at 9, the technical menu uses 8 for service requests and 9 to repeat, and the generated retention menu repeats at 9. Both handoffs hold the real declared wait: 30 s then 90 s, with the recorded hold audio looping while the status stays `TRANSFERRING`, the assistant's listening dots stay up, and the right orb stays idle. The first care line stops the hold audio. The result card still reports 2 transfers and a 2-minute wait. `DEMO_HOLD_SCALE` defaults to 1.0; 0 is the text-only harness. A full call takes about 5 minutes. The prompts use contractions, short turns, one question at a time, no repeated confirmations, and a closing exchange; the prober asks for the complaint ID and the three-day credit only after the visit, and never confirms the credit before Suresh issues it. The transcript drawer shows one compact line per call, such as `PRIYA TOOL lookup_account -> Ravi Kumar, active`, plus a `TRANSFER Neha -> Priya, broadband technical, 30 s hold` line. `clean_request` flattens whitespace and replaces angle brackets with spaces as input cleanup. That is not prompt-injection protection, and the request only drives this fixed broadband scenario.
- Generated replies use Chatterbox 0.5B through a local sidecar on `127.0.0.1:11500` (`tools/chatterbox_tts_server.py`, started with `just tts`). Each reply is a 24 kHz mono int16 WAV written to `%TEMP%\seedha-tts\reply-<uuid>.wav` and served from `/audio/generated/<file>`. The voices are cloned from synthetic Piper references: `assets/audio/voices/priya.wav` (Kathleen), `prober-ryan.wav` (Ryan, 22.05 kHz), `neha.wav` (lessac), and `suresh.wav` (Alan). `prober.wav` (Danny) stays for the A/B. They are generated voices, not a real person. The sidecar maps the old `tara`/`dan` names, the clearer `priya`/`prober` names, and the new `neha` and `suresh` names to those clips. The model is `ResembleAI/chatterbox`, 0.5B, MIT, English. It runs with `exaggeration=0.5` and `cfg_weight=0.5`. The A/B samples at 0.7/0.3, 0.5/0.5, and 0.3/0.7, the default Priya voice, and the Ryan/Danny prober references are in `C:\Users\vikk\AppData\Local\Temp\opencode\realism-voice-ab\`; the choice is based on ASR clarity and clipping, not a MOS. Chatterbox cannot perform the Orpheus tags, so the sidecar strips `<sigh>`, `<chuckle>`, and the other expression tags before synthesis; the tags still reach Orpheus in the optional mode. The model loads in 7.3 s. Chatterbox may add its Perth implicit watermark to the output. If the sidecar is down, returns a non-200, or returns an invalid WAV, the demo uses Piper; if Piper also fails, the page falls back to browser speech synthesis.
- All four voices are guarded. The guards reject OTPs, human claims, invented references, a complaint ID before the visit agreement, a credit reference before the billing phase, and carrier actions or promises by the prober. A rejected turn speaks a safe fallback and is labelled `guard`. The technical line carries the complaint ID and visit, and the billing line carries the credit reference. The normal run has zero `guard` badges.
- The sidecars and Piper speak long digit runs digit by digit through `spoken_form`, so `98123 45678` and `AIRTEL-4821` are read as separate digits while dates and times stay natural. Expression tags survive `spoken_form` and are removed from the visible text. The transcript keeps the normal form.
- The realism build was verified on 28 November 2026 with `qwen3.5-4b` on 11435, the Chatterbox sidecar on 11500 at 0.5/0.5 with the Ryan prober reference, and the real holds. At 1280x800 the call took 275.8 s from Connect to the result; at 390x667 it took 285.7 s. The actual holds were 29.78 s and 90.06 s at 1280x800, and 30.17 s and 89.63 s at 390x667. The recorded hold audio played unmuted and looped through both waits, the status stayed `TRANSFERRING`, the assistant's listening dots stayed at opacity 1, and the right orb stayed idle; the first care line paused the audio within 1 ms. The realism eval scored the 1280x800 call 100/100 and the 390x667 call 90/100; the 390 transcript repeated the visit window, which is the only component it lost. Both runs made 9 tool calls, produced two `Transfer` events with 30 s and 90 s waits, had zero `guard` badges, zero console errors, and zero horizontal overflow, and ended with `AIRTEL-4821`, 29 November 2026, 10:00-12:00, 2 transfers, and a 120 s result-card wait. The 1280 drawer held 28 turns; the 390 drawer held 30. Screenshots `realism-1280-*.png`, `realism-390-*.png`, the state JSON `realism-1280-state.json` and `realism-390-state.json`, the hold evidence `realism-1280-holds.json` and `realism-390-holds.json`, and the hold log `realism-1280-hold-log.json` are in `C:\Users\vikk\AppData\Local\Temp\opencode`. These evidence files are local session artifacts, not committed to the PR.
- The minimal UI pass was verified on 28 November 2026 at 1280x800 and 390x667 with `DEMO_HOLD_SCALE=0.05`. The stage carries five persistent chrome elements, down from nine, and the redundant-copy count fell from 13 to 0. `ui.html` fell from 1,852 to 1,587 lines with no dead selectors, listeners, or removed-feature state. Both runs made 15 speech turns, 9 tool calls, two transfers with 30 s and 90 s holds, 28 drawer turns, and zero guard badges; both ended at `AIRTEL-4821`, 2 min, 2 transfers, zero console errors, and zero horizontal overflow. The 1280 run took 165 s and the 390 run 163 s. The frozen rubric scores the final page 94/100 against a 49/100 baseline: minimalism 25, redundant copy 15, hierarchy 19, spacing 13, interaction 10, responsive 10, reader load 2. The three prototypes scored A 64, B 89, and C 94; C was kept. The two orb blocks and the shader hash are unchanged. The intake, IVR, first transfer, Suresh, result, and drawer screenshots are `ui-final-1280-*.png` and `ui-final-390-*.png`; the three prototypes are `ui-prototype-A-*`, `ui-prototype-B-*`, and `ui-prototype-C-*`, all in the local session temp folder `C:\Users\vikk\AppData\Local\Temp\opencode`. These evidence files are local session artifacts, not committed to the PR.
- The fast path fires on 38 of the 50 menu fixtures and never picks the wrong digit. The full model-backed eval lands with the worker.
- The earlier two-agent build's orb states were checked at 1280x800 and 390x667. During the disclosure the assistant was `speaking` and Priya `idle`; during the IVR both were `idle`; when Priya spoke the assistant was `listening` with the three dots at opacity 1 and its outer ring at 0; when the prober spoke Priya was `listening` with the same. Both viewports used WebGL, with no console error and no horizontal overflow. The full 1280x800 call took 147.1 s, made 7 tool calls, held 19 drawer turns, had zero `guard` badges, and ended on `AIRTEL-4821`. The 390x667 run reached the same states with 27px dots and no overflow. Screenshots `orb-final-1280-priya-speaking.png`, `orb-final-1280-agent-speaking.png`, `orb-390-priya-listening-final.png`, and `orb-390-agent-listening-final.png`, plus the 6 s clip `orb-wobble.mp4`, are in the local session temp folder.
- The nine-option IVR build was verified on the RTX 4080 Super with `qwen3.5-4b` on 11435 and the Chatterbox sidecar on 11500. The 1280x800 run took 137.1 s and the 390x667 run 136.7 s. The opening-fix build took 111.5 s and 108.4 s, so the two nine-option menus add about 26 s: the root clip is 23.9 s and the technical clip is 22.7 s, against 8.5 s and 6.3 s before. Each run produced 10 speech turns: 2 recorded and 8 generated, plus 2 recorded IVR prompt clips. All 8 generated lines came from Chatterbox, with 6.0 s to 15.6 s of audio per line on the 1280x800 run. Both runs had zero `guard` badges, 7 tool calls, and 19 drawer turns including the two IVR prompts and 7 tool lines. Priya spoke first with her greeting, name, AI disclosure, and help question. The prober's first line was the three-day outage and the red light, and it never asked whether the other side was an AI or a human. Priya's raw final line and the prober's close carried a `<chuckle>`, and one line-test line carried a `<sigh>`; every `Speech` event, the caption, and the drawer carry the stripped text, so the visible transcript has no tag. Priya took the mobile and restart, the line test found a fault, the prober agreed to the visit and asked for the complaint ID and credit, and Priya gave `AIRTEL-4821`, 29 November 2026, 10:00-12:00, and `CR-3DAY-4821` from the tools. The prober verified the complaint with `check_complaint`. The outcome was `AIRTEL-4821`, 29 November 2026, 10:00-12:00, 30 Nov 11 am, zero wait, zero transfers. The result card is a simulated demo outcome, not an observed carrier result. The root and technical menus were read from the recorded audio and the page showed 1-9 on both. Qwen3-ASR transcribed all nine options on both clips; it heard the synthetic brand name as `Artil`, not as a wrong option. The earlier Piper build also ran a five-day request in 91 s and reached the same resolution. The run JSONs are `ivr-nine-run.json` and `ivr-nine-mobile-run.json`, the keypad measurements are `ivr-nine-keypad-mobile.json`, and the screenshots are the `ivr-nine-*` set in the local session temp folder, `C:\Users\vikk\AppData\Local\Temp\opencode` on this PC. These evidence files are local session artifacts. They are not committed to the PR or the repository.
- The earlier build's TTS fallback, with `TTS_URL` pointed at a dead port, fell back to Piper for all 7 generated lines. It took 92.7 s, produced 7 WAVs at 16 kHz, zero `guard` badges, the same 7 tool calls and outcome, and no console error or overflow. `piper-fallback-demo-run.json` holds the run. The nine-option IVR build was not re-run on Piper; only the 1280x800 and 390x667 Chatterbox path was re-run.
- The earlier two-agent build was checked in Chromium via Playwright at 1280x800 and 390x667 with the intake, keypad, drawer, and result. The keypad showed 1-9 on the root and technical menus, pressed 2 at both, and hid at hold. It is a 3x3 grid at both viewports; at 390x667 the keypad measured 190x138 and the page had zero horizontal overflow while each menu played. Priya lit at `human`, the status reached VERIFIED, BRIDGED, and CALL ENDED, the result card showed `AIRTEL-4821` and 29 November 2026, and there was no horizontal overflow or console error. Each run held 19 drawer turns, including the 7 tool lines. The 390x667 result and drawer had no horizontal overflow. The drawer's modal focus behavior is unchanged: the background is inert, Tab and Shift+Tab stay inside, Escape closes it, and focus returns to Transcript. Screenshots: the `ivr-nine-*` set in the local session temp folder, `C:\Users\vikk\AppData\Local\Temp\opencode` on this PC. These screenshot files are local session artifacts, not committed to the PR or the repository.
- If llama.cpp is down, the badge shows `scripted (no tools)` and the agents use canned replies. The scripted fallback announces both transfers in speech, gives the complaint and credit references, and a unit test covers the three-agent fallback order. It cannot call tools, so it does not produce tool lines or a tool-backed outcome. The earlier two-agent build's model-down run produced 13 turns, 11 scripted, zero tool calls, zero `guard` badges, and `AIRTEL-4821` in 99 s; `tool-demo-offline.json` holds the run. If the TTS sidecar is down, the same line is synthesized with Piper with the tags stripped. If Piper is also missing or fails, the page speaks the generated text through the browser's local speech synthesis. The earlier build's Piper-down path produced 10 drawer turns, 6 generated lines with no audio URL, zero `guard` badges, and `AIRTEL-4821`. These evidence files are local session artifacts in the session temp folder, not committed to the PR.

## Run the offline demo

### One-time: llama.cpp and a model

Download the current llama.cpp Windows CUDA build from <https://github.com/ggml-org/llama.cpp/releases> and unpack it, including the matching `cudart` zip. This build was verified with `b12814` and CUDA 12.4:

```powershell
# llama.cpp binaries
C:\Users\vikk\llama.cpp\b12814\llama-server.exe

# models
C:\Users\vikk\models\Qwen3.5-4B-Q4_K_M.gguf
C:\Users\vikk\models\Qwen3.5-9B-Q4_K_M.gguf
```

Start the server on port 11435:

```powershell
C:\Users\vikk\llama.cpp\b12814\llama-server.exe `
  --model C:\Users\vikk\models\Qwen3.5-4B-Q4_K_M.gguf `
  --host 127.0.0.1 --port 11435 `
  -c 8192 -ngl 99 -np 1 -fa on `
  --alias qwen3.5-4b --jinja `
  --chat-template-kwargs '{\"enable_thinking\":false}'
```

`just llama-fast` does the same thing, and it is what the demo and the live test use. `just llama-9b` starts the larger model on 11434 as an optional swap. Point the demo at it with `LLAMA_BASE_URL=http://127.0.0.1:11434`. Both models fit in 16 GB.

### Live two-agent test

The demo is the three-agent transfer showcase. The live end-to-end test stays the two-agent no-transfer reference, and both use the fast 4B on port 11435. Start it once:

```powershell
just llama-fast   # 4B on 127.0.0.1:11435, alias qwen3.5-4b, 8192 context
just e2e
```

`just e2e` runs `cargo test -p seedha-demo --test two_agent_e2e -- --ignored --nocapture`. The test is ignored by default, so `cargo test --workspace` does not need a model. It runs two independent message histories: the prober, an AI assistant calling Airtel support for a customer, and Priya, an Airtel AI support agent. Each side sees its own previous lines as `assistant` and the other side's lines as `user`. Neither side is scripted and there is no fallback. If the model is down, the test fails.

The test gives each side native OpenAI function tools from `seedha-core`. Priya opens and discloses she is an AI assistant, and the prober's first line states the three-day outage and red light and never asks whether the other side is an AI or a human. The prober looks up the customer before that line and verifies the complaint after Priya gives the ID. Priya looks up the account, runs a line test, creates the complaint, books the visit, and issues the credit. A tool-using turn allows up to three tool rounds, and the final reply must be spoken text. The prober is offered the verifier only after the complaint ID appears, so it cannot invent one. The test asserts Priya's greeting and AI disclosure, the prober's issue-first opening and no AI/human question, that Priya never asks for the mobile before the issue, that Priya calls all five support tools and the prober calls both lookups, and that Priya's last line carries `AIRTEL-4821`, 29 November, and `CR-3DAY-4821`. It stays at temperature 0. It fails if Priya gives the complaint ID before the prober agrees to the visit, if she claims to be human, if the prober never successfully verifies the complaint and credit, or if the call runs past eight prober turns. On start it reads `/v1/models` and rejects a missing alias, the 9B, and any inkling or looped-transformer name (`inkling`, `loop`, `looped`, `ouro`, `huginn`, `rwkv`).

### Realism eval

`tools/realism_eval.py` scores a call from 0 to 100. The frozen v1.0 rubric weights prompt naturalness 40, flow 20, holds 20, IVR options 10, and transfer announcements 10. It accepts the demo's `/api/state` JSON, an event list, a drawer dump, or a plain transcript, and it prints every component plus the work it did and any parse errors. Hold timings and audio are not in the state file, so pass the browser-measured `--hold-evidence` JSON.

```powershell
python tools\realism_eval.py --state C:\Users\vikk\AppData\Local\Temp\opencode\realism-1280-state.json `
  --hold-evidence C:\Users\vikk\AppData\Local\Temp\opencode\realism-1280-holds.json
```

The frozen baseline from `5377a1d` scored 22.86/100: prompt 4.86/40, flow 8/20, holds 4/20, IVR 0/10, and transfer lines 6/10. The final 1280x800 call scored 100/100 and the 390x667 call 90/100. The three text-only prompt runs at temperature 0.3 scored 80, 82, and 84, a median of 84 before the 16 hold points. The decision log is `.audit/demo-realism/decision.tsv`, local and not committed.

The text-only harness starts the demo with `DEMO_NO_AUDIO=1` and `DEMO_HOLD_SCALE=0`, then runs the same three-agent dialogue without TTS or holds:

```powershell
$env:DEMO_NO_AUDIO = "1"
$env:DEMO_HOLD_SCALE = "0"
cargo run -p seedha-demo
python tools\realism_run.py --runs 3
```

The live demo defaults to audio on and `DEMO_HOLD_SCALE=1.0`. A real call takes about 5 minutes.

### One-time: Chatterbox 0.5B voice

The generated lines are spoken by Chatterbox 0.5B through a small FastAPI sidecar. It needs a Python 3.11 venv with CUDA torch and `chatterbox-tts`:

```powershell
# venv
uv venv --python 3.11 C:\Users\vikk\AppData\Local\Temp\chatterbox-venv

# torch first, from the CUDA 12.4 wheel index, then the package
uv pip install --python C:\Users\vikk\AppData\Local\Temp\chatterbox-venv\Scripts\python.exe `
  torch torchaudio --index-url https://download.pytorch.org/whl/cu124
uv pip install --python C:\Users\vikk\AppData\Local\Temp\chatterbox-venv\Scripts\python.exe `
  -r tools\chatterbox-requirements.txt

# sidecar on 127.0.0.1:11500
just tts
```

The sidecar loads `ResembleAI/chatterbox` on startup, 7.5 s on this machine, and `GET /health` answers `{"status":"loading"}` until then. `POST /tts` takes `{"text": "...", "voice": "priya"}` and returns a 24 kHz mono int16 WAV; an empty text or an unknown voice returns 400. The voices are `priya`, `prober`, `neha`, and `suresh`. `tara` and `dan` still work as aliases. Each one clones a synthetic Piper reference in `assets/audio/voices/`: `priya.wav` is Kathleen at 16 kHz and 4.82 s, `prober-ryan.wav` is Ryan at 22.05 kHz and 9.94 s, `neha.wav` is lessac at 22.05 kHz and 5.96 s, and `suresh.wav` is Alan at 16 kHz and 9.18 s. `prober.wav` (Danny) stays in the folder for the A/B. They are generated voices, not a real person. The sidecar runs with `exaggeration=0.5` and `cfg_weight=0.5`. `exaggeration=0.7` and `cfg_weight=0.3` keep the delivery expressive but stable. The text may carry the Orpheus tags, but Chatterbox cannot perform them, so the sidecar strips `<sigh>`, `<chuckle>`, `<laugh>`, `<gasp>`, `<cough>`, `<sniffle>`, `<groan>`, and `<yawn>` before synthesis. The transcript and caption strip them too. The model may add the Perth implicit watermark to the audio. Restart the sidecar after changing the voice table or a reference clip; VOICES is read at startup.

`CHATTERBOX_PORT` defaults to `11500`, `CHATTERBOX_DEVICE` to `cuda`, `CHATTERBOX_EXAGGERATION` to `0.5`, and `CHATTERBOX_CFG` to `0.5`. `CHATTERBOX_PYTHON` overrides the venv for `just tts`. `setuptools<81` is in the requirements because resemble-perth imports `pkg_resources`; without it the watermarker is `None` and the model fails to load. The model is MIT. The demo sidecar serializes synthesis, and the demo starts preparing each line while the previous one plays. A live line of 6.8 s to 15.6 s audio took 4.0 s to 8.5 s.

#### Optional: Orpheus 3B

Orpheus 3B stays available as a slower, more expressive mode on `127.0.0.1:11501`. It needs a Python 3.11 venv with `orpheus-cpp` and a matching `llama-cpp-python` wheel:

```powershell
# venv
C:\Users\vikk\AppData\Local\Temp\orpheus-venv\Scripts\python.exe

# CUDA runtime DLLs loaded by llama-cpp-python
$env:LLAMA_CPP_DLL_DIR = "C:\Users\vikk\llama.cpp\b12814"

uv pip install --python C:\Users\vikk\AppData\Local\Temp\orpheus-venv\Scripts\python.exe `
  -r tools\orpheus-requirements.txt
uv pip install --python C:\Users\vikk\AppData\Local\Temp\orpheus-venv\Scripts\python.exe `
  llama-cpp-python --extra-index-url https://abetlen.github.io/llama-cpp-python/whl/cu124

# sidecar on 127.0.0.1:11501
just tts-orpheus
$env:TTS_URL = "http://127.0.0.1:11501"
```

The sidecar loads in about 4 s when the GGUF is cached. Its voices are `tara`, `leah`, `jess`, `leo`, `dan`, `mia`, `zac`, and `zoe`; the demo maps `priya` to `tara`, `prober` to `dan`, `neha` to `zoe`, and `suresh` to `leo`. Orpheus performs the expression tags as sound. `ORPHEUS_MODEL_LANG` defaults to `en`, `ORPHEUS_GPU_LAYERS` to `99`, and `ORPHEUS_PORT` to `11500`; `just tts-orpheus` sets the port to `11501`, and `ORPHEUS_PYTHON` overrides the venv. The base model `canopylabs/orpheus-3b-0.1-ft` is gated on Hugging Face, and this machine's account has access. The GGUF quant is `isaiahbjork/orpheus-3b-0.1-ft-Q4_K_M-GGUF` under Apache-2.0, the `orpheus-cpp` wrapper is MIT, and the SNAC decoder is `onnx-community/snac_24khz-ONNX`. Orpheus is slower: a 6.57 s line took 13.75 s, live lines took 22 s to 48 s each, and the full call took 237 s. The TTS sidecar serializes synthesis.

### Start the app

```powershell
cargo run -p seedha-demo
```

Open <http://localhost:8080>. The page opens on the request intake with a sample Airtel broadband prompt. Edit it or keep it, then press **Connect the agent**. The IVR, hold, and disclosure are recorded. Neha, Priya, Suresh, and the caller are generated through the local model and spoken with Chatterbox 0.5B. The orbs and the status pill carry the current speaker and each transfer; the IVR keypad shows the digits the technical leg presses. No live call is placed; the retention and care legs are visual only. A full call takes about 5 minutes because the two transfer holds run for the real 30 s and 90 s. `DEMO_HOLD_SCALE` defaults to 1.0 and audio is on; `DEMO_HOLD_SCALE=0` with `DEMO_NO_AUDIO=1` is the dev-only text harness.

Piper is the fallback and still needs its files:

```powershell
# defaults
$env:PIPER_EXE = "C:\Users\vikk\piper\piper\piper.exe"
$env:PIPER_VOICE = "C:\Users\vikk\piper\voices\en_US-danny-low.onnx"            # caller
$env:PIPER_VOICE_KATHLEEN = "C:\Users\vikk\piper\voices\en_US-kathleen-low.onnx" # Priya
$env:PIPER_VOICE_NEHA = "C:\Users\vikk\piper\voices\en_US-lessac-medium.onnx"    # Neha
$env:PIPER_VOICE_SURESH = "C:\Users\vikk\piper\voices\en_GB-alan-low.onnx"       # Suresh
```

The sidecar writes `reply-<uuid>.wav` to the system temp directory under `seedha-tts`, and the demo serves it from `/audio/generated/<file>`. If the sidecar is down or returns an error or an invalid WAV, the demo synthesizes the same line with Piper. If Piper is missing or fails too, the server omits the audio URL and the page speaks the text with the browser's local speech synthesis. The demo never fails because a voice is missing.

If llama.cpp is not running, the app prints `llama.cpp not reachable ... using the scripted model` and the UI badge shows `scripted (no tools)`.

### Container path

```powershell
podman machine set --memory 8192
podman machine start
podman compose -f deploy/podman-compose.yml up --build -d
```

The container reaches the native llama.cpp server at `host.containers.internal:11435`. If that alias does not resolve, set `LLAMA_BASE_URL` to the Windows LAN IP in `deploy/.env`.

## Model choice

The strategist only chooses one digit from a closed set. The prompt already lists the valid digits and their labels. That makes a small model enough, and the measurements agree.

| Model | Size | Measured p50 | Measured p95 | When to use it |
|---|---|---|---|---|
| `Qwen3.5-4B` Q4_K_M | 2.7 GB | 738 ms | 814 ms | Default. Fastest, fits with room for 8K context. |
| `Qwen3.5-9B` Q4_K_M | 5.7 GB | 1046 ms | 1468 ms | Stronger on ambiguous or code-mixed menus. |
| `gemma-4-12b` Q4_K_M | 7.1 GB | not measured | not measured | Fallback if Qwen underperforms on the Hindi fixtures. |

All figures come from this machine, 20 requests per model, 8K context, the same JSON schema and prompt. The fixture set was 10 menus, two runs each. The 9B scored 18/20, the 4B scored 20/20. That sample is too small to claim a quality difference, but it is enough to pick the 4B as the default and keep the 9B as a one-flag swap.

Why not a larger model. The 26B to 35B MoE models need 16 GB to 22 GB for the weights before any context. They spill to CPU on this card and miss the latency budget. The 14B to 24B dense models add latency without adding much on a closed-set digit choice.

The model cannot invent a digit. The JSON schema puts the current menu digits in an `enum`, so the sampler cannot emit anything else. The Rust guard checks the digit against the parsed menu as a second boundary.

## Offline

Once llama.cpp, the GGUF, the Chatterbox venv, and Piper are on disk, the demo needs no network. There is no Ollama, no Twilio, no Sarvam, and no cloud model in the path. The technical leg plays four fixed local WAVs served by the demo binary. Neha, Priya, Suresh, and the caller are generated by llama.cpp and synthesized locally with Chatterbox 0.5B, with Orpheus 3B as an optional mode and Piper as the fallback. `spoken_form` reads long digit runs one digit at a time, so the mobile and complaint ID are digit-by-digit while dates and times stay natural. The fixed menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp; `assets/audio/asr.json` holds that output. No live call is placed.

To prove it, disconnect the network and run the demo again. The page, the call, the model, and the audio all still work.

## Database

Postgres 16 is part of the full stack. The schema, the Airtel seed graph, and the store live in `migrations/` and `crates/seedha-adapters/src/store/`. The offline demo still keeps its events in memory.

```powershell
# one time: copy deploy/.env.example to deploy/.env and set POSTGRES_PASSWORD
just db        # start Postgres 16 on localhost:5433
just migrate   # apply migrations/0001, 0002, and 0003
just test-db   # seven Postgres integration tests
```

`just test-db` uses `TEST_DATABASE_URL`, then `DATABASE_URL`, then `postgres://seedha:seedha@localhost:5433/seedha`. Use `localhost`, not `127.0.0.1`; Podman's Windows port forward does not answer on the IPv4 loopback. For a direct run:

```powershell
$env:DATABASE_URL = "postgres://seedha:seedha@localhost:5433/seedha"
cargo test -p seedha-adapters --test store_ranking -- --ignored
```

The database has seven tables plus `_sqlx_migrations`. The seed inserts Airtel and five broadband outage entry points across the front line, nodal, and appellate levels. Ranking reads the p50 wait from observations in the last 30 days where a human was reached, and falls back to `expected_wait_s` when there are none. Migration 0003 stores the consent grant, the recording flag, and the grant time on the request.

The Twilio and Sarvam adapters are behind transport traits with fakes and recorded cassettes. The tests never touch the network, and no live call or cloud transcription is placed. The Twilio adapter maps the opaque graph channel to an E.164 number through its config; a live run needs that map filled.

## Run the API

The API is the Postgres path. It owns the store, the supervisor, the event bus, and the live runtime in one process.

```powershell
$env:DATABASE_URL = "postgres://seedha:seedha@localhost:5433/seedha"
$env:TELEPHONY = "mock"
$env:MOCK_SPEED = "20"
cargo run -p seedha-api
```

Open <http://localhost:8080>. The form creates a request, the page opens the SSE stream, and the graph tab lists and edits the entry points. The mock trace is pinned to the three seeded front-line channels. The SSE stream supports `Last-Event-ID`, so a refresh keeps the plan and the event log.

The API emits `human_detected`, then `verified` only after the department reply is classified. The live view shows the verified department, the brief, the bridge, and the outcome. A wrong department gets one transfer, then an escalation.

## What the demo shows

1. The page opens on the request intake. The sample prompt is an Airtel broadband outage, three days down. Connect the agent; the request goes to the prober only, and the drawer keeps a request chip. The top request strip and the visible caption speaker label are gone. The orbs carry the speaker; the status pill carries the call state and the transfer holds, and a visually hidden caption speaker stays for assistive tech.
2. Three entry points opened in parallel. Retention, broadband technical, general care.
3. The technical leg plays four fixed clips: the disclosure, a synthetic Airtel-style root IVR with options 1-9, a synthetic Airtel-style technical IVR with options 1-9, and the hold. Neha, Priya, Suresh, and the prober are generated turn by turn against `qwen3.5-4b`, with the four Chatterbox cloned voices.
4. The IVR keypad shows 1-9 on the root and technical menus and presses 2 at both while the recorded IVR plays, then hides when the call reaches hold. The keypad is a 3x3 grid on desktop and mobile. The root menu repeats at 9, the technical menu uses 8 for service requests and 9 to repeat, and the generated retention menu repeats at 9; no menu offers a human or an agent.
5. The root menu goes to the local strategist. The technical menu is a fast-path hit. Every chosen digit is checked against the parsed menu.
6. The transfer call is turn-based. Each care agent keeps its own message history: its own lines as `assistant`, the caller's lines as `user`, and its own tool calls and tool results. The prober's single history spans all three agents. The prober's prompt carries the intake request. A new care agent starts from a transfer brief built only from what was said on the call, so no care agent sees the request. No line is scripted; the one opening instruction tells the prober to run the customer lookup and put the outage first. Neha opens with a greeting, her name, her AI disclosure, and a help question. The prober calls `lookup_customer` before its first spoken line, then states the outage with the request's own duration words and the red light, and asks to get it fixed. It never asks whether an agent is an AI or a human, and it never asks for a transfer. Neha calls `transfer_to_technical`. Priya greets the transferred caller, asks for the mobile and restart, runs `lookup_account` and `run_line_test`, offers the visit, and after agreement runs `create_complaint` and `book_visit`. She calls `transfer_to_billing`, and Suresh runs `issue_credit`. The tools are offered by phase. The prober calls `check_complaint` after Suresh gives the credit reference. The drawer shows one compact tool line per call and a line per transfer. The prompts use contractions, short turns, one question at a time, no repeated confirmations, and a closing exchange. The prober asks for the complaint ID and the three-day credit after the visit, and never confirms the credit before Suresh issues it. The care agents never see the intake request.
7. All four voices are guarded. The guards reject OTPs, human claims, invented references, a complaint ID before the visit is agreed, a credit reference before the billing phase, and carrier actions or promises by the prober. A rejected turn uses a safe fallback and shows `guard` in the transcript.
8. Neha opens with the AI disclosure and takes the issue, then transfers to Priya in broadband technical. Priya takes the mobile, asks about the restart, offers the visit, creates the complaint, and books the visit. Her line carries `AIRTEL-4821` and the 29 November 2026 visit from the tool results. She transfers to Suresh in billing and retention, who issues the credit and gives `CR-3DAY-4821`. The prober verifies the complaint, visit, and credit with `check_complaint`. Both transfers hold the real 30 s and 90 s with the recorded hold audio looping, and the result card shows 2 transfers and a 2-minute wait. It is a simulated demo outcome built from the tool results and the spoken lines, not an observed carrier result.
9. The orb stage shows the active speaker as a WebGL ring that wobbles with the audio, the listener as three long dots, the IVR pill during IVR and hold, and the right orb's name and department switching NEHA, PRIYA, then SURESH. The status pill shows TRANSFERRING during each hold, the recorded hold audio loops, the assistant's listening dots stay up, the right orb stays idle, and the first care line stops the audio. The arc flows at `bridged`, and the result card rises at `OUTCOME`.

The demo footer says "Synthetic Airtel-style IVR and hold are recorded. The care agents and assistant are generated. No live call is placed." The fixed audio is our own synthetic Airtel-style IVR, not a real Airtel call. The care agents and the prober are generated at runtime and spoken with Chatterbox 0.5B, with Orpheus 3B as an optional mode and Piper as the fallback; only the model-down fallback is canned.

## Documents

- [Architecture and implementation plan](docs/plans/2026-11-27_182951-seedha-architecture.md)
- [Navigation design, the single turn](docs/design/navigation.md)
- [Agentic loop, the call](docs/design/agentic-loop.md)
- [Demo showcase](docs/demo/showcase.md)
- [Why llama.cpp rather than Ollama](docs/adr/0004-local-llama-cpp.md)
- [Handover context](context.md)

## Stack

- Rust 1.98, axum, tokio, reqwest
- llama.cpp with an OpenAI-compatible server and a GGUF model
- Qwen3.5 4B or 9B, Q4_K_M
- Podman Compose and a Containerfile
- Piper with Danny, Kathleen, lessac, Alan, and Ryan voices for the fixed clips and references, and Chatterbox 0.5B cloned from those synthetic voices for the generated agents, with Orpheus 3B as an optional mode and Piper as the fallback, served locally by the demo binary
- Postgres 16 backs the persistence layer, including the schema, the Airtel seed, and the store. The offline demo still keeps its events in memory.

## Why it is structured this way

- The call lifecycle is pure and I/O-free, so every recorded call is a replayable test.
- The agent is two layers. A reflex parses one menu and picks a digit. A strategist keeps a belief, a plan, and a budget, and decides when to press, wait, go back, ask the user, or escalate.
- The model chooses only among digits that exist in the parsed menu, and a pure guard rejects anything outside it.
- The assistant's conversation is model-generated from the intake request and native tool results. A guard rejects OTPs, human claims, invented complaint IDs, premature complaint IDs, and carrier actions, and the safe fallback is spoken if a reply fails.
- Priya is the technical care agent, and Neha and Suresh are the front-office and billing agents. Each care agent has its own policy and history and never sees the intake request. The prober carries the request across all three, and a fresh agent starts from a transfer brief built only from the call. Neither side sees the other's instructions, and no stage move is supplied. All of them use the shared tools from `seedha-core`, and a stateless guard keeps every side safe without constraining the order of the conversation.
- Telephony and speech are traits with mock implementations, so the demo never depends on a live network.
- The routing graph is a database table, not a hardcoded tree, because menus rot.

## Commands

```bash
cargo test --workspace          # the workspace suite, 8 ignored: 7 database, 1 live model
cargo run -p seedha-demo        # three-agent transfer orb demo on http://localhost:8080
cargo run -p seedha-worker      # routing preview
just db                         # Postgres 16 on localhost:5433
just migrate                    # apply the schema and the Airtel seed
just test-db                    # the seven Postgres integration tests
just llama-fast                 # start the fast 4B on 11435 for the demo and the e2e test
just llama-9b                   # start the 9B on 11434 as an optional swap
just tts                        # start the Chatterbox 0.5B TTS sidecar on 11500
just e2e                        # live two-agent test against the fast 4B
podman compose -f deploy/podman-compose.yml up --build -d
podman compose -f deploy/podman-compose.yml down
```

## Next step

Implement the rest of the architecture plan as stacked phase PRs. The offline scope is fixed. Telephony and speech are mock adapters with contract tests, not live paid integrations. The live view stays a single offline HTML page. The synthetic Airtel-style IVR audio is Piper-generated and served locally; its menu lines, including all nine options on both menus, were transcribed with `Qwen3-ASR-0.6B` on llama.cpp. No menu offers a human: 9 repeats, and the technical menu uses 8 for service requests. The two transfer holds run for the declared 30 s and 90 s, with the recorded hold audio looping. Both conversation agents are generated at runtime, guarded, and spoken locally. The audio is not copied from a carrier, and no live call is placed.
