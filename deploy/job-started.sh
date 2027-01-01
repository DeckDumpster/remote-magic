#!/usr/bin/env bash
# The runner runs this before every job, ahead of its steps (ACTIONS_RUNNER_HOOK_JOB_STARTED).
# Anything but a push to main of this repository fails here, whatever the workflow file says.
if [ "${GITHUB_REPOSITORY-}" = DeckDumpster/remote-magic ] &&
  [ "${GITHUB_EVENT_NAME-}" = push ] &&
  [ "${GITHUB_REF-}" = refs/heads/main ]; then
  exit 0
fi
echo "refused: this runner takes only a push to main of DeckDumpster/remote-magic, not ${GITHUB_EVENT_NAME-} of ${GITHUB_REF-} in ${GITHUB_REPOSITORY-}" >&2
exit 1
