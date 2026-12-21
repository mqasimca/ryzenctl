#!/usr/bin/env bash
# Run from the repository root. Only stage files explicitly listed below.
set -euo pipefail

if [[ $(uname -sm) != "Linux x86_64" ]]; then
    echo "The release archive requires an x86-64 Linux host" >&2
    exit 1
fi

export CARGO_TARGET_DIR="$PWD/target"
dist="$CARGO_TARGET_DIR/dist"
archive=ryzenctl-linux-x86_64.tar.gz
mkdir -p "$dist"
stage=$(mktemp -d "$dist/stage.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT

cargo build --release --locked --bin ryzenctl
install -s -m 755 target/release/ryzenctl "$stage/ryzenctl"
install -m 644 README.md LICENSE "$stage/"
cargo run --locked --example manpages -- "$stage/man/man1"
mkdir "$stage/completions"
for shell in bash zsh fish elvish powershell; do
    case "$shell" in
        zsh) file=_ryzenctl ;;
        powershell) file=ryzenctl.ps1 ;;
        elvish) file=ryzenctl.elv ;;
        *) file=ryzenctl.$shell ;;
    esac
    "$stage/ryzenctl" completions "$shell" > "$stage/completions/$file"
    test -s "$stage/completions/$file"
done

tar --owner=0 --group=0 -czf "$dist/$archive" -C "$stage" ryzenctl README.md LICENSE man completions
cd "$dist"
sha256sum "$archive" > checksums.txt
sha256sum -c checksums.txt
mkdir "$stage/check"
tar -xzf "$archive" -C "$stage/check"
cd "$stage/check"
./ryzenctl --version
./ryzenctl profile list
bash -n completions/ryzenctl.bash
test -s man/man1/ryzenctl.1
test -s man/man1/ryzenctl-bios-diff.1
test -s man/man1/ryzenctl-profile-validate.1
