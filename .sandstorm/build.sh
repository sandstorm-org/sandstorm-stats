#!/bin/bash
set -euo pipefail
cd /opt/app
export RUSTUP_HOME=/opt/rustup CARGO_HOME=/var/tmp/stats-cargo
export RUSTUP_TOOLCHAIN=stable
export PATH=/opt/cargo/bin:$PATH
# Keep build intermediates on the guest disk, outside the shared source mount.
export CARGO_TARGET_DIR=/var/tmp/sandstorm-stats-target
export CARGO_BUILD_JOBS=1
cargo build --release --locked
sudo install -D "$CARGO_TARGET_DIR/release/sandstorm-stats" /opt/sandstorm-stats/bin/sandstorm-stats
