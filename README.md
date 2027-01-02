# remote-magic

A virtual table for playing Magic: The Gathering live with friends, two to four at a time, with decks from deckdumpster. The players move the cards and run the rules themselves, as they do in person, and talk on whatever they already use.

- [docs/design.md](docs/design.md): what it is, how it works, what was rejected
- [docs/look-and-feel.md](docs/look-and-feel.md): how the page behaves
- [mockup/](mockup/README.md): the approved mock-up, which the page must match

| Path | Holds |
|---|---|
| `crates/draft` | the rules of drafting |
| `crates/drafts` | drafts on the server: their addresses and files |
| `crates/record` | the saved game's format, shared with commander-lab |
| `mockup/` | the reference for the page; never shipped |

## Run it on one machine

```sh
cargo run --release -p play
```

Then open <http://127.0.0.1:8080>, start a table, and send its link to the other players. Without
sign-in each seat belongs to a browser, so a second player on the same machine needs another browser
or a private window. Reading a deck list needs Scryfall; what it answers is kept in `.runtime/cards`.

`bash gate.sh` runs every check, in the image named in `.spira/testenv.toml`. Outside it,
`PLAY_CHROMIUM=/path/to/chrome cargo run --release -p play --example speed` reports what one tap costs
the page at four seats; the mock-up takes about 16 ms.

## Sign-in

