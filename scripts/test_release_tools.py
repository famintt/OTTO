#!/usr/bin/env python3
"""Regression tests for release failure paths. No network or production cores."""
import copy
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import zipfile

import release_tools as gate


class ReleaseGateTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="otto-release-tests-")
        self.root = Path(self.temp.name)
        self.addCleanup(self.temp.cleanup)
        (self.root / ".github").mkdir()

    def asset(self, payload=b"reviewed archive"):
        return {"schema_version": 1, "assets": {"test": {
            "url": "https://github.com/MetaCubeX/mihomo/releases/download/v1/test.zip",
            "sha256": hashlib.sha256(payload).hexdigest(),
            "provenance": "independent release owner attestation, reviewed 2026-12-04",
            "format": "zip", "member": "*.exe", "output": "core/mihomo.exe",
        }}}

    def write_lock(self, value):
        path = self.root / ".github/upstream-lock.json"
        path.write_text(json.dumps(value), encoding="utf-8")
        return path

    def response(self, payload):
        response = io.BytesIO(payload)
        response.url = "https://release-assets.githubusercontent.com/approved/test.zip"
        return response

    def test_missing_trust_fails_before_any_network(self):
        lock = self.asset()
        lock["assets"]["test"]["sha256"] = None
        with mock.patch.object(gate, "open_asset") as network:
            with self.assertRaisesRegex(ValueError, "reviewed SHA256"):
                gate.fetch_asset("test", self.write_lock(lock))
            network.assert_not_called()

    def test_checksum_failure_preserves_previous_core(self):
        lock = self.asset(b"approved")
        (self.root / "core").mkdir()
        target = self.root / "core/mihomo.exe"
        target.write_bytes(b"previous verified core")
        with mock.patch.object(gate, "ROOT", self.root), mock.patch.object(gate, "open_asset", return_value=self.response(b"tampered")):
            with self.assertRaisesRegex(ValueError, "SHA256 mismatch"):
                gate.fetch_asset("test", self.write_lock(lock))
        self.assertEqual(target.read_bytes(), b"previous verified core")

    def test_output_outside_core_is_rejected_before_network(self):
        lock = self.asset()
        lock["assets"]["test"]["output"] = "../escape.exe"
        with mock.patch.object(gate, "ROOT", self.root), mock.patch.object(gate, "open_asset") as network:
            with self.assertRaisesRegex(ValueError, "directly inside core"):
                gate.fetch_asset("test", self.write_lock(lock))
            network.assert_not_called()

    def test_verified_zip_stream_cannot_traverse_paths(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as zipped:
            zipped.writestr("../../outside.exe", b"test fixture, never executed")
        payload = archive.getvalue()
        with mock.patch.object(gate, "ROOT", self.root), mock.patch.object(gate, "open_asset", return_value=self.response(payload)):
            gate.fetch_asset("test", self.write_lock(self.asset(payload)))
        self.assertEqual((self.root / "core/mihomo.exe").read_bytes(), b"test fixture, never executed")
        self.assertFalse((self.root / "outside.exe").exists())

    def test_ambiguous_archive_never_replaces_core(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as zipped:
            zipped.writestr("a.exe", b"one")
            zipped.writestr("b.exe", b"two")
        payload = archive.getvalue()
        with mock.patch.object(gate, "ROOT", self.root), mock.patch.object(gate, "open_asset", return_value=self.response(payload)):
            with self.assertRaisesRegex(ValueError, "exactly one"):
                gate.fetch_asset("test", self.write_lock(self.asset(payload)))
        self.assertFalse((self.root / "core/mihomo.exe").exists())

    def test_http_api_and_placeholder_assets_are_rejected(self):
        for url in (
            "http://github.com/a/releases/download/v1/a",
            "https://api.github.com/repos/a/releases",
            "https://github.com/a/releases/download/v1/a?token=x",
            "https://github.com:8443/a/b/releases/download/v1/a",
            "https://user:password@github.com/a/b/releases/download/v1/a",
        ):
            lock = self.asset()
            lock["assets"]["test"]["url"] = url
            with self.assertRaises(ValueError):
                gate.trusted_asset(lock, "test")
        lock = self.asset()
        lock["assets"]["test"]["sha256"] = "0" * 64
        with self.assertRaises(ValueError):
            gate.trusted_asset(lock, "test")

    def test_redirect_is_rejected_before_requesting_api_or_untrusted_hosts(self):
        handler = gate.ReleaseRedirectHandler()
        request = gate.urllib.request.Request(self.asset()["assets"]["test"]["url"])
        for url in ("https://api.github.com/repos/a", "http://github.com/a", "https://localhost/a", "https://github.com:8443/a"):
            with mock.patch.object(gate.urllib.request.HTTPRedirectHandler, "redirect_request") as forward:
                with self.assertRaisesRegex(ValueError, "unreviewed release asset redirect"):
                    handler.redirect_request(request, None, 302, "Found", {}, url)
                forward.assert_not_called()
        signed = "https://release-assets.githubusercontent.com/a?signature=reviewed"
        redirected = handler.redirect_request(request, None, 302, "Found", {}, signed)
        self.assertEqual(redirected.full_url, signed)

    def test_source_requires_reviewed_immutable_commit(self):
        source = {"url": "https://github.com/MetaCubeX/mihomo.git", "ref": "v1", "commit": None, "provenance": None}
        with self.assertRaisesRegex(ValueError, "immutable source commit"):
            gate.trusted_source({"sources": {"mihomo": source}}, "mihomo")
        source.update(commit="1234567890abcdef1234567890abcdef12345678", provenance="reviewed immutable upstream release commit", url="https://github.com/famintt/otter-proxy.git")
        with self.assertRaisesRegex(ValueError, "unreviewed source repository"):
            gate.trusted_source({"sources": {"mihomo": source}}, "mihomo")

    def test_production_config_keeps_ipc_and_rejects_cdp_and_null_csp(self):
        base = gate.read_json(gate.ROOT / "src-tauri/tauri.conf.json")
        self.assertEqual(gate.check_config(base), [])
        for flag in ("--remote-debugging-port=9412", "--disable-features=msSmartScreenProtection", "--disable-web-security"):
            bad = copy.deepcopy(base)
            bad["app"]["windows"][0]["additionalBrowserArgs"] = flag
            self.assertTrue(gate.check_config(bad))
        bad = gate.merge_patch(base, {"app": {"security": {"csp": None}}})
        self.assertTrue(gate.check_config(bad))
        bad = copy.deepcopy(base)
        bad["app"]["security"]["csp"] = bad["app"]["security"]["csp"].replace("http://ipc.localhost", "")
        self.assertTrue(gate.check_config(bad))

    def test_signing_certificate_must_match_single_approved_identity(self):
        fingerprint = hashlib.sha256(b"approved certificate fixture").hexdigest()
        report = self.root / "certificate.txt"
        report.write_text("Signer #1 certificate SHA-256 digest: " + fingerprint + "\n", encoding="utf-8")
        gate.certificate_gate(report, fingerprint.upper())
        with self.assertRaisesRegex(ValueError, "upgrade identity"):
            gate.certificate_gate(report, hashlib.sha256(b"other identity").hexdigest())
        report.write_text(report.read_text() + "Signer #2 certificate SHA-256 digest: " + fingerprint + "\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "upgrade identity"):
            gate.certificate_gate(report, fingerprint)
        with self.assertRaisesRegex(ValueError, "OTTO_ANDROID_CERT_SHA256"):
            gate.certificate_gate(report, None)

    def test_unreviewed_material_and_missing_device_evidence_block_release(self):
        (self.root / ".github/release-materials.json").write_text("{}", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "install/upgrade/package/device evidence"):
            gate.materials_gate("android", self.root)


if __name__ == "__main__":
    unittest.main()
