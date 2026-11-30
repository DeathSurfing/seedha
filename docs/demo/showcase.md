# Seedha demo showcase

> Historical: this document describes the earlier three-leg parallel demo. The
> current build is the request-driven two-agent demo in `README.md`; the line
> still simulates the far-end audio and does not place a real call.

## The one line

You never wait on hold again, and you never get transferred to the wrong desk.

## The person in the room

The judge is not watching a product tour. They are the customer. They pick the company, they say the problem, and their own phone rings when the right human is on the line.

That is the whole demo. Everything else is evidence that the moment is real.

## The three acts

### Act 1. The pain, in ten seconds

Do not open with architecture. Open with the thing everyone in the room has lived through.

> "Airtel broadband dies on Monday. You call 121, press 1, press 2, get transferred to billing, get transferred back, and forty minutes later someone tells you the ticket is with the wrong team. That is an hour of your life, gone."

Put the stat on the screen. ServiceNow's 2026 India report, 5,000 consumers. 45% get transferred between departments. 48% say the interaction has no context. Complex issues take up to 39 hours.

Then stop talking about the problem. The rest of the demo is the answer.

### Act 2. The call, in forty-five seconds

The intake screen has one input. The judge says the problem in their own words.

> "Airtel broadband has been dead for three days. They keep transferring me."

The screen extracts Airtel, broadband outage, and the ask. The routing plan appears.

> "We do not guess one door. We open three at once. Retention, broadband technical, general care."

Three leg cards appear. Each one shows the IVR navigation in real time. Press 2. Press 1. Hold 00:42. The center panel shows the agent's assessment and plan, in plain English, so the judge can see it thinking.

> "It is in the billing menu, but the goal is broadband technical. It backs out and takes the other branch."

One leg hits a recorded message. The card stays amber.

> "That is a recording, not a human. It does not transfer."

Another card turns green.

> "Human detected. Department verified. Broadband technical."

The other two cards go grey. Cancelled.

> "The other two calls drop. We only pay for the one that worked."

Then the judge's phone rings.

> "That is for you."

### Act 3. The payoff, in twenty seconds

The judge answers. A ten-second brief plays before the human joins.

> "Broadband technical. Complaint AIRTEL-4821. Ask for a line test and a three day credit."

The judge talks to the human. The screen shows the live transcript and the outcome card filling in. Complaint ID. Promised fix date. Follow-up.

Then the closing card.

> "You waited zero minutes. You were transferred zero times. That is the product."

The price.

> "Forty-nine rupees a call."

## The storyboard

| Time | Screen | What happens | What you say |
|---|---|---|---|
| 0:00 | Pain card | Stat lands | "Everyone here has lost an hour to an IVR." |
| 0:10 | Intake | Judge speaks | "Tell it the company and the problem." |
| 0:18 | Routing plan | Three entries | "We open three doors at once." |
| 0:25 | Live call | Legs dial | "Retention, technical, care." |
| 0:34 | Live call | IVR navigation | "Press 2. Press 1. Hold." |
| 0:44 | Live call | Recorded message | "That is a recording. It does not transfer." |
| 0:52 | Live call | Human detected | "Human. Department verified." |
| 0:58 | Bridge | Judge's phone rings | "That is for you." |
| 1:10 | Outcome | Card fills | "Complaint ID and a promised date." |
| 1:22 | Close | Price | "Forty-nine rupees." |

## The screens

### Intake

One field. A sentence. The parser fills company, issue, account reference, and the ask. A single button, "Get me through."

### Routing plan

Three ranked entry points, each with a department, an expected wait, and a source. The source matters. Show "published nodal officer" next to the escalation tier. It proves the graph is real.

### Live call

Three leg cards, left to right. Each card has a state, a timer, the last prompt, and the last keypress. The center panel shows the agent's belief.

```text
assessment: We are in the billing menu, but the target is broadband technical.
plan:       press * to go back, press 2 for broadband, press 1 for technical
action:     press *
confidence: 0.78
```

The event log on the right is the receipts. `prompt`, `parse`, `decide`, `guard`, `press`, `hold`, `human`, `verify`, `bridge`.

### Bridge

A full-width card with the judge's number, the department, and the brief. The audio plays through the speaker. The card turns green when the human joins.

### Outcome

Complaint ID, promised date, follow-up date, and the two numbers that matter. User wait. Transfers.

## The technical setup

Two phones. The demo phone is the one the judge answers. The backup phone is on a different carrier.

One laptop on the projector. One laptop as the backup, already logged in and seeded.

The live call view runs at 60 fps. The SSE stream is the only network dependency on the demo laptop.

The seed data is frozen. Airtel broadband, Airtel mobile billing, and one bank. No live graph edits during the demo.

The model cache is warmed with the exact prompts from the rehearsal. The first menu decision should be a cache hit.

The mock telephony trace is loaded and ready. It is one keystroke away.

## The fallback plan

Real calls fail in venues. Carrier blocks, weak signal, KYC, a queue that behaves differently at 7pm. Plan for it.

If the live call does not connect in twenty seconds, switch to the recorded trace. The UI is identical, the timings are real, and the judge still answers a phone. Say the truth.

> "The carrier is blocking outbound calls from this venue, so we are on the recorded trace. Same engine, same timings."

Never fake a live call. If it is recorded, say it is recorded. The demo is strong enough without a lie.

Have a ninety-second screen recording as the last resort. It plays from disk, no network.

## The judge interaction

Give the judge a job. Do not narrate at them.

- "Pick a company."
- "Say the problem in your own words."
- "When your phone rings, you are through. Ask for the credit."

A judge who talks to a human on a real call remembers it. A judge who watches a slide does not.

## What not to show

Do not open with the architecture diagram. Do not explain the model prompt. Do not show the routing graph table. Do not show the eval harness in the first ninety seconds.

Keep the receipts in the appendix. If a judge asks how the model decides, show the assessment panel and say, "It chooses only among the digits in the menu, and a guard rejects anything else." That is the answer in one sentence.

## The close

> "An hour of your life, back. Forty-nine rupees."

Pause. Then the ask.

> "We are starting with Airtel broadband in one city. Who here has an Airtel horror story?"

That question is the lead generation. The demo is the proof.
