#!/bin/bash
# Builds OpenSkyDrive from this checkout and installs it in /Applications, in place of the
# copy there, then opens it.
#
#   scripts/reinstall.sh            build, install, open
#   scripts/reinstall.sh --test     run the tests first; stop if one fails
#   scripts/reinstall.sh --yes      quit a running copy without asking
#   scripts/reinstall.sh --no-open  install without opening
#
# The build is signed like scripts/bundle.sh signs it (your Developer ID when the keychain
# has one), so the permissions given to the app stay. Settings in
# ~/Library/Application Support/OpenSkyDrive and the API key in the keychain are untouched.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
destination="/Applications"
app_name="OpenSkyDrive.app"
run_tests=false
assume_yes=false
open_after=true

for argument in "$@"; do
    case "$argument" in
        --test) run_tests=true ;;
        --yes) assume_yes=true ;;
        --no-open) open_after=false ;;
        -h | --help)
            sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "reinstall: unknown option $argument (try --help)" >&2
            exit 2
            ;;
    esac
done

cd "$root"
echo "Branch: $(git branch --show-current 2>/dev/null || echo unknown), commit $(git log --oneline -1 2>/dev/null | cut -c1-60)"

if [ "$run_tests" = true ]; then
    echo "Running the tests…"
    cargo test --workspace --quiet
fi

echo "Building…"
scripts/bundle.sh release
built="$root/target/$app_name"
[ -x "$built/Contents/MacOS/openskydrive" ] || { echo "reinstall: the build did not produce $built" >&2; exit 1; }
codesign --verify --strict "$built" || { echo "reinstall: the new build's signature is broken" >&2; exit 1; }

# A running copy is told to stop like Ctrl-C, which ends its session cleanly.
running="$(pgrep -f "$destination/$app_name/Contents/MacOS/openskydrive" || true)"
if [ -n "$running" ]; then
    if [ "$assume_yes" != true ]; then
        read -r -p "OpenSkyDrive is running. Quit it and install the new build? [y/N] " answer
        case "$answer" in
            y | Y | yes | si | sì) ;;
            *) echo "Nothing installed; the build stays in $built."; exit 0 ;;
        esac
    fi
    kill -INT $running 2>/dev/null || true
    for _ in $(seq 1 50); do
        pgrep -f "$destination/$app_name/Contents/MacOS/openskydrive" >/dev/null || break
        sleep 0.1
    done
    if pgrep -f "$destination/$app_name/Contents/MacOS/openskydrive" >/dev/null; then
        echo "reinstall: OpenSkyDrive did not quit; quit it from the menu bar and run this again." >&2
        exit 1
    fi
fi

# Copied next to the old app first, so the old one is replaced only once the new one is
# complete, and comes back if the final move fails.
stage="$(mktemp -d "$destination/.OpenSkyDrive.install.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
ditto "$built" "$stage/$app_name"
if [ -d "$destination/$app_name" ]; then
    mv "$destination/$app_name" "$stage/previous.app"
fi
if ! mv "$stage/$app_name" "$destination/$app_name"; then
    [ -d "$stage/previous.app" ] && mv "$stage/previous.app" "$destination/$app_name"
    echo "reinstall: could not replace $destination/$app_name; the old copy is back." >&2
    exit 1
fi
codesign --verify --strict "$destination/$app_name"
echo "Installed in $destination/$app_name."

if [ "$open_after" = true ]; then
    open "$destination/$app_name"
    echo "Opened. The session log is in ~/Library/Logs/OpenSkyDrive."
fi
