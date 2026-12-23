packer {
  required_plugins {
    null = {
      version = "= 1.1.1"
      source  = "github.com/hashicorp/null"
    }
  }
}

# Customize a verified cloud disk offline. No SSH listener or build account.
source "null" "session" {
  communicator = "none"
}

build {
  sources = ["source.null.session"]
  provisioner "shell-local" {
    command = "bash build.sh"
  }
}
