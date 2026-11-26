#!/bin/bash
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends build-essential ca-certificates curl
# Install current stable Rust in the guest, never on the host.
export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/stats-rustup.sh
sh /tmp/stats-rustup.sh -y --profile minimal --default-toolchain stable --no-modify-path
/opt/cargo/bin/rustup default stable
/opt/cargo/bin/rustup update stable
# Builds run as the VM user, while provisioning runs as root.
chmod -R a+rX /opt/rustup /opt/cargo
