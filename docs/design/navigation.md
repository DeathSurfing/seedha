# Navigation design: how Seedha decides to press 1

This document answers one question. When the IVR says something, how does the system choose the next key?

The short answer is a hybrid. A parser turns the prompt into a closed set of valid digits. A model chooses among those digits. A guard rejects anything outside the set. The model never invents a keypress, and the parser never decides.

That split is the whole design. Read the rest as an argument for it.

## The loop

```mermaid
sequenceDiagram
    participant T as Twilio
    participant W as Worker
    participant A as Sarvam ASR
    participant P as Menu parser
    participant M as Model
    participant G as Guard

    T->>W: 8 kHz mulaw media frames
    W->>A: 1s audio chunk
    A-->>W: partial transcript
    W->>P: transcript
    P-->>W: options [(3, "complaints"), (1, "billing")]
    W->>M: goal + options + history
    M-->>W: {action: press, digit: 3, confidence: 0.86}
    W->>G: validate against options
    G-->>W: press 3
    W->>T: TwiML <Play digits="3">
    T->>W: next prompt
```

Five things happen per turn, and four of them are cheap. The expensive one is the model.

## Why not let the model decide freely

A free-generation model can output a digit that is not in the menu. That is the worst failure mode in the product, because the caller lands in a random department and the routing graph learns a false observation.

A free-generation model is also slow and non-deterministic. On a live IVR with a five-second input window, a 1.5 second model call leaves little headroom. And a demo that presses a different key on each run is not a demo.

## Why not use only a parser

Real Indian IVRs do not follow one grammar. Airtel says "for broadband press 2". A bank says "2 dabayein". A third says "कृपया बिल संबंधी शिकायत के लिए 3 दबाएं". A fourth changes the wording when the language is Hindi but keeps the English digits. A keyword matcher is brittle to synonyms, and the caller's goal is often a sentence rather than a menu label.

The model handles the semantic gap. The parser handles the grammar. Together they cover both.

## The pipeline

Current state: only the denoise and Sarvam request shaping are built. `Denoiser::process` handles 8 kHz mono PCM16, mu-law, and PCM16 WAV with RNNoise at 48 kHz; text chunks pass through. The Twilio media path, the 800 to 1200 ms buffering, and a turn-level segmenter are not built, and the demo has no inbound PCM. The mock trace supplies transcript text plus fixture `speech` and `music` levels.

### 1. Capture

Twilio Media Streams would send 8 kHz mulaw frames over a WebSocket. The worker buffers 800 to 1200 ms and forwards the chunk to Sarvam Saaras v4 in `codemix` mode. The REST endpoint accepts up to 30 seconds per request, so a rolling chunk is safe. Move to the streaming WebSocket if the turn latency exceeds 1.5 seconds.

Keep a 300 ms pre-roll so the first syllable is not clipped.

### 2. Segment

An IVR prompt is a burst of speech followed by silence. The implemented inbound stage uses RNNoise's per-frame VAD as the chunk's speech level (90th percentile, gated below 0.5), so a noisy line does not look like speech and the turn classifier sees a cleaned level. A turn-level gate that finds the end of the prompt is not built; the mock trace already supplies one media chunk per utterance. The denoiser filters each chunk independently, so utterance-sized chunks are the contract; carrying FIR state across 20 ms frames is not built.

If the audio is continuous and has no speech, classify it as hold music and do not call the model.

### 3. Parse

The parser is deterministic and pure. It extracts digit and label pairs from the transcript.

```rust
// crates/seedha-core/src/menu.rs

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub digit: char,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub prompt: String,
    pub items: Vec<MenuItem>,
}

impl Menu {
    pub fn has(&self, digit: char) -> bool {
        self.items.iter().any(|item| item.digit == digit)
    }

    pub fn digits(&self) -> Vec<char> {
        self.items.iter().map(|item| item.digit).collect()
    }
}
```

Patterns to support, in order.

```text
(?i)press\s+(?P<d>[0-9]|one|two|three|four|five|six|seven|eight|nine|zero)\s*(?:for|to)
(?i)(?P<d>[0-9])\s*(?:for|ke liye|ke liye|dabayein|dabaaye|dabaiye)
(?P<d>[0-9])\s*(?:दबाएं|दबायें|के लिए)
(?i)(?P<d>[0-9])\s*[-.)]\s*(?P<label>.+)
```

