# pr2bar in Rust

pr2bar for Linux, and later macOS and Windows. To try it on a Mac, see [macOS](../README.md#macos).

<img src="../docs/screenshot-linux.png" alt="pr2bar's window on Linux, in the Adwaita theme" width="390">

| Crate | What |
| --- | --- |
| `pr2bar-core` | The list on disk, pull request links, coding agent sessions, the MCP server, and the Bitbucket, GitHub and GitLab clients. |
| `pr2bar` | The program: the tray app (Tauri), and with `--mcp` the MCP server. Its page is `crates/pr2bar/ui/popover.html`. |

## 1. Install on Linux

Works on Ubuntu 22.04 and later, Debian 12 and later, and Fedora 40 and later (tested on Ubuntu 24.04 and Fedora 45),
with MATE, Xfce, KDE or GNOME. pr2bar uses GTK 3, which every one of these has, GNOME included.

### From a package

The packages need Ubuntu 24.04, Debian 13 or Fedora 40, or later. Ubuntu 22.04 has a package of its own, from 2.4.3 on. On
Debian 12, build from source.

Download the `.deb` or `.rpm` from [Releases](https://github.com/denisl78/pr2bar/releases), or from the latest
[build](https://github.com/denisl78/pr2bar/actions) (pr2bar-linux), then:

    # Ubuntu, Debian
    sudo apt install ./pr2bar_*_amd64.deb
    # Ubuntu 22.04
    sudo apt install ./pr2bar_*_ubuntu22.04_amd64.deb
    # Fedora
    sudo dnf install ./pr2bar-*.x86_64.rpm

It installs `/usr/bin/pr2bar`, with a menu entry. Open pr2bar from the menu.

### With updates

The same packages, from a repository, so that new versions come with your system's updates. It has the last 5 versions.

    # Fedora 41 and later
    sudo dnf config-manager addrepo --from-repofile=https://denisl78.github.io/pr2bar/pr2bar.repo
    sudo dnf install pr2bar
    # Fedora 40
    sudo curl -fo /etc/yum.repos.d/pr2bar.repo https://denisl78.github.io/pr2bar/pr2bar.repo
    sudo dnf install pr2bar
    # Ubuntu, Debian
    sudo wget -P /etc/apt/sources.list.d https://denisl78.github.io/pr2bar/pr2bar.sources
    sudo apt update && sudo apt install pr2bar
    # Ubuntu 22.04
    sudo wget -P /etc/apt/sources.list.d https://denisl78.github.io/pr2bar/pr2bar-ubuntu22.04.sources
    sudo apt update && sudo apt install pr2bar

Fedora asks whether to trust the key. Its fingerprint is
`D2C1 A9EC 6B77 5E4E 8DE7 CFEB B5D1 8214 718B 40B4`. This also works if you already installed a package. After an update, quit pr2bar
and open it again. To stop getting updates, delete `/etc/yum.repos.d/pr2bar.repo` or
`/etc/apt/sources.list.d/pr2bar.sources` (`pr2bar-ubuntu22.04.sources` on Ubuntu 22.04).

After upgrading Ubuntu 22.04 to a later version, delete `pr2bar-ubuntu22.04.sources` and add the repository for Ubuntu
above. The next update then brings the usual package.

### From source

You need Rust 1.92 or later, and some libraries:

    # Ubuntu, Debian: Ubuntu's own cargo is too old, so get Rust from https://rustup.rs
    sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libdbus-1-dev pkg-config
    # Fedora: its own Rust is recent enough on Fedora 45 (1.100). On older ones, check that `cargo --version` says
    # 1.92 or later, or get Rust from https://rustup.rs
    sudo dnf install rust cargo webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel libxdo-devel

After installing Rust with rustup, open a new terminal or run `. "$HOME/.cargo/env"`. Then, from this folder:

    bash install-linux.sh

It puts `pr2bar` in `~/.local/bin`, adds it to the applications menu, and opens it. Run it again after pulling changes:
it rebuilds and restarts the app. `bash install-linux.sh --remove` takes it out again and keeps your list.

To make the packages yourself: `cargo install tauri-cli --version "^2" --locked`, then in `crates/pr2bar`,
`cargo build --release --locked`, which also makes the app's page, and `cargo tauri build --bundles deb,rpm`. They are in `target/release/bundle`.

### In the panel

The icon is in the panel. A left click opens the list, a right click shows the menu. To start it with your session,
open Settings (the sliders icon at the bottom right) and tick Open at login.

- **MATE, Xfce, KDE:** the icon shows in the notification area.
- **Ubuntu GNOME:** works as is.
- **Fedora and other GNOME:** GNOME has no tray of its own. Install the AppIndicator extension, turn it on, then log
  out and in:

      sudo dnf install gnome-shell-extension-appindicator
      gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com
- **Wayland:** the app runs through XWayland, so its window can open by the panel. Set `GDK_BACKEND` to choose otherwise.

## 2. Connect Bitbucket, GitHub or GitLab

Open the app, then Settings. For the tokens and their permissions, see
[Connect Bitbucket](../README.md#connect-bitbucket), [Connect GitHub](../README.md#connect-github) and
[Connect GitLab](../README.md#connect-gitlab).
pr2bar tries a token before it keeps it, and keeps it in the system keyring (GNOME Keyring or KWallet), never in the
list's folder.

pr2bar then finds your open pull requests and the ones that wait for your review by itself.

## 3. Connect your coding agents

Agents use pr2bar through its MCP server: the same program, started with `--mcp`. Every agent and the app share one
list, so a pull request that an agent adds shows in the panel a second later, and the app checks it right away.

### The quick way: Set up

Open Settings (right click on the icon, Settings…), and under Coding agents click Set up next to an agent. pr2bar
finds Claude Code, the Claude desktop app, Codex, GitHub Copilot, Cursor, Gemini CLI and Windsurf. It adds its MCP
server and, where the agent has them, instructions and permissions. Everything else in those files stays as it is, each
file is copied to `<name>.pr2bar-backup` first, and Remove takes out only what pr2bar added. Restart the agent
afterwards: the Claude desktop app, for one, reads its settings only when it starts.

To do it yourself instead, the program is `/usr/bin/pr2bar` if you installed a package, or `~/.local/bin/pr2bar` if
you built it. `command -v pr2bar` tells you which. The examples below use the
first: change the path if you built it.

### Claude Code

    claude mcp add --scope user pr2bar -- /usr/bin/pr2bar --mcp

Start a new session, then check it with `claude mcp list`: pr2bar should be ✔ Connected. This also covers Claude Code
in Orca and in the Claude desktop app's Code tab.

### Claude desktop app (Chat)

Chat has its own settings file, `~/.config/Claude/claude_desktop_config.json` on Linux. Add pr2bar to `mcpServers`
in it, and keep what is already there:

```json
{
  "mcpServers": {
    "pr2bar": {
      "command": "/usr/bin/pr2bar",
      "args": ["--mcp"]
    }
  }
}
```

If you built pr2bar, write your home folder out in full, as in `/home/YOU/.local/bin/pr2bar`: the app doesn't expand
`~`. Then quit the Claude desktop app completely (from its tray
icon, not just by closing the window) and open it again: it reads this file only when it starts.

To check it, look for pr2bar among the tools in a new chat, or ask "list my pull requests in pr2bar". The first time
it asks before using a tool: choose Allow always. If something is wrong, its log is
`~/.config/Claude/logs/mcp-server-pr2bar.log`.

### Other agents

In Settings, under Coding agents, Copy JSON config gives the `mcpServers` entry with the right path for Cursor,
Gemini CLI, Windsurf and others. For Codex, add this to `~/.codex/config.toml`:

```toml
[mcp_servers.pr2bar]
command = "/usr/bin/pr2bar"
args = ["--mcp"]
```

### Let agents add their pull requests by themselves

Agents add a pull request when you ask them to. To have them do it each time they open one, Copy instructions in
Settings, under Coding agents, and paste the text into the agent's instructions: `~/.claude/CLAUDE.md` for Claude
Code, or a Project's instructions in the Claude desktop app.

### What agents can do

`list_prs`, `add_prs`, `link_session`, `wait_for`, `remove_prs`, `move_prs`, `rename_group`, `remove_group`,
`clear_merged`, `refresh_prs`. The MCP server only edits the list. It can't read your tokens, and it can't merge or
change anything on Bitbucket, GitHub or GitLab.

## Build and test

    cargo test                   # the service tests need python3: they use crates/pr2bar-core/tests/mock_server.py
    cargo build --release        # target/release/pr2bar

## Where things are

| What | Where |
| --- | --- |
| The list | `~/.local/share/pr2bar/prs.json`, or `$PR2BAR_HOME` |
| Found pull requests, preferences, which servers have a token | `found.json`, `preferences.json`, `accounts.json` in the same folder |
| Tokens | the system keyring, under `pr2bar`: GNOME Keyring, or KWallet on KDE |

## Troubleshooting

- **`cargo` says the `resolver` setting `3` is not valid:** that is Ubuntu's old `cargo`. Run `. "$HOME/.cargo/env"`.
- **An agent doesn't see pr2bar:** check the path in its settings with `ls -l /usr/bin/pr2bar`, and that
  `echo '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | /usr/bin/pr2bar --mcp` prints the tools. If you built it, use
  `~/.local/bin/pr2bar` in both.
- **"The pr2bar app isn't running" in an agent's answer:** the list is still saved. Open the app to check statuses.
- **"Bitbucket asked to slow down":** Bitbucket Cloud allows only a few merge-check requests a minute per token. Pull
  requests keep their last status, and are checked again a minute later, the ones that waited longest first.
- **Anything else with Bitbucket, GitHub or GitLab:** `PR2BAR_DEBUG=1 pr2bar` writes each answer's status and rate limit
  headers to stderr, never a token. Quit the app from its menu first.

## Still to port

- Opening sessions in Orca (`orca-ide` on Linux) and T3 Code
- Updates from the app
