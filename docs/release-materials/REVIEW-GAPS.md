# License and source delivery findings

Recorded on 2026-12-04. This is a factual inventory of delivered evidence and outstanding review.

- OTTO has no supplied root project license. No PROJECT-LICENSE.txt was invented. The current uncommitted working tree also needs an exact final project source archive and package-to-source record.
- Otter 0.2.6 declares MIT in package metadata, but the pinned repository has no project-level LICENSE, COPYING or NOTICE text. No OTTER-LICENSE.txt was invented. The preserved Quinn MIT and Apache texts apply to Quinn and do not establish an Otter copyright grant.
- Mihomo 1.19.34 includes its actual complete GPLv3 license and tracked component notices. The delivered exact tag archive contains build instructions and dependency lock data. It does not vendor all dependency sources. The official executable records vcs.modified=true; upstream CI replaces its CA bundle before compiling, so complete corresponding source and any further build changes need review.
- Publisher SHA-256 metadata was captured independently of downloaded binary bytes. Windows Mihomo and Otter archives passed those checks before extraction. No publisher signature or byte-reproducible build is claimed. macOS digests were recorded without downloading/testing those artifacts. Android build/device work was not performed.
- .github/release-materials.json remains pending with null maintainer approval and platform evidence. A successful local application build does not complete these release conditions.

The exact source ZIPs preserve the original tracked files and upstream notices. Temporary Git checkouts are removed from this legal-materials directory after export. See MIHOMO-SOURCE.txt, OTTER-SOURCE.txt and UPSTREAM-EVIDENCE.json for precise commits, digests and limits.
