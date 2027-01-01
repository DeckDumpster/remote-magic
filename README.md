# remote-magic

A virtual table for playing Magic: The Gathering live with friends, two to four at a time, with decks from deckdumpster. The players move the cards and run the rules themselves, as they do in person, and talk on whatever they already use.

- [docs/design.md](docs/design.md): what it is, how it works, what was rejected
- [docs/look-and-feel.md](docs/look-and-feel.md): how the page behaves
- [mockup/](mockup/README.md): the approved mock-up, which the page must match

| Path | Holds |
|---|---|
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

With sign-in, only the members of one group can start or join a table, a seat belongs to the account,
and only then may the server listen beyond this machine (`PLAY_ADDR` or `--addr`). The settings are
those of [`dumpster-kit-oidc`](https://github.com/DeckDumpster/dumpster-kit/blob/v0.2.0/crates/dumpster-kit-oidc/src/config.rs),
read from the environment as `PLAY_OIDC_*`, and are described there. The redirect address is the
site's own followed by `/auth/callback`.

With none of them set there is no sign-in. With only some, or a provider that can't be reached, the
server does not start and says why, naming every setting still missing.

## Hosting

A commit that lands on `main` and passes CI is running at <https://play.dumpster.cards> a few minutes
later: CI builds the release, starts it, and hands it to `play-deploy` (`crates/deploy`) on the
runner on `ubuntu-mini-0`. It runs there as the rootless Quadlet unit `play` of user `ryangantt`,
listening on `127.0.0.1` at the port in `deploy/port` only, with its games on the volume `play-data`
and its tunnel in `cloudflared-play`. A deploy of the same program, units and settings changes
nothing. A version whose `/healthz` does not answer is replaced by the one before, and the run
fails. No backups yet.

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

`bash gate.sh` formats, validates and tests `infra/` with mocked providers.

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

Everything is Rust, except the page: plain HTML, CSS and JavaScript modules with no build step.

Magic: The Gathering is property of Wizards of the Coast. This is an unofficial fan project, and card pictures load from Scryfall.
