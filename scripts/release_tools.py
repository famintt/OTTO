#!/usr/bin/env python3
"""Offline release gates plus explicit, checksum-verified direct asset downloads.
No GitHub REST/GraphQL/gh clients are used. Nothing executes a downloaded core.
"""
import argparse
import fnmatch
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent
MAX_ARCHIVE = 256 * 1024 * 1024
MAX_BINARY = 512 * 1024 * 1024


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def merge_patch(base, patch):
    if not isinstance(patch, dict):
        return patch
    result = dict(base) if isinstance(base, dict) else {}
    for key, value in patch.items():
        if value is None:
            result.pop(key, None)
        else:
            result[key] = merge_patch(result.get(key), value)
    return result


def check_config(config):
    errors = []
    for window in config.get("app", {}).get("windows", []):
        args = window.get("additionalBrowserArgs", "").lower()
        for forbidden in ("remote-debugging", "disable-features", "disable-web-security", "no-sandbox", "ignore-certificate-errors", "disable-site-isolation"):
            if forbidden in args:
                errors.append("production browser argument forbidden: " + forbidden)
    security = config.get("app", {}).get("security", {})
    csp = security.get("csp")
    if not isinstance(csp, str) or not csp.strip():
        errors.append("production CSP must be a nonempty policy string")
        return errors
    directives = {part.split()[0]: part.split()[1:] for part in csp.split(";") if part.strip()}
    required = {"default-src": "'self'", "script-src": "'self'", "object-src": "'none'", "base-uri": "'self'", "frame-ancestors": "'none'"}
    for key, expected in required.items():
        if directives.get(key) != [expected]:
            errors.append(key + " must be " + expected)
    connect = directives.get("connect-src", [])
    if "ipc:" not in connect or "http://ipc.localhost" not in connect:
        errors.append("CSP must preserve Tauri ipc: and http://ipc.localhost")
    if set(connect) - {"'self'", "ipc:", "http://ipc.localhost", "https://ipc.localhost"}:
        errors.append("production connect-src contains an unreviewed network origin")
    if security.get("dangerousDisableAssetCspModification"):
        errors.append("asset CSP modification must remain enabled")
    return errors


def config_gate(root=ROOT):
    base = read_json(root / "src-tauri/tauri.conf.json")
    for platform in ("windows", "macos", "android"):
        override = root / ("src-tauri/tauri." + platform + ".conf.json")
        config = merge_patch(base, read_json(override)) if override.exists() else base
        errors = check_config(config)
        if errors:
            raise ValueError(platform + ": " + "; ".join(errors))
    print("production configuration: windows/macos/android CSP and browser arguments passed")


