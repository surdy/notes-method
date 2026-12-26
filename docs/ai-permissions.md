# AI Agent Permissions

The Notesmith AI agent can read your notes, search your vault, run queries, and — when you choose read-write mode — propose edits. When the agent asks to do something, it waits until you allow it, and you can choose exactly how long that approval lasts.

This guide explains the approval flow and how each choice works.

For the chat interface and mode toggle, see [AI Chat](ai-chat.md). For agent-assisted editing in the editor, see [AI Editor](ai-editor.md).

## The basic flow

When the agent program asks for permission (for a write, or for another tool call that it does not make by itself):

1. The agent pauses.
2. A **permission card** appears in the chat pane, describing what the agent wants to do.
3. For file edits, the card includes a **diff preview** showing what will change.
4. You choose one of these responses: **Allow once**, **Allow this session**, **Always allow** (only in read-write mode), or **Deny**.
5. The agent proceeds (or stops) based on your answer.

Until you make a choice, nothing happens. The agent does not time out and retry on its own.

A request belongs to the conversation, mode, and window that it came from. If you switch between read-only and read-write, start or open another conversation, close the window, or load it again, the agent of that session is stopped and its open request is refused.

## Tool-call cards

Alongside permission cards, the chat also shows **tool-call cards** for actions the agent runs. A card looks like:

```
▸  write_note                                    RUNNING…
```

Click the card to expand it and see the arguments the agent passed and, once the call completes, the result. The status label reads **running…**, **done**, or **failed**. Tool-call cards are informational — they show what the agent did, not what it is about to do. Only actions that the agent program asks about pause for your approval.

## The permission card

When the agent proposes a write, a highlighted card appears in the chat pane:

> **The agent wants to run `write_note` (create).**

The card shows the tool name and, when relevant, the operation kind (for example `create`, `update`, or `append`).

### Diff preview

For edits to existing notes, the card includes a diff preview block. The file path is shown at the top. Below it, the current content of the affected area is shown in **red with a `−` prefix**, and the proposed new content is shown in **green with a `+` prefix**. You can scroll the preview if the change is long.

Example (adding a heading to a note):

```diff
General/My Note.md
- This is the first line of the note.
+ # Project Status
+ This is the first line of the note.
```

The diff renders the full old-text block first, then the full new-text block. This is a clear, accessible before/after view — not a line-level patch — so you can quickly judge whether the change looks right.

Nothing is written until you respond to the card.

## Permission choices

These buttons appear on a permission card. **Always allow** is there only in read-write mode:

| Button | Decision | What it means | How long it lasts |
|---|---|---|---|
| **Allow once** | `allow_once` | Approve this single call. | This call only — you will be asked again next time. |
| **Allow this session** | `allow_session` | Approve and suppress further prompts for this tool for the rest of the current chat session. | Until you close Chat or start a new conversation. |
| **Always allow** | `allow_always` | Approve and save the grant so this tool is never re-prompted, even after a restart. | Across all future read-write sessions for this vault, until you revoke it. |
| **Deny** | `deny` | Refuse this call. The agent is told the action was denied and will respond accordingly. | This call only — does not prevent you from allowing it later. |

### Where decisions are remembered

- **Allow once** and **Deny** persist nothing. The next call from the same tool will prompt again.
- **Allow this session** is held in memory for the duration of the current chat session only. Closing Chat or reopening the app clears it.
- **Always allow** writes a persistent grant to the daemon. When you start a new session, these grants are loaded and seeded in automatically, so you do not see a prompt for that tool again in read-write mode. Read-only sessions, and runs without the chat, do not use them. To revoke an Always allow grant, use **Settings → AI → Permissions**.

## Read-only vs read-write

The agent runs in one of two permission scopes set when the session starts:

- **Read-only** (the default): the agent is connected to a read-only MCP endpoint, which has no tools that change notes. This is the safest mode for exploration and Q&A.
- **Read-write**: Notesmith's tools that change notes become available.

The permission flow described in this guide is active in both. The read-only mode limits what Notesmith gives to the agent, but agent programs also have tools of their own, for example to run a command or to edit a file. When the agent program asks about one of these, you see a permission card in the read-only mode too, and it runs if you allow it.

**Reading notes in read-only mode.** GitHub Copilot and Claude Code are told at the start of a read-only session that they may use the tools of this vault without asking, so that you are not asked for each note. This covers only Notesmith's read-only server for the vault, which gets a new name for each session, such as `notesmith-1f0c2a9b7d3e`. It covers no other MCP server, companion memory included. Other agents, agents that you start with a command of your own, and Claude Code while filesystem and terminal access is turned on in the settings, ask as they always do. Use **Allow this session** then.

**Saved grants do not count in read-only mode.** You are asked even about a tool with an **Always allow** grant, and the card does not offer to save one.

