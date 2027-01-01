terraform {
  required_version = ">= 1.10"

  required_providers {
    cloudflare = {
      source  = "cloudflare/cloudflare"
      version = "5.28.1"
    }
    pocketid = {
      source  = "Trozz/pocketid"
      version = "2.4.2"
    }
  }

  # Shared state bucket, S3-native locking, deploy role. The bucket and role are per-account,
  # so they come from -backend-config (see README).
  backend "s3" {
    key          = "remote-magic/infra/terraform.tfstate"
    region       = "us-west-2"
    encrypt      = true
    use_lockfile = true
  }
}

# Tokens come from the environment, never from a variable or a file in git.
provider "cloudflare" {
  # CLOUDFLARE_API_TOKEN
}

provider "pocketid" {
  # POCKETID_API_TOKEN
  base_url = "https://id.gantt.pub"
}
