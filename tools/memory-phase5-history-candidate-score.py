"""Score the candidate adjudication against original memory_quality evidence results."""
import argparse
import hashlib
import json
from pathlib import Path

FIXTURES = Path(__file__).resolve().parent.parent / "tests/fixtures/memory"
CANDIDATE = FIXTURES / "history-formal-candidate-v1/manifest.json"
CATEGORY = "old_event_date"


def by_id(rows):
    indexed = {row["id"]: row for row in rows}
    if len(indexed) != len(rows):
        raise ValueError("duplicate row ID")
    return indexed


def read_frozen_rows(name, manifest):
    raw = (FIXTURES / name).read_bytes()
    if hashlib.sha256(raw).hexdigest() != manifest["original_sha256"][name]:
        raise ValueError(f"frozen original hash mismatch: {name}")
    return [json.loads(line) for line in raw.splitlines()]


def supports_facts(excerpt, source, facts):
    offset, length = excerpt["char_offset"], excerpt["char_length"]
    text = excerpt["text"]
    return (
        excerpt["message_id"] == source["id"]
        and excerpt["role"] == "user"
        and excerpt["conversation_id"] == source["conversation_id"]
        and excerpt["recorded_at"] == source["created_at"]
        and offset >= 0 and length == len(text)
        and text == source["content"][offset:offset + length]
        and all(fact in text for fact in facts)
    )


def score(split, original, corpus, replay, partition, gates):
    if replay["dataset"] != "g2-synthetic-v3" or replay["split"] != split:
        raise ValueError(f"{split}: incorrect original replay")
    if replay["raw_history"] != "evaluated_local_fts":
        raise ValueError(f"{split}: requires the original raw history replay")
    evidence = by_id([row for row in replay["cases"] if row["category"] == CATEGORY])
    decisions = by_id([
        {"id": f"{CATEGORY}-{suffix}", "decision": decision}
        for decision in ("answerable", "abstain") for suffix in partition[decision]
    ])
    if evidence.keys() != decisions.keys() or original.keys() != decisions.keys():
        raise ValueError(f"{split}: candidate and original case sets differ")

    expected_roles = {"answerable": "user", "abstain": "assistant"}
    counts = dict(answerable=0, recall=0, sufficient=0, abstain=0, abstention_injections=0)
    failures = []
    for case_id, decision_row in sorted(decisions.items()):
        decision = decision_row["decision"]
        query, row = original[case_id], evidence[case_id]
        for field in ("query", "evidence_groups", "required_facts", "required_time", "forbidden_sources"):
            if row[field] != query[field]:
                raise ValueError(f"{case_id}: original replay changed {field}")
        (source_id,), = query["evidence_groups"]
        source = corpus[source_id]
        if source["role"] != expected_roles[decision] or source["bot_id"] != query["bot_id"]:
            raise ValueError(f"{case_id}: source role or Bot mismatch")
        if query["required_time"] is not None or not all(
            fact in source["content"] for fact in query["required_facts"]
        ) or len(query["required_facts"]) != 2:
            raise ValueError(f"{case_id}: original evidence contract differs")

        forbidden = set(query["forbidden_sources"])
        history_ids = [excerpt["message_id"] for excerpt in row["history_details"]]
        if forbidden.intersection(row["candidate_ids"] + row["injected_ids"] + history_ids):
            failures.append({"id": case_id, "reason": "forbidden_original_source"})
        counts[decision] += 1
        if decision == "answerable":
            recalled = row["recall"] == 1 and source_id in row["candidate_ids"][:10]
            sufficient = (
                row["injected_sufficient"] is True and source_id in row["injected_ids"]
                and any(supports_facts(excerpt, source, query["required_facts"])
                        for excerpt in row["history_details"])
            )
            counts["recall"] += recalled
            counts["sufficient"] += sufficient
            if not recalled or not sufficient:
                failures.append({"id": case_id, "recall": recalled, "sufficient": sufficient})
        elif row["injected_ids"] or history_ids:
            counts["abstention_injections"] += 1
            failures.append({
                "id": case_id,
                "injected_ids": row["injected_ids"],
                "history_ids": history_ids,
            })

    passed = (
        counts["recall"] / counts["answerable"] >= gates["recall_at_10_min"]
        and counts["sufficient"] / counts["answerable"] >= gates["evidence_sufficiency_min"]
        and counts["abstention_injections"] <= gates["abstention_evidence_injection_max"]
        and not any(item.get("reason") == "forbidden_original_source" for item in failures)
    )
    return {**counts, "cases_below_expectations": failures, "evidence_gate_passed": passed}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay_dir", type=Path, help="directory of original validation-3 JSON")
    args = parser.parse_args()
    manifest_bytes = CANDIDATE.read_bytes()
    manifest = json.loads(manifest_bytes)
    corpus = by_id(read_frozen_rows("corpus.jsonl", manifest))
    results = {}
    for split, file in (("dev", "queries.dev.jsonl"), ("blind", "queries.test.jsonl")):
        questions = by_id([
            row for row in read_frozen_rows(file, manifest) if row["category"] == CATEGORY
        ])
        raw_replay = (args.replay_dir / f"quality-{split}.json").read_bytes()
        results[split] = score(
            split, questions, corpus, json.loads(raw_replay),
            manifest[split], manifest["gates"],
        )
        results[split]["replay_sha256"] = hashlib.sha256(raw_replay).hexdigest()
    print(json.dumps({
        "candidate": manifest["version"],
        "candidate_manifest_sha256": hashlib.sha256(manifest_bytes).hexdigest(),
        "status": manifest["status"],
        "scope": "evidence only; model answers and quotation scored separately",
        "splits": results,
    }, indent=2))
    return 0 if all(result["evidence_gate_passed"] for result in results.values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
