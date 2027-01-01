#!/usr/bin/env bash
# Registers the `play-prod` GitHub Actions runner on the host as a user service. Idempotent.
# usage: PLAY_RUNNER_TOKEN=<token> deploy/runner-setup.sh
#   The token lasts an hour and needs repository admin:
#   gh api -X POST repos/DeckDumpster/remote-magic/actions/runners/registration-token --jq .token
#   It is needed only for the first registration.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
want=$(tr -d '[:space:]' <"$here/prod-host")
[ "$(hostname -s)" = "$want" ] || { echo "runner-setup.sh: run on $want" >&2; exit 2; }
[ "$(id -un)" = ryangantt ] || { echo "runner-setup.sh: run as ryangantt" >&2; exit 2; }

dir=$HOME/actions-runner-play
lib=$HOME/.local/lib/play-runner
unit=$HOME/.config/systemd/user/play-runner.service
mkdir -p "$dir" "$lib" "$(dirname "$unit")"

# The refusal is in place before the runner can take a job.
install -m 755 "$here/job-started.sh" "$lib/job-started.sh"
touch "$dir/.env"
sed -i '/^ACTIONS_RUNNER_HOOK_JOB_STARTED=/d' "$dir/.env"
echo "ACTIONS_RUNNER_HOOK_JOB_STARTED=$lib/job-started.sh" >>"$dir/.env"

if [ ! -x "$dir/run.sh" ]; then
  ver=$(curl -fsSL -o /dev/null -w '%{url_effective}' https://github.com/actions/runner/releases/latest)
  ver=${ver##*/v}
  curl -fsSL "https://github.com/actions/runner/releases/download/v$ver/actions-runner-linux-x64-$ver.tar.gz" | tar -xz -C "$dir"
fi
if [ ! -f "$dir/.runner" ]; then
  token=${PLAY_RUNNER_TOKEN:?set PLAY_RUNNER_TOKEN to a registration token (see the header)}
  (cd "$dir" && ./config.sh --unattended --url https://github.com/DeckDumpster/remote-magic \
    --token "$token" --name play-prod --labels play-prod --work _work --replace)
fi

cat >"$unit" <<UNIT
[Unit]
Description=GitHub Actions runner (play-prod)
After=network-online.target

[Service]
WorkingDirectory=$dir
ExecStart=$dir/run.sh
Restart=always
RestartSec=10
CPUQuota=100%

[Install]
WantedBy=default.target
UNIT
systemctl --user daemon-reload
systemctl --user enable play-runner.service
# A restart, so that a runner already running reads .env.
systemctl --user restart play-runner.service
# Without this the service, the tunnel and the runner stop at logout and do not start at boot.
loginctl enable-linger ryangantt
echo "runner play-prod registered; check: systemctl --user status play-runner"
