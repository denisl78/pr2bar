# Optional: let Claude Code keep PR Tracker up to date

With these instructions, Claude Code adds the pull requests it creates to PR Tracker, removes the ones it
declines, and groups related ones. The app works fine without them.

## 1. Connect the MCP server

In PR Tracker, open Settings, click **Copy Claude Code command**, and run it in Terminal. It looks like this:

    claude mcp add --scope user pr-tracker -- "/Applications/PR Tracker.app/Contents/MacOS/PRTracker" --mcp

Check it with `claude mcp list`.

## 2. Add the instructions

Copy this into `~/.claude/CLAUDE.md`, which Claude Code reads in every project:

```markdown
## PR Tracker

I follow my pull requests in a menu bar app, through the `pr-tracker` MCP server.
It supports Bitbucket pull requests only. Skip it for other services.
Keep it up to date without asking me.

**When you create a PR:** right after it is created, call `add_prs` with its full link.

**When you decline or delete a PR:** call `remove_prs` with its link.
Don't remove merged PRs. The app marks those by itself.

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

After updating it, mention it in a few words, such as "Added to PR Tracker under Checkout redesign".
```

## 3. Optional: skip the permission prompts

Merge this into `~/.claude/settings.json`. The bulk and group-changing tools are left out on purpose.

```json
{
  "permissions": {
    "allow": [
      "mcp__pr-tracker__list_prs",
      "mcp__pr-tracker__add_prs",
      "mcp__pr-tracker__move_prs",
      "mcp__pr-tracker__remove_prs"
    ]
  }
}
```

Start a new Claude Code session afterwards.
