# Decisions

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
- "desktop app did not come up" (`e2e/target.js`) in the Windows CI was two different failures, by the logs of five runs between 2026-12-14 and 2026-12-22 (three of them green, the retry having passed):
  - **The app exited**, with `0x800700AA` ("The requested resource is in use") creating its webview, in a login spec that stops the app and starts it again on the same profile. An app now starts only once the last webview has let go of its profile (its `lockfile` is gone), for 10 s at most.
  - **The app ran, and the spec never got its page** (eleven launches, `app.log` empty). They came in pairs, within seconds of each other on the runner's two workers, in different specs, except on 2026-12-20, when one worker's launch failed beside a setting not saved within 5 s on the other, and both retries failed too. Why isn't known. The launch waited on a single connection; it now drops one that doesn't answer in 5 s or doesn't show the page in 8 s and makes another, for 40 s in all.
- The error says how far the launch got (no port written, a port that doesn't answer, connected without the app's page) and what the webview's DevTools server lists, to tell the cause of the next one.
- Not checked on Windows: these changes were tried against Chrome (`e2e/webview.spec.js`), and CI hasn't run them.

Not decided: whether the app itself should try again when its webview is still held. Seen only in the specs, which start it again within a moment; a person who quits Hangar on Windows and opens it at once might meet the same exit. Trying again for a few seconds would cover it, at the cost of a slower start in that case; left as it is, Hangar would have to be opened a second time.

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
- Open at Login is kept in Hangar's own settings; on start Hangar writes the login item again when it was taken away (on Windows the installer's uninstall step deletes it on updates from its window).
- Open at Login is also a switch in Settings and in the tray's right-click menu, not only an item of the window's menu. On Windows, Settings say where closing and minimizing the window go: closing leaves Hangar in the tray (on unless turned off), minimizing puts it in the tray (off unless turned on).
- Open at Login lets the person choose how Hangar starts: in the tray (on macOS, without the window), with the window minimized, or with the window shown.
- Open at Login turned off in Windows' own Startup apps (Task Manager, Settings) stays off: Hangar keeps that choice and Settings show it off. Hangar writes the login item again only when it was taken away.
- A Claude session in a herdr terminal comes back after a restart in the terminal hc brings back for it, the same one: the account's session hooks tell the terminal how to resume it, and hc runs that itself. Hangar never types into a terminal, so there is no restore button, card or setting.
- The session hooks follow Settings' "Restore Claude sessions in herdr terminals": on, Hangar puts them in the settings.json of every account that isn't hidden, only where hc answers; off, it takes them out of all. A hidden account has none. Hangar writes them when it opens and when the switch, the hc path or an account changes, never again on its own while open: hooks taken out by hand stay out until then. There is no switch per account.
