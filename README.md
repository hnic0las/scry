<p align="center">
  <img src=".github/scry-icon.png" width="128" height="128" alt="Scry app icon">
</p>

<h1 align="center">Scry</h1>

<p align="center">
  <strong>See through your merge conflicts.</strong><br>
  A local-first merge and diff tool for git: a native macOS app and the <code>git scry</code> command.
</p>

Scry (`git-scry`) is a local-first tool, integrated with git, for merging and reviewing changes. It resolves conflicts through `git mergetool`, opens the whole operation in a native app, checks each choice by parsing the file, and works with your Claude Code: your agent resolves, explains and proposes resolutions through Scry's plugin, you review in Scry. It also reads a change before you commit it: the files that differ, each one whole, with its history, its blame and Explain on the lines you select. And it reviews a branch or a GitHub pull request: commit by commit, with private comments, findings from your Claude Code session, GitHub's threads, and a review posted only when you say so.

Status: version 0.4.0 adds the review of branches and GitHub pull requests (private comments, Review with Claude, GitHub's threads, posting a review) to the merge tool and diff viewer (the macOS app and the `git-scry` CLI) and the Claude Code plugin. See the [Roadmap](#roadmap) for what comes next.

![The merge editor in use: theirs for the first conflict, then both sides for the second, which Scry marks "Does not parse", then ours, which parses: 2 of 2 conflicts resolved](.github/screenshots/merge-editor.gif)

| Scry | |
|---|---|
| [Merges conflict by conflict](#conflict-by-conflict) | Ours, theirs, both or your own text, one key each, every choice checked by parsing in 19 languages |
| [Merges the files git gets wrong](#files-a-text-merge-gets-wrong) | Xcode projects, String Catalogs, `Package.resolved`, Jupyter notebooks, lockfiles of 18 package managers |
| [Drives the whole operation](#the-whole-operation-at-a-glance) | Merge, rebase, cherry-pick or revert: its overview, the rebase plan as a graph, Continue, Skip, Abort |
| [Reads a change](#reading-a-change) | Each file whole, live, with its history, blame and Explain on the lines you select |
| [Reviews a branch or a pull request](#reviewing-a-branch-or-a-pull-request) | Commit by commit, private comments, GitHub's threads, a review posted when you say so |
| [Works with Claude Code](#with-claude-code) | Resolve, Explain, Suggest, Review with Claude and Ask Claude, through your own session |

**Contents:** [Install](#install) · [Use](#use) · [Settings](#settings) · [Features](#features) · [Roadmap](#roadmap) · [License](#license) · [Contributing](CONTRIBUTING.md)

## Install

With [Homebrew](https://brew.sh), one line installs the app and the `git scry` command:

```sh
brew install hnic0las/scry/scry
```

Then go to step 3. Without Homebrew:

1. **The app.** Download Scry from the [releases](https://github.com/hnic0las/scry/releases/latest) and move it to the Applications folder, or build it from this repository (`scripts/install-app.sh`, see [macOS app](CONTRIBUTING.md#macos-app)). It needs macOS 15 or later on a Mac with Apple silicon.
2. **The `git scry` command.** Scry › Settings › CLI › **Install git scry** links the app's `git-scry` into a folder of your terminal's `PATH` (the first of `~/.local/bin`, `/opt/homebrew/bin` or `/usr/local/bin` it can write to), or shows the commands to run when it cannot. The link follows the app's updates.
3. **git's merge tool** (optional). Scry › Settings › CLI › **Use Scry as git's Merge Tool** sets `merge.tool`, `mergetool.scry.cmd` and `mergetool.scry.trustExitCode` in your global git configuration, and keeps the merge tool it replaces, to put it back with **Stop Using Scry**. **Use Scry as git's Diff Tool** does the same for `git difftool`; `git scry diff` needs no setting.
4. **Claude Code** (optional). Scry › Settings › Agent › **Install Scry's Plugin**, or in a terminal:

   ```sh
   claude plugin marketplace add hnic0las/scry
   claude plugin install git-scry@scry
   ```

   or, inside Claude Code, `/plugin marketplace add hnic0las/scry` then `/plugin install git-scry@scry`. Then restart your Claude Code sessions: a session loads its plugins when it starts. The plugin runs the app's `git-scry`, so install the app first.

## Use

To read a change, in any repository:

| Where | What | Does |
|---|---|---|
| Terminal | `git scry` | With no operation in progress, opens the app on everything not committed, as `git scry diff` does |
| Terminal | `git scry diff` | Opens everything not committed: staged, not staged and new files |
| Terminal | `git scry diff --staged` | Opens what the next commit holds |
| Terminal | `git scry diff main`, `main..topic` | Opens the working copy against a commit, or one commit against another |
| Terminal | `git scry diff main...topic` | Opens the review of `topic` against `main`: the branch's own changes, all at once or commit by commit |
| Scry | File ▸ Review a Branch… (⇧⌘R) | The same, with the branch and its base chosen in a sheet |
| Scry | File ▸ Pull Requests… (⇧⌘P) | Lists the repository's open pull requests on GitHub, and opens the review of one |
| Scry | Review, on a recent repository | Opens the review of the branch checked out there, when it has commits its base has not |
| Terminal | `git scry diff --print` | Prints the list of files instead (`--print=unified` or `--print=split` for each file whole) |
| Terminal | `git scry log <file>` | Opens one file's history, followed through its renames (`--print` to list it) |
| Terminal | `git difftool` | Opens each file in a reduced window, once Scry is git's diff tool |
| Scry | ⌥⌘↓ and ⌥⌘↑, ⌃⌘↓ and ⌃⌘↑ | Next and previous change, next and previous file |
| Scry | ⌥⌘L | Unified or split |
| Scry | ⌥⌘V | Marks the file viewed and goes to the next one that is not |
| Scry | ⌥⌘F | Filters the list of files by part of a path |
| Scry | ⇧⌥⌘F | Hides the noise of a change, or shows it again |
| Scry | ⌥⌘C, ⌥⌘R | In a review: comments the selected lines, and marks a comment done |
| Scry | ⌃⌘P, ⌥⌘Y, ⌥⌘⌫ | In a review: Review with Claude, then keeps the finding as your comment, or dismisses it |
| Scry | ⇧⌥⌘↓ and ⇧⌥⌘↑ | In a review: next and previous comment or finding |
| Scry | ⌥⌘K, ⌥⌘← and ⌥⌘→ | In a review: the range of commits, and the previous and next commit |
| Scry | ⌘Y, ⌥⌘B | The file's history, and blame |
| Scry | ⌃⌘E on selected lines | Explain: your Claude Code session open in the repository says what the lines do and why they changed |

In a repository with a merge, rebase, cherry-pick or revert in progress:

| Where | What | Does |
|---|---|---|
| Terminal | `git scry` | Opens the app on the operation's overview, from any folder of the repository |
| Terminal | `git mergetool` | Opens each conflicted file in Scry, once Scry is git's merge tool |
| Terminal | `git scry session` | Prints the operation, who is on each side and the files left with conflicts |
| Terminal | `git scry conflicts <file>` | Prints a file's conflicts and the size of each side |
| Terminal | `git scry highlight <file>` | Prints a file with the app's syntax colours (`--spans` to list them) |
| Claude Code | `/git-scry:resolve [path]` | Your agent resolves the conflicts, each with its reason, and stages nothing |
| Scry | ⌃⌘E on a conflict | Explain: your Claude Code session open in the repository says what each side meant |
| Scry | ⌃⌘G on a conflict | Suggest: that session proposes a resolution, for you to accept, edit or reject |
| Scry | ⌘/ | Every keyboard shortcut |

Two more commands are for the plugin, not for you to run: `git scry mcp` (Scry's MCP server) and `git scry wait` (prints each Explain, Suggest, review, opinion or plan you ask for in Scry).

## Settings

- **CLI**: the `git scry` command (Install git scry), Scry as git's merge tool (Use Scry as git's Merge Tool, Stop Using Scry) and as git's diff tool (Use Scry as git's Diff Tool), each with the command git runs for each file.
- **Agent**:
  - **Claude Code**: whether Claude Code and Scry's plugin are installed, with Install Scry's Plugin, Turn On Scry's Plugin, Uninstall from Claude Code, and the two commands to copy. Installing also adds to Claude Code's user settings (`~/.claude/settings.json`) the rules that let the plugin's read tools, `explain`, `suggest`, `findings`, `opinion` and `plan` run without asking, so Explain, Suggest, Review with Claude and Ask Claude are never stopped by a question; `resolve`, which writes your files, still asks. Uninstalling removes those rules. Warnings, each with its button: an earlier Scry's `scry` server, registered with `claude mcp add`, which made Claude Code show Scry twice (Remove the Earlier Server); the plugin's tools not allowed yet (Allow Scry's Tools); the plugin unable to find Scry (move Scry to Applications, or install the `git scry` command).
  - **Explain and Suggest**: the switch "Explain and suggest with Claude Code", on by default. Off, there is no Explain, Suggest, Review with Claude or Ask Claude anywhere in Scry; answers already received are hidden, not deleted.
- **GitHub**: how Scry reaches GitHub, which you choose. **gh, GitHub's command**, the default: Scry acts as the account `gh` is signed in with and keeps no token; the tab says where `gh` is and its version, lists the accounts it knows on each host (the active one, one not used, one signed out) with what each sign-in may do, and gives the command to copy when `gh` is missing or must sign in again. **A personal access token**, classic or fine-grained: give a host and a token, Check and Save asks GitHub whose it is and keeps it in your Keychain, one per host; Scry then asks GitHub's API itself and never runs `gh`. A classic token needs the `repo` scope (and `read:org` to see teams asked for a review); a fine-grained one needs Pull requests read and write and Contents read, for one owner. Remove takes a token out of the Keychain without revoking it on GitHub. Fetching a pull request's commits uses git and its own credentials either way.
- **Appearance**: the merge editor's layout, three columns or the sides above the result.

<p align="center"><img src=".github/screenshots/settings-agent-light.png" width="520" alt="Scry › Settings › Agent: Scry's plugin installed in Claude Code, and the Explain switch"></p>

## Features

### The whole operation at a glance

![The overview of an interactive rebase: the conflicted files, and the rebase plan as a graph](.github/screenshots/overview-light.png)

- A merge, rebase, cherry-pick or revert opens on its **overview**: the conflicted files and their state, and who is on each side.
- A rebase shows its **plan as a graph**: each pick, reword, fixup or drop, where git stopped, and which steps it ran on its own. A merge shows both branches since their merge base.
- **Drive the operation from the app**: Stage and Unstage per file (Unstage hands the conflict back to git and keeps your resolution), Stage resolved, Continue, Skip and Abort.
- A `reword` step asks for the commit message in the overview, before Continue: git never opens an editor of its own.

### Conflict by conflict

![The merge editor: ours, the result and theirs, with the inspector and each candidate checked by parsing](.github/screenshots/editor-light.png)

- **One key per choice**: ours, theirs, both in either order, base or none, from the keyboard, the lens row's menu, the › ‹ buttons beside each conflict or the inspector.
- **Edit the result by hand**, conflict by conflict, with undo and redo throughout.
- **Your choices are kept**: a file resolved in Scry, in the app or through `git mergetool`, opens again with the candidate or the text you chose for each conflict, as long as the file still holds it.
- **Word-level differences** and **syntax highlighting** in the three panes.
- **Show the base** (⌥⌘B) under each conflict, to see what both sides changed from.
- **Two layouts**: three columns, or both sides above the result (⌥⌘L). The second is chosen automatically in a narrow window.
- **Overview ruler**: one mark per conflict, coloured by its state; click one to go to it.
- Synchronised scrolling, horizontal included, and every shortcut listed in Help › Keyboard Shortcuts (⌘/).

### Checked before it is written

- In **19 languages** (Swift, Objective-C, C, C++, Rust, JavaScript, TypeScript, TSX, HTML, CSS, Python, Kotlin, Java, Go, Ruby, Bash, JSON including `.xcstrings`, YAML, TOML), Scry parses each candidate and marks the ones that would break the file, at the line of the error.
- A file that would not parse is written only after you confirm it.
- Merging an **Xcode project**, Scry checks that every reference still points to an object.

### Files a text merge gets wrong

Each of these gets its own view:

- a file **deleted on one side**: keep it or delete it;
- a **binary file**: take one version, with an image preview;
- an **Xcode project** (`.pbxproj`): keep both sides' additions;
- a **String Catalog**: merge key by key;
- **`Package.resolved`**: merge package by package, each pin whole;
- a **Jupyter notebook** (`.ipynb`): merged cell by cell. Execution counts, outputs and metadata are settled without asking, and outputs follow the source they were run from. Only the cells whose source both sides changed are left for the merge editor, which shows the notebook as code, cell by cell, highlighted in its language. A cell resolved as one side has it gets that side's outputs back, and each side's header names the commit that last changed the cell's lines. The same holds through `git mergetool`, in the app or in the terminal, and a notebook both sides only ran again is settled whole. The file stays a notebook Jupyter opens, written as the notebook itself is written: its numbers digit for digit, its line ends, its escapes. A cell is followed by its id, so a cell one side moved and the other edited is kept once, with the edit. A notebook edited by hand since git merged it is still merged from its three versions, but Scry asks before writing over those edits (`--replace-edits` in the terminal);
- **lockfiles from 18 package managers** (`package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `bun.lock`, `deno.lock`, `Cargo.lock`, `Podfile.lock`, `Cartfile.resolved`, `Gemfile.lock`, `poetry.lock`, `uv.lock`, `Pipfile.lock`, `composer.lock`, `pubspec.lock`, `gradle.lockfile`, `flake.lock`, `mix.lock`, `go.sum`): take one side, see the packages each side changed and the command that writes the file again. `go.sum` can also keep both sides' lines.

### Reading a change

![Reading a change: each file marked viewed in turn with ⌥⌘V, its folder closing once all its files are viewed, then lines selected and explained by Claude Code](.github/screenshots/diff-viewer.gif)

- **The whole change in one window**: `git scry diff` lists the files that differ and shows the selected one **whole**, not as hunks, with its changes coloured in place, syntax colours and word-level marks. Unified by default, or split (⌥⌘L).
- **The list as you want it**: by folder or flat, narrowed by a filter on the paths (⌥⌘F), in git's groups (Staged, Not staged, Untracked) for what is not committed. A change map beside the file has one mark per block; ⌥⌘↓ goes from block to block, then to the next file.
- **Viewed** (⌥⌘V): mark a file once read. The mark is tied to the file's content: a file that changes afterwards says "changed since viewed". A folder closes when all its files are viewed, and a right click on a folder or a group marks all its files.
- **Live**: the window follows the repository while you, or an agent, write in it. The lines you are reading stay where they are, and files that changed or arrived get a dot.
- **The inspector** (⌃⌘I) says what the file is (state, lines, sizes, last commit) and lists its blocks; a click goes to one.
- **One file's history** (⌘Y, or `git scry log <file>`): what is not committed of it, then each commit that touched it, followed through its renames, each against its parent or against a point you pin. On a commit, the inspector shows its whole message, its author, date, id and parent, and the files it changed; a click on one opens the whole commit on that file. The history is live too: a commit made meanwhile arrives in the list with a dot, and what is not committed is read again where you are reading.
- **Blame** (⌥⌘B): who last wrote each line and when, beside the code; a click on a line opens the history on its commit.
- **Explain the selected lines** (⌃⌘E): click line numbers to select whole lines, and your Claude Code session says what they do and why they changed. The explanation stays with its lines, and says so when they changed after it was written. Nothing is written to your files.
- **`git difftool`** opens Scry too, in a reduced window: git hands over two files and nothing else, so it has no list, no history and no blame.
- Read only: the diff viewer never stages, commits or changes a file.

<details>
<summary>More screenshots: the Changes window, Explain, history, blame</summary>

![The Changes window: the files by folder in git's groups, the selected file whole with its changes in place, and the inspector with the file's facts, its blocks and an explanation](.github/screenshots/diff-changes-light.png)

![Explain on selected lines: lines 14 to 20 selected in the gutter, and Claude Code's explanation in the inspector](.github/screenshots/diff-explain-light.png)

![One file's history: each commit that touched it, and what the selected one changed](.github/screenshots/diff-history-light.png)

![Blame: the age and author of each line beside the change, lines not committed marked as such](.github/screenshots/diff-blame-light.png)

</details>

### Reviewing a branch or a pull request

![Review with Claude: Claude Code reads the branch and proposes findings under their lines, one kept as a private comment](.github/screenshots/review-with-claude.gif)

- **Review a branch** (⇧⌘R, the Review button of a recent repository, or `git scry diff main...topic`): the branch's own commits against its base, which git suggests and you can change. Read **all changes**, **one commit** or a **range** (shift-click); ⌥⌘← and ⌥⌘→ step through the commits. "Viewed" is kept per range, and a line that a later commit changes again is dimmed, with a link to that commit.
- **Since your last review**: Mark as Reviewed remembers where you stopped, and so does a review posted or given on GitHub. When the branch has moved, one row reads only the commits you have not read; after a rebase or a force-push, commits are matched by what they change (`git patch-id`).
- **Hide noise** (⇧⌥⌘F): lock files, generated and vendored code, test data, renames with no change and binaries leave the list, each with its reason ("test data: JSON under Tests/data/"). A change cannot hide its own files. Hide Files Like This One… adds a pattern of your own, kept per repository.
- **Private comments** (⌥⌘C): select lines by their numbers and write a draft in Markdown, kept on your Mac and posted nowhere. A comment follows its lines from one range to another, or stays where they were, marked Outdated. Mark Done with ⌥⌘R.
- **Review with Claude** (⌃⌘P): your Claude Code session reads the range on screen and proposes findings with a severity, under their lines. Keep one as your comment (⌥⌘Y) or dismiss it (⌥⌘⌫); a later review leaves dismissed ones out. The agent posts nothing and changes no file.
- **Pull requests** (⇧⌘P): the open pull requests, those asking for your review first, each with its description, reviewers, checks and conversation. **Review** fetches its commits under `refs/scry/pull/` (none of your branches moves) and opens them as the review of a branch, with GitHub's threads under their lines. Scry reaches GitHub through [`gh`](https://cli.github.com) or a personal access token (see [Settings](#settings)).
- **Submit a review**: Comment, Approve or Request Changes, a text, and the private comments you tick, each shown where it will land. Nothing is sent before **Post to GitHub**; on a thread, **Reply** and **Resolve** post when you press them. Nothing else in Scry writes to GitHub.
- **Ask Claude** on a thread or a comment: first **its opinion** (agrees, agrees in part, disagrees, cannot tell, with its reasons), for you alone; then **a plan to fix it**, which you approve in your Claude Code session and which Scry shows under the comment with where it stands. Nothing changes before you approve.

<details>
<summary>More screenshots: a branch review, pull requests, Ask Claude, Submit review</summary>

![The review of a branch: its commits in the Range section, a private draft and a finding of Claude Code's under their lines, and the agent's review in the inspector](.github/screenshots/review-branch-light.png)

![Pull requests: those asking for your review first, and the one selected with its description drawn as GitHub draws Markdown](.github/screenshots/pull-requests-light.png)

![Ask Claude on a thread of a pull request: Claude Code's opinion, then its plan to fix it, waiting for approval in Claude Code](.github/screenshots/ask-claude-plan-light.png)

![Submit review: Comment, Approve or Request Changes, a text, and the private comments that go with it; nothing is sent before Post to GitHub](.github/screenshots/submit-review-light.png)

</details>

### With Claude Code

Scry works with Claude Code through its plugin, `git-scry`, and through your own Claude Code session: no API key, no account of Scry's, and Scry never starts Claude Code.

- **Your agent resolves, you review.** Scry's MCP server gives your agent the operation, each conflict's sides, base, candidates checked by parsing and the commits behind each side (`overview`, `conflicts`, `conflict`), instead of whole files and `git log`. Its `resolve` writes one conflict's lines with the agent's reason, never a resolution someone else made, and stages nothing. Type `/git-scry:resolve` in Claude Code, then review each resolution in Scry: the inspector shows who resolved it and why, with Mark Reviewed and Reopen, and staging a file not fully reviewed asks first.
- **Explain** (⌃⌘E) a conflict in Scry: what each side meant, the risk of each candidate, and which one looks safe. Keep a Claude Code session open in the repository: the plugin watches for Scry's asks (a monitor running `git scry wait --follow`) and hands each to a helper agent in the background, so your conversation goes on; the answer shows in the inspector within seconds, with who wrote it. The status bar says whether a session is there ("Claude Code is here"); an ask made while none is waits for one. The helper runs on your session's model, can read and search the repository, and writes only its answer, under the git folder; it never changes the result. Your session writes one short line when it starts the helper, and one when the answer is ready.
- **Suggest** (⌃⌘G) a resolution for a conflict, asked the same way and answered by a second helper agent. The proposal shows in the inspector as the agent's card: one of the candidates or its own text, its reason, what it leaves out of either side, and whether the file parses with it. Accept it (⌘Z undoes), Edit it by hand, Reject it or Ask Again. The agent writes nothing to your file: the proposal is written with your other choices when you mark the file resolved, and the file then reopens as resolved by Claude Code, reviewed by you.
- **Review with Claude** (⌃⌘P) and **Ask Claude** on a comment, in a review of a branch or a pull request: findings under their lines, an opinion on a remark, a plan to fix it. See [Reviewing a branch or a pull request](#reviewing-a-branch-or-a-pull-request).
- Everything an agent did is marked with its source; nothing is staged, committed or pushed by an agent.

![Explain: Claude Code's explanation of a conflict in the inspector, and "Claude Code is here" in the status bar](.github/screenshots/explain-light.png)

<details>
<summary>More screenshots: reviewing a conflict Claude Code resolved</summary>

![Reviewing a conflict Claude Code resolved: its reason, Mark Reviewed and Reopen](.github/screenshots/review-light.png)

</details>

### In your workflow

- **`git mergetool`**, in the app or in the terminal with the same digits as the app's shortcuts.
- **`git difftool`**, and **`git scry diff`** and **`git scry log`** for the whole change and one file's history.
- **`git scry`** opens the app on the operation in progress, or on what is not committed, from any folder of the repository.
- `git scry session`, `conflicts`, `highlight`, `diff --print` and `log --print` print what the app shows, for scripts and terminals.
- Scry never stages, commits or pushes on its own: each of those steps is a button you press.
- Local first: no account and no server. Scry sends nothing itself; what Claude reads goes through your own Claude Code session.

### Tested against git

Scry's merges are checked against `git merge-file` on generated conflicts, line endings and marker sizes included. Mutation testing checks that the tests catch changes in the code. The hand-written parsers are fuzzed. See [Development](CONTRIBUTING.md#development).

## Roadmap

- **Suggest for a whole file** and **Ask** on a conflict, and Explain and Suggest with other models: your own Claude API key, a local model, Apple's on-device model. Every proposal keeps its source, is checked by code and is accepted by you; no agent stages, commits, pushes or posts.
- **More files merged well**: storyboards and `.xib` files; migrations both sides added (Django, Alembic, Rails `schema.rb`), which leave two heads without any text conflict; `.strings` in UTF-16, Android `strings.xml`, `.po`, `.resx`; `CHANGELOG.md`, where both sides add at the top; running `npm install` or `yarn install` directly to repair their lockfiles.
- **Pull requests**: merging and creating a pull request, and built-in checks such as secret scanning.
- **Editing the whole file**, not only conflicts.
- **Other front ends**: the core holds all the logic and is built and tested on macOS, Linux and Windows, so another app could use it.

## License

Scry is free software: you can redistribute it and modify it under the terms of the [GNU General Public License](LICENSE), version 3 or, at your option, any later version (`GPL-3.0-or-later`). It comes without any warranty.

Copyright © 2026 Nicolas Hoareau.

Contributions are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md) to build, test and run Scry. A first pull request asks you to sign a contributor licence agreement, so that Scry can also be published under other terms, such as a Mac App Store version.
