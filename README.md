# pr2bar

Follow your Bitbucket and GitHub pull requests, and GitLab merge requests, from the panel: what's ready to merge, what's blocked, and why.

<img src="docs/screenshot-linux.png" alt="pr2bar's window on Linux: two groups of pull requests with their status and when each last changed" width="390">

- **Find** the pull requests you open, and see the ones that wait for your review
- **Group** related pull requests by piece of work, even across repos and services
- **See why** a pull request can't be merged: approvals, builds and checks, open tasks, conflicts
- **Set the merge order** between pull requests, also across repos: the second waits until the first is merged
- **Get notified** when a status changes or someone asks for your review
- **Merge** from the panel, with a confirmation
- **See the open issues** assigned to you, from Jira, GitHub and GitLab
- **Continue** the Claude Code session that created a pull request
- **Let your AI assistant update the list** through the built-in MCP server

> **Supported services:** Bitbucket (Cloud and Data Center), GitHub (github.com and Enterprise) and GitLab
> (gitlab.com and self-managed).

## Install

### Linux

Ubuntu 22.04, Debian 12 and Fedora 41, or later. New versions come with your system's updates:

    # Ubuntu, Debian
    sudo wget -P /etc/apt/sources.list.d https://denisl78.github.io/pr2bar/pr2bar.sources
    sudo apt update && sudo apt install pr2bar
    # Fedora
    sudo dnf config-manager addrepo --from-repofile=https://denisl78.github.io/pr2bar/pr2bar.repo
    sudo dnf install pr2bar

Then open pr2bar from the menu. On GNOME outside Ubuntu, the icon needs an extension.

To update, when pr2bar says a new version is available (Settings shows the command for your system, with Copy):

    # Ubuntu, Debian
    sudo apt update && sudo apt install pr2bar
    # Fedora
    sudo dnf upgrade --refresh pr2bar

