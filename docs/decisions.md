# Decisions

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
- Open at Login is kept in Hangar's own settings; on start Hangar writes the login item again when it was taken away (on Windows the installer's uninstall step deletes it on updates from its window).
- Open at Login is also a switch in Settings and in the tray's right-click menu, not only an item of the window's menu. On Windows, Settings say where closing and minimizing the window go: closing leaves Hangar in the tray (on unless turned off), minimizing puts it in the tray (off unless turned on).
- Open at Login lets the person choose how Hangar starts: in the tray (on macOS, without the window), with the window minimized, or with the window shown.
- Open at Login turned off in Windows' own Startup apps (Task Manager, Settings) stays off: Hangar keeps that choice and Settings show it off. Hangar writes the login item again only when it was taken away.
- A Claude session in a herdr terminal comes back after a restart in the terminal hc brings back for it, the same one: the account's session hooks tell the terminal how to resume it, and hc runs that itself. Hangar never types into a terminal, so there is no restore button, card or setting.
