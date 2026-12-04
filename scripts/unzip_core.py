#!/usr/bin/env python3
"""Compatibility entry: fetch a reviewed asset through the common verifier."""
import sys

from release_tools import ROOT, fetch_asset

if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in ("mihomo-windows", "otter-windows"):
        sys.exit("Use: python scripts/unzip_core.py <mihomo-windows|otter-windows>; reviewed SHA256/provenance are mandatory.")
    try:
        fetch_asset(sys.argv[1], ROOT / ".github/upstream-lock.json")
    except (ValueError, KeyError, OSError) as error:
        sys.exit("release gate: " + str(error))
