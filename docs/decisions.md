# Decisions

## Command line and skills

- Every Hangar control has a command, and the repository's skills do through them all that Hangar does. The design asks for little upkeep: a skill points at the tool and its help instead of listing commands, and a change to a feature updates the command line and the skills with it.
- The commands are one table (`core/src/commands.rs`) that the parser, the help and the routing read. A route, body field or menu item without a command, or a declared exception with its reason, fails in debug builds and in the tests.
- The tool is `hangar-cli`, a console program beside the app's executable: on Windows a shell neither waits for a GUI program nor gets its output. `Hangar --offer`, `--pair` and `--restore` keep working.
- The running app does the work, reached the way `--offer` already reached it (a reply file and the single instance). With Hangar closed a command starts it, without its window.
- Answers are JSON, the same the API gives; there is no second format to keep up.
- What ends, removes or opens something up (closing a session, removing an account or machine, turning remote control on…) doesn't run without `--yes`, and the skill asks the person before using it.
- Another machine is reached with `--machine`, through the relay, only for what that machine already lets a paired device do (`core/src/remote.rs`).
- The pairing code is read from stdin only, and no command prints it but the one that made it.

## Core and tests

- A new database is created in one commit, not one per table: each commit waits for the disk, and one per table took about a second on Windows, past the suites' 15 s with the disk busy.
- `startServer` (`test/helpers.js`) stops a server that doesn't come up. Left running, its pipes would keep the test run from ending, the likely reason a Windows job sat until GitHub's six hours were up.

## Machines and herdr

- Every machine runs its own Hangar. Each Hangar notes and restores the herdr terminals of its own machine only; another machine's terminals (`machine/t7` in hc) are left to that machine's Hangar.
- Hangar never opens a session of another machine through herdr. Acting on another machine goes through remote control: the Cloudflare relay to that machine's Hangar, which acts there.
- Settings' Terminal description names every terminal app Hangar knows (Terminal, iTerm2, Ghostty, WezTerm, Windows Terminal, herdr) on any OS.
- Remote (PR 5): with another machine picked, Resume's menu lists that machine's terminals and shells and Resume opens with its default; the "Restore in herdr" button shows and restores that machine's recovered terminals. The relay allows reading the openers and the herdr status, resuming with an opener and restoring; Settings (openers, herdr, accounts) stay out of the relay.
- With another machine picked, Settings show exactly what they show normally: this machine's settings, read and saved on this machine, with no change for the machine picked.
- Adding a machine adds it to the odahcam account, not to the machine whose code it types: it then reaches all the account's machines. The button says "Add a machine to the account", with a line under it saying the code is typed on the new machine, and the "Your machines" card's subtitle says what the card's machines are.
- Hangar is an app, not a website: no "Hangar" title on top (the window's title bar has the name), and the language is picked in Settings, not on top.
- The machine switch isn't on top: it doesn't change Settings and isn't app-wide, as the header suggests. It sits beside the Pending, Done and Insights tabs.
- Resume in herdr asks where, every time: a space's new tab, beside one of its tabs (a new pane), a new space, or in the background (herdr-core, no window, shows when herdr opens). The space the session last ran in is suggested. With herdr's window closed the dialog offers the background or opening the window to choose. A session going back into the herdr terminal that lost it doesn't ask. It works the same for another machine's herdr, through the relay.
- Resume of a session already running in a herdr terminal without a pane shows it over the tab (herdr-app's `terminal.peek`, with its keep and close buttons), without changing the layout; not a new tab nor a pane beside (`terminal.keep`), whose closing ends the session, and without asking. One with a pane has it focused. Which of the two comes from `herdr-app ls`, not from `agent.focus` failing: for a terminal without a pane it can answer ok and show nothing.
- Hangar starts Terminal.app only to open a session in it. Listing sessions, looking for a tab, closing a session and closing idle tabs ask first whether it runs.
- Open at Login is kept in Hangar's own settings; on start Hangar writes the login item again when it was taken away (on Windows the installer's uninstall step deletes it on updates from its window).
- Open at Login is also a switch in Settings and in the tray's right-click menu, not only an item of the window's menu. On Windows, Settings say where closing and minimizing the window go: closing leaves Hangar in the tray (on unless turned off), minimizing puts it in the tray (off unless turned on).
- Open at Login lets the person choose how Hangar starts: in the tray (on macOS, without the window), with the window minimized, or with the window shown.
- Open at Login turned off in Windows' own Startup apps (Task Manager, Settings) stays off: Hangar keeps that choice and Settings show it off. Hangar writes the login item again only when it was taken away.
- Restoring herdr sessions when Hangar opens and the "Restore in herdr" button are one feature, not necessarily one piece of code: a preference turns on restoring at open, otherwise the person clicks the button. The button always shows what is happening; while sessions are being restored at open it doesn't offer to restore them.
- Restoring at open is off by default when Hangar is opened by hand: someone may be typing in a shell, and the resume line could land in a program they opened (ssh, a password prompt). Started by the login item, right after the computer starts, Hangar restores on its own whatever the preference says, since nobody is in the middle of a command yet.
- The restore button goes inside an info card (the warning card's format, in the project's primary color for the border and the button) with text saying what it restores, not alone on the line under "Check for done now".