Normalize Devanagari digits `०१२३४५६७८९` to ASCII before matching. Map English number words to digits. Deduplicate by digit and keep the first label.

If the parser finds fewer than two items, run a second extraction prompt that returns JSON `[{digit, label}]`. If that also fails, treat the prompt as a non-menu and wait.

The parser gets a fixture file of fifty real prompts. It is tested without the model, so a regression is obvious.

### 4. Decide

The model sees a small, closed problem. The output is a JSON object validated against a schema.

```json
{
  "action": "press",
  "digit": "3",
  "confidence": 0.86,
  "reason": "complaints matches the billing dispute"
}
```

The action is one of `press`, `operator`, `wait`, `human`, `hangup`. The digit is a single character or null. Confidence is 0 to 1.

Prompt:

```text
You are the navigation policy for an assistant placing a phone call in India.

Goal: {goal}
Company: {company}
Target department: {department}
Turn: {turn}
Previous prompts:
{history}

Current prompt, transcribed from telephone audio and possibly code-mixed:
"{transcript}"

Valid options, parsed from the prompt. You may only choose these digits:
{options}

Decide the next action.
1. If an option leads to the target department or satisfies the goal, press its digit.
2. If no option matches and an operator or zero option exists, choose operator.
3. If the prompt is hold music, a recorded apology, or unintelligible, choose wait.
4. If the prompt is a live human greeting, choose human.
5. Never choose a digit that is not in the valid options.
6. If two options are plausible, choose the one closer to the goal and lower your confidence.

Return JSON only. No prose.
```

Use structured output or function calling so the schema is enforced by the provider, not by a regex on the reply. Temperature 0. Max output 120 tokens. Timeout 800 ms.

Model choice. Benchmark a small structured-output model on the fixture set and pick the cheapest one above 90% digit accuracy. Candidates are Gemini 2.5 Flash, GPT-4.1 mini, and Sarvam-M. Do not pick by reputation. Pick by the fixture score and the p95 latency.

Cache by a normalized prompt key. IVRs repeat the same menu for every caller, so the second call should not pay for the model again. A cache hit should be under 5 ms.

### 5. Guard

The guard is pure and lives in `seedha-core`. It is the only thing allowed to turn a decision into a keypress.

```rust
// crates/seedha-core/src/decide.rs

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Press { digit: char, confidence: f32, reason: String },
    Operator { confidence: f32 },
    Wait { reason: String },
    Human { confidence: f32 },
    Hangup { reason: String },
}

pub fn guard(menu: &Menu, decision: Decision, repeated: bool) -> Decision {
    if repeated {
        return operator_or_wait(menu, "menu repeated");
    }
    match decision {
        Decision::Press { digit, confidence, .. } => {
            if !menu.has(digit) {
                operator_or_wait(menu, "digit not in menu")
            } else if confidence < 0.55 {
                operator_or_wait(menu, "low confidence")
            } else {
                decision
            }
        }
        other => other,
    }
}

fn operator_or_wait(menu: &Menu, reason: &str) -> Decision {
    if menu.has('0') {
        Decision::Operator { confidence: 1.0 }
    } else {
        Decision::Wait { reason: reason.into() }
    }
}
```

Hard rules, all tested.

- A digit not in the parsed menu is rejected.
- Confidence below 0.55 falls back to the operator.
- The same prompt text twice forces the operator.
- More than twelve turns ends the leg.
- An empty transcript waits one turn, then falls back.
- A `human` decision is provisional until the audio detector agrees.

The guard is where the product's reliability lives. The model is allowed to be wrong. It is not allowed to be unconstrained.

## Human detection

The model classifies the transcript. The audio detector classifies the sound. Both must agree.

```rust
pub enum TurnClass {
    Menu,
    Hold,
    Human,
    Voicemail,
    Dead,
}

pub fn is_human(model: TurnClass, detector: &mut HumanDetector, audio: &AudioWindow) -> bool {
    model == TurnClass::Human && detector.observe(&audio.transcript, audio.speech, audio.music)
}
```

The two-window rule stays. One live-sounding greeting is not enough, because a recorded welcome can sound live. Two consecutive windows with speech, a greeting, and no recorded-prompt markers is the bar.

## Department verification

Reaching a human is not the same as reaching the right human. After the bridge is proposed, the agent asks one question before joining the user.