def valid_digest(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None and len(set(value)) > 1


def reviewed(value):
    return isinstance(value, str) and value.strip() and not any(word in value.lower() for word in ("todo", "pending", "placeholder", "unreviewed"))


def trusted_asset(lock, key):
    asset = lock["assets"][key]
    if not valid_digest(asset.get("sha256")) or not reviewed(asset.get("provenance")):
        raise ValueError(key + ": missing independently reviewed SHA256/provenance in .github/upstream-lock.json")
    url = urllib.parse.urlsplit(asset["url"])
    if not allowed_asset_location(asset["url"]) or url.hostname != "github.com" or "/releases/download/" not in url.path or url.query or url.fragment:
        raise ValueError(key + ": only direct HTTPS release asset URLs are allowed")
    return asset


def trusted_source(lock, key):
    source = lock["sources"][key]
    commit = source.get("commit")
    if not isinstance(commit, str) or re.fullmatch(r"[0-9a-f]{40}", commit) is None or len(set(commit)) == 1 or not reviewed(source.get("provenance")):
        raise ValueError(key + ": missing reviewed immutable source commit/provenance in .github/upstream-lock.json")
    repositories = {"mihomo": "https://github.com/MetaCubeX/mihomo.git", "otter": "https://github.com/famintt/otter-proxy.git"}
    if source.get("url") != repositories.get(key):
        raise ValueError(key + ": unreviewed source repository")
    return source


def sha256(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_file(path, expected):
    if not valid_digest(expected) or sha256(path) != expected:
        raise ValueError("SHA256 mismatch or missing trusted digest: " + Path(path).name)


def bounded_copy(source, destination, limit):
    total = 0
    while True:
        block = source.read(1024 * 1024)
        if not block:
            return
        total += len(block)
        if total > limit:
            raise ValueError("asset exceeds size budget")
        destination.write(block)


def allowed_asset_location(url):
    parsed = urllib.parse.urlsplit(url)
    return (parsed.scheme == "https" and parsed.hostname in ("github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com")
            and parsed.port in (None, 443) and parsed.username is None and parsed.password is None)


class ReleaseRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, response, code, message, headers, newurl):
        # Check BEFORE urllib sends a redirected request, including any API URL.
        if not allowed_asset_location(newurl):
            raise ValueError("unreviewed release asset redirect")
        return super().redirect_request(request, response, code, message, headers, newurl)


def open_asset(request):
    return urllib.request.build_opener(ReleaseRedirectHandler()).open(request, timeout=60)


def fetch_asset(key, lock_path):
    asset = trusted_asset(read_json(lock_path), key)  # Validate trust before ANY network I/O.
    destination = (ROOT / asset["output"]).resolve()
    if ROOT not in destination.parents or destination.parent != ROOT / "core":
        raise ValueError("asset output must be directly inside core/")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="otto-asset-") as temp:
        archive = Path(temp) / "asset"
        request = urllib.request.Request(asset["url"], headers={"User-Agent": "OTTO-release-verifier"})
        with open_asset(request) as response, archive.open("wb") as out:
            if not allowed_asset_location(response.url):
                raise ValueError("unreviewed release asset redirect")
            bounded_copy(response, out, MAX_ARCHIVE)
        verify_file(archive, asset["sha256"])  # Before extraction, signing or packaging.
        candidate = Path(temp) / "binary"
        if asset["format"] == "zip":
            with zipfile.ZipFile(archive) as zipped:
                matches = [entry for entry in zipped.infolist() if not entry.is_dir() and fnmatch.fnmatch(Path(entry.filename).name, asset["member"])]
                if len(matches) != 1 or matches[0].file_size > MAX_BINARY:
                    raise ValueError("archive must contain exactly one expected binary")
                with zipped.open(matches[0]) as source, candidate.open("wb") as out:
                    bounded_copy(source, out, MAX_BINARY)
        elif asset["format"] == "gzip":
            with gzip.open(archive, "rb") as source, candidate.open("wb") as out:
                bounded_copy(source, out, MAX_BINARY)
        else:
            raise ValueError("unsupported asset archive format")
        with candidate.open("rb") as source, tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as out:
            staged = Path(out.name)
            shutil.copyfileobj(source, out)
        try:
            staged.chmod(0o755)
            os.replace(staged, destination)
        finally:
            staged.unlink(missing_ok=True)
    print("verified and extracted " + key + "; core was not executed")


def certificate_gate(report, expected):
    expected = re.sub(r"[:\s]", "", expected or "").lower()
    if not valid_digest(expected):
        raise ValueError("missing valid OTTO_ANDROID_CERT_SHA256 signing identity")
    matches = re.findall(r"^Signer #\d+ certificate SHA-256 digest:\s*([0-9a-fA-F:]+)\s*$", Path(report).read_text(encoding="utf-8"), re.MULTILINE)
    if len(matches) != 1 or re.sub(r"[:\s]", "", matches[0]).lower() != expected:
        raise ValueError("Android signing certificate does not match the approved upgrade identity")
    print("Android signing certificate matches the approved identity")


def materials_gate(platform, root=ROOT, candidate=False):
    manifest = read_json(root / ".github/release-materials.json")
    errors = []
    for name in ("project", "mihomo") + (() if platform == "macos" else ("otter",)):
        item = manifest.get(name, {})
        if item.get("status") != "reviewed" or not reviewed(item.get("review_evidence")):
            errors.append(name + ": license/source delivery review is pending")
        for field in ("license_file", "source_record"):
            path = (root / item.get(field, "__missing__")).resolve()
            legal_dir = (root / "docs/release-materials").resolve()
            if legal_dir not in path.parents or not path.is_file() or not path.read_text(encoding="utf-8").strip() or "UNREVIEWED TEMPLATE" in path.read_text(encoding="utf-8"):
                errors.append(name + ": incomplete " + field)
    evidence = manifest.get("platform_evidence", {}).get(platform, {})
    if not candidate and (evidence.get("status") != "passed" or not reviewed(evidence.get("record"))):
        errors.append(platform + ": install/upgrade/package/device evidence is pending")
    if errors:
        raise ValueError("; ".join(errors))
    print(platform + (": candidate legal/source review passed; final device evidence remains required" if candidate else ": release license/source/device evidence passed"))


