# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import base64
import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

import vote_privacy_audit as audit


class BallotArtifactAudit(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.forbidden = {"voter_id": ["synthetic-private-voter"], "username": ["Jörg Synthetic"],
                          "ip": ["198.51.100.7"], "country": ["US"], "device": ["synthetic-device"]}
        self.config = self.write("forbidden.json", json.dumps(self.forbidden))

    def write(self, name, text):
        path = self.root / name
        path.write_text(text, encoding="utf-8")
        return path

    def test_clean_pseudonymous_artifacts_pass_without_country_substring_false_positive(self):
        for name, content in [("ballot.json", '{"pseudonym":"7QKM-2HXD","status":"valid"}'),
                              ("ballot.csv", 'pseudonym,ballot_id\n7QKM-2HXD,ABCD-EFGH\n'),
                              ("receipt.pdf.txt", 'Ballot ABCD-EFGH, pseudonym 7QKM-2HXD')]:
            self.assertEqual(audit.scan(self.write(name, content), self.forbidden), [])

    def test_decoded_json_nested_envelope_and_signed_base64_are_scanned(self):
        body = {"encrypted_ballot": json.dumps({"username": "Jörg Synthetic"}),
                "received_entry": base64.b64encode(b'\x01synthetic-private-voter\x00').decode()}
        self.assertEqual(audit.scan(self.write("proof.json", json.dumps(body)), self.forbidden),
                         ["username", "voter_id"])

    def test_signed_ballot_export_envelope_accepts_realistic_nested_json(self):
        # Activity-log JSON wraps a serialized signed Message, whose privacy
        # evidence in turn embeds the serialized encrypted ballot.
        ballot = {"version": 3, "contests": ["synthetic-ciphertext"]}
        message = {"statement": {"body": {"BallotReceived": {
            "encrypted_ballot": json.dumps(ballot)}}}}
        rows = [{"message": json.dumps(message)}]
        path = self.write("ballot-log.json", json.dumps(rows))
        self.assertEqual(audit.scan(path, self.forbidden), [])
        ballot["username"] = "Jörg Synthetic"
        message["statement"]["body"]["BallotReceived"]["encrypted_ballot"] = json.dumps(ballot)
        rows[0]["message"] = json.dumps(message)
        path = self.write("ballot-log.json", json.dumps(rows))
        self.assertEqual(audit.scan(path, self.forbidden), ["username"])

    def test_country_code_inside_base64_or_binary_is_not_a_finding(self):
        # Random signatures and record bytes hold any two letters now and then.
        record = b"\x07\xffUS\x01" + bytes(range(200, 256))
        body = {"signature": "q3J0/US==", "hash": "US/k2+e1", "tail": "x+US",
                "received_entry": base64.b64encode(record).decode()}
        self.assertEqual(audit.scan(self.write("proof.json", json.dumps(body)), self.forbidden), [])

    def test_country_code_as_text_or_borsh_string_is_a_finding(self):
        for text in ['{"country":"US"}', "country=US", "country: US\n", "US"]:
            self.assertEqual(audit.scan(self.write("log.txt", text), self.forbidden), ["country"])
        record = b"\x01" + len(b"US").to_bytes(4, "little") + b"US\xff\x00"
        body = {"cast_entry": base64.b64encode(record).decode()}
        self.assertEqual(audit.scan(self.write("proof.json", json.dumps(body)), self.forbidden),
                         ["country"])

    def test_excessive_nesting_still_fails_closed(self):
        nested = "synthetic-private-voter"
        for _ in range(40):
            nested = {"nested": nested}
        with self.assertRaises(ValueError):
            audit.scan(self.write("too-deep.json", json.dumps(nested)), self.forbidden)

    def test_csv_plain_and_extracted_pdf_text_detect_network_and_device(self):
        for extension in ["csv", "txt", "pdf.txt"]:
            path = self.write("artifact." + extension, '198.51.100.7,"US",synthetic-device')
            self.assertEqual(audit.scan(path, self.forbidden), ["country", "device", "ip"])

    def test_failure_reports_categories_without_echoing_private_values(self):
        path = self.write("ballots.csv", 'synthetic-private-voter,198.51.100.7')
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            status = audit.main(["--forbidden", str(self.config), str(path)])
        self.assertEqual(status, 1)
        self.assertIn("FAIL ballots.csv: ip, voter_id", output.getvalue())
        for values in self.forbidden.values():
            for value in values:
                self.assertNotIn(value, output.getvalue())

    def test_missing_artifact_and_unextracted_pdf_fail_closed_without_content(self):
        for path in [self.root / "missing.json", self.write("receipt.pdf", "synthetic-private-voter")]:
            output = io.StringIO()
            with contextlib.redirect_stderr(output):
                status = audit.main(["--forbidden", str(self.config), str(path)])
            self.assertEqual(status, 2)
            self.assertNotIn("synthetic-private-voter", output.getvalue())


if __name__ == "__main__":
    unittest.main()
