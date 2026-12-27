#!/bin/bash
# Compiles Smooth and packs it for Fedora. The package ends up in target/rpm.
# Needs: sudo dnf install cargo gcc rpm-build pulseaudio-libs-devel libxkbcommon-devel \
#     cmake gcc-c++ extra-cmake-modules kdecoration-devel kf6-kcoreaddons-devel qt6-qtbase-devel
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
# Fast rather than small: the size is only a matter for the download on Windows.
CARGO_PROFILE_RELEASE_OPT_LEVEL=3 cargo build --release --locked -p smooth-shell
cmake -S packaging/fedora/frame -B target/frame -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr >/dev/null
cmake --build target/frame
rm -rf target/screens
mkdir -p target/screens
python3 packaging/fedora/screens/words.py packaging/fedora/screens crates/core/src/lang >target/screens/Words.js
rm -rf target/rpm
mkdir -p target/rpm/build
rpmbuild -bb --quiet \
    --define "_topdir $root/target/rpm/build" --define "_rpmdir $root/target/rpm" --define "_build_id_links none" \
    --define "smooth_version $version" --define "smooth_date $(date -u +%F)" \
    --define "smooth_source $root" --define "smooth_binary $root/target/release/smooth" \
    --define "smooth_words $root/target/screens/Words.js" \
    --define "smooth_frame $root/target/frame/io.github.fursonek.smooth.frame.so" \
    packaging/fedora/smooth-shell.spec
rm -rf target/rpm/build
find target/rpm -name '*.rpm'
