# Release material assembly (not a license grant)

No project copyright owner or third-party license text has been invented here. The release is intentionally blocked until maintainers supply and review these files. Do not distribute this checklist as a replacement for applicable licenses.

- PROJECT-LICENSE.txt: project license text approved by the actual rightsholders. README previously stated MIT; that statement alone does not establish the copyright notice or a complete grant.
- PROJECT-SOURCE.txt: exact OTTO version/commit, source location and build instructions.
- MIHOMO-LICENSE.txt and MIHOMO-SOURCE.txt: applicable upstream license/notice material, exact version and immutable source commit, corresponding source delivery location and build/patch instructions. Check the actual version rather than guessing from a project name.
- OTTER-LICENSE.txt and OTTER-SOURCE.txt: the same records for the exact desktop/JNI source fork and version distributed. macOS currently excludes Otter.

Record qualified review evidence and set each reviewed entry in .github/release-materials.json only after supplying the complete files. Complete platform evidence after examining the actual installer/APK/.app, license resource content, signatures and install/upgrade behavior. A textual gate cannot substitute for that examination.

The directory is mapped to legal/ in Tauri resources. Release assembly must also include it as a sidecar, together with the two release manifests, source commit and output SHA256. For Android, inspect the final APK assets; for macOS inspect Contents/Resources/legal; for Windows inspect the installed legal resource directory. Keep a source-delivery link reachable from the release page.
