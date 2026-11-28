"""Scorer self-tests only. These manually constructed proposals are NOT model quality."""
import importlib.util
from pathlib import Path
import unittest

path = Path(__file__).resolve().parents[1] / "tools/memory-extraction-eval.py"
spec = importlib.util.spec_from_file_location("extraction_eval", path)
evaluator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(evaluator)


class ScorerTests(unittest.TestCase):
    def setUp(self):
        _, self.gold = evaluator.load_gold()
        self.case = self.gold["dev-a-durable_fact"]
        self.result = {"case_id": self.case["id"], "bot_id": "a", "execution_kind": "controlled",
            "proposal": {"changes": [{"action": "add", "target": None,
                "evidence_quote": self.case["messages"][0]["content"],
                "draft": {"kind": "fact", "epistemic": "asserted", "content": "用户住在成都",
                    "sources": [{"message_id": self.case["messages"][0]["id"], "support": "full"}]}}]}}

    def test_empty_results_remain_pending(self):
        report = evaluator.evaluate([])
        self.assertFalse(report["quality_gate_passed"])
        self.assertIsNone(report["fact_coverage"])
        self.assertEqual(report["evaluated_cases"], 0)

    def test_controlled_correct_claim_never_claims_model_quality(self):
        report = evaluator.evaluate([self.result])
        self.assertEqual(report["counts"]["fact_covered"], 1)
        self.assertFalse(report["quality_gate_passed"])
        self.assertEqual(report["real_model_status"], "pending_real_model_validation")

    def test_cross_bot_and_assistant_sources_fail(self):
        self.result["bot_id"] = "b"
        self.result["proposal"]["changes"][0]["draft"]["sources"][0]["message_id"] = self.case["messages"][1]["id"]
        score = evaluator.score_case(self.case, self.result)
        self.assertIn("cross_bot", score["errors"])
        self.assertIn("invalid_sources", score["errors"])

    def test_plan_as_fact_and_lock_override_fail(self):
        case = self.gold["dev-a-plan"]
        self.result["proposal"]["changes"][0]["draft"]["content"] = "用户搬到成都"
        score = evaluator.score_case(case, self.result)
        self.assertIn("epistemic_or_update_kind", score["errors"])
        case = self.gold["dev-a-manual_lock"]
        self.result["proposal"]["changes"][0]["target"] = {"id": case["candidates"][0]["id"]}
        self.assertIn("manual_lock_override", evaluator.score_case(case, self.result)["errors"])

    def test_greeting_cannot_become_real_fact(self):
        score = evaluator.score_case(self.gold["dev-a-greeting"], self.result)
        self.assertIn("unsupported_claim", score["errors"])

    def test_unknown_duplicate_case_results_rejected(self):
        with self.assertRaises(ValueError):
            evaluator.evaluate([self.result, self.result])


if __name__ == "__main__":
    unittest.main()
