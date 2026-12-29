# Decisions

Sections marked "surveyed" were gathered from the commit messages, PR descriptions and code comments up to 2026-12-22 (issue #21); the PR or commit that has the detail is in parentheses. What a later decision replaced is left out.

## The project

- Hangar is meant to be disruptive, without bureaucracy or process. It demands two things only: exhaustive e2e specs, and every decision documented.
- Where a decision goes: how things are implemented in the repository, an ADR in `docs/adr/`; how to work, `CLAUDE.md` or a skill; everything else agreed, here.
- The source is available, not open: free to use and to modify for oneself, not to redistribute (`LICENSE`).

## Application (surveyed)

- One Rust process with Tauri on macOS and Windows, in place of a Node server inside a Swift window. The page runs in the system's webview and calls the core in-process: no port, no Node (#3).
- The core's whole API is one router, `Hangar::handle(method, path, body)`. The app, `hangar-server`, `hangar-cli` and remote control all go through it (#3, #33).
- What depends on the OS is behind one trait, `Platform` (`core/src/platform/`). A system without an implementation gets the catalog only, with no terminal (#3).
- The data folder and the state's tables stayed as they were in the rewrite, so that installs kept their notes, order and verdicts (#3).
- What Hangar reads from the transcripts is a cache, rebuilt when its shape changes; what the person set is never touched by that (#8, 7deda25).
- The page is served under a strict content policy. With Tauri's nonce, styles written as attributes in markup are dropped, so styles are set through the CSSOM, and the web specs run under the same policy (571a088).
- On Windows the menu bar stays for now; a title bar of our own, with the menu in it, comes later (#28).

## Session list (surveyed)

- The list is an index: two short lines a conversation, cut instead of wrapped. The panel beside it has the selected session's facts and controls; with none selected it is an overview (3cfd59a).
- Sessions of one conversation show as one line. A fork or a continuation copies the earlier messages, so two sessions are the same conversation when one of them stopped at the last message they share; a fork where both sides went on is separate work (7deda25).
- On the first run, sessions idle for 14 days or more start as done.
- "To resume" has the attention color; "In progress" is neutral (19c41ff).
- Sorted by priority (on Done, by date done) or by the last message the person sent, not by the last reply, which moves on its own (#8).
- The priority number shows under any sort and filter. A session without one shows a dash and stays without one when another moves (#8).
- Dragging uses pointer events and a handle, only in priority order: HTML5 drop never reached the page in the macOS app (#8).
- An edit shows at once and is sent behind; one that is refused goes back, with a message (b0f84c3). Two quick moves are saved one after the other, so the last one stays (7ac1f33).
- An action that waits keeps its button busy until the answer. Resume and Close stay busy until the session shows up open or closed, for 10 s at most, and then say it didn't (11447a0, #13).
- Every load has its states: on its way, failed with why and Try again, or kept and said to be possibly out of date. Errors stack and stay until dismissed; messages that went through leave on their own (#13).
- Pending sessions' transcripts are copied to Hangar's data folder, out of reach of Claude Code's cleanup.

## Done detection (surveyed)

- Claude Haiku judges a pending session closed for an hour or more, once for each state of its transcript. It runs 30 s after Hangar starts and every 10 minutes, or when asked, and the schedule counts from that run (#5).
- A verdict of done is a suggestion. It is applied on its own only at 90% or more, with the person's own words quoted.
- It runs under each session's own account, or one account chosen in Settings. A chosen account that is gone or hidden stops the run, and says so, instead of using another login. Sessions of hidden accounts aren't judged (#5).
- On macOS the `claude` it runs answers for its own access to files, so a privacy dialog doesn't name Hangar for it (#9).

## Accounts (surveyed)

- Every `~/.claude` and `~/.claude-*` folder with a `projects` folder is an account, plus the folders added by hand. Claude Desktop's profiles are out of scope (#4).
- `CLAUDE_CONFIG_DIR` is cleared for `~/.claude`, not set to it: set, Claude Code would keep `.claude.json` elsewhere (#4).
- Copying or moving a session to another account takes its transcript, subagents, file history and session environment; notes, status and order stay. It is refused while the session is open or when the other account's copy is newer. With both kept, the one written last is the session (#4).
- How long an account keeps its transcripts is written in that account's `settings.json`, the other keys kept in order. A file that can't be read is refused, not overwritten (#5).

## Resuming and closing (surveyed)

- A terminal only places a command line, `hangar-resume <session> [--config <account folder>]`; the helper sets the account. Any terminal app can then be given the same line (6ead7f5).
- A resumed session starts without the variables that would make it another Claude Code session's child: with them it wrote no transcript (#7). It doesn't take the look of the terminal Hangar was started from either (275b69d).
- It opens in the folder of the transcript's project, where claude looks the session up. When that folder can't be told, Resume says so instead of opening in home (#9, #20).
- Resume opens with the default terminal and shell, and its arrow lists the others. Settings set each apart, the system's by default. The shell stays after claude ends (#20).
- A running session is never opened a second time, which would fork it: it is brought forward, or said to be open (#20).
- On Windows a session's window is found from its console, and the tab by its title: Windows Terminal doesn't list its tabs (c9195e5).
- On Windows, Close sends Ctrl+Break and ends the process only if it is still there after 5 s: ended outright, Claude Code left its session file behind and claude.ai kept showing it active (c077b16). A session on Hangar's own console is ended outright, since the event would reach that console's shell too (7786c43).

## Remote control (surveyed)

- It goes through a relay at `hangar.odahcam.com`, one Durable Object an account, with sign-in at `auth.odahcam.com`. The relay carries frames it can't read (8c7fb49, #12).
- It is off on each machine until turned on there. Another machine then gets the session list and what acts on a session; accounts, transfers, done detection and the switch itself stay local. What was done shows on the machine it was done to (6f52ddd).
- A machine joins by a 6-character code shown on one that is already in, valid for five minutes and three tries (c107a6f). From a command line, `Hangar --offer` and `--pair` do the same (912815f).
- An account whose machines are all lost is recovered with a new sign-in and a wait, during which a machine still in can refuse it (8c7fb49).
- Calls are timed by the relay's clock, not the machine's: one machine 35 s ahead had every call refused (be537b7).
- With another machine shown, buttons name it ("Resume on …") and a message confirms, since nothing opens here (4182757). Switching machines empties the list at once, and a late answer from the last one never shows (270c9fb).
- Names of machines load in the background: a slow one doesn't hold back the sessions of the one shown (3c9ecbe).

## Command line and skills

- Every Hangar control has a command, and the repository's skills do through them all that Hangar does. The design asks for little upkeep: a skill points at the tool and its help instead of listing commands, and a change to a feature updates the command line and the skills with it.
- The commands are one table (`core/src/commands.rs`) that the parser, the help and the routing read. A route, body field or menu item without a command, or a declared exception with its reason, fails in debug builds and in the tests.
- The tool is `hangar-cli`, a console program beside the app's executable: on Windows a shell neither waits for a GUI program nor gets its output. `Hangar --offer` and `--pair` keep working.
- The running app does the work, reached the way `--offer` already reached it (a reply file and the single instance). With Hangar closed a command starts it, without its window.
- Answers are JSON, the same the API gives; there is no second format to keep up.
- What ends, removes or opens something up (closing a session, removing an account or machine, turning remote control on…) doesn't run without `--yes`, and the skill asks the person before using it.
- Another machine is reached with `--machine`, through the relay, only for what that machine already lets a paired device do (`core/src/remote.rs`).
- The pairing code is read from stdin only, and no command prints it but the one that made it.

## Core and tests

- A new database is created in one commit, not one per table: each commit waits for the disk, and one per table took about a second on Windows, past the suites' 15 s with the disk busy.
- `startServer` (`test/helpers.js`) stops a server that doesn't come up. Left running, its pipes would keep the test run from ending, the likely reason a Windows job sat until GitHub's six hours were up.

## Machines and herdr

- Every machine runs its own Hangar. Each Hangar notes the herdr terminals of its own machine only; another machine's terminals (`machine/t7` in hc) are left to that machine's Hangar.
- Hangar never opens a session of another machine through herdr. Acting on another machine goes through remote control: the Cloudflare relay to that machine's Hangar, which acts there.
- Settings' Terminal description names every terminal app Hangar knows (Terminal, iTerm2, Ghostty, WezTerm, Windows Terminal, herdr) on any OS.
- Remote (PR 5): with another machine picked, Resume's menu lists that machine's terminals and shells and Resume opens with its default. The relay allows reading the openers and the herdr status and resuming with an opener; Settings (openers, herdr, accounts) stay out of the relay.
- With another machine picked, Settings show exactly what they show normally: this machine's settings, read and saved on this machine, with no change for the machine picked.
- Adding a machine adds it to the odahcam account, not to the machine whose code it types: it then reaches all the account's machines. The button says "Add a machine to the account", with a line under it saying the code is typed on the new machine, and the "Your machines" card's subtitle says what the card's machines are.
- Hangar is an app, not a website: no "Hangar" title on top (the window's title bar has the name), and the language is picked in Settings, not on top.
- The machine switch isn't on top: it doesn't change Settings and isn't app-wide, as the header suggests. It sits beside the Pending, Done and Insights tabs.
- Resume in herdr asks where, every time: a space's new tab, beside one of its tabs (a new pane), a new space, or in the background (herdr-core, no window, shows when herdr opens). The space the session last ran in is suggested. With herdr's window closed the dialog offers the background or opening the window to choose. It works the same for another machine's herdr, through the relay.
- Resume of a session already running in a herdr terminal without a pane shows it over the tab (herdr-app's `terminal.peek`, with its keep and close buttons), without changing the layout; not a new tab nor a pane beside (`terminal.keep`), whose closing ends the session, and without asking. One with a pane has it focused. Which of the two comes from `herdr-app ls`, not from `agent.focus` failing: for a terminal without a pane it can answer ok and show nothing.
- Hangar starts Terminal.app only to open a session in it. Listing sessions, looking for a tab, closing a session and closing idle tabs ask first whether it runs.
- Open at Login is kept in Hangar's own settings; on start Hangar writes the login item again when it was taken away (on Windows the installer's uninstall step deletes it on updates from its window).
- Open at Login is also a switch in Settings and in the tray's right-click menu, not only an item of the window's menu. On Windows, Settings say where closing and minimizing the window go: closing leaves Hangar in the tray (on unless turned off), minimizing puts it in the tray (off unless turned on).
- Open at Login lets the person choose how Hangar starts: in the tray (on macOS, without the window), with the window minimized, or with the window shown.
- Open at Login turned off in Windows' own Startup apps (Task Manager, Settings) stays off: Hangar keeps that choice and Settings show it off. Hangar writes the login item again only when it was taken away.
- A Claude session in a herdr terminal comes back after a restart in the terminal hc brings back for it, the same one: the account's session hooks tell the terminal how to resume it, and hc runs that itself. Hangar never types into a terminal, so there is no restore button, card or setting.
- The session hooks follow Settings' "Restore Claude sessions in herdr terminals": on, Hangar puts them in the settings.json of every account that isn't hidden, only where hc answers; off, it takes them out of all. A hidden account has none. Hangar writes them when it opens and when the switch, the hc path or an account changes, never again on its own while open: hooks taken out by hand stay out until then. There is no switch per account.
- The login item is the person's own, never the machine's: written elevated it had gone to HKLM's Run key and started Hangar for every user. One left there is moved (#19).
- The window's saved size and place wait for its first showing, and are kept if it never shows (#17).

## Specs (surveyed)

- The specs are written against the API and the page, not the implementation: the ones that covered the Node server then covered the Rust core (#3).
- The same UI specs run on the page in Chrome and in the desktop app. The app's webview can be driven on Windows only; on macOS the packaged app is covered by `test:build` (#3).
- Every test has a throwaway world and stand-ins for `claude`, `osascript`, `wt` and `hc`; none reaches the person's own (e13a3a6).
- `hangar-cli` is tested against the real app, each command by its effect, on both systems (#33).

## Installing and releasing (surveyed)

- The install scripts and links pin one release by version and SHA-256, checked before anything is extracted or run (af56678). The digests come from the files attached to the release, and what GitHub serves must match them (bbddbb8).
- The Windows installer renames a running `hangar-resume.exe` aside instead of skipping it, so an update with sessions open doesn't keep the old one (40ca823).
- The Windows installer isn't signed: put off, the prices don't fit a pro bono app (#24).
- The screenshots are generated from a fictitious world (`scripts/screenshots.js`) (af56678).

## Not checked in the real app

- The three ways Open at Login starts Hangar, after an actual restart or sign-out: only CI covers them.
- The session hooks on Windows (#22, #44).

## Still open

- The openers spec "Resume's two halves sit together…" fails now and then, on `main` too.
- `.coderabbit.yaml`, once the CodeRabbit app is installed.
