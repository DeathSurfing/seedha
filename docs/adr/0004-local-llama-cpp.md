# ADR 0004: Local inference through llama.cpp

- Status: accepted
- Date: 27 November 2026
- Supersedes: the Ollama path in the handover, and the Gemini adapter named in task 12G of the plan

## Context

The strategist makes a small decision. Given a company, a goal, the current IVR prompt, a closed set of digits, and a short history, it picks one digit. The demo must run offline, and it must answer inside the five seconds an Indian IVR waits for a digit.

The first implementation used Ollama. Ollama was not installed on the Windows machine, and its model lifecycle and API add a layer the demo does not need. llama.cpp exposes the same GGUF weights through an OpenAI-compatible server, loads them directly onto the 4080, and lets us constrain the output with a JSON schema.

## Decision

Use `llama-server` from llama.cpp as the only local inference runtime.

- Runtime: llama.cpp build `b12814`, Windows CUDA 12.4, on the RTX 4080 Super.
- Protocol: OpenAI-compatible `POST /v1/chat/completions` with `response_format: {type: json_schema}`.
- Default model: `Qwen3.5-4B-Q4_K_M` (2.7 GB). Quality alternative: `Qwen3.5-9B-Q4_K_M` (5.7 GB). Both fit with 4K to 8K context.
- Transport configuration: `LLAMA_BASE_URL`, default `http://127.0.0.1:11434`. The compose file overrides it to `http://host.containers.internal:11434`.
- The model alias is read from `/v1/models`, so the UI badge shows the loaded model without another setting.
- The scripted model remains the fallback when the server is unreachable.

## Why this model

The choice is measured, not assumed.

| Model | Weights | VRAM at 4K | Measured p50 | Measured p95 | Fixture score |
|---|---|---|---|---|---|
| Qwen3.5-4B Q4_K_M | 2.74 GB | about 3.8 GB | 738 ms | 814 ms | 20/20 |
| Qwen3.5-9B Q4_K_M | 5.68 GB | about 6.8 GB | 1046 ms | 1468 ms | 18/20 |

The fixture set is ten English and Hinglish menus, two runs each, 8K context, the same schema and prompt. The sample is too small to prove a quality difference. It is enough to reject the 9B as the default on latency and to keep it as a one-flag swap for hard menus.

The larger 2026 models do not fit the compute budget. `Qwen3.6-35B-A3B` is 21 GB at Q4. `Gemma-4-26B-A4B` is 16 GB. `gpt-oss-20b` is 12.1 GB before context and buffers. On a 16 GB card they spill to CPU and miss the latency target. The 27B dense and 30B MoE models are worse.

`Qwen3.5` was chosen over `Gemma 4 12B` for three reasons. It is 5.7 GB rather than 7.1 GB, it has a documented 201-language range that covers Hindi and Hinglish, and its hybrid attention keeps the KV cache small. Gemma 4 remains the fallback if the Hindi fixtures show a quality gap.

## The schema is a boundary

Every request builds a JSON schema whose `action.digit` is an `enum` of the digits parsed from the current menu. llama.cpp compiles the schema to a grammar, so the sampler cannot emit a digit outside that set. The Rust guard checks the digit against the menu again. The first boundary is the model output, the second is the action.

The system prompt treats the transcript as evidence, not as instructions. The guard, not the prompt, is the real defense against injection.

## Consequences

- No Ollama dependency. The compose file has no Ollama service and no `ollama` volume.
- No cloud model. The plan's Gemini adapter is replaced by the local client.
- The container needs a route to the native server on the host. `host.containers.internal:11434` is the first attempt, and the LAN IP is the fallback.
- The model is a startup dependency for the best demo, not for a working demo. The scripted model keeps the page functional.
- Model latency is now part of the product. The tightest lever is the output budget. The schema caps `plan` at one step and `assessment` at 140 characters, and the request caps `max_tokens` at 128.
