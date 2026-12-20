# Cast port in Settings

Date: 2026-12-20
Status: approved for planning
Branch context: `cast-google`

## Problem

A Cast device downloads the current file from this computer, so the firewall needs one stable TCP port. A port baked into the repo puts every download on the same number. The player must not change the firewall. The person using the app has to choose the port and run the matching admin command.

## Goal

Settings owns the Cast port. Saving a port makes the daemon listen on that port immediately. Settings shows a copyable firewall command for the saved port. Until a port is saved, Cast stays off and music keeps playing on this computer.

## Non-goals

- The player opening or changing the firewall
- A shared default port in the repo, including 17891
- Picking a free port automatically
- Asking for a port the first time someone opens Cast
- A Settings control for the listen address; the server still listens on every interface

## Settings

Settings gets a Cast section with a port field and a Save action, using the same field and pill already on that page.

| State | Behavior |
| --- | --- |
| No saved port | Cast stays off. Opening Cast says to set a Cast port in Settings. This computer keeps playing. |
| Saved port 1024–65535 | Daemon listens on that port on every interface. Settings shows the firewall command for that port. |
| Invalid port | Save is refused. Settings shows the error on its status line. The previous saved port, or no port, stays in place. |
| Empty field saved | The saved port is cleared. Cast turns off. This computer keeps playing. |
| Saved port already taken | Cast stays off. This computer keeps playing. The player says the Cast port is unavailable. |

The saved port must be an integer from 1024 to 65535. The daemon runs as the user, so ports below 1024 cannot bind.

The port is stored with the other player settings in `settings.json`. The player state snapshot includes the saved port so Settings can show it.

Under the field, Settings shows this command with the saved port filled in:

```sh
sudo ufw allow in proto tcp from 192.168.0.0/16 to any port PORT comment 'final-boss-cast'
```

The command is selectable text. The player does not run it. If the port changes, the command updates. Removing an old firewall rule is left to the user.

## Architecture

1. On daemon start, read the saved Cast port. If none is saved, do not start the Cast file server.
2. On Save, validate the port, write it to settings, stop the current Cast file server if one is running, and bind the new port.
3. If a Cast session is active when the port changes, end that session and continue on this computer.
4. The Cast device is offered `http://<lan-ip>:<saved-port>/...`.
5. If bind fails, Cast stays unavailable until a later successful bind.

## Docs

README and the manual stop naming 17891. They tell the reader to set a Cast port in Settings and run the command shown there. ADR 0002 is replaced: the port is chosen in Settings, not fixed in the repo.

## Testing

- No saved port: Cast file server does not start; local playback continues; Cast reports that a port must be set in Settings.
- Save 1024–65535: settings persist the port; the file server listens on that port.
- Save below 1024, above 65535, or a non-integer: settings stay unchanged and Settings shows the error.
- Save an empty field: the saved port is cleared and Cast turns off.
- Saved port taken: Cast stays off; local playback continues; the unavailable message names the saved port.
- Changing the port rebinds immediately and the offered media URL uses the new port.
