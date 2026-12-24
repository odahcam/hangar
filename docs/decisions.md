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

## Clocks of the account's machines (issue #15)

- Hangar compares the clocks of two devices and tells the person when they are out of sync: it suggests adjusting the clock, and requires it when the difference is larger than the window.
- The window is 60 s, down from 120 s: a relay clock further than that from the machine's own isn't what its calls are timed by.
- Each machine measures its clock against the relay's when it connects, and sends the measure with every call and answer, refusals included. The difference between two measures is how far apart the two clocks are; the machine further from the relay's clock is the one to adjust.
- A clock that is set while Hangar is connected makes it connect again, which measures it again.

Not decided; what the code does meanwhile, and the other ways:

- **From how far apart the adjustment is suggested.** Now 30 s, half the window. Less (5 s, say) warns sooner, about differences that change nothing in use; suggesting only past the window leaves one warning, the required one.
- **What "require" does.** Now a warning that doesn't go away until the clock is set, while the calls that are too far off are refused as they already were. Hangar could also not let the person pick that machine: nothing fails halfway, but a difference that calls would still survive (45 s to each side of the relay's clock) closes the machine too.
- **Where it shows.** Now the required one is a bar over every tab, and both are in Settings › Your machines, by the machine. Settings alone is quieter, and the person finds out when a call fails.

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