**The agent has to ask in read-only mode.** Agent programs have modes of their own in which they act without asking, such as `acceptEdits` and `bypassPermissions` of Claude Code, or `autopilot` and *Allow All* of GitHub Copilot. Notesmith sets none of them, in either mode. In read-only mode it also does this:

- If a saved conversation goes on in such a mode, it is not loaded, and the chat says why. Switch to read-write to go on with it, or start a new conversation. The saved conversation stays as it is.
- If the agent changes to such a mode during the session, Notesmith stops the agent and says why.
- When Claude Code asks "Ready to code?" at the end of its plan, **Allow once** and **Allow this session** both mean that it goes on and asks about each edit. Its other answer, to accept all edits, is not used.
- A message that starts with `/` reaches the agent as text and not as a command of the agent program.
- The variable `COPILOT_ALLOW_ALL` in your environment does not count.

Notesmith looks for this in every message of the agent. It knows these modes by name, for Claude Code, Copilot, Codex, and Gemini. It cannot notice a mode that the agent does not report.

You toggle between modes using the **read/write switch** in the Chat header. The mode is locked in when the session starts; if you toggle it while a session is active the change takes effect at the next session start.

See [AI Chat](ai-chat.md) for details on enabling read-write mode.

## What the agent program does by itself

The agent is a program on your computer that runs with your rights. Notesmith can only answer what the program asks about. What it does without asking depends on the program and on its own settings.

It also runs in the folder of the vault, so it reads files there that are meant for agents: instruction files such as `CLAUDE.md` and `AGENTS.md`, and its own settings. **Rules and hooks in these settings can allow actions beforehand. Notesmith then gets no question to show you or to refuse.** What Notesmith can do about that depends on the program:

- **Claude Code** reads `.claude/settings.json` and `.claude/settings.local.json`. In read-only sessions, headless runs and jobs without write permission included, Notesmith tells it to leave out the settings of the vault (see below). In read-write mode they count. It then also saves grants in them itself when you choose **Allow this session** or **Always allow**, and these stay when the session ends. Delete them from `.claude/settings.local.json` to be asked again. In read-only mode Notesmith never lets it save one. If the agent offers only a permanent permission there, the request is refused and the chat says why.
- **GitHub Copilot** runs hooks and other commands that it finds in the folder, in every mode. It has no option to leave them out, so Notesmith only warns you (see below).
- **Other agents** may have settings in the folder too. Notesmith neither turns these off nor warns about them.

Look at such files when you open a vault that somebody else made or can change.

### Claude Code in a read-only session

Rules that allow something, hooks and `defaultMode` in the two settings files do not count, and neither do the servers in `.mcp.json` and the skills, commands, sub-agents, plugins and rules of the folder. Your own settings outside the vault, in `~/.claude`, still count, also a rule there that allows something.

Two things from the settings files of the vault are still used, because the adapter between Notesmith and Claude Code reads them itself:

