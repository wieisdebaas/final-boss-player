# Cast port is chosen in Settings

A Cast device downloads the current file from this computer, so the firewall needs one stable TCP port. A port baked into the repo would put every download on the same number. Settings owns the port: Cast stays off until the user saves one, the daemon rebinds immediately, and Settings shows the matching firewall command. The player does not change the firewall. We previously listened on a fixed port, 17891, and dropped that because a public repo should not share one default.