With sign-in, only the members of one group can start or join a table, a seat belongs to the account
(which may take another from each further browser),
and only then may the server listen beyond this machine (`PLAY_ADDR` or `--addr`). The settings are
those of [`dumpster-kit-oidc`](https://github.com/DeckDumpster/dumpster-kit/blob/v0.2.0/crates/dumpster-kit-oidc/src/config.rs),
read from the environment as `PLAY_OIDC_*`, and are described there. The redirect address is the
site's own followed by `/auth/callback`.

With none of them set there is no sign-in. With only some, or a provider that can't be reached, the
server does not start and says why, naming every setting still missing.

`PLAY_DECKDUMPSTER_URL`, such as `https://deckdumpster.example`, is the address of the deckdumpster
whose decks a waiting table lists, read by the player's browser with their own sign-in there. Unset,
the page does not show that part, and a deploy succeeds without it. On the host it is one more line
of `~/.config/play/play.env`.

`PLAY_DRAFTING=off` turns [drafting](docs/drafting.md) off: its addresses are `404`, and the drafts
already saved are left alone. Unset or `on`, it is on; anything else stops the server from starting.

## Hosting

A commit that lands on `main` and passes CI is running at <https://play.dumpster.cards> a few minutes
later: CI builds the release, starts it, and hands it to `play-deploy` (`crates/deploy`) on the
runner on `ubuntu-mini-0`. It runs there as the rootless Quadlet unit `play` of user `ryangantt`,
listening on `127.0.0.1` at the port in `deploy/port` only, with its games on the volume `play-data`
and its tunnel in `cloudflared-play`. A deploy of the same program, units and settings changes
nothing. A version whose `/healthz` does not answer is replaced by the one before, and the run
fails. The games are backed up off the machine ([Backups](#backups-and-the-restore-drill)).

The push does not run the suite again when a passed run of the merged pull request tested exactly
the same tree: its summary names that run (`crates/tested`). In any doubt, and for a run started by
hand, the whole suite runs.

The runner refuses every job that is not a push to `main` of this repository
(`deploy/job-started.sh`), so nothing from a pull request runs on the host.

### Address and sign-in

`infra/` is Terraform for everything between a browser and the service: a Cloudflare tunnel that
takes `play.dumpster.cards` to `127.0.0.1` at the port in `deploy/port` and answers 404 to anything
else, the proxied DNS record, and the Pocket ID client, limited to the group `magic-users`. A change
of port needs an apply as well as a deploy.

To apply it, from a checkout:

1. Have in the environment an AWS session that can assume the Terraform deploy role, a Cloudflare
   API token with Cloudflare Tunnel edit and DNS edit on the dumpster.cards zone, and a Pocket ID
   admin API key:

       export CLOUDFLARE_API_TOKEN=...
       export POCKETID_API_TOKEN=...

2. Plan and apply:

       cd infra
       terraform init -backend-config="bucket=<StateBucketName>" \
         -backend-config="assume_role={role_arn=\"<DeployRoleArn>\"}"
       terraform plan -out=play.tfplan -var cloudflare_account_id=<account id> \
         -var cloudflare_zone_id=<dumpster.cards zone id>
       terraform apply play.tfplan

   Run the same plan again: it must show no changes.

3. From the same `infra` directory, put the tunnel token and the client's id and secret on the
   product host, in 0600 files, without showing them. Other lines in `play.env` stay as they are.

       host=ubuntu-mini-0
       token=$(terraform output -raw tunnel_token) &&
         printf 'TUNNEL_TOKEN=%s\n' "$token" |
         ssh "$host" 'umask 077 && mkdir -p ~/.config/play && cd ~/.config/play &&
           cat > cloudflared.env.new && mv cloudflared.env.new cloudflared.env'
       id=$(terraform output -raw oidc_client_id) &&
         secret=$(terraform output -raw oidc_client_secret) &&
         printf 'PLAY_OIDC_CLIENT_ID=%s\nPLAY_OIDC_CLIENT_SECRET=%s\n' "$id" "$secret" |
         ssh "$host" 'umask 077 && mkdir -p ~/.config/play && cd ~/.config/play && touch play.env &&
           { awk "!/^PLAY_OIDC_CLIENT_(ID|SECRET)=/" play.env && cat; } > play.env.new &&
           mv play.env.new play.env'
       unset token id secret

`bash gate.sh` formats, validates and tests `infra/` and `infra-backups/` with mocked providers.

### The first deploy

After the Terraform steps above, on `ubuntu-mini-0` as `ryangantt`:

1. Add the rest of sign-in's settings to `~/.config/play/play.env`, which stays mode 0600:

   ```
   PLAY_OIDC_ISSUER=https://id.gantt.pub
   PLAY_OIDC_REDIRECT_URL=https://play.dumpster.cards/auth/callback
   PLAY_OIDC_REQUIRED_GROUP=magic-users
   ```

   The first deploy adds `PLAY_OIDC_COOKIE_KEY` and never replaces it. The file then also holds
   `PLAY_OIDC_CLIENT_ID` and `PLAY_OIDC_CLIENT_SECRET`, and `~/.config/play/cloudflared.env` holds
   `TUNNEL_TOKEN`, both from the Terraform steps.
2. Register the runner from a checkout of `main`. The token lasts an hour; get it where `gh` has
   repository admin:
   `gh api -X POST repos/DeckDumpster/remote-magic/actions/runners/registration-token --jq .token`

   ```sh
   PLAY_RUNNER_TOKEN=<token> deploy/runner-setup.sh
   ```
3. In GitHub, run the `deploy` job of the latest CI run on `main` (a job that is still waiting for
   the runner starts by itself).

A deploy that finds a setting missing stops and names it. A changed setting takes effect at the next
deploy: run that job again. `journalctl --user -u play` has the service's log.

### Backups and the restore drill

Every 5 minutes `play-backup.timer` uploads every game and draft file on `play-data` (running games,
who holds their seats, finished records, tables not yet started, drafts; not Scryfall's answers) as one
`play-<UTC>-<random>.tar.gz` to `remote-magic-backups-<account id>`, a private, versioned,
encrypted bucket in the CI account. Nothing is uploaded when no game has changed. The server keeps
running. The host's credential can only `s3:PutObject`. Current copies never expire.

`play-backup-check.timer` looks every minute, and sends one Pushover message (credentials in
`~/.config/pkdump/alerts.env`) when the last good run is over an hour old or none has ever
succeeded, and one when that is over. It runs on the same host, so it says nothing if the host is
down. `journalctl --user -u play-backup -u play-backup-check` has both logs.

**The host's settings files (`~/.config/play/`, `~/.config/pkdump/`) are not in the backup.**
After losing the disk, make them again as above.

#### Applying it

1. Have `remote-magic` added to `TERRAFORM_NAME_PREFIXES` in `DeckDumpster/ephemeral-ci`
   (`infra/lib/terraform-bootstrap-stack.ts`) and `TerraformBootstrap` redeployed, or the deploy
   role refuses the bucket, user and secret.
2. With an AWS session that can assume the Terraform deploy role:

       cd infra-backups
       terraform init -backend-config="bucket=<StateBucketName>" \
         -backend-config="assume_role={role_arn=\"<DeployRoleArn>\"}"
       terraform plan -out=backups.tfplan -var deploy_role_arn=<DeployRoleArn> \
         -var permissions_boundary_arn=<the account's terraform-deploy-boundary policy ARN>
       terraform apply backups.tfplan

3. From the same directory, with an AWS identity that may read the secret, put the credential on
   the host in a 0600 file without showing it (needs `jq` here, and the AWS CLI on the host):

       host=ubuntu-mini-0
       secret=$(aws secretsmanager get-secret-value --region us-west-2 \
           --secret-id "$(terraform output -raw credential_secret)" \
           --query SecretString --output text) &&
         bucket=$(terraform output -raw bucket) &&
         { printf '%s' "$secret" | jq -r 'to_entries[] | "\(.key)=\(.value)"' &&
           printf 'AWS_DEFAULT_REGION=us-west-2\nPLAY_BACKUP_BUCKET=%s\n' "$bucket"; } |
         ssh "$host" 'umask 077 && mkdir -p ~/.config/play && cd ~/.config/play &&
           cat > backup.env.new && mv backup.env.new backup.env'
       unset secret

4. Run the latest `deploy` job again. Until `backup.env` is there a deploy succeeds, says that
   backups are not running, and leaves both timers off.

#### The drill

With your own AWS identity (never the host's credential), from a checkout, fetch the newest copy,
restore it into an empty folder, have the server open it, and compare it with the live games:

```sh
mkdir live
ssh ubuntu-mini-0 'tar -C "$(podman volume inspect play-data --format "{{.Mountpoint}}")" \
  --exclude=./cards --exclude="*.tmp" -cf - .' | tar -C live -xf -
PLAY_BACKUP_BUCKET=<bucket> cargo run -p play-deploy -- drill --newest --into restored --reference live
```

It fails if a game or a draft is missing, differs, or is skipped by the server as damaged. A game
played or started, or a move made in a draft, since the last copy reads as different or missing: run it again when the table is quiet.
Without `--reference` it only checks that the server opens every game and draft. `--archive <file>` restores
a copy you already have. The fetched copy is left beside the folder as `restored.tar.gz`.

#### Restoring for real

Run the drill without `--reference` into a new folder (for an older copy, fetch it with
`aws s3api get-object` and pass `--archive`). Then, with the host set up and deployed and no games
worth keeping on its volume, stop the server and the backup, copy the folder in, and start them:

```sh
ssh ubuntu-mini-0 'systemctl --user stop play-backup.timer play'
tar -C restored -cf - . |
  ssh ubuntu-mini-0 'tar -C "$(podman volume inspect play-data --format "{{.Mountpoint}}")" -xf -'
ssh ubuntu-mini-0 'systemctl --user start play play-backup.timer'
```

Everything is Rust, except the page: plain HTML, CSS and JavaScript modules with no build step.

remote-magic is unofficial Fan Content permitted under the Fan Content Policy. Not approved/endorsed by Wizards. Portions of the materials used are property of Wizards of the Coast. ©Wizards of the Coast LLC.