- **Rules that forbid (`deny`) still count for one tool**: the one with which the agent reads files through Notesmith when [filesystem access](#filesystem-and-terminal-access) is on. They do not count for the tools of Claude Code itself, so do not rely on them.
- The `model` set there is the one that the chat starts with.

The adapter would also use rules that allow, but only for writing files and running commands through Notesmith. A read-only session has neither.

Claude Code then leaves out `CLAUDE.md` too, so Notesmith reads the text and passes it on:

- `CLAUDE.md`, `.claude/CLAUDE.md` and `CLAUDE.local.md` of the vault folder, and the files that they import with `@path`, up to five steps deep. Paths in code do not count. Notesmith does not read Markdown as exactly as other programs, so it also leaves out a path that could be in code: in a fence in a quote or a list, up to the next line that starts at the margin; near a backtick without its partner, up to the next empty line; in indented lines after an empty line; in HTML comments. After a fence that is indented or closed in an unusual way, it follows no more paths in that file. Put imports on lines of their own at the margin.
- Only text files within the vault, and none in `.notesmith`, `.obsidian` or `.git`. Links that lead out of the vault are not followed, and neither are imports from your home folder.
- No file that has a second name (a hard link), none in a folder that a link named `.notesmith`, `.obsidian` or `.git` beside it or above it leads to, and none where Notesmith cannot check this, for example because a folder cannot be listed. A link to a settings folder from another part of the vault is not noticed.
- At most 64 KiB and 50 files. Files without text count too.
- Not `CLAUDE.md` in the folders below or above the vault folder, and not `.claude/rules/`. The agent can still read those in the vault as ordinary files.

The text is read when the session starts. The agent is told which files are left out because of these rules and limits, except for files outside the vault and in settings folders. If the vault folder does not answer within five seconds, the session starts without the text, and the agent is told that.

This was tested with version 0.16.2 of the adapter `@zed-industries/claude-code-acp`. Another adapter or version that does not know these options goes on as before: the session works, but the settings of the vault count.

### GitHub Copilot and commands in the vault

When a session starts, also after a change of the mode, Notesmith looks for files with commands that Copilot runs by itself, and names them: in the chat panel, on the error output of a headless run, and in the log and the result of a job (`notesmith job list`). It blocks nothing. Some hooks can already run when the session starts, and the chat starts one when you open it.

It looks in these places, which are those of Copilot CLI 1.0.129:

- `.github/hooks/`, with the folders in it. Copilot runs these hooks without asking.
- Hooks in `.github/copilot/settings.json` and `.claude/settings.json`, and in `settings.local.json` beside them, and servers with a command in `.mcp.json` and `.github/mcp.json`. Copilot runs these only if you have marked the folder as trusted in Copilot.

If the vault is in a git repository, Copilot looks for these in the main folder of the repository, and for servers also in the folders between. Notesmith does the same, from the real folder of the vault if you added it through a link.

Notesmith also says when it could not look at everything: with more than 1,000 files and folders in `.github/hooks/`, folders that are more than eight levels deep there, a settings file that is larger than 1 MiB or cannot be read, or a vault folder that does not answer within five seconds. The session starts anyway.

**No warning does not mean that a vault is safe.** Other versions can look in other places, and the instructions in a vault can still ask the agent for something you do not want.

## Filesystem and terminal access

**Allow filesystem & terminal access** in **Settings → AI** is off by default. When it is on, agents can read files of the vault through Notesmith, and in read-write mode also write files and run commands. Not every agent uses this. Some only use tools of their own, which this setting does not switch on or off.

**The agent does not undo your changes.** It gets to replace a file only if it has read all of it in this session, and the file is still the same. Otherwise the write is refused, and the agent is told to read the file again. What it wrote itself counts as read, and it may create new files. Notesmith looks at the file and replaces it in one step, so that no save in Notesmith gets lost in between. Four limits remain:

- Another program that saves the file at that very moment can still be overwritten.
- On Windows, and on network drives that cannot lock folders, that is also true for a save in Notesmith.
- If another process keeps the folder of the file locked for more than two seconds, for example because it hangs, the write goes on without waiting any longer.
- Commands in the terminal, and the agent's own tools, do not go through this check.

Notesmith's own tools for notes have [a check of the same kind](mcp.md#replacing-a-note).

**Settings folders are out of reach for this file access.** The agent can neither read nor write anything in `.notesmith`, `.obsidian` and `.git` through it, wherever in the vault they are, and also not by another spelling or an ordinary link to them. Links to other folders outside the vault are followed. Notesmith does not search the whole vault for unusual links: if a settings folder in a subfolder is itself a link, another link to the same place is not recognized, and neither is every hard link to a file in a settings folder.

**This does not limit commands.** A command in the terminal runs with your rights. It starts in the vault, but it can read and change these folders and everything else that you can. The same goes for the agent's own tools, whether this setting is on or off. Notesmith does not ask before it runs a command or writes a file for the agent; the agent program asks if it is made to. Leave this setting off if the agent should not have that much.

## Walkthrough: adding a heading to a note

Here is a complete example of the approval flow.

**You type in Chat:**

> Add a "## Status" heading at the top of General/Project Alpha.md

**The agent responds** with a plan, then pauses and shows a permission card:

> The agent wants to run **`write_note`** (update).
>
> ```
> General/Project Alpha.md
> - This note covers the current phase of Project Alpha.
> + ## Status
> + This note covers the current phase of Project Alpha.
> ```
>
> [ Allow once ]  [ Allow this session ]  [ Always allow ]  [ Deny ]

**You click Allow once.**

The agent proceeds, the heading is written to disk, and the chat shows the tool-call card flipping from **running…** to **done**. The editor refreshes the note automatically.

Because you chose Allow once, the next edit to any note will prompt again.

## Tips

- **Use Allow this session** when you are in the middle of a focused editing burst — for example, cleaning up headings across several notes in one conversation. You will not be prompted on every individual write, but the grant expires when you close Chat.
- **Use Deny** to stop a specific action you did not intend, without ending the conversation. You can rephrase your request and try again.
- **Use Always allow** only for tools you trust completely for all future work in this vault. A good candidate is a low-risk tool you use repeatedly, like reading or searching.

## Safety summary

- What the agent asks about does not happen until you click an allow button.
- Read-only mode gives the agent no Notesmith tools that change notes. For everything else that it asks about, you see a card.
- A headless run or a job without write permission has nobody to ask, so every request is refused, whatever is granted in the chat. What the agent's own settings allow is not asked (see [above](#what-the-agent-program-does-by-itself)).
- Denying a call does not break the session; the agent can attempt a different approach if you ask.
- Always allow grants are per-vault, not global — granting a tool in one vault does not affect other vaults. They count only in read-write sessions.
