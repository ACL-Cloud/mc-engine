#!/bin/sh
# Builds the Linux binary given to servers: the same commit gives the same file, byte for byte.
# usage: tools/build-release.sh OUTPUT_FOLDER   (needs git, a C compiler, cmake and mold)
set -eu
out=$(mkdir -p "$1" && cd "$1" && pwd)
cd "$(dirname "$0")/.."
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "uncommitted changes" >&2; exit 1; }
commit=$(git rev-parse HEAD)
src=$(pwd)
target=${CARGO_TARGET_DIR:-$src/target}
cargo_home=${CARGO_HOME:-$HOME/.cargo}
sysroot=$(rustc --print sysroot)
# No local path or date in the binary.
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
RUSTFLAGS="-C target-cpu=x86-64-v2 -C link-arg=-fuse-ld=mold --remap-path-prefix=$src=/engine --remap-path-prefix=$target=/target --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$sysroot=/rust"
CFLAGS="-ffile-prefix-map=$src=/engine -ffile-prefix-map=$target=/target -ffile-prefix-map=$cargo_home=/cargo"
CXXFLAGS=$CFLAGS
CARGO_INCREMENTAL=0
# Fat LTO spends over half an hour on one core for the last step.
CARGO_PROFILE_RELEASE_LTO=thin
export SOURCE_DATE_EPOCH RUSTFLAGS CFLAGS CXXFLAGS CARGO_INCREMENTAL CARGO_PROFILE_RELEASE_LTO
cargo build --release --locked --bin pumpkin
cp "$target/release/pumpkin" "$out/mc-engine"
cp LICENSE "$out/LICENSE"
cat > "$out/SOURCE.txt" <<TEXT
This program is a modified version of Pumpkin (https://github.com/Pumpkin-MC/Pumpkin),
under the GNU General Public License version 3 (see LICENSE).
Upstream commit: 07c5eb107981e8d8128d55bffa96ed9d1b480b6d
Commit of this build: $commit
Compiler: $(rustc --version)
TEXT
cd "$out" && sha256sum mc-engine | tee mc-engine.sha256
