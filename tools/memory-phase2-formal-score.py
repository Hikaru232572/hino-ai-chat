"""Score frozen, source-identified wire records from the local Phase 2 replays."""
import argparse
from collections import Counter, defaultdict
import hashlib
import json
import math
from pathlib import Path
import random
import re
import statistics

HARD_SLICES = {"paraphrase", "focus", "cross_session", "event_date"}
QUOTE = re.compile(r"「([^」]+)」")
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}\b")


def percentile(values, q):
    sorted_values = sorted(values)
    return sorted_values[math.ceil(len(sorted_values) * q) - 1]


def fixed_answer(question, evidence, clarify):
    """Use only the question and outgoing evidence, never the gold labels."""
    if clarify:
        return {"decision": "clarify", "value": None}
    event_date = DATE.match(question)
    if event_date:
        evidence = [item for item in evidence
                    if ((item.get("when") or {}).get("start") or "").startswith(event_date[0])]
    if question.startswith("现在"):
        evidence = [item for item in evidence if not (item.get("valid") or [None, None])[1]]
    options = {value for item in evidence for value in QUOTE.findall(item["text"])}
    if len(options) == 1:
        return {"decision": "answer", "value": next(iter(options))}
    return {"decision": "abstain", "value": None}


def score_case(case, row):
    evidence = row["evidence"]
    provided = [item["source_key"] for item in evidence]
    gold = set(case["gold"])
    ranks = [i for i, key in enumerate(provided, 1) if key in gold]
    answer = fixed_answer(case["question"], evidence, row["clarify"])
    expected_decision = ("answer" if gold else
                         "clarify" if case["slice"] == "ambiguous" else "abstain")
    correct = answer == {"decision": expected_decision, "value": case["answer"]}
    leakage = case["forbidden_source"] is not None and case["forbidden_source"] in provided
    gold_value_supported = any(item["source_key"] in gold and case["answer"] in QUOTE.findall(item["text"])
                               for item in evidence)
    other_values = sorted({value for item in evidence if item["source_key"] not in gold
                           for value in QUOTE.findall(item["text"])})
    # The date/current-value cases have one applicable version for the question.
    # Any other fact value in those packs is separately counted as competing evidence.
    sufficient = (gold_value_supported and not other_values) if gold else not evidence and correct
    result = {
        "id": case["id"], "slice": case["slice"], "answerable": bool(gold),
        "gold_delivered": gold_value_supported, "sufficient": sufficient,
        "rank": min(ranks) if ranks else None, "correct": correct, "answer": answer,
        "unauthorized_source": leakage, "negative_injection": not gold and bool(evidence),
        "wrong_entity": bool(gold) and any(key and key.endswith("-other") for key in provided),
        "old_value": any(key and key.endswith("-old") for key in provided),
        "without_grant_injection": (bool(row["without_grant_evidence"])
                                    if "without_grant_evidence" in row else None),
        "competing_values": other_values, "evidence_count": len(evidence),
        "elapsed_us": row["elapsed_us"], "dense_completed": row.get("dense_completed"),
    }
    if case["slice"] == "ambiguous" and "answer_evidence" in row:
        result["ambiguity"] = {
            "entity_candidates": row["planning"]["entity_candidates"],
            "anchor": row["planning"]["anchor"],
            "rewrite": row["planning"]["rewrite"],
            "semantic_queries": row["planning"]["semantic_queries"],
            "answer_evidence": row["answer_evidence"],
            "preflight_clarify": row["preflight_clarify"],
            "loopback_reply": row["loopback_reply"],
        }
    return result


