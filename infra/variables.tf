variable "cloudflare_account_id" {
  type = string
}

variable "cloudflare_zone_id" {
  type        = string
  description = "Zone id of dumpster.cards. The zone is shared: only play.dumpster.cards's record is managed here."
}
