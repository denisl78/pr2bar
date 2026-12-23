# pr2bar in Rust

The cross-platform port of pr2bar, for macOS, Linux and Windows. It shares its list with the Swift app: same `prs.json`,
same locks, so both can run at once while the port is under way.

| Crate | What |
| --- | --- |
| `pr2bar-core` | The list on disk, pull request links, coding agent sessions, the MCP server. Bitbucket and GitHub clients to come. |
| `pr2bar` | The program. `pr2bar --mcp` is the MCP server. The tray app (Tauri) comes later. |

## Build and test

    cargo test
    cargo build --release        # target/release/pr2bar

## Use the MCP server

    claude mcp add --scope user pr2bar -- "$PWD/target/release/pr2bar" --mcp

The list is in `~/.local/share/pr2bar` on Linux, `~/Library/Application Support/pr2bar` on macOS, or `$PR2BAR_HOME`.
Statuses are filled in by the app, so until the clients are ported they stay "not checked yet" on Linux.

## Still to port

- Bitbucket and GitHub clients, status mapping, refresh, discovery (`client.rs` lists the Swift files)
- Agent setup, with each agent's config path per system (Claude desktop: `~/.config/Claude` on Linux)
- Opening sessions in Orca (`orca-ide` on Linux) and T3 Code
- The tray app, tokens in the system keychain, notifications, launch at login, updates
