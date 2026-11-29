# Decisions

## Machines and herdr

- Every machine runs its own Hangar (lightfury, hamburguer, gl-lb). Each Hangar notes and restores the herdr terminals of its own machine only; another machine's terminals (`machine/t7` in hc) are left to that machine's Hangar.
- Hangar never opens a session of another machine through herdr. Acting on another machine goes through remote control: the Cloudflare relay to that machine's Hangar, which acts there.
- Settings' Terminal description names every terminal app Hangar knows (Terminal, iTerm2, Ghostty, WezTerm, Windows Terminal, herdr) on any OS.
- Remote (PR 5): with another machine picked, Resume's menu lists that machine's terminals and shells and Resume opens with its default; the "Restore in herdr" button shows and restores that machine's recovered terminals. The relay allows reading the openers and the herdr status, resuming with an opener and restoring; Settings (openers, herdr, accounts) stay out of the relay.
