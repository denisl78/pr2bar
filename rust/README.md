# pr2bar in Rust

The cross-platform port of pr2bar, for Linux now, and later macOS and Windows. It shares its list with the Swift app:
same `prs.json`, same locks, so both can run at once.

| Crate | What |
| --- | --- |
| `pr2bar-core` | The list on disk, pull request links, coding agent sessions, the MCP server, and the Bitbucket and GitHub clients. |
| `pr2bar` | The program: the tray app (Tauri), and with `--mcp` the MCP server. Its page is `Resources/popover.html`, shared with the macOS app. |

## 1. Install on Linux

You need Rust 1.89 or later. Ubuntu's own `cargo` is too old, so install it from https://rustup.rs, then open a new
terminal or run `. "$HOME/.cargo/env"`.

You also need some libraries:

    # Ubuntu, Debian
    sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev pkg-config
    # Fedora
    sudo dnf install webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel libxdo-devel

Then, from this folder:

    bash install-linux.sh

It puts `pr2bar` in `~/.local/bin`, adds it to the applications menu, and opens it. Run it again after pulling changes:
it rebuilds and restarts the app. `bash install-linux.sh --remove` takes it out again and keeps your list.

The icon is in the panel. A left click opens the list, a right click shows the menu. To start it with your session,
open Settings (the sliders icon at the bottom right) and tick Open at login.

- **MATE, Xfce, KDE:** the icon shows in the notification area.
- **Ubuntu GNOME:** works as is.
- **Fedora and other GNOME:** GNOME has no tray of its own. Install the AppIndicator extension, then log out and in:
  `sudo dnf install gnome-shell-extension-appindicator`
- **Wayland:** the app runs through XWayland, so its window can open by the panel. Set `GDK_BACKEND` to choose otherwise.

## 2. Connect Bitbucket or GitHub

Open the app, then Settings. The tokens and their permissions are the same as for the macOS app: see
[Connect Bitbucket](../README.md#connect-bitbucket) and [Connect GitHub](../README.md#connect-github).
pr2bar tries a token before it keeps it, and keeps it in the system keyring (GNOME Keyring or KWallet), never in the
list's folder.

pr2bar then finds your open pull requests and the ones that wait for your review by itself.

## 3. Connect your coding agents

Agents use pr2bar through its MCP server: the same program, started with `--mcp`. Every agent and the app share one
list, so a pull request that an agent adds shows in the panel a second later, and the app checks it right away.

### Claude Code

    claude mcp add --scope user pr2bar -- ~/.local/bin/pr2bar --mcp

Start a new session, then check it with `claude mcp list`: pr2bar should be ✔ Connected. This also covers Claude Code
in Orca and in the Claude desktop app's Code tab.

### Claude desktop app (Chat)

Chat has its own settings file, `~/.config/Claude/claude_desktop_config.json` on Linux. Add pr2bar to `mcpServers`
in it, and keep what is already there:

```json
{
  "mcpServers": {
    "pr2bar": {
      "command": "/home/YOU/.local/bin/pr2bar",
      "args": ["--mcp"]
    }
  }
}
```

Use your own home folder: the app doesn't expand `~`. Then quit the Claude desktop app completely (from its tray
icon, not just by closing the window) and open it again: it reads this file only when it starts.

To check it, look for pr2bar among the tools in a new chat, or ask "list my pull requests in pr2bar". The first time
it asks before using a tool: choose Allow always. If something is wrong, its log is
`~/.config/Claude/logs/mcp-server-pr2bar.log`.

### Other agents

In Settings, under Coding agents, Copy JSON config gives the `mcpServers` entry with the right path for Cursor,
Gemini CLI, Windsurf and others. For Codex, add this to `~/.codex/config.toml`:

```toml
[mcp_servers.pr2bar]
command = "/home/YOU/.local/bin/pr2bar"
args = ["--mcp"]
```

### Let agents add their pull requests by themselves

Agents add a pull request when you ask them to. To have them do it each time they open one, Copy instructions in
Settings, under Coding agents, and paste the text into the agent's instructions: `~/.claude/CLAUDE.md` for Claude
Code, or a Project's instructions in the Claude desktop app.

### What agents can do

`list_prs`, `add_prs`, `link_session`, `wait_for`, `remove_prs`, `move_prs`, `rename_group`, `remove_group`,
`clear_merged`, `refresh_prs`. The MCP server only edits the list. It can't read your tokens, and it can't merge or
change anything on Bitbucket or GitHub.

## Build and test

    cargo test                   # the service tests need python3: they use ../Tests/mock_server.py
    cargo build --release        # target/release/pr2bar

## Where things are

| What | Where |
| --- | --- |
| The list | `~/.local/share/pr2bar/prs.json`, or `$PR2BAR_HOME` |
| Found pull requests, preferences, which servers have a token | `found.json`, `preferences.json`, `accounts.json` in the same folder |
| Tokens | the system keyring, under `pr2bar` |

## Troubleshooting

- **`cargo` says the `resolver` setting `3` is not valid:** that is Ubuntu's old `cargo`. Run `. "$HOME/.cargo/env"`.
- **An agent doesn't see pr2bar:** check the path in its settings with `ls -l ~/.local/bin/pr2bar`, and that
  `echo '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | ~/.local/bin/pr2bar --mcp` prints the tools.
- **"The pr2bar app isn't running" in an agent's answer:** the list is still saved. Open the app to check statuses.
- **"Bitbucket asked to slow down":** Bitbucket Cloud allows only a few merge-check requests a minute per token. Pull
  requests keep their last status, and are checked again a minute later, the ones that waited longest first.
- **Anything else with Bitbucket or GitHub:** `PR2BAR_DEBUG=1 pr2bar` writes each answer's status and rate limit
  headers to stderr, never a token. Quit the app from its menu first.

## Still to port

- Setting up agents from Settings, as on macOS
- Opening sessions in Orca (`orca-ide` on Linux) and T3 Code
- Updates from the app
