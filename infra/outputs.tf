# All sensitive: the README pipes them to the host without showing them.
output "tunnel_token" {
  description = "cloudflared token for the tunnel; TUNNEL_TOKEN in ~/.config/play/cloudflared.env."
  value       = data.cloudflare_zero_trust_tunnel_cloudflared_token.play.token
  sensitive   = true
}

# The provider's client_id is an unset input; the generated identifier is id.
output "oidc_client_id" {
  description = "PLAY_OIDC_CLIENT_ID in ~/.config/play/play.env."
  value       = pocketid_client.play.id
  sensitive   = true
}

output "oidc_client_secret" {
  description = "PLAY_OIDC_CLIENT_SECRET in ~/.config/play/play.env."
  value       = pocketid_client.play.client_secret
  sensitive   = true
}