```text
Hi, I am an assistant calling about a broadband outage.
Am I through to the broadband technical team?
```

The reply is classified as `yes`, `no`, or `unclear` by the same model with a tiny schema. On `no`, the agent asks for one transfer. On a second `no`, the leg escalates to the next level in the routing graph. On `unclear`, the agent repeats the question once, then escalates.

This step is what makes the product different from a hold-waiter. It is also the step most likely to be skipped in a demo, so put it on screen.

## Pressing the digit

Twilio Media Streams are built for inbound audio. Sending DTMF mid-call is the awkward part.

Three options, in order of preference.

1. **TwiML redirect.** Update the live call with new TwiML that plays `<Play digits="3">`, then reconnects the media stream. This is the supported path and the one to spike first. Expect 300 to 800 ms and a brief stream reconnect.
2. **Conference with a DTMF sender.** Put the call in a conference and add a second leg that plays the digit. More moving parts, but no stream reconnect.
3. **FreeSWITCH in a container.** Full control with `uuid_send_dtmf` over ESL, but a SIP trunk and its KYC. This is the fallback if Twilio cannot meet the latency bar.

Do not build the model loop before the DTMF spike passes. The model is useless if the digit cannot be sent.

## Latency budget

| Step | Budget | Notes |
|---|---|---|
| Media to worker | 50 ms | same region |
| Chunk and VAD | 100 ms | 800 to 1200 ms buffer; the RNNoise VAD is in the worker, the live chunker is not built |
| ASR | 400 ms | streaming partial, or REST |
| Parse | 5 ms | pure Rust |
| Model | 500 ms | p50, small model, cache on repeat |
| Guard | 1 ms | pure Rust |
| DTMF | 400 ms | TwiML redirect |
| Total | about 1.5 s | fits a 5 s IVR window |

If the total exceeds 2 seconds, the first fix is the cache, the second is streaming ASR, the third is a smaller model.

## Evaluation

A fixture is one menu and one goal.

```json
{
  "company": "Airtel",
  "goal": "refund for a failed transaction",
  "transcript": "For cards press 1. For loans press 2. For complaints press 3.",
  "options": [["1", "cards"], ["2", "loans"], ["3", "complaints"]],
  "expected": "3"
}
```

Fifty fixtures across telecom, banking, and airlines. Half in English, half code-mixed Hindi.

Metrics.

- Exact digit accuracy.
- Operator fallback rate.
- False press rate. A press outside the menu is a hard fail.
- p50 and p95 decision latency.
- Cost per decision.
- Turns to human on the recorded traces.

Targets. Above 90% digit accuracy, zero false presses, p95 under 900 ms, and a cache hit above 40% on repeat calls.

The harness runs the parser, the model, and the guard in the same order as production. It is the same harness the replay command uses on real traces.

## Failure modes and responses

| Failure | Response |
|---|---|
| ASR hears a number that is not in the menu | Guard rejects, operator fallback |
| Menu changes mid-call | Parser re-parses each prompt, no cached tree |
| Hindi prompt, English digits | Parser normalizes both, model sees the transcript |
| Hold music transcribed as words | Audio gate classifies hold before the model |
| Recorded greeting sounds human | Two-window detector plus recorded markers |
| Human is the wrong department | Verification question, one transfer, then escalate |
| Model timeout | Guard uses the heuristic score for this turn |
| Model returns invalid JSON | Retry once with a repair prompt, then heuristic |
| Call drops during DTMF | Supervisor retries the leg once, then falls to the next entry point |

## Code shape

```text
crates/seedha-core/src/
  menu.rs        # parser and Menu type
  decide.rs      # Decision, guard, policy
  human.rs       # audio and transcript detector
  leg.rs         # state machine consumes Decision

crates/seedha-adapters/src/
  model/
    mod.rs       # ModelClient trait
    gemini.rs
    openai.rs
    sarvam.rs
    mock.rs
    cache.rs
  asr/           # Sarvam Saaras
  telephony/     # Twilio, mock

crates/seedha-worker/src/
  leg_runner.rs  # wires audio -> ASR -> parser -> model -> guard -> DTMF
  supervisor.rs
```

The state machine does not call the model. The leg runner does, then feeds a `Decision` into the machine. That keeps the machine pure and the model swappable.

## The one sentence to remember

The model chooses among the keys that exist, and the guard decides whether the choice is allowed.
