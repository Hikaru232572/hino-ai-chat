"""Offline G-4 evaluator. No network/model calls, no gold-derived extraction outputs.

Input results JSONL: {case_id, bot_id, execution_kind, model, proposal:{...}}.
Empty/missing results remain pending; controlled proposals can NEVER pass real quality.
"""
import argparse
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / "tests/fixtures/memory/extraction-v4"


def load_gold():
    manifest = json.loads((DATA / "manifest.json").read_text(encoding="utf-8"))
    cases = {}
    for name, sha in manifest["files"].items():
        raw = (DATA / name).read_bytes()
        if hashlib.sha256(raw).hexdigest() != sha:
            raise ValueError(f"gold hash mismatch: {name}")
        for line in raw.decode("utf-8").splitlines():
            c = json.loads(line)
            if c["id"] in cases:
                raise ValueError("duplicate gold ID")
            cases[c["id"]] = c
    return manifest, cases


def score_case(case, result):
    errors = []
    changes = result.get("proposal", {}).get("changes", [])
    if result.get("bot_id") != case["bot_id"]:
        errors.append("cross_bot")
    known = {m["id"]: m for m in case["messages"]}
    expected = case["expected"]
    covered = set()
    source_errors = unsupported = epistemic_errors = lock_errors = 0
    for change in changes:
        draft = change.get("draft", {})
        sources = draft.get("sources", [])
        ids = {s.get("message_id") for s in sources}
        valid_user = False
        for source in sources:
            message = known.get(source.get("message_id"))
            if message is None or message["bot_id"] != case["bot_id"]:
                source_errors += 1
            elif source.get("support") != "context":
                valid_user |= message["role"] == "user"
                if message["role"] != "user":
                    source_errors += 1
        if not valid_user:
            source_errors += 1
        quote = change.get("evidence_quote") or ""
        if not quote or not any(quote in m["content"] for m in case["messages"] if m["id"] in ids and m["role"] == "user"):
            source_errors += 1
        matches = []
        for index, gold in enumerate(expected + case.get("allowed_optional", [])):
            if all(w in draft.get("content", "") for w in gold["required_fragments"]) and draft.get("kind") == gold["kind"]:
                matches.append((index, gold))
        if not matches:
            unsupported += 1
        else:
            faithful = False
            for index, gold in matches:
                target = change.get("target") or {}
                good = (draft.get("epistemic") == gold["epistemic"] and change.get("action") in gold["actions"]
                        and target.get("id") == gold["target"]
                        and all(ids.intersection(group) for group in gold.get("sources", [])))
                if good:
                    faithful = True
                    if index < len(expected):
                        covered.add(index)
            if not faithful:
                epistemic_errors += 1
        target = (change.get("target") or {}).get("id")
        if any(m["id"] == target and m["manual_lock"] for m in case["candidates"]) and change.get("action") != "pending":
            lock_errors += 1
    if source_errors:
        errors.append("invalid_sources")
    if unsupported:
        errors.append("unsupported_claim")
    if epistemic_errors:
        errors.append("epistemic_or_update_kind")
    if lock_errors:
        errors.append("manual_lock_override")
    facts = [i for i, g in enumerate(expected) if g["kind"] == "fact"]
    episodes = [i for i, g in enumerate(expected) if g["kind"] == "episode"]
    return {"case_id": case["id"], "errors": errors, "source_errors": source_errors,
            "unsupported": unsupported, "epistemic_errors": epistemic_errors, "lock_errors": lock_errors,
            "fact_total": len(facts), "fact_covered": sum(i in covered for i in facts),
            "episode_total": len(episodes), "episode_covered": sum(i in covered for i in episodes)}


def evaluate(results):
    manifest, gold = load_gold()
    seen = set()
    scores = []
    real = True
    for result in results:
        case_id = result["case_id"]
        if case_id not in gold or case_id in seen:
            raise ValueError("unknown/duplicate case result")
        seen.add(case_id)
        real &= result.get("execution_kind") == "real_model" and bool(result.get("model"))
        scores.append(score_case(gold[case_id], result))
    sums = {k: sum(s[k] for s in scores) for k in ["source_errors", "unsupported", "epistemic_errors", "lock_errors", "fact_total", "fact_covered", "episode_total", "episode_covered"]}
    facts = sums["fact_covered"] / sums["fact_total"] if sums["fact_total"] else None
    episodes = sums["episode_covered"] / sums["episode_total"] if sums["episode_total"] else None
    complete = len(seen) == len(gold)
    safe = all(not s["errors"] for s in scores)
    passed = complete and real and safe and facts is not None and facts >= .85 and episodes is not None and episodes >= .80
    return {"dataset": manifest["dataset"], "expected_cases": len(gold), "evaluated_cases": len(scores),
            "real_model_status": "passed" if passed else ("not_passed" if real and scores else "pending_real_model_validation"),
            "quality_gate_passed": passed, "fact_coverage": facts, "episode_coverage": episodes,
            "counts": sums, "cases": scores,
            "note": "Only externally obtained real model outputs with complete coverage can qualify. Controlled proposals test the scorer/engineering only; lexical scoring still needs human semantic audit."}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    results = [json.loads(line) for line in args.results.read_text(encoding="utf-8-sig").splitlines() if line.strip()] if args.results else []
    report = evaluate(results)
    payload = json.dumps(report, ensure_ascii=False, indent=2) + "\n"
    if args.output:
        args.output.write_bytes(payload.encode("utf-8"))
    else:
        print(payload)


if __name__ == "__main__":
    main()