Installed from a single package instead? Add the repository with the first line of the install above, then update.
pr2bar then offers Restart, to switch to the new version.
[Install on Linux](rust/README.md#1-install-on-linux) has that, Fedora 40, single packages, and building from source.

### macOS

> **Not tried on a Mac yet.** The code passes the compiler's checks for Apple silicon and Intel, but nobody has built or run
> it there. There is no download, so you build it yourself.

Needs macOS 13 or later.

1. Install Apple's command line tools, [Rust](https://rustup.rs) 1.92 or later, and the Tauri CLI:

       xcode-select --install
       curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
       . "$HOME/.cargo/env"
       cargo install tauri-cli --version "^2" --locked

2. Build it from a clone, and put it in Applications:

       cd rust/crates/pr2bar
       cargo build --release --locked
       cargo tauri build --bundles app
       rm -rf /Applications/pr2bar.app
       cp -R ../../target/release/bundle/macos/pr2bar.app /Applications/
       open /Applications/pr2bar.app

   The first build command also makes the app's page, which the second one needs.

The icon is in the menu bar: a left click opens the list, a right click shows the menu. Clicking a notification doesn't
open the pull request on macOS yet. To update, pull the changes and do step 2 again. macOS may then ask once for Keychain
access: choose Always Allow.

To remove it, turn off Open at login in Settings, quit pr2bar and delete `/Applications/pr2bar.app`. Your list and tokens
stay.

### Windows

Not built or tested yet.

## Connect Bitbucket

Open the app, then Settings (the sliders icon).

**Bitbucket Cloud:** create an API token *with scopes* at
https://id.atlassian.com/manage-profile/security/api-tokens, choose Bitbucket, and tick
`read:pullrequest:bitbucket`, `read:repository:bitbucket` and `read:user:bitbucket`. For the Merge and Close buttons,
also tick `write:pullrequest:bitbucket`. Enter your Atlassian email and the token.

The user permission is how pr2bar knows which pull requests are yours. Without it, everything works except finding them
and showing new comments. A token's permissions can't be changed later: if yours doesn't have it, create a new one.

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
  statuses and Contents. For the Merge button, give Contents write access, and for Close, Pull requests write access.
  pr2bar can then tell you that a pull request is blocked, but not always by which check. Some organizations have to
  approve these tokens first.
- **GitHub Enterprise:** paste any pull request link from your server first. Settings then shows a field for that server.

## Connect GitLab

In Settings, click **Connect** next to GitLab, then **Create a token**. GitLab's page opens with the `api` scope ticked,
which the Merge button needs. To only follow merge requests, tick `read_api` instead. Give the token an expiry date.

- **Self-managed GitLab:** paste any merge request link from your server first. Settings then shows a field for that server.
  A GitLab under a path, such as `company.com/gitlab`, isn't supported.
- **Merge trains:** pr2bar doesn't merge in a project that uses them. Add the merge request to the train on GitLab.

## Connect Jira

The Issues tab shows the open Jira issues assigned to you. This works with Jira Cloud, one site at a time. pr2bar only reads
issues and never changes them.

1. Open Settings and click **Connect** next to Jira, or click **Connect Jira** in the Issues tab.
2. Click **Create a token**. On Atlassian's page, choose **Create API token**, not the one *with scopes*: Jira doesn't accept
   those at your site's address. This also means that the token you made for Bitbucket doesn't work here.
3. Fill in the form, then click **Save token**:
   - **Site:** the address you see when Jira is open in your browser, such as `your-company.atlassian.net`. You can also paste
     a link to any issue.
   - **Email:** the one of your Atlassian account.
   - **API token:** the token you just created.

pr2bar tries the token before it keeps it. Atlassian's tokens expire after a year at most. When yours does, create a new one and
click **Change** next to Jira.

Under Issues in Settings you can:

- show only some projects, by their keys, such as `PROJ, OPS`
- choose which statuses to hide, for finished ones that your Jira workflow doesn't count as done
- turn off the notification for newly assigned issues, or the whole tab

If it doesn't connect:

- **"isn't a Jira site":** open Jira in your browser and copy the address before `/browse`.
- **"Jira rejected the email or token":** check that the email is your Atlassian account's, and that the token was made without
  scopes.

## Start an issue in Claude or Copilot

Point at an issue in the Issues tab and click **Start in…**, then pick where: Claude Code in a terminal, Code or Chat in
the Claude desktop app, or Copilot CLI. The menu lists only what is installed. A new session opens with the issue's key,
title and link. Nothing is sent until you press Enter there.

- **Claude** gets the prompt typed in. Claude Code counts as installed once you have sent it a message in a terminal.
- **Copilot CLI** opens in a terminal, with the prompt copied: paste it, read it, then press Enter. Copilot would run a
  prompt given at its start right away, and an issue's title is written by others.
- **The folder:** a GitHub or GitLab issue starts in the folder whose git `origin` is its repository, among the folders
  Claude Code and the Claude desktop app were used in. Otherwise pr2bar asks, offering those folders, the most recent
  first, and remembers the answer for that Jira project or repository. Settings lists these answers. To use another
  folder, pick **Other folder…** in the Start in… menu.
- **The description isn't included.** For Claude to read the rest of a Jira issue, connect Jira to Claude too.

## Use

- Copy one or more links (or a whole message containing them), open the app, press Ctrl+V.
- Pick the group next to the paste field, or choose New group. Drag a pull request to another group.
- Click a pull request to open it. The arrow on the right shows its merge checks, and each build of its newest commit,
  failed ones first: click one to open it on Bitbucket Pipelines, Jenkins, GitHub Actions or GitLab.
- Hover over a ready pull request and click Merge, then confirm. The app checks it again first and stops if
  the pull request changed. Bitbucket uses the repository's default merge strategy. GitHub uses the method you used last
  there, or the repository's default, and the confirmation says which. GitLab uses the project's merge method, and
  squashes if the merge request says so. Branches with a merge queue use the queue.
- To end a pull request without merging it, open its merge checks with the arrow and click **Close pull request**,
  then confirm. On Bitbucket that declines it, and Bitbucket Cloud can't reopen it later.
- When the rules want a branch to be up to date and it is behind, hover over it and click **Update**, then confirm. On GitHub
  this merges the target branch into it. On GitLab it rebases the branch, which rewrites its commits. The checks run again,
  and you get a notification when it's ready to merge. If you have the branch on your computer, pull it before you continue
  working. Bitbucket has no button for this.
- Merged and closed pull requests stay in the list for an hour, then leave it at the next check, in a group or not. To
  keep them for a day or a week, until each one of their group is merged or closed, or until you remove them, change
  **Keep merged and closed ones** in Settings.
- The number on the panel icon is how many are ready to merge.
- A speech bubble shows how many comments you haven't read. Click it to go to the first one. See [Comments](#comments).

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
| Grey question mark | Bitbucket, GitHub or GitLab couldn't say |

### Your pull requests, and the ones to review

- **New ones of yours** are added to the list by themselves. One that you take out isn't added again. To choose yourself, set
  **When it finds one** to **Ask me first** in Settings: new ones then show as one line above the list.
- **To review** lists open pull requests that ask for your review, the longest waiting first. After you ask for changes, one
  moves to "Waiting for the author", and it comes back when your review is asked for again.
- **On GitHub** this covers everything your token can see, including requests to your teams.
- **On GitLab** this covers every project your token can see. Ones you approved or reviewed disappear until you are asked again.
- **On Bitbucket Cloud** your own are found in the workspaces of the repositories in your list. Reviews can only be asked
  for one repository at a time: pr2bar checks the ones in your list, and any you add in Settings.

By default pr2bar finds every open one. To leave out old ones, set a number of days under **How far back** in Settings. It
counts from when a pull request was opened or, for reviews on GitHub, from when you were asked. The ones already in your list
stay.

pr2bar looks every 10 minutes, and when you click Check now. With more than about 50 Bitbucket repositories it looks less
often.

### Comments

When someone comments on a pull request in your list, you get a notification that opens the comment, and a speech bubble with
the number of new ones shows in the list. It goes away when you open the pull request from pr2bar, or choose **Mark as read** in
its details. Replies and comments on the code count too. Your own comments, bots, and comments from before you added the
pull request don't. After it is merged, pr2bar no longer looks. Notifications can be turned off in Settings.

On Bitbucket Cloud the token needs `read:user:bitbucket` for this, so that pr2bar can tell which comments are yours.

### Merge order

Open the details of a pull request with the arrow on the right and pick another one under **Merge after**. Until that one is
merged, the first shows as waiting, has no Merge button and isn't counted as ready. You get a notification when it's its
turn. Bitbucket, GitHub and GitLab don't know about this order, so it doesn't stop anyone from merging on their websites.

## Coding agents

In Settings, click **Set up** next to an agent. pr2bar adds its MCP server and instructions, and for Claude Code the
permissions, and shows which files that changes. It supports Claude Code, Codex, Copilot CLI, Copilot in JetBrains IDEs,
VS Code, Cursor, Gemini CLI, Windsurf and the Claude desktop app. Everything else in those files stays as it is, each
file is copied to `<name>.pr2bar-backup` first, and **Remove** takes out only what pr2bar added.

## MCP server

In Settings, copy the Claude Code command or the JSON config for other tools. It has the right path for your computer, such as:

    claude mcp add --scope user pr2bar -- /usr/bin/pr2bar --mcp                                      # Linux, from the .deb or .rpm
    claude mcp add --scope user pr2bar -- ~/.local/bin/pr2bar --mcp                                  # Linux, from source
    claude mcp add --scope user pr2bar -- /Applications/pr2bar.app/Contents/MacOS/pr2bar --mcp  # macOS

Tools: `list_prs`, `add_prs`, `link_session`, `wait_for`, `remove_prs`, `move_prs`, `rename_group`, `remove_group`, `clear_merged`, `refresh_prs`, `list_comments`.
The server only edits the list. It can't read your tokens or change anything on Bitbucket, GitHub or GitLab.

### Get back to the session behind a pull request

When a coding agent adds a pull request with `add_prs`, pr2bar remembers the session. For Claude Code sessions, Copy
resume command gives you the command that continues the conversation in any terminal.

For pull requests you already track, ask the agent in the right session to link them; it uses `link_session`.

### Claude Code instructions (optional)

[docs/claude-code-instructions.md](docs/claude-code-instructions.md) has ready-made instructions that make Claude Code
add, group and remove pull requests by itself as it works.

## How it works

- The app only reads from Bitbucket, GitHub, GitLab and Jira, except when you confirm a merge or an update of a branch. The
  MCP server can't merge.
- Tokens are in the system keyring (GNOME Keyring or KWallet, the Keychain on macOS). The list is in
  `~/.local/share/pr2bar/prs.json`, or `~/Library/Application Support/pr2bar/prs.json` on macOS, and what pr2bar found is
  next to it in `found.json`.
- Cloud merge checks come from Bitbucket's mergeability endpoint; Data Center ones from the `/merge` endpoint.
- GitHub's status comes from its GraphQL API, in one request per check for most pull requests.
- GitLab's status comes from its `detailed_merge_status`, with the approvals and reviewers in two more requests.
- Merged and declined pull requests are no longer polled. Closed ones on GitHub and GitLab are, because they can be reopened.
- With more than about 6 open pull requests on Bitbucket, or 30 on GitHub, checks slow down a little to stay well inside
  the hourly request limits. If one service's limit is reached, the others carry on.

`rust/crates/pr2bar-core` is the logic and MCP server, `rust/crates/pr2bar-desktop` what the desktop apps share,
`rust/crates/pr2bar` the tray app, and `rust/crates/pr2bar/ui/popover.html` the interface. In `rust`, `cargo test` runs
the tests against a pretend Bitbucket, GitHub and GitLab. More in [rust/README.md](rust/README.md).

## Not affiliated

This is an independent project. It is not affiliated with or endorsed by Atlassian,
GitHub or GitLab. Bitbucket and Jira are trademarks of Atlassian. GitHub is a trademark of GitHub, Inc. GitLab is a trademark of
GitLab Inc.

## License

[MIT](LICENSE)
