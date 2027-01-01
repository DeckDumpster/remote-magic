# Everything between a browser and the service. No Cloudflare Access application: the service
# signs people in itself.

locals {
  hostname = "play.dumpster.cards"
  # Where cloudflared reaches the service on the product host. The service listens on the same
  # file's port.
  origin = "http://127.0.0.1:${trimspace(file("${path.module}/../deploy/port"))}"
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "play" {
  account_id = var.cloudflare_account_id
  name       = "play"
  config_src = "cloudflare"
}

resource "cloudflare_zero_trust_tunnel_cloudflared_config" "play" {
  account_id = var.cloudflare_account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.play.id

  config = {
    ingress = [
      {
        hostname = local.hostname
        service  = local.origin
      },
      { service = "http_status:404" },
    ]
  }
}

resource "cloudflare_dns_record" "play" {
  zone_id = var.cloudflare_zone_id
  name    = local.hostname
  type    = "CNAME"
  content = "${cloudflare_zero_trust_tunnel_cloudflared.play.id}.cfargotunnel.com"
  proxied = true
  ttl     = 1
}

data "cloudflare_zero_trust_tunnel_cloudflared_token" "play" {
  account_id = var.cloudflare_account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.play.id
}

# deckdumpster's group, looked up by name so no id is kept here.
data "pocketid_group" "magic_users" {
  name = "magic-users"
}

resource "pocketid_client" "play" {
  name          = "play"
  callback_urls = ["https://${local.hostname}/auth/callback"]
  # Where dumpster-kit-oidc's sign-out asks Pocket ID to send the browser back.
  logout_callback_urls = ["https://${local.hostname}/signed-out"]
  allowed_user_groups  = [data.pocketid_group.magic_users.id]
  pkce_enabled         = true
}
