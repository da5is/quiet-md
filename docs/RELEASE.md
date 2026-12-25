# Releasing Quiet

The whole path from a commit on main to a published version, in order. A release is cut only when the maintainer asks for one; an agent prepares it up to a draft and stops there unless told to publish.

Secrets (signing identities, notary and API keys, the minisign key's password, OAuth client secrets) never appear in this file, in the repository or in a log. They live in the maintainer's keychain and are piped into the commands that need them; the maintainer's own values (key ids, machine names, keychain item names) are in their local notes, not here.

**This fork releases Windows packages only** (steps 5, 7 and 8). Its CI no longer builds the macOS, Linux, Android, web or AUR ones; what is said about them below describes upstream's releases.

## 0. What a release contains

| Platform | Package | Built where |
|---|---|---|
| macOS arm64, x86_64 | `quiet-md-<v>-macos-<arch>.dmg` (download) and `.zip` (in-app update only) | the maintainer's Mac, `scripts/release.sh` |
| Windows x64 | `quiet-md-<v>-windows-x64-setup.exe` (Inno Setup, `packaging/windows/quiet-md.iss`) and `-portable.zip` | a Windows machine (cross-compiling stalls on `ring`) |
| Windows ARM64 (when the maintainer includes it) | `quiet-md-<v>-windows-arm64-setup.exe` and `-portable.zip` | CI, by hand: `gh workflow run windows.yml --ref release/<v>` |
| Linux x86_64 | AppImage, its `.zsync`, `.deb` | CI (`gh run download <run> -n linux-x86_64-packages`) |
| Android arm64 | `quiet-md-<v>-android-arm64.apk` (download only, no update manifest) | `packaging/android/apk.sh` |
| Arch Linux | `quiet-md-bin-<v>-1-x86_64.pkg.tar.zst` | CI, `.github/workflows/aur.yml`, after the GitHub release is out |

## 1. Pick the commit and cut the release branch

1. The starting point is a main commit whose **full** CI is green: `gh workflow run ci.yml --ref main` (a push to main runs only the quick job; see AGENTS.md › CI). Fix a red run on main first.
2. Releases come from `release/<v>`, not from main, so the many pushes to main don't knock the release commit out of the way:
   ```sh
   git switch --detach <sha>
   # version, notes, README (below), committed here
   git push origin HEAD:refs/heads/release/<v>      # not scripts/push-main.sh
   ```
   A fix wanted in the release goes in with `git cherry-pick -x`. Every new sha on the branch means every package is built again. The branch stays for `x.y.z.1` hotfixes.

## 2. Version, notes, README

- **Version:** the three `Cargo.toml` (root, `crates/core`, `crates/cli`) together, then `cargo update -w`, and `#define AppVersion` in `packaging/windows/quiet-md.iss`. Android's versionCode is derived from the root `Cargo.toml`.
- **Release notes:** write `dist/notes-<v>.md` with a `## 中文` and a `## English` half. Group points by kind and order them by how much users feel them (new features and the most-asked-for fixes first; a catch-all 其他 / Also last). Under each point put one card line, in each half:
  ```markdown
  - **嵌入文档**：在一篇里显示另一篇，卡片或可编辑的预览
    <!-- card: 在文档里嵌入另一篇文档 -->
  ```
  about 20 characters in Chinese and 38 letters in English with the heading; the update card shows the first six. Then `scripts/release-notes.py <v>` writes `assets/releases/<v>.md` (date and `store::FORMAT` in its front matter); commit it with the version. It refuses notes without card lines. Changes users must know about (a sync or format change, something removed) are stated plainly, with what happens to older versions. See docs/UPDATES.md for how the changelog and card read these files.
- **README:** update "Recent updates" in all seven READMEs (`README.md`, `README.zh-CN.md`, and the five in `docs/readme/`): the new version in detail (from the notes), older entries shortened to one line each. Write English and Chinese yourself; translate the others with the terms in `src/l10n`.

## 3. Checks on the release commit

Run these checks on the release commit.

- `scripts/check.sh --full`: every test and both clippy passes in release, the web build, `FDL_FUZZ_SEEDS=2000 random_edits`, and `this_release_has_notes_in_its_own_format`.
- `gh workflow run ci.yml --ref release/<v>`: every job green (macOS, Windows, Linux, Android, web). Keep the run id; the Linux packages and symbols come from it.
- The Windows installer acceptance (step 5).

**Performance checks are opt-in after 0.2.16.** Only run a release performance check when the maintainer explicitly requests it for that version. Otherwise proceed without starting or waiting for a performance run. Scheduled monitoring on main continues independently.

For a requested full check, use the release commit’s green `perf/nightly` status or run `scripts/perf-nightly.sh --run <release-ci-run-id> --force` in a clean, dedicated checkout. See the [performance gate](performance/gate.md) for the baseline and how to investigate regressions.

The push hook's tier is not enough for a tag.

## 4. macOS

```sh
SIGNING_IDENTITY="Developer ID Application: …" NOTARY_KEY_ID=… NOTARY_ISSUER=… scripts/release.sh
MACOS_TARGET=x86_64-apple-darwin SIGNING_IDENTITY=… NOTARY_KEY_ID=… NOTARY_ISSUER=… scripts/release.sh
```

- Produces `dist-release.*/quiet-md-<v>-macos-<arch>.{dmg,zip}`; the app and the DMG are each notarized (App Store Connect API key). The DMG is for people, the zip only for in-app updates: `latest/update-*.json` always points at a zip.
- The final fat-LTO link of `quiet_md` needs about 11 GB; where a memory governor would kill it, build with `CARGO_PROFILE_DIST_LTO=thin` (0.2.11's Mac packages did).
- Crash symbols: `release.sh` uploads the dSYM to the private symbols bucket (`quiet-md-symbols/<v>/macos-<arch>/`, `SKIP_SYMBOLS=1` skips) and compiles in `QUIET_COMMIT`. Symbols never go to the downloads bucket.

## 5. Windows

- Build on Windows from a `git archive` of the release sha (zip it: Windows' `tar` can't unpack the guides whose names hold a full-width colon; afterwards check the file count against `git ls-files | wc -l`, and touch every file's time so the shared target rebuilds the workspace crates). Set `QUIET_COMMIT=<40-char sha>` and `QUIET_GOOGLE_DESKTOP_SECRET` (piped, never written to disk) before compiling; package with Inno Setup.
- **Installer acceptance:** a clean install, an upgrade over an older version with a library in an older format and pinned pages, the PATH option, launch, sync sign-in reaching Google. GUI steps run through an interactive scheduled task, since an ssh session's programs run in session 0.
- Copy the exe and its `.sha256` back and check them; upload the symbols: `scripts/upload-symbols.sh <v> windows-x86_64 quiet_md.exe quiet_md.pdb`.
- **ARM64:** `gh workflow run windows.yml --ref release/<v>` cross-compiles on an x64 runner, then installs and self-tests the package on Windows on ARM. It needs the `QUIET_GOOGLE_DESKTOP_SECRET` repository secret; the run warns without it, and such a package must not ship. Take `windows-arm64-package` from the run, and `windows-arm64-symbols` for `scripts/upload-symbols.sh <v> windows-aarch64 quiet_md.exe quiet_md.pdb`. Publishing the setup.exe (step 9) writes `latest/update-windows-arm64.json`, which ARM64 copies update from: once one release has ARM64 packages, every later one needs them.
- The packaging script puts the C++ runtime files the programs load beside them (x64: `vcruntime140_1.dll` too) and stops when one is missing.
- The installer is not code-signed yet, so some antivirus products flag it (#822).

## 6. Linux and Android

- Linux: `gh run download <run id> -n linux-x86_64-packages` from step 3's run, and `-n linux-x86_64-symbols` → `scripts/upload-symbols.sh <v> linux-x86_64 quiet_md quiet_md.dwp`.
- Android: `packaging/android/apk.sh` signs with the release keystore (lose it and installed copies can't be upgraded).

## 7. Check every final package

- **Google sign-in secret** (0.2.2 shipped without it): in each final package run `quiet sync login` with a temporary `QUIET_MD_HOME` and send the callback a made-up code. `invalid_grant` is right; `invalid_request` means the secret wasn't compiled in, and the package must not ship. x86 builds store the string in pieces, so search for it piece by piece.
- Every package's `.sha256` matches.

## 8. Draft the GitHub release

```sh
gh release create v<v> --draft --target <full 40-char sha> --title "Quiet <v>" --notes-file <notes>
gh release upload v<v> <file> …        # one at a time when there are many; check each size
```

- A short sha gets a 422.
- Attachments: the eight packages (two DMGs, two zips, the Windows installer and portable zip, the AppImage, the `.deb`), each with its `.sha256` and `.minisig`, `SHA256SUMS` (all of them; ten with Windows ARM64) and `SHA256SUMS.minisig`, and the AppImage's `.zsync` (#741; its name must match the AppImage's). Publishing the release adds the Arch package (step 9).
- Sign with `minisign -S -s <key> -m <file> -x <file>.minisig -t <file name>`; the key's password comes from the keychain.

An agent stops here and reports the draft (notes, attachments, test results, anything blocked) unless the maintainer has said to publish.

## 9. Publish

1. Publish the draft on GitHub.
2. `DRY_RUN=1 scripts/publish-downloads.sh <arm64 dmg> <arm64 zip> <x86_64 dmg> <x86_64 zip> <win exe> [win arm64 exe and zip] <AppImage> [apk]`, then without `DRY_RUN`. It uploads each package to `v<v>/` on download.quiet.md, signs it and writes `latest/update-<platform>.json` last, which is what makes installed copies update.
   - Packages under `v<v>/` are cached as immutable for a year: a published package is never replaced in place. To replace one, upload to a new folder (`v<v>-r1/`) and point `latest/update-*.json` at it. Never delete a published version's folder: rolling back downloads from it.
3. AUR: publishing the release runs `.github/workflows/aur.yml`, which checks the AppImage's sha256 and signature, builds the package in an Arch container and attaches it to the release. `gh run list -w AUR` should be green; rerun with `gh workflow run aur.yml -f version=<v>` (`-f pkgrel=2` for the same version again).
4. Cherry-pick the README and `assets/releases/<v>.md` commits back to main with `scripts/push-main.sh`.
5. `node services/stats/symbolicate.mjs` to symbolicate crashes reported so far.
6. Reply to and close the issues the release fixes.

## Rolling back

Installed copies can go back one release from Settings › Changelog (docs/UPDATES.md). To withdraw a release for everyone, point `latest/update-*.json` back at the previous version's packages; the version's own folder stays.
