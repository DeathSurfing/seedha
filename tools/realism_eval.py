#!/usr/bin/env python3
"""Score a Seedha demo call for conversational realism.

The rubric is frozen at version 1.0. The weights sum to 100:

  prompt naturalness  40  word range, contractions, formal phrases, 4-grams
  flow                20  no premature credit, closing exchange, no repeat question
  holds               20  two holds, actual 30 s and 90 s, hold audio playing
  IVR                 10  zero recorded or generated human/agent options
  transfer lines      10  a hold/transfer line before each hold

Input is the demo's /api/state JSON (an object with "events", or a bare event
list), a baseline drawer JSON, or a plain transcript. A plain transcript may
prefix speakers as "NEHA: ...", "PRIYA: ...", "SURESH: ...", "ASSISTANT: ...";
without prefixes the parser infers the speaker from the line and reports each
guess. Hold timings and audio cannot be read from a state file, so pass
--hold-evidence with the browser-measured holds:

  [{"declared_s": 30, "actual_s": 30.2, "audio": true},
   {"declared_s": 90, "actual_s": 90.1, "audio": true}]

Missing evidence scores as a 0 s silent hold. The tool prints the work it did,
every component, and the parse errors. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import math
import re
import statistics
import sys
from dataclasses import dataclass, field
from pathlib import Path

RUBRIC_VERSION = "1.0"

CARE_SPEAKERS = {"neha", "priya", "suresh", "human"}
GENERATED_SPEAKERS = CARE_SPEAKERS | {"agent"}
HUMAN_LABEL = re.compile(
    r"\b(human|agent|representative|operator|person|advisor|executive|supervisor)\b",
    re.IGNORECASE,
)
HUMAN_TEXT = re.compile(
    r"(to talk to a human|for an agent|speak to a human|talk to an agent|"
    r"press 0|press zero|human agent|live agent)",
    re.IGNORECASE,
)
CONTRACTION = re.compile(
    r"\b(?:i'm|i've|i'll|i'd|you're|you've|you'll|you'd|we're|we've|we'll|"
    r"we'd|they're|they've|they'll|they'd|he's|he'll|he'd|she's|she'll|"
    r"she'd|it's|it'll|that's|that'll|there's|there'll|here's|what's|who's|"
    r"where's|when's|why's|how's|let's|don't|doesn't|didn't|isn't|aren't|"
    r"wasn't|weren't|can't|couldn't|won't|wouldn't|shouldn't|haven't|hasn't|"
    r"hadn't|mustn't|needn't)\b",
    re.IGNORECASE,
)
FORMAL_PHRASES = [
    "i am",
    "i confirm",
    "would you like me to",
    "please provide",
    "kindly",
    "i will",
    "we will",
    "do you wish",
    "may i",
    "shall i",
    "i would like to",
    "thank you for calling",
    "i appreciate your patience",
    "allow me to",
    "is there anything else",
    "please be advised",
    "at your earliest convenience",
    "i am afraid",
]
CONFIRM = re.compile(r"\b(confirm|confirmed|approve|approved|all set)\b", re.IGNORECASE)
THANKS = re.compile(r"\b(thanks|thank you|appreciate|bye|goodbye|take care)\b", re.IGNORECASE)
CREDIT = re.compile(r"\bcredit\b", re.IGNORECASE)


@dataclass
class Turn:
    speaker: str
    text: str
    kind: str = "speech"
    data: dict = field(default_factory=dict)


@dataclass
class Parsed:
    events: list[Turn]
    source: str
    parse_errors: list[str]
    inferred: int = 0


def norm(text: str) -> str:
    text = text.lower().replace("\u2019", "'").replace("\u2018", "'")
    text = re.sub(r"[^a-z0-9'\s]", " ", text)
    return " ".join(text.split())


def words(text: str) -> int:
    return len(re.findall(r"[A-Za-z0-9']+", text))


def contraction_count(text: str) -> int:
    return len(CONTRACTION.findall(text))


def formal_count(text: str) -> int:
    lower = " " + norm(text) + " "
    return sum(lower.count(" " + phrase + " ") for phrase in FORMAL_PHRASES)


def four_grams(text: str) -> list[str]:
    tokens = norm(text).split()
    return [" ".join(tokens[index : index + 4]) for index in range(len(tokens) - 3)]


def repeated_4grams(turns: list[Turn]) -> list[str]:
    seen: dict[str, set[int]] = {}
    for index, turn in enumerate(turns):
        for gram in set(four_grams(turn.text)):
            seen.setdefault(gram, set()).add(index)
    return sorted(gram for gram, indexes in seen.items() if len(indexes) > 1)


def jaccard(left: str, right: str) -> float:
    a = set(norm(left).split())
    b = set(norm(right).split())
    if not a or not b:
        return 0.0
    return len(a & b) / len(a | b)


def state_events(raw: object) -> tuple[list[dict], str] | None:
    if isinstance(raw, list) and all(isinstance(item, dict) for item in raw):
        return raw, "event list"
    if isinstance(raw, dict):
        if isinstance(raw.get("events"), list):
            return raw["events"], "api state"
        if isinstance(raw.get("drawer"), dict) and isinstance(raw["drawer"].get("text"), str):
            return [], "drawer json"
    return None


def events_to_turns(events: list[dict]) -> tuple[list[Turn], list[str]]:
    turns: list[Turn] = []
    errors: list[str] = []
    for event in events:
        kind = str(event.get("kind", ""))
        if kind == "speech":
            speaker = str(event.get("speaker", "")).lower()
            text = str(event.get("text", "")).strip()
            if speaker and text:
                turns.append(Turn(speaker, text, "speech", event))
        elif kind in {"prompt", "transfer", "tool", "outcome"}:
            turns.append(Turn(kind, str(event.get("text", "")), kind, event))
        elif kind in {
            "started",
            "leg_opened",
            "thinking",
            "decision",
            "human",
            "holding",
            "cancelled",
            "finished",
            "verified",
            "bridged",
            "line",
            "interrupt",
            "detector",
            "ended",
            "reprompt",
            "error",
        }:
            continue
        else:
            errors.append(f"unknown event kind {kind!r}")
    return turns, errors


def infer_speaker(line: str, previous: str, after_transfer: bool) -> tuple[str, str]:
    lower = line.lower()
    if lower.startswith("tool "):
        return "tool", "prefix"
    if lower.startswith("transfer ") or "s hold" in lower and "→" in line:
        return "transfer", "prefix"
    if lower.startswith("thank you for calling airtel broadband support") or lower.startswith(
        "for mobile services"
    ):
        return "ivr", "known ivr line"
    if lower.startswith("your call is important") or lower.startswith("this call is assisted"):
        return "ivr", "known ivr line"
    if re.search(r"\b(neha)\b", lower) and re.search(r"\b(front office)\b", lower):
        return "neha", "named front office"
    if re.search(r"\b(priya)\b", lower) and re.search(r"\b(broadband|technical)\b", lower):
        return "priya", "named technical"
    if re.search(r"\b(suresh)\b", lower) and re.search(r"\b(billing|retention)\b", lower):
        return "suresh", "named billing"
    if lower.startswith(("the customer's", "the customer ", "yes,", "no,", "thank you, priya", "thank you, suresh")):
        return "agent", "caller opening or closing"
    if lower.startswith(("hello", "hi,", "hi!", "namaste")):
        return "care", "greeting"
    if "?" in line:
        return "care", "question"
    if after_transfer and previous in CARE_SPEAKERS | {"care"}:
        return previous, "continued care"
    if re.search(r"\b(engineer|complaint|line test|visit|credit reference|reference)\b", lower):
        return "care", "care vocabulary"
    return "agent", "fallback"


def plain_transcript(text: str) -> tuple[list[Turn], list[str], int]:
    turns: list[Turn] = []
    errors: list[str] = []
    inferred = 0
    previous_speaker = "agent"
    after_transfer = False
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        prefixed = re.match(r"^([A-Za-z ]{3,20}):\s+(.*)$", line)
        if prefixed and prefixed.group(1).strip().upper() in {
            "NEHA",
            "PRIYA",
            "SURESH",
            "ASSISTANT",
            "IVR",
            "HUMAN",
        }:
            speaker = prefixed.group(1).strip().lower()
            body = prefixed.group(2).strip()
            turns.append(Turn(speaker, body))
            previous_speaker = speaker
            after_transfer = False
            continue
        speaker, why = infer_speaker(line, previous_speaker, after_transfer)
        if speaker in {"care", "unknown"}:
            speaker = previous_speaker if previous_speaker in CARE_SPEAKERS else "priya"
            if why in {"greeting", "question", "care vocabulary", "continued care"}:
                errors.append(f"care speaker inferred as {speaker} from {why}: {line[:70]!r}")
        if speaker not in {"tool", "transfer", "ivr"}:
            inferred += 1
        if speaker == "transfer":
            after_transfer = True
            turns.append(Turn("transfer", line))
        elif speaker == "tool":
            turns.append(Turn("tool", line))
        else:
            turns.append(Turn(speaker, line))
            previous_speaker = speaker
            after_transfer = False
    return turns, errors, inferred


def parse_file(path: Path) -> Parsed:
    text = path.read_text(encoding="utf-8-sig")
    try:
        raw = json.loads(text)
    except json.JSONDecodeError:
        turns, errors, inferred = plain_transcript(text)
        return Parsed(turns, f"transcript {path}", errors, inferred)

    parsed_state = state_events(raw)
    if parsed_state is not None:
        events, label = parsed_state
        if label == "drawer json":
            turns, errors, inferred = plain_transcript(raw["drawer"]["text"])
            return Parsed(turns, f"drawer text in {path}", errors, inferred)
        turns, errors = events_to_turns(events)
        return Parsed(turns, f"{label} {path}", errors, 0)

    turns, errors, inferred = plain_transcript(text)
    errors.append("json did not look like state, events, or a drawer dump; parsed as text")
    return Parsed(turns, f"transcript {path}", errors, inferred)


def load_hold_evidence(path: Path | None) -> tuple[list[dict], list[str]]:
    if path is None:
        return [], []
    raw = json.loads(path.read_text(encoding="utf-8-sig"))
    if isinstance(raw, dict):
        raw = raw.get("holds", [])
    if not isinstance(raw, list):
        return [], ["hold evidence is not a list"]
    return [item for item in raw if isinstance(item, dict)], []


def score(parsed: Parsed, holds: list[dict]) -> dict:
    turns = parsed.events
    care = [t for t in turns if t.kind == "speech" and t.speaker in CARE_SPEAKERS]
    generated = [t for t in turns if t.kind == "speech" and t.speaker in GENERATED_SPEAKERS]
    prober = [t for t in turns if t.kind == "speech" and t.speaker == "agent"]
    prompts = [t for t in turns if t.kind == "prompt"]
    transfers = [t for t in turns if t.kind == "transfer"]
    tools = [t for t in turns if t.kind == "tool"]

    components: dict[str, dict] = {}

    # Prompt naturalness, 40.
    avg_words = statistics.fmean([words(t.text) for t in care]) if care else 0.0
    if 8 <= avg_words <= 22:
        word_score = 10.0
    else:
        distance = 8 - avg_words if avg_words < 8 else avg_words - 22
        word_score = max(0.0, 10.0 - 2.0 * distance)
    contractions = sum(contraction_count(t.text) for t in care)
    per_turn = contractions / len(care) if care else 0.0
    contraction_score = min(10.0, 10.0 * per_turn / 0.6)
    formals = [(t.speaker, phrase) for t in generated for phrase in FORMAL_PHRASES if f" {phrase} " in f" {norm(t.text)} "]
    formal_score = max(0.0, 10.0 - 2.0 * len(formals))
    repeated = repeated_4grams(generated)
    repeat_score = max(0.0, 10.0 - 2.0 * len(repeated))
    components["prompt_naturalness"] = {
        "score": round(word_score + contraction_score + formal_score + repeat_score, 2),
        "max": 40,
        "avg_words": round(avg_words, 2),
        "contractions": contractions,
        "contractions_per_turn": round(per_turn, 2),
        "formal_phrases": formals,
        "repeated_4grams": repeated,
        "detail": {
            "word_range": round(word_score, 2),
            "contractions": round(contraction_score, 2),
            "formal": round(formal_score, 2),
            "repeats": round(repeat_score, 2),
        },
    }

    # Flow, 20.
    credit_index = None
    for index, turn in enumerate(turns):
        if turn.kind == "tool" and "issue_credit" in turn.text:
            credit_index = index
            break
        if turn.kind == "speech" and "CR-3DAY-4821" in turn.text.upper():
            credit_index = index
            break
    premature = []
    cutoff = credit_index if credit_index is not None else len(turns)
    for turn in turns[:cutoff]:
        if turn.kind == "speech" and turn.speaker == "agent":
            if CREDIT.search(turn.text) and CONFIRM.search(turn.text):
                premature.append(turn.text)
    premature_score = 6.0 if not premature else 0.0

    closing_score = 0.0
    closing_note = "no credit reference in the call"
    if credit_index is not None:
        after = turns[credit_index + 1 :]
        prober_close = next(
            (i for i, turn in enumerate(after) if turn.kind == "speech" and turn.speaker == "agent" and THANKS.search(turn.text)),
            None,
        )
        if prober_close is not None:
            care_after = any(
                turn.kind == "speech" and turn.speaker in CARE_SPEAKERS
                for turn in after[prober_close + 1 :]
            )
            if care_after:
                closing_score = 6.0
                closing_note = "caller thanked the agent and the agent replied"
            else:
                closing_note = "caller thanked the agent, but the agent never replied"
        else:
            closing_note = "no caller closing after the credit"

    questions = [
        t for t in generated if "?" in t.text and not t.text.lower().startswith(("tool ", "transfer "))
    ]
    repeated_questions = []
    for left in range(len(questions)):
        for right in range(left + 1, len(questions)):
            if jaccard(questions[left].text, questions[right].text) >= 0.8:
                repeated_questions.append(
                    {
                        "first": questions[left].text,
                        "second": questions[right].text,
                        "similarity": round(jaccard(questions[left].text, questions[right].text), 2),
                    }
                )
    repeat_question_score = max(0.0, 8.0 - 4.0 * len(repeated_questions))
    components["flow"] = {
        "score": round(premature_score + closing_score + repeat_question_score, 2),
        "max": 20,
        "premature_credit_confirmation": premature,
        "closing": closing_note,
        "repeated_questions": repeated_questions,
        "detail": {
            "premature": premature_score,
            "closing": closing_score,
            "repeat_question": repeat_question_score,
        },
    }

    # Holds, 20.
    declared = [int(t.data.get("wait_s", 0)) for t in transfers]
    two_hold_score = min(4.0, 2.0 * min(2, len(declared)))
    actual_score = 0.0
    audio_score = 0.0
    hold_rows = []
    for index, expected in enumerate((30, 90)):
        evidence = holds[index] if index < len(holds) else {}
        actual = float(evidence.get("actual_s", 0.0) or 0.0)
        playing = bool(evidence.get("audio", False))
        declared_s = int(evidence.get("declared_s", declared[index] if index < len(declared) else 0))
        delta = abs(actual - expected)
        if delta <= 2.0:
            actual_score += 4.0
        elif delta <= 5.0:
            actual_score += 2.0
        if playing:
            audio_score += 4.0
        hold_rows.append(
            {
                "expected_s": expected,
                "declared_s": declared_s,
                "actual_s": round(actual, 2),
                "audio": playing,
                "delta_s": round(delta, 2),
            }
        )
    components["holds"] = {
        "score": round(two_hold_score + actual_score + audio_score, 2),
        "max": 20,
        "declared": declared,
        "holds": hold_rows,
        "detail": {
            "two_holds": two_hold_score,
            "actual": actual_score,
            "audio": audio_score,
        },
    }

    # IVR, 10.
    human_options = []
    for prompt in prompts:
        for option in prompt.data.get("options", []):
            label = str(option.get("label", ""))
            if HUMAN_LABEL.search(label):
                human_options.append({"digit": option.get("digit"), "label": label})
        if HUMAN_TEXT.search(prompt.text):
            human_options.append({"digit": None, "label": "prompt text", "text": prompt.text})
    ivr_score = max(0.0, 10.0 - 5.0 * len(human_options))
    components["ivr"] = {
        "score": round(ivr_score, 2),
        "max": 10,
        "human_options": human_options,
        "prompt_count": len(prompts),
    }

    # Transfer announcements, 10.
    transfer_rows = []
    transfer_score = 0.0
    for transfer in transfers[:2]:
        from_name = str(transfer.data.get("from", "")).lower()
        position = turns.index(transfer)
        before = [
            turn
            for turn in turns[:position]
            if turn.kind == "speech" and turn.speaker == from_name
        ]
        line = before[-1].text if before else ""
        lower = line.lower()
        if "hold" in lower:
            points = 5.0
        elif "transfer" in lower or "put you through" in lower:
            points = 3.0
        else:
            points = 0.0
        transfer_score += points
        transfer_rows.append({"from": from_name, "line": line, "points": points})
    components["transfer_announcements"] = {
        "score": round(transfer_score, 2),
        "max": 10,
        "lines": transfer_rows,
    }

    total = sum(component["score"] for component in components.values())
    return {
        "rubric_version": RUBRIC_VERSION,
        "source": parsed.source,
        "parse_errors": parsed.parse_errors,
        "work": {
            "turns": len(turns),
            "care_turns": len(care),
            "generated_turns": len(generated),
            "prober_turns": len(prober),
            "prompts": len(prompts),
            "transfers": len(transfers),
            "tools": len(tools),
            "inferred_speakers": parsed.inferred,
        },
        "components": components,
        "realism_score": round(total, 2),
    }


def print_report(result: dict) -> None:
    print(f"REALISM EVAL v{result['rubric_version']}")
    print(f"source: {result['source']}")
    work = result["work"]
    print(
        "work: {turns} turns, {care_turns} care, {generated_turns} generated, "
        "{prober_turns} prober, {prompts} prompts, {transfers} transfers, "
        "{tools} tools, {inferred_speakers} inferred speakers".format(**work)
    )
    errors = result["parse_errors"]
    print(f"parse errors: {len(errors)}")
    for error in errors:
        print(f"  ! {error}")

    for name, component in result["components"].items():
        print(f"\n{name}: {component['score']}/{component['max']}")
        if name == "prompt_naturalness":
            print(
                "  avg words/turn {avg_words}, contractions {contractions} "
                "({contractions_per_turn}/turn)".format(**component)
            )
            print(f"  formal phrases: {len(component['formal_phrases'])}")
            for speaker, phrase in component["formal_phrases"]:
                print(f"    - {speaker}: {phrase!r}")
            print(f"  repeated 4-grams: {len(component['repeated_4grams'])}")
            for gram in component["repeated_4grams"]:
                print(f"    - {gram!r}")
        elif name == "flow":
            print(f"  premature credit confirmations: {len(component['premature_credit_confirmation'])}")
            for text in component["premature_credit_confirmation"]:
                print(f"    - {text!r}")
            print(f"  closing: {component['closing']}")
            print(f"  repeated questions: {len(component['repeated_questions'])}")
            for row in component["repeated_questions"]:
                print(f"    - {row['first']!r} ~ {row['second']!r} ({row['similarity']})")
        elif name == "holds":
            print(f"  declared wait_s: {component['declared']}")
            for row in component["holds"]:
                print(
                    "  hold: declared {declared_s}s, actual {actual_s}s, "
                    "expected {expected_s}s, audio={audio}, delta {delta_s}s".format(**row)
                )
        elif name == "ivr":
            print(f"  prompts checked: {component['prompt_count']}")
            print(f"  human/agent options: {len(component['human_options'])}")
            for option in component["human_options"]:
                print(f"    - {option}")
        elif name == "transfer_announcements":
            for row in component["lines"]:
                print(f"  {row['from']}: {row['line']!r} ({row['points']}/5)")

    print(f"\nREALISM SCORE {result['realism_score']} / 100")
    if result["realism_score"] >= 80:
        print("TARGET MET (>= 80)")
    else:
        print("TARGET NOT MET (< 80)")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--state", type=Path, help="demo /api/state JSON, an event list, or a drawer dump")
    group.add_argument("--transcript", type=Path, help="plain transcript")
    parser.add_argument("--hold-evidence", type=Path, help="browser-measured hold evidence JSON")
    parser.add_argument("--json-out", type=Path, help="write the full result JSON")
    args = parser.parse_args(argv)

    path = args.state or args.transcript
    try:
        parsed = parse_file(path)
        holds, hold_errors = load_hold_evidence(args.hold_evidence)
    except (OSError, json.JSONDecodeError) as error:
        print(f"cannot read the input: {error}", file=sys.stderr)
        return 2

    parsed.parse_errors.extend(hold_errors)
    result = score(parsed, holds)
    print_report(result)
    if args.json_out:
        args.json_out.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        print(f"json: {args.json_out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
