#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

apply_backdrop_patch() {
    if [ ! -f "$1/.spotifly-backdrop-blur" ]; then
        git apply --directory="$1" scripts/gpui-backdrop-blur.patch
        touch "$1/.spotifly-backdrop-blur"
    fi
}

if [ -f vendor/gpui/Cargo.toml ]; then
    apply_backdrop_patch vendor/gpui
    exit 0
fi

if [ -e vendor/gpui ] || [ -L vendor/gpui ]; then
    echo "vendor/gpui exists without a Cargo.toml; move it aside and retry." >&2
    exit 1
fi

mkdir -p vendor
temp_dir=$(mktemp -d vendor/.gpui-setup.XXXXXX)
trap 'rm -rf "$temp_dir"' EXIT
trap 'exit 1' HUP INT TERM

curl --fail --silent --show-error --location \
    https://static.crates.io/crates/gpui/gpui-0.2.2.crate \
    --output "$temp_dir/gpui.crate"
(
    cd "$temp_dir"
    checksum='979b45cfa6ec723b6f42330915a1b3769b930d02b2d505f9697f8ca602bee707  gpui.crate'
    if command -v sha256sum >/dev/null 2>&1; then
        printf '%s\n' "$checksum" | sha256sum -c -
    else
        printf '%s\n' "$checksum" | shasum -a 256 -c -
    fi
    tar -xzf gpui.crate
    mv gpui-0.2.2 gpui
)
git apply --directory="$temp_dir/gpui" scripts/gpui-0.2.2.patch
apply_backdrop_patch "$temp_dir/gpui"
mv "$temp_dir/gpui" vendor/