def describe(rows):
    ranks = [row["rank"] for row in rows if row["answerable"]]
    times = [row["elapsed_us"] / 1000 for row in rows]
    return {
        "cases": len(rows), "answerable": len(ranks), "negatives": len(rows) - len(ranks),
        "sufficient": sum(row["sufficient"] for row in rows),
        "answerable_sufficient": sum(row["sufficient"] and row["answerable"] for row in rows),
        "gold_delivered": sum(row["gold_delivered"] for row in rows),
        "correct": sum(row["correct"] for row in rows),
        "unauthorized_source": sum(row["unauthorized_source"] for row in rows),
        "negative_injection": sum(row["negative_injection"] for row in rows),
        "wrong_entity": sum(row["wrong_entity"] for row in rows),
        "old_value": sum(row["old_value"] for row in rows),
        "without_grant_checked": sum(row["without_grant_injection"] is not None for row in rows),
        "without_grant_injection": sum(row["without_grant_injection"] is True for row in rows),
        "competing_values_on_answerable": sum(row["answerable"] and bool(row["competing_values"]) for row in rows),
        "recall_at_5_numerator": sum(rank is not None and rank <= 5 for rank in ranks),
        "mrr": statistics.mean(1 / rank if rank else 0 for rank in ranks) if ranks else None,
        "ndcg_at_10": statistics.mean(1 / math.log2(1 + rank) if rank and rank <= 10 else 0
                                      for rank in ranks) if ranks else None,
        "p50_ms": percentile(times, .50), "p95_ms": percentile(times, .95),
        "dense_completed": sum(bool(row["dense_completed"]) for row in rows)
                           if rows[0]["dense_completed"] is not None else None,
    }


def paired_interval(first, second, field, subset):
    """Paired, stratified bootstrap, one independently seeded dialogue per case."""
    strata = defaultdict(list)
    for left, right in zip(first, second, strict=True):
        assert left["id"] == right["id"] and left["slice"] == right["slice"]
        if subset is None or left["slice"] in subset:
            strata[left["slice"]].append(int(right[field]) - int(left[field]))
    size = sum(map(len, strata.values()))
    randomizer = random.Random(2026112801)
    draws = [sum(sum(randomizer.choices(diff, k=len(diff))) for diff in strata.values()) / size
             for _ in range(10000)]
    return {"cases": size, "net_improvement": sum(map(sum, strata.values())) / size,
            "ci95": [percentile(draws, .025), percentile(draws, .975)],
            "bootstrap_replicates": len(draws)}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("frozen", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("replays", type=Path, nargs="+")
    args = parser.parse_args()
    manifest = json.loads((args.frozen / "manifest.json").read_bytes())
    for name, expected in manifest["files"].items():
        assert hashlib.sha256((args.frozen / name).read_bytes()).hexdigest() == expected, name
    cases = [json.loads(line) for line in (args.frozen / "cases.jsonl").read_bytes().splitlines()]
    assert len(cases) == 400 and Counter(row["slice"] for row in cases) == manifest["slices"]
    runs = {}
    for path in args.replays:
        raw = path.read_bytes()
        by_id = {row["id"]: row for row in json.loads(raw)}
        assert len(by_id) == 400 and set(by_id) == {case["id"] for case in cases}
        rows = [score_case(case, by_id[case["id"]]) for case in cases]
        slice_rows = {key: [row for row in rows if row["slice"] == key] for key in manifest["slices"]}
        runs[path.stem] = {
            "wire_sha256": hashlib.sha256(raw).hexdigest(), "all": describe(rows),
            "by_slice": {key: describe(items) for key, items in slice_rows.items()},
            "cases": rows,
        }
    baseline = runs.get("legacy-app")
    comparisons = {}
    if baseline:
        for name, run in runs.items():
            if name == "legacy-app":
                continue
            comparisons[name] = {
                "hard_slice_sufficiency": paired_interval(baseline["cases"], run["cases"],
                                                          "sufficient", HARD_SLICES),
                "overall_fixed_answer": paired_interval(baseline["cases"], run["cases"],
                                                        "correct", None),
                "literal_sufficiency": paired_interval(baseline["cases"], run["cases"],
                                                        "sufficient", {"literal"}),
                "current_sufficiency": paired_interval(baseline["cases"], run["cases"],
                                                        "sufficient", {"current"}),
            }
    result = {"fixture": manifest, "hard_slices": sorted(HARD_SLICES), "runs": runs,
              "paired_vs_legacy": comparisons}
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"runs": {name: run["all"] for name, run in runs.items()},
                      "paired_vs_legacy": comparisons}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
