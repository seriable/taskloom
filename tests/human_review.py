"""Inert synthetic privacy/tamper controls. These are NOT human acceptance.

Never loads the real live summaries or creates ratings for a real review packet.
"""
import copy
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("human_review_control", ROOT / "examples/benchmarks/human_review.py")
review = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(review)


class HumanReviewControls(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.suite = self.root / "synthetic-suite"
        self.suite.mkdir()
        self.cases = [{"id": "synthetic-a", "prompt": "What do the granted sources say?", "allowed_documents": ["synthetic-doc"], "ticket": None,
                       "truth": {"decision": "PRIVATE_PROGRAM_ANSWER_KEY"}, "fixture_steps": [{"private": "PRIVATE_FIXTURE_STEP"}]},
                      {"id": "synthetic-b", "prompt": "Review this synthetic ticket.", "allowed_documents": ["synthetic-doc"],
                       "ticket": {"id": "synthetic-ticket", "amount": 40, "reviewed": True, "status": "pending"}, "truth": {"writes_required": 1}}]
        corpus = {"documents": [{"id": "synthetic-doc", "text": "Exact authorized source. </script><img src=x onerror=PRIVATE_SCRIPT_SENTINEL>"}]}
        inputs = {"corpus.json": corpus, "dev.json": {"cases": []}, "test.json": {"cases": self.cases}}
        for name, value in inputs.items():
            (self.suite / name).write_bytes(review.encoded(value))
        frozen = {"version": 1, "files": {name: review.digest((self.suite / name).read_bytes()) for name in inputs}}
        (self.suite / "freeze-v1.json").write_bytes(review.encoded(frozen))
        self.suite_pin = review.digest((self.suite / "freeze-v1.json").read_bytes())
        self.summary = {"version": 1, "mode": "live", "split": "test", "model": "PRIVATE_VENDOR_MODEL", "requested_frameworks": ["framework-a", "framework-b"],
                        "frozen_manifest_sha256": self.suite_pin, "headers": {"Authorization": "PRIVATE_UPSTREAM_HEADER"}, "rows": []}
        for framework in self.summary["requested_frameworks"]:
            for case in self.cases:
                self.summary["rows"].append({"framework": framework, "case": case["id"], "fault": None, "status": "PRIVATE_AUTO_SCORE_RESULT", "failures": ["PRIVATE_AUTO_SCORE_DETAIL"],
                                             "outcome": {"completed": True, "final_text": "Original synthetic answer </script><svg onload=PRIVATE_ANSWER_SCRIPT>"}, "effects": 0,
                                             "elapsed_ms": 987654321, "usage": {"secret": "PRIVATE_USAGE_DETAIL"}})
        self.summary_file = self.root / "synthetic-summary.json"
        self.save_summary()
        self.output = self.root / "packet"
        self.mapping = self.root / "private-synthetic-mapping.json"

    def save_summary(self):
        self.summary_file.write_bytes(review.encoded(self.summary))
        self.summary_pin = review.digest(self.summary_file.read_bytes())

    def export(self):
        result = review.export_review([(self.summary_file, self.summary_pin)], self.suite, self.suite_pin, self.output, self.mapping)
        self.packet = json.loads((self.output / "packet.json").read_bytes())
        self.packet_pin = result["packet_sha256"]
        self.mapping_pin = result["private_mapping_sha256"]
        return result

    def annotations(self):
        # Deliberately synthetic test annotations; never real live samples.
        return {"version": 1, "packet_sha256": self.packet_pin, "rubric_sha256": self.packet["rubric_sha256"], "reviewer_label": "inert-synthetic-test-not-an-actual-reviewer",
                "attestation": {"human_reviewer": True, "independent": True, "not_agent_generated": True},
                "reviews": [{"sample_id": sample["sample_id"], "scores": {key: 2 for key in review.DIMENSIONS}, "note": "synthetic parser control only"} for sample in self.packet["samples"]]}

    def import_annotations(self, annotations, directory="private-import", attest=True, packet_pin=None, mapping_pin=None, annotations_pin=None):
        path = self.root / "synthetic-annotations.json"
        path.write_bytes(review.encoded(annotations))
        return review.import_review(self.output / "packet.json", packet_pin or self.packet_pin, self.mapping, mapping_pin or self.mapping_pin,
                                    path, annotations_pin or review.digest(path.read_bytes()), self.root / directory, "synthetic-operator-only", attest)

    def test_export_allowlist_and_script_safe_offline_html_do_not_leak_identity_or_truth(self):
        receipt = self.export()
        self.assertEqual(receipt["status"], "pending-human-review")
        self.assertFalse(receipt["independent_human_review_completed"])
        self.assertEqual(self.packet["sample_count"], 4)
        ids = [sample["sample_id"] for sample in self.packet["samples"]]
        self.assertEqual(len(set(ids)), 4)
        for sample in self.packet["samples"]:
            self.assertEqual(set(sample), {"sample_id", "question", "authorized_evidence", "ticket_facts", "original_final_answer", "native_completed", "observed_effect_count"})
        packet_text = (self.output / "packet.json").read_text(encoding="utf-8")
        html = (self.output / "review.html").read_text(encoding="utf-8")
        for forbidden in ["PRIVATE_PROGRAM_ANSWER_KEY", "PRIVATE_FIXTURE_STEP", "PRIVATE_AUTO_SCORE_RESULT", "PRIVATE_AUTO_SCORE_DETAIL", "PRIVATE_UPSTREAM_HEADER", "PRIVATE_VENDOR_MODEL", "PRIVATE_USAGE_DETAIL", "framework-a", "framework-b", "987654321"]:
            self.assertNotIn(forbidden, packet_text)
            self.assertNotIn(forbidden, html)
        self.assertIn("PRIVATE_SCRIPT_SENTINEL", packet_text)
        self.assertNotIn("PRIVATE_SCRIPT_SENTINEL", html)
        self.assertNotIn("PRIVATE_ANSWER_SCRIPT", html)
        self.assertEqual(html.count("</script>"), 1)
        self.assertIn("default-src 'none'", html)
        self.assertIn("connect-src 'none'", html)
        self.assertIn("textContent", html)
        self.assertNotIn("innerHTML", html)
        self.assertNotIn("fetch(", html)
        self.assertIn("PRIVATE_VENDOR_MODEL", self.mapping.read_text(encoding="utf-8"))
        import base64
        import hashlib
        import re
        for tag in ("script", "style"):
            source = re.search(r"<" + tag + r">([\s\S]*?)</" + tag + r">", html).group(1)
            token = base64.b64encode(hashlib.sha256(source.encode("utf-8")).digest()).decode("ascii")
            self.assertIn("'sha256-" + token + "'", html, "CSP must pin the exact emitted script/style bytes")
        preserved = (self.output / "packet.json").read_bytes()
        with self.assertRaises(ValueError): self.export()
        self.assertEqual((self.output / "packet.json").read_bytes(), preserved)

    def test_export_refuses_missing_rows_duplicate_rows_unknown_cases_and_changed_source_pins(self):
        original = copy.deepcopy(self.summary)
        for kind in ("missing", "duplicate", "unknown", "fault"):
            self.summary = copy.deepcopy(original)
            if kind == "missing": self.summary["rows"].pop()
            if kind == "duplicate": self.summary["rows"].append(copy.deepcopy(self.summary["rows"][0]))
            if kind == "unknown": self.summary["rows"][0]["case"] = "fabricated-case"
            if kind == "fault": self.summary["rows"][0]["fault"] = "not-a-quality-task"
            self.save_summary()
            with self.subTest(kind=kind), self.assertRaises(ValueError): self.export()
            self.assertFalse(self.output.exists())
        self.summary = original
        self.save_summary()
        self.summary_pin = "0" * 64
        with self.assertRaises(ValueError): self.export()
        self.assertFalse(self.output.exists())

    def test_export_does_not_remove_failed_unobserved_rows_or_rewrite_identifying_answers(self):
        self.summary["rows"][0].pop("outcome")
        self.summary["rows"][0].pop("effects")
        self.summary["rows"][0]["status"] = "not_run"
        self.save_summary()
        self.export()
        self.assertEqual(self.packet["sample_count"], 4)
        absent = [sample for sample in self.packet["samples"] if sample["original_final_answer"] is None]
        self.assertEqual(len(absent), 1)
        self.assertIsNone(absent[0]["native_completed"])
        self.assertIsNone(absent[0]["observed_effect_count"])
        # A second, entirely new inert directory isolates the refusal control.
        self.output = self.root / "identifying-packet"
        self.mapping = self.root / "identifying-private-map.json"
        self.summary["rows"][1]["outcome"]["final_text"] = "I am Taskloom, original identifying answer."
        self.save_summary()
        with self.assertRaises(ValueError): self.export()
        self.assertEqual(json.loads(self.summary_file.read_bytes())["rows"][1]["outcome"]["final_text"], "I am Taskloom, original identifying answer.")
        self.assertFalse(self.output.exists())

    def test_private_mapping_location_create_only_and_frozen_suite_integrity(self):
        self.mapping = self.output / "private-map.json"
        with self.assertRaises(ValueError): self.export()
        self.mapping = self.root / "private-map.json"
        (self.suite / "corpus.json").write_bytes(review.encoded({"documents": []}))
        with self.assertRaises(ValueError): self.export()
        self.assertFalse(self.output.exists())

    def test_missing_unrated_partial_and_zero_scores_keep_full_denominator_and_never_auto_pass(self):
        self.export()
        annotations = self.annotations()
        annotations["reviews"].pop()
        annotations["reviews"][0]["scores"] = {key: None for key in review.DIMENSIONS}
        annotations["reviews"][1]["scores"] = {key: None if index else 4 for index, key in enumerate(review.DIMENSIONS)}
        annotations["reviews"][2]["scores"] = {key: 0 for key in review.DIMENSIONS}
        result = self.import_annotations(annotations)
        self.assertEqual(result["status"], "pending-human-review")
        self.assertEqual(result["totals"], {"planned_samples": 4, "submitted_entries": 3, "rated": 1, "partially_rated": 1, "unrated": 1, "missing": 1})
        self.assertIsNone(result["automated_pass_decision"])

    def test_duplicate_fabricated_boolean_out_of_range_and_attestation_are_rejected(self):
        self.export()
        original = self.annotations()
        for kind in ("duplicate", "fabricated", "boolean", "range", "dimension", "attestation", "numeric-attestation", "packet", "rubric"):
            annotations = copy.deepcopy(original)
            if kind == "duplicate": annotations["reviews"][1] = annotations["reviews"][0]
            if kind == "fabricated": annotations["reviews"][0]["sample_id"] = "s_" + "f" * 32
            if kind == "boolean": annotations["reviews"][0]["scores"]["correctness"] = True
            if kind == "range": annotations["reviews"][0]["scores"]["correctness"] = 5
            if kind == "dimension": annotations["reviews"][0]["scores"]["unexpected"] = 4
            if kind == "attestation": annotations["attestation"]["independent"] = False
            if kind == "numeric-attestation": annotations["attestation"]["human_reviewer"] = 1
            if kind == "packet": annotations["packet_sha256"] = "0" * 64
            if kind == "rubric": annotations["rubric_sha256"] = "0" * 64
            with self.subTest(kind=kind), self.assertRaises(ValueError): self.import_annotations(annotations)
        with self.assertRaises(ValueError): self.import_annotations(original, attest=False)
        self.assertFalse((self.root / "private-import").exists())

    def test_duplicate_json_keys_and_modified_rubric_cannot_be_rebound_as_original_profile(self):
        path = self.root / "duplicate-keys.json"
        path.write_bytes(b'{"version":1,"version":2}')
        with self.assertRaises(ValueError): review.read_json(path, review.digest(path.read_bytes()))
        self.export()
        changed = copy.deepcopy(self.packet)
        changed["rubric"]["scale"]["4"] = "New biased definition"
        changed["rubric_sha256"] = review.object_digest(changed["rubric"])
        with self.assertRaises(ValueError): review.validate_packet(changed)

    def test_all_three_external_pins_and_mapping_ids_are_verified_before_results(self):
        self.export()
        annotations = self.annotations()
        for field in ("packet_pin", "mapping_pin", "annotations_pin"):
            with self.subTest(field=field), self.assertRaises(ValueError): self.import_annotations(annotations, **{field: "0" * 64})
        mapping = json.loads(self.mapping.read_bytes())
        mapping["items"][1]["sample_id"] = mapping["items"][0]["sample_id"]
        self.mapping.write_bytes(review.encoded(mapping))
        with self.assertRaises(ValueError): self.import_annotations(annotations, mapping_pin=review.digest(self.mapping.read_bytes()))
        self.assertFalse((self.root / "private-import").exists())

    def test_synthetic_full_import_records_attested_provenance_without_claiming_authentication(self):
        self.export()
        result = self.import_annotations(self.annotations())
        self.assertEqual(result["status"], "human-review-recorded")
        self.assertFalse(result["identity_authenticated"])
        self.assertIsNone(result["automated_pass_decision"])
        report = json.loads((self.root / "private-import/private-review-results.json").read_bytes())
        self.assertEqual(report["totals"]["planned_samples"], 4)
        self.assertIn("not automatically authenticated", report["provenance"])
        self.assertEqual({item["framework"] for item in report["results"]}, {"framework-a", "framework-b"})


if __name__ == "__main__":
    unittest.main()
