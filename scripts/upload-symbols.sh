#!/bin/zsh
# A release's debug files to the private R2 bucket quiet-md-symbols (never the public downloads),
# where services/stats/symbolicate.mjs finds them to resolve crash reports (src/crash.rs).
#
#   scripts/upload-symbols.sh <version> <os>-<arch> <file>...
#     macos-aarch64 / macos-x86_64: the dSYM zip scripts/release.sh leaves (dSYM-quiet-md-…zip) or a quiet_md.dSYM folder
#     windows-x86_64 / windows-aarch64: quiet_md.exe and quiet_md.pdb from target\dist (ARM64: windows.yml's symbols)
#     linux-x86_64:   quiet_md (as built, before the AppImage strips it) and quiet_md.dwp
#     android-aarch64: libquiet_md.so before stripping
# Stored as <version>/<os>-<arch>/<name>; DRY_RUN=1 only prints.
set -eu
[ $# -ge 3 ] || { sed -n 2,11p "$0"; exit 2; }
version=$1 target=$2; shift 2
cd "$(dirname "$0")/../services/stats"
put() { # <file> <name>
  echo "→ quiet-md-symbols/$version/$target/$2 ($(du -h "$1" | cut -f1))"
  [ "${DRY_RUN:-0}" = 1 ] || npx -y wrangler@4 r2 object put "quiet-md-symbols/$version/$target/$2" --remote --file "$1" >/dev/null
}
for f in "$@"; do
  case "$f" in
    *.dSYM|*.dSYM/) tmp=$(mktemp -d); ditto -c -k --norsrc --keepParent "${f%/}" "$tmp/quiet_md.dSYM.zip"; put "$tmp/quiet_md.dSYM.zip" quiet_md.dSYM.zip; rm -rf "$tmp" ;;
    *dSYM*.zip) put "$f" quiet_md.dSYM.zip ;;
    *) put "$f" "${f:t}" ;;
  esac
done
