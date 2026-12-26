#!/bin/bash
# Compiles Smooth and packs it for Fedora. The package ends up in target/rpm.
# Needs: sudo dnf install cargo gcc rpm-build pulseaudio-libs-devel libxkbcommon-devel
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
cargo build --release --locked -p smooth-shell
rm -rf target/rpm
mkdir -p target/rpm/build
rpmbuild -bb --quiet \
    --define "_topdir $root/target/rpm/build" --define "_rpmdir $root/target/rpm" --define "_build_id_links none" \
    --define "smooth_version $version" --define "smooth_date $(date -u +%F)" \
    --define "smooth_source $root" --define "smooth_binary $root/target/release/smooth" \
    packaging/fedora/smooth-shell.spec
rm -rf target/rpm/build
find target/rpm -name '*.rpm'