def assemble_candidate(platform, target=None):
    config_gate()
    lock = read_json(ROOT / ".github/upstream-lock.json")
    if platform == "android":
        for key in ("mihomo", "otter"):
            trusted_source(lock, key)
    elif platform == "windows":
        for key in ("mihomo-windows", "otter-windows"):
            trusted_asset(lock, key)
    elif platform == "macos" and target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
        trusted_asset(lock, "mihomo-macos-arm64" if target == "aarch64-apple-darwin" else "mihomo-macos-x64")
    else:
        raise ValueError("assemble requires a supported platform and macOS --target")
    materials_gate(platform, candidate=True)
    if platform == "windows":
        packages = list((ROOT / "src-tauri/target/release/bundle/nsis").glob("*.exe"))
    elif platform == "macos" and target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
        packages = list((ROOT / ("src-tauri/target/" + target + "/release/bundle/dmg")).glob("*.dmg"))
    elif platform == "android":
        packages = [ROOT / "OTTO_arm64.apk"]
    else:
        raise ValueError("assemble requires a supported platform and macOS --target")
    if len(packages) != 1 or not packages[0].is_file() or not packages[0].stat().st_size:
        raise ValueError("expected exactly one nonempty candidate package")
    label = platform + ("-" + target if target else "")
    destination = ROOT / "release-candidate" / label
    destination.parent.mkdir(exist_ok=True)
    if destination.exists():
        raise ValueError("candidate directory exists; inspect/archive it before assembling again")
    commit = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip()
    with tempfile.TemporaryDirectory(prefix=".candidate-", dir=destination.parent) as temporary:
        staged = Path(temporary) / label
        staged.mkdir()
        shutil.copy2(packages[0], staged / packages[0].name)
        shutil.copytree(ROOT / "docs/release-materials", staged / "legal")
        for name in ("upstream-lock.json", "release-materials.json", "release-notes.md"):
            shutil.copy2(ROOT / ".github" / name, staged / name)
        record = {"status": "candidate-not-published", "project_commit": commit, "platform": platform, "target": target,
                  "warning": "Requires final install/upgrade/device/package evidence and legal review before manual publication."}
        (staged / "candidate.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
        entries = [sha256(path) + "  " + path.relative_to(staged).as_posix() for path in sorted(staged.rglob("*")) if path.is_file()]
        (staged / "SHA256SUMS").write_text("\n".join(entries) + "\n", encoding="utf-8")
        os.replace(staged, destination)
    print("local candidate assembled: " + str(destination))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("config", "asset", "sources", "fetch", "materials", "checksum", "certificate", "assemble"))
    parser.add_argument("value", nargs="?")
    parser.add_argument("--lock", type=Path, default=ROOT / ".github/upstream-lock.json")
    parser.add_argument("--expected")
    parser.add_argument("--target")
    parser.add_argument("--candidate", action="store_true", help="legal/source review only; does not authorize publication")
    args = parser.parse_args()
    if args.command == "config":
        config_gate()
    elif args.command == "assemble":
        assemble_candidate(args.value, args.target)
    elif args.command == "certificate":
        certificate_gate(args.value, args.expected or os.environ.get("OTTO_ANDROID_CERT_SHA256"))
    elif args.command == "checksum":
        verify_file(args.value, args.expected)
    elif args.command == "sources":
        lock = read_json(args.lock)
        for key in ("mihomo", "otter"):
            trusted_source(lock, key)
        print(json.dumps(lock["sources"]))
    elif args.command == "asset":
        print(json.dumps(trusted_asset(read_json(args.lock), args.value)))
    elif args.command == "fetch":
        fetch_asset(args.value, args.lock)
    elif args.command == "materials":
        if args.value not in ("windows", "macos", "android"):
            raise ValueError("materials requires windows, macos or android")
        materials_gate(args.value, candidate=args.candidate)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, zipfile.BadZipFile) as error:
        print("release gate: " + str(error), file=sys.stderr)
        sys.exit(1)
