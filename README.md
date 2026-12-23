# pr2bar

Follow your Bitbucket and GitHub pull requests from the Mac menu bar: what's ready to merge, what's blocked, and why.

![pr2bar in light and dark mode](docs/screenshot.png)

- **Find** the pull requests you open, and see the ones that wait for your review
- **Group** related pull requests by piece of work, even across repos and services
- **See why** a pull request can't be merged: approvals, builds and checks, open tasks, conflicts
- **Set the merge order** between pull requests, also across repos: the second waits until the first is merged
- **Get notified** when a status changes or someone asks for your review
- **Merge** from the menu bar, with a confirmation
- **Jump back** to the coding session that created a pull request, in [Orca](https://github.com/stablyai/orca) or
  [T3 Code](https://github.com/pingdotgg/t3code)
- **Let your AI assistant update the list** through the built-in MCP server

> **Supported services:** Bitbucket (Cloud and Data Center) and GitHub (github.com and Enterprise).

## Install

Needs macOS 13 or later.

**One line in Terminal** builds the newest version on your Mac. It needs Apple's command line tools
(`xcode-select --install`):

    curl -fsSL https://raw.githubusercontent.com/idanso/pr2bar/master/get.sh | bash

You can [read the script](get.sh) first. The app goes in `~/Applications`, and later versions install with one click from
the app.

**Or download** the `.dmg` from [Releases](https://github.com/idanso/pr2bar/releases) and drag pr2bar to Applications. The
app isn't notarized by Apple yet, so macOS blocks it the first time: try to open it once, then go to System Settings,
Privacy & Security, and click **Open Anyway**.

**From a clone:** `bash install.sh` builds and installs it. `bash install.sh --remove` deletes the app but keeps your list
and tokens.

The first time it opens, a short guide connects Bitbucket or GitHub and your coding agents.

## Connect Bitbucket

Open the app, then Settings (the sliders icon).

**Bitbucket Cloud:** create an API token *with scopes* at
https://id.atlassian.com/manage-profile/security/api-tokens, choose Bitbucket, and tick
`read:pullrequest:bitbucket`, `read:repository:bitbucket` and `read:user:bitbucket`. For the Merge button, also tick
`write:pullrequest:bitbucket`. Enter your Atlassian email and the token.

The user permission is how pr2bar knows which pull requests are yours. Without it, everything works except finding them.
Tokens made before version 1.8 may not have it, and a token's permissions can't be changed later, so create a new one.

**Bitbucket Data Center:** paste any pull request link from your server first. Settings then shows a
field for that server. Use an HTTP access token with read access, or write access to merge.

## Connect GitHub

In Settings, click **Connect** next to GitHub and paste a token. Which kind depends on what you need:

| Token | Good for | Limits |
| --- | --- | --- |
| Classic, `repo` scope | Private repositories, with every check by name | Can read and write every repository you can |
| Classic, `public_repo` scope | Public repositories only | Can write to public repositories |
| Fine-grained | The least access | One account or organization, and GitHub doesn't let it read check runs in private repositories |

pr2bar uses the token only to read pull requests, and to merge when you confirm. Give it an expiry date.

- **Classic:** **Create a token** in Settings opens GitHub's page with `repo` ticked. If your organization uses single
  sign-on, click Configure SSO next to the new token and authorize it.
- **Fine-grained:** create it under
  [Fine-grained tokens](https://github.com/settings/personal-access-tokens/new) with read access to Pull requests, Commit
  statuses and Contents. For the Merge button, give Contents write access. pr2bar can then tell you that a pull request is
  blocked, but not always by which check. Some organizations have to approve these tokens first.
- **GitHub Enterprise:** paste any pull request link from your server first. Settings then shows a field for that server.

## Keychain

Rebuilding the app can make macOS ask once for Keychain access. Choose Always Allow.

## Use

- Copy one or more links (or a whole message containing them), open the app, press ⌘V.
- Pick the group next to the paste field, or choose New group. Drag a pull request to another group.
- Click a pull request to open it. The arrow on the right shows its merge checks.
- Hover over a ready pull request and click Merge, then confirm. The app checks it again first and stops if
  the pull request changed. Bitbucket uses the repository's default merge strategy. GitHub uses the method you used last
  there, or the repository's default, and the confirmation says which. Branches with a merge queue use the queue.
- The number in the menu bar is how many are ready to merge.

| Icon | Meaning |
| --- | --- |
| Blue arrow | Ready to merge |
| Grey ring | Checks running, or in the merge queue |
| Grey clock | Ready, but another pull request has to be merged first |
| Amber bar | Blocked, with the reason |
| Red triangle | Merge conflict |
| Green tick | Merged |
| Dashed ring | Draft |
| Grey cross | Declined or closed |
| Grey question mark | Bitbucket or GitHub couldn't say |

### Your pull requests, and the ones to review

- **New ones of yours** show as one line above the list. Add them all, or choose. In Settings, pr2bar can add them by itself.
- **To review** lists open pull requests that ask for your review, the longest waiting first. After you ask for changes, one
  moves to "Waiting for the author", and it comes back when your review is asked for again.
- **On GitHub** this covers everything your token can see, including requests to your teams.
- **On Bitbucket Cloud** your own are found in the workspaces of the repositories in your list. Reviews can only be asked
  for one repository at a time: pr2bar checks the ones in your list, and any you add in Settings.

pr2bar looks every 10 minutes, and when you click Check now. With more than about 50 Bitbucket repositories it looks less
often.

### Merge order

Open the details of a pull request with the arrow on the right and pick another one under **Merge after**. Until that one is
merged, the first shows as waiting, has no Merge button and isn't counted as ready. You get a notification when it's its
turn. Bitbucket and GitHub don't know about this order, so it doesn't stop anyone from merging on their websites.

## Coding agents

In Settings, click **Set up** next to an agent. pr2bar adds its MCP server and instructions, and for Claude Code the
permissions, and shows which files that changes. It supports Claude Code, Codex, GitHub Copilot, Cursor, Gemini CLI,
Windsurf and the Claude desktop app. Everything else in those files stays as it is, each file is copied to
`<name>.pr2bar-backup` first, and **Remove** takes out only what pr2bar added.

## MCP server

In Settings, copy the Claude Code command or the JSON config for other tools. It has the right path for your Mac, such as:

    claude mcp add --scope user pr2bar -- "/Applications/pr2bar.app/Contents/MacOS/pr2bar" --mcp

Tools: `list_prs`, `add_prs`, `link_session`, `wait_for`, `remove_prs`, `move_prs`, `rename_group`, `remove_group`, `clear_merged`, `refresh_prs`.
The server only edits the list. It can't read your tokens or change anything on Bitbucket or GitHub.

### Open the session behind a pull request

When a coding agent adds a pull request with `add_prs`, pr2bar remembers the session. Hover over the pull request and
click the terminal icon to go back to it.

- **Orca** shows the terminal, or opens its workspace if the terminal is closed.
- **T3 Code** opens the thread.

For Claude Code sessions, Copy resume command gives you the command that continues the conversation in any terminal.

For pull requests you already track, ask the agent in the right session to link them; it uses `link_session`.
In Orca, other agents must pass Orca's variables on to MCP servers. For Codex, add this to `[mcp_servers.pr2bar]`:

    env_vars = ["ORCA_AGENT_PANE", "ORCA_PANE_KEY", "ORCA_WORKTREE_ID", "ORCA_AGENT_SESSION_ID"]

### Claude Code instructions (optional)

[docs/claude-code-instructions.md](docs/claude-code-instructions.md) has ready-made instructions that make Claude Code
add, group and remove pull requests by itself as it works.

## How it works

- The app only reads from Bitbucket and GitHub, except when you confirm a merge. The MCP server can't merge.
- Tokens are in the login Keychain. The list is in `~/Library/Application Support/pr2bar/prs.json`, and what
  pr2bar found is next to it in `found.json`.
- Cloud merge checks come from Bitbucket's mergeability endpoint; Data Center ones from the `/merge` endpoint.
- GitHub's status comes from its GraphQL API, in one request per check for most pull requests.
- Once a day it asks GitHub for the newest version. You can turn that off in Settings.
- Merged and declined pull requests are no longer polled. Closed ones on GitHub are, because they can be reopened.
- With more than about 6 open pull requests on Bitbucket, or 30 on GitHub, checks slow down a little to stay well inside
  the hourly request limits. If one service's limit is reached, the other carries on.

`Sources/Core` is the logic and MCP server, `Sources/App` the macOS part, `Resources/popover.html` the interface.
`Tests/run.sh` runs the tests against a pretend Bitbucket and GitHub.

## Make a disk image

    bash make-dmg.sh

This makes `pr2bar-<version>.dmg` for Apple silicon and, where Apple's tools allow it, Intel Macs. It contains no
tokens, links or settings. Each person adds their own token.

Without an Apple Developer ID, macOS asks each person to approve the app once; the steps are in the disk image.
With one, this avoids the approval:

    SIGN_ID="Developer ID Application: Name (TEAMID)" NOTARY_PROFILE=profile bash make-dmg.sh

## Coming from PR Tracker

pr2bar was called PR Tracker up to version 1.2. It takes over your list and tokens the first time it opens. macOS asks
to use the saved token: choose Always Allow. Then turn on Open at login again in Settings if you use it, delete the old
app, and connect the MCP server again under its new name:

    claude mcp remove --scope user pr-tracker

Then run the command from pr2bar's Settings. If you use the Claude Code instructions, replace `pr-tracker` with `pr2bar`
in `~/.claude/CLAUDE.md` and `~/.claude/settings.json`.

## Not affiliated

This is an independent project. It is not affiliated with or endorsed by Atlassian or
GitHub. Bitbucket is a trademark of Atlassian. GitHub is a trademark of GitHub, Inc.

## License

[MIT](LICENSE)
