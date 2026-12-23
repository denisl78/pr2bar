# Let your coding agent keep pr2bar up to date

**The easy way:** in pr2bar, open Settings and click **Set up** next to your agent. It does everything below for Claude Code,
Codex, GitHub Copilot, Cursor, Gemini CLI and others, and **Remove** undoes it.

The rest of this page is for doing it by hand.

With these instructions, Claude Code adds the pull requests it creates to pr2bar, removes the ones it
declines, and groups related ones. The app works fine without them.

## 1. Connect the MCP server

In pr2bar, open Settings, click **Copy Claude Code command**, and run it in a terminal. It looks like this:

    claude mcp add --scope user pr2bar -- /usr/bin/pr2bar --mcp         # from the .deb or .rpm
    claude mcp add --scope user pr2bar -- ~/.local/bin/pr2bar --mcp     # from source, on Linux

Check it with `claude mcp list`.

## 2. Add the instructions

Copy this into `~/.claude/CLAUDE.md`, which Claude Code reads in every project. It works for other agents too, in their
own instructions file.

If you added them before version 2.0, replace the line that says which services are supported.

```markdown
## pr2bar

I follow my pull requests in a menu bar app, through the `pr2bar` MCP server.
It supports Bitbucket and GitHub pull requests, and GitLab merge requests. Skip it for other services.
Keep it up to date without asking me.

**When you create a PR:** right after it is created, call `add_prs` with its full link.

**When I ask to link a PR to this session:** call `link_session` with its link. New PRs are linked by themselves.

**When you decline or delete a PR:** call `remove_prs` with its link.
Don't remove merged PRs. The app marks those by itself.

**When one PR must be merged before another** (such as infrastructure before the service that uses it):
call `wait_for`. Set an order only when it matters.

**When you replace a PR with a new one:** add the new one to the same group and remove the old one.

**Grouping:**
- PRs from the same session that belong to the same piece of work go in one group, even across repos.
- A single PR with no related ones: add it without a group.
- When a second related PR appears, call `add_prs` with both links and the group name.
  This moves the already tracked one into the group.
- Before creating a group, call `list_prs` and reuse a group that already covers this work.
- Unrelated work in the same session gets its own group, or none.
- Name groups after the work, in 2 to 5 words, starting with the ticket key if there is one.
  Example: "PROJ-123 Checkout redesign". Never use a repo or branch name alone.

**Limits:**
- Only change PRs and groups related to the current work. Never use `clear_merged`, `remove_group`
  or `rename_group` unless I ask.
- If the tracker isn't available or a call fails, say so in one line and carry on with the task.

After updating it, mention it in a few words, such as "Added to pr2bar under Checkout redesign".
```

## 3. Optional: skip the permission prompts

Merge this into `~/.claude/settings.json`. The bulk and group-changing tools are left out on purpose.

```json
{
  "permissions": {
    "allow": [
      "mcp__pr2bar__list_prs",
      "mcp__pr2bar__add_prs",
      "mcp__pr2bar__link_session",
      "mcp__pr2bar__move_prs",
      "mcp__pr2bar__remove_prs",
      "mcp__pr2bar__wait_for"
    ]
  }
}
```

Start a new Claude Code session afterwards.
