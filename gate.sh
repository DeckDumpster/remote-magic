#!/usr/bin/env bash
# The one gate CI and `testenv --suites gate` both run. It asserts nothing itself: every
# assertion lives in a cargo test. `--build-only` compiles and fetches what the gate needs and
# runs no test.
set -euo pipefail
build_only=0
case "${1-}" in
  "") ;;
  --build-only) build_only=1 ;;
  *) echo "usage: bash gate.sh [--build-only]" >&2; exit 2 ;;
esac

CHROME_VERSION="156.0.8078.79"
CHROME_SHA256="7088865f510de22a83226817266274a1a4a57157d78ab429e6315701b19669f7"
TERRAFORM_VERSION="1.13.3"
TERRAFORM_SHA256="71fc43d92ea09907be5d416d2405a6a9c2d1ceaed633f5e175c0af26e8c4b365"

# The browser and its .deb archives are kept under CARGO_HOME, which testenv mounts from the
# host, so a pin is fetched once. It lands in a scratch directory beside its final name and is
# renamed in only after its sha256 checks, so no half-written entry is ever used.
cache="${CARGO_HOME:-$HOME/.cargo}/remote-magic-gate"
chrome="$cache/chrome-$CHROME_SHA256"

# The official Chrome for Testing build, and the libraries its own deb.deps names.
fetch_chrome() {
  mkdir -p "$cache/apt/partial"
  # A fresh VM runs unattended-upgrades; wait for its dpkg lock rather than fail.
  local apt=(apt-get -o DPkg::Lock::Timeout=600 -o Acquire::Retries=3 -o Dir::Cache::Archives="$cache/apt" -qq)
  "${apt[@]}" update >/dev/null
  DEBIAN_FRONTEND=noninteractive "${apt[@]}" install -y --no-install-recommends curl unzip ca-certificates >/dev/null
  if [ ! -d "$chrome" ]; then
    local scratch
    scratch="$(mktemp -d "$cache/.fetch.XXXXXX")"
    curl -fsSL --retry 3 --max-time 600 -o "$scratch/a.zip" \
      "https://storage.googleapis.com/chrome-for-testing-public/${CHROME_VERSION}/linux64/chrome-linux64.zip"
    echo "$CHROME_SHA256  $scratch/a.zip" | sha256sum --check --strict - >/dev/null
    unzip -q "$scratch/a.zip" -d "$scratch/out"
    # Another run may have renamed the same pin in meanwhile; either copy is the checked one.
    mv -T "$scratch/out" "$chrome" 2>/dev/null || true
    rm -rf "$scratch"
  fi
  DEBIAN_FRONTEND=noninteractive "${apt[@]}" satisfy -y --no-install-recommends \
    "$(paste -sd, "$chrome/chrome-linux64/deb.deps")" >/dev/null
}

# Terraform and the providers each root's .terraform.lock.hcl names, cached the same way. Needs the
# curl and unzip fetch_chrome installs.
terraform="$cache/terraform-$TERRAFORM_SHA256"
export TF_PLUGIN_CACHE_DIR="$cache/terraform-plugins"
roots=(infra infra-backups)
fetch_terraform() {
  mkdir -p "$TF_PLUGIN_CACHE_DIR"
  if [ ! -d "$terraform" ]; then
    local scratch
    scratch="$(mktemp -d "$cache/.fetch.XXXXXX")"
    curl -fsSL --retry 3 --max-time 600 -o "$scratch/a.zip" \
      "https://releases.hashicorp.com/terraform/${TERRAFORM_VERSION}/terraform_${TERRAFORM_VERSION}_linux_amd64.zip"
    echo "$TERRAFORM_SHA256  $scratch/a.zip" | sha256sum --check --strict - >/dev/null
    unzip -q "$scratch/a.zip" terraform -d "$scratch/out"
    mv -T "$scratch/out" "$terraform" 2>/dev/null || true
    rm -rf "$scratch"
  fi
  local root
  for root in "${roots[@]}"; do
    "$terraform/terraform" -chdir="$root" init -backend=false -input=false -lockfile=readonly >/dev/null
  done
}

rustup component add rustfmt clippy >/dev/null 2>&1 || true
tests=(cargo test --workspace --all-targets --locked)
if [ "$build_only" = 1 ]; then
  "${tests[@]}" --no-run
  fetch_chrome
  fetch_terraform
  exit 0
fi
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
fetch_chrome
fetch_terraform
for root in "${roots[@]}"; do
  "$terraform/terraform" -chdir="$root" fmt -check -recursive
  "$terraform/terraform" -chdir="$root" validate
  "$terraform/terraform" -chdir="$root" test
done
"${tests[@]}"
# The browser tests.
PLAY_CHROMIUM="$chrome/chrome-linux64/chrome" "${tests[@]}" -- --ignored
