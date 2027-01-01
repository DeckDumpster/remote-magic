# Assertions with mocked providers: no credentials, no network.
mock_provider "cloudflare" {
  mock_data "cloudflare_zero_trust_tunnel_cloudflared_token" {
    defaults = {
      token = "mock-token"
    }
  }
}
mock_provider "pocketid" {
  mock_data "pocketid_group" {
    defaults = {
      id = "magic-users-id"
    }
  }
  mock_resource "pocketid_client" {
    defaults = {
      id            = "mock-client"
      client_secret = "mock-secret"
    }
  }
}

variables {
  cloudflare_account_id = "acct"
  cloudflare_zone_id    = "zone"
}

run "the_hostname_reaches_the_port_and_anything_else_is_404" {
  command = apply

  assert {
    condition = (
      length(cloudflare_zero_trust_tunnel_cloudflared_config.play.config.ingress) == 2 &&
      cloudflare_zero_trust_tunnel_cloudflared_config.play.config.ingress[0].hostname == "play.dumpster.cards" &&
      cloudflare_zero_trust_tunnel_cloudflared_config.play.config.ingress[0].service == "http://127.0.0.1:${trimspace(file("../deploy/port"))}" &&
      cloudflare_zero_trust_tunnel_cloudflared_config.play.config.ingress[1].hostname == null &&
      cloudflare_zero_trust_tunnel_cloudflared_config.play.config.ingress[1].service == "http_status:404"
    )
    error_message = "play.dumpster.cards must go to the port in deploy/port, and anything else to 404"
  }
}

run "the_record_is_a_proxied_cname_to_the_tunnel" {
  command = apply

  assert {
    condition = (
      cloudflare_dns_record.play.name == "play.dumpster.cards" &&
      cloudflare_dns_record.play.type == "CNAME" &&
      cloudflare_dns_record.play.proxied &&
      cloudflare_dns_record.play.content == "${cloudflare_zero_trust_tunnel_cloudflared.play.id}.cfargotunnel.com"
    )
    error_message = "the record must be a proxied CNAME to the tunnel"
  }
}

run "the_client_is_pkce_and_limited_to_magic_users" {
  command = apply

  assert {
    condition = (
      pocketid_client.play.callback_urls == tolist(["https://play.dumpster.cards/auth/callback"]) &&
      pocketid_client.play.logout_callback_urls == tolist(["https://play.dumpster.cards/signed-out"]) &&
      pocketid_client.play.pkce_enabled &&
      data.pocketid_group.magic_users.name == "magic-users" &&
      pocketid_client.play.allowed_user_groups == toset([data.pocketid_group.magic_users.id])
    )
    error_message = "the client must call back here, use PKCE and admit only magic-users"
  }
}

run "the_host_gets_the_token_id_and_secret" {
  command = apply

  assert {
    condition     = output.tunnel_token == "mock-token" && output.oidc_client_id == "mock-client" && output.oidc_client_secret == "mock-secret"
    error_message = "the outputs must be the tunnel's token and the client's id and secret"
  }
}
