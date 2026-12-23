# BG Tracker for Linux

A native Linux overlay for **Hearthstone Battlegrounds**: opponents' ratings next to
their portraits, their last seen boards, a minion list by tier / tribe / keyword,
comp guides, lingering-buff counters, session MMR tracking and combat odds.

![Minion list with the card on hover (new look)](docs/images/minion-list.png)

## What's new in v0.12.0

- **Obsidian, a new look**, optional and **hidden in the settings for now**: the
  classic look stays the default until you switch it on in ⚙ Settings → Look &
  layout → Look. It brings one column next to the leaderboard (the lobby's tribes in
  and out, your deity, the anomaly, and your session with a rating graph and your last
  games), buttons at the top right with a ☰ menu, a narrower minion list, and boxless
  tier shields by the portraits. Feedback welcome!
- For everyone: **search** in the minion list, **Trinkets**, **Dark Gifts** and
  **Timewarped** tabs, **pin** an opponent's last-seen board with a click (with their
  trinkets and Dark Gifts), **match history** for 200 games with a recap of each,
  **patch notes** in the app, and settings **search**, **presets** and **export /
  import**.
- From trueneu (#16–#19): the Mission keyword, pinning whole groups, a fodder counter
  and a fixed Ancestral Automaton counter. Thanks!

| | |
| --- | --- |
| ![The new look's column](docs/images/column.png) | ![Top-right buttons and the menu](docs/images/top-menu.png) |

![Match history](docs/images/match-history.png)

## What's new in v0.11.6

- **Last opponent marker** and a **fixed free refresh counter**, contributed by
  trueneu (#15, #14). Thanks!
- **Tier 7** is always in the minion list, also in games where the tavern stops at 6
  (cards, heroes and anomalies bring tier 7 minions into many of them).
- In solos, the odds box's damage and lethal numbers follow the game's **damage cap**
  (5, 10, 15, then none with four players left).

![Tier 7 in the minion list](docs/images/tier7.png)

## What's new in v0.11.5

Shop rings fixes: the tavern spell now counts in Bob's row (rings were half a card
off; use Settings → Reset rings once if you moved them to compensate), rings work on
the first turn, and Varden Dawngrasp's copied minion is placed correctly. A **Clear
pins** button in the minion list unpins everything at once. In layout mode the "your
warband last game" window shows up too, so it can be moved and resized. The session
recap now stays up in the Battlegrounds menu as well, not only during games.

![Clear pins in the minion list](docs/images/clear-pins.png)

## What's new in v0.11.4

Fix: triples per tier no longer all land on tier 1.

![Triples per tier in the timeline](docs/images/board-triples.png)

## What's new in v0.11.3

Hovering an opponent you haven't fought yet shows the last-seen board popup too: their
tier timeline, triples per tier and main tribe, with "Not fought yet" for the board.

![An opponent not fought yet](docs/images/board-not-fought.png)

## What's new in v0.11.2

Fixes a start-up bug: when the tracker started after Hearthstone but before its first
game (as it does after an auto-update), the menu, the odds box and the last-seen
boards stayed missing for the whole session (issues #8, #11).

![The odds box and last-seen board, back after an update](docs/images/odds-box.png)

## What's new in v0.11.1

- **Triples per tier** in the last-seen board's tier timeline (issue #10).
- **Move and resize the last-seen board** in layout mode (⇲): drag it, mouse wheel
  for size (issue #13).
- **Faster start**: the overlays no longer wait for the leaderboard or the card
  list downloads (issue #12).
- **Fixes**: last-seen boards are kept for every opponent you've fought, odds or
  not (issues #8, #11), and late in a game a fight still playing on screen no
  longer counts as a second fight.

Details in the [patch notes](CHANGELOG.md).

![Triples per tier in the timeline](docs/images/board-triples.png)

![The last-seen board in layout mode, made bigger](docs/images/board-layout.png)

## What's new in v0.11.0

**Combat odds overhaul.** The latest Firestone simulator with this season's cards, a
card list that updates itself daily, and a much fuller fight input (enchantments,
per-game counters, tiers and health for both players), so the odds now match what
HDT and Firestone calculate. The odds box warns when it can't be sure (e.g. the
opponent has a secret). Details in the [patch notes](CHANGELOG.md).

![Odds box with a warning](docs/images/odds-warning.png)

## What's new in v0.10.0

A new look, closer to hsbg.cards, with the old one kept as an option everywhere.
All changes are in the [patch notes](CHANGELOG.md).

- **Settings window** (⚙ on the control bar): every overlay and every counter can be
  switched on and off, looks picked, panels reset.
- **Tavern tier and main tribe next to every portrait**, and the lobby's tribes in a
  row at the top-left.
- **Last-board hover redone**, with a **tier timeline** (the turn each opponent
  reached each tier), their triples and main tribe.
- **Odds box** at the top: win / tie / loss, damage and lethal chances; click to fold.
- **Session recap** with your last games; **hover one for its final warband**. Your
  last game's warband also shows for Timewarped Thief / Master Thief.
- **Counters** as tiles or pills, each on, off for this game, or off for good; any of
  them can have its own place. New: **gold spent this turn / this game**.

| | |
| --- | --- |
| ![Settings window](docs/images/settings.png) | ![Tiers and tribes next to the portraits](docs/images/tribes-tiers.png) |
| ![Last-board hover, classic and new](docs/images/last-board-looks.png) | ![Odds box, open and folded](docs/images/odds-box.png) |
| ![Session recap and last game's warband](docs/images/recap-warbands.png) | ![Counters: tiles, pills, pills with names](docs/images/counters.png) |

## Why this exists

Linux players don't have a good native Battlegrounds tracker. HDT and Firestone are
Windows apps; running them under Wine next to the game is fiddly and breaks often.

I found the open-source [Battlegrounds Tracker for Linux](https://codeberg.org/steffektif/battlegrounds-tracker-linux)
by **steffektif**, which already had a solid base (log parsing, opponent boards,
hero stats, combat odds), but I was missing too many of the things I use every
game: opponent MMR, the minion list, lingering-buff counters, session tracking and
more. So I forked it and started adding them. This repo is that fork.

It is a fan project. It is not made by, or affiliated with, Blizzard, HSReplay/HDT
or Firestone.

## Features

**Opponents**
- **Names and ratings on the portraits** (like Firestone). Every player's name and
  MMR (8,000+, from Blizzard's public leaderboard) appears in a small tag over their
  portrait as soon as the game starts; players below 8,000 say so. The **MMR** button
  turns it off.
- **Tavern tier and main tribe next to each portrait** (like hsbg.cards): a tier
  shield and the tribe the player's board leans on with how many of it ("Pirates 5"),
  the same things the game's tooltip shows on hover, always visible. The lobby's
  tribes sit in a row at the top-left. Icons are card art, letters or symbols, your
  pick (in ⚙ settings). Needs memory reading.
- **Last opponent:** crossed swords next to the portrait of the opponent you
  fought most recently.
  Move and resize the swords in layout mode, or switch them off in Portraits & lobby settings.
- **Last seen board on hover.** Hover an opponent's portrait and their board from the
  last time you saw it pops up, drawn like the game's board: art, attack/health,
  tavern tier, golden frame, taunt, divine shield, reborn, venom, windfury. Above the
  board: **a tier timeline** with the turn they reached each tier, to judge tempo
  against tiering, plus their name and rating, triples and main tribe. The earlier
  look is still there as an option.
- **Pin a board:** click a portrait and its last-seen board stays up until you click
  it again. It lists the trinkets that player's fights have shown, and marks minions
  carrying a Dark Gift.
- **Opponents panel** (OP) with everyone's last boards. *(from the original project)*

![Names and ratings on the portraits (new look)](docs/images/portrait-ratings.png)
![Last seen board, pinned, with trinkets and a Dark Gift (new look)](docs/images/last-board.png)
![Tiers and tribes next to the portraits, in the three icon styles](docs/images/tribes-tiers.png)
![Last-board hover: classic look (top) and the new look with the tier timeline](docs/images/last-board-looks.png)

**New look (optional)**
- **Obsidian**: switch it on in ⚙ Settings → Look & layout. One column next to the
  leaderboard with the turn, the lobby's tribes in and out, your deity in Aberration
  lobbies, the anomaly when there is one, and your session (rating graph, last games
  with hero, place and MMR change). Buttons at the top right for match history, hero
  guide, layout mode, patch notes and the ☰ menu, in the order you like. Accent
  colour, tribe and keyword styles, and how solid the boxes by the portraits are, are
  all settings. The classic look stays the default.

**Minion list** (ML), like HDT's and Firestone's
- **Search**: click the field and type a name, tribe, keyword or `t4`. An optional
  hotkey opens it from the game.
- **Trinkets** (yours, seen on opponents, all), **Dark Gifts** and **Timewarped**
  cards, each in its own tab.
- Buttons for tavern tiers, the lobby's five tribes and keywords (Battlecry,
  Deathrattle, End of Turn, Rally, Start of Combat, Avenge, Divine Shield, Taunt,
  Reborn, Magnetic, Blood Gems, spell synergy, and **Eco**: cards that make you
  richer, like gold, cheaper or free refreshes, extra cards or bodies, sell value),
  tavern spells and comp guides.
- A tier shows its minions grouped by tribe (spells at the bottom); a tribe or
  keyword shows its minions grouped by tier. Only the lobby's tribes are listed.
- Minions Bob is offering right now are highlighted.
- Hover a minion to see the full card and its golden version, plus its text.

**Comp guides** (CG), from HSReplay (the guides on the HDT / HSReplay site)
- Each comp with its tier, tribe, difficulty and signature minion; comps for tribes
  not in your lobby go to the bottom.
- Click a comp for its core and add-on minions, when to commit and how to play.

![Counters: tiles, pills, pills with names](docs/images/counters.png)
![Odds box, open and folded](docs/images/odds-box.png)
![Rings around pinned shop cards (top); layout mode rings every card, with the Shop row bar to line them up (bottom)](docs/images/halos.png)
![Session recap: hover a game for its warband (top); last game's warband for a Timewarped Thief (bottom)](docs/images/recap-warbands.png)
![Comp guides](docs/images/comps.png) ![A comp](docs/images/comp-guide.png)

**Your game**
- **Counters:** lingering buffs and economy that the game hides, each as its own small
  tile with a card picture, shown once they have a value: Blood Gem, tavern spell,
  Elemental, Pirate and Volumizer buffs, gold next turn, free refreshes, fodders in the
  next refresh, **gold spent this turn** (Lovesick Balladist) and **this game** (Thorim,
  the 45-gold Timewarp hero), plus "this game" tallies. Tiles or round pills (a
  setting). Any counter can be switched off, for one game or for good, in ⚙ settings
  or in layout mode.
- **Rings around pinned cards in the shop** *(test feature, off by default; Settings →
  Minion list)*: right-click a minion or a tribe heading in the minion list to pin it,
  or pin a comp's core cards from its guide. Pinned cards in Bob's shop get a gold
  ring, which helps in fast-rolling builds. If the rings don't sit on the cards on
  your screen, open layout mode while the shop is up: every card gets a ring and a
  gold **Shop row** bar appears under them. Drag the bar to move the rings, scroll on
  it to make the row bigger or smaller (Settings → Minion list → Reset rings undoes it).
- **Session recap** (left of the leaderboard, like hsbg.cards): your rating at the
  start of the session and now, and your last games with hero, place and rating
  change. **Hover a game to see its final warband.** The tracker keeps your last 200
  games in `~/bglnx-tracker/history.json`. The classic session panel (today's
  summary) is still an option.
- **Last game's warband for Timewarped Thief / Master Thief:** while one is offered
  or in your hand, your warband from last game shows at the top (at 20/20 for the
  Thief), so you know what you'd Discover from.
- **Combat odds** against your next opponent, in a box at the top like other trackers:
  win / tie / loss, your and their average damage, and both lethal chances. Click it
  to fold it to one line. Uses the latest Firestone simulator with an up-to-date card
  list; a ⚠ line says when the odds can't be sure (an opponent's secret). Every
  fight's odds and real result are saved to `~/bglnx-tracker/odds-history.jsonl` (the last 1000 fights).
  *(needs Node.js; the classic panel is still an option)*
- **Match history:** your last 200 games, your rating over time, and for each game
  the best turn, damage per fight, tiers, triples and the final board. Older games are
  read from Hearthstone's earlier logs. In Settings → Match history, or a button in
  the new look.
- **Hero stats** during hero selection (HG). *(from the original project, uses HSReplay)*
- **Turn counter.** *(from the original project)*

**Duos** (early support)
- Detected automatically. The minion list includes Duos-only cards (and leaves them
  out in solo), and ratings come from the Duos leaderboard, listed in the Lobby MMR
  box (the portrait tags don't know the Duos leaderboard layout yet).
- Combat odds are off in Duos for now (the simulator input doesn't include
  teammates' boards yet).

**Quality of life**
- Movable and resizable panels, remembered per panel.
- 2x size on 4K screens automatically, with a manual size option.
- Updates itself from this repo's releases (never mid-game).
- Quits 15 seconds after Hearthstone closes.

What changed in each version: [CHANGELOG.md](CHANGELOG.md) (also on each
[release](https://github.com/HeIIKaiser/bg-tracker-linux/releases)).

## Requirements

- Linux, 64-bit (x86-64).
- Hearthstone running through **Steam/Proton, Lutris or Bottles** (Battle.net under
  Wine). The tracker finds the game's log folder in all three.
- A desktop: **GNOME** (works through XWayland), or **KDE, Sway, Hyprland** (through
  the layer-shell overlay protocol).
- **Optional:** Node.js 18+ for combat odds (`brew install node` on Bazzite or other
  systems with Homebrew, or your distro's `nodejs` package).

## Install

1. Download **`BG_Tracker_MMR-x86_64.AppImage`** from the
   [latest release](https://github.com/HeIIKaiser/bg-tracker-linux/releases/latest).
2. Make it executable and run it:
   ```sh
   mkdir -p ~/Applications
   mv ~/Downloads/BG_Tracker_MMR-x86_64.AppImage ~/Applications/
   chmod +x ~/Applications/BG_Tracker_MMR-x86_64.AppImage
   ~/Applications/BG_Tracker_MMR-x86_64.AppImage
   ```
3. Start (or restart) Hearthstone. On the first run the tracker turns on the game's
   logging (`log.config`); Hearthstone only picks that up when it starts, so if it
   was already running, restart it once.
4. Allow memory reading (next section). Strongly recommended.

You can start the tracker before or after Hearthstone. It closes itself 15 seconds
after the game does.

### App launcher / dock icon (optional)

```sh
mkdir -p ~/.local/share/applications ~/.local/share/icons
curl -L -o ~/.local/share/icons/bg-tracker.svg \
  https://raw.githubusercontent.com/HeIIKaiser/bg-tracker-linux/main/assets/battlegrounds-tracker.svg
cat > ~/.local/share/applications/bg-tracker.desktop <<EOF
[Desktop Entry]
Type=Application
Name=BG Tracker
Exec=$HOME/Applications/BG_Tracker_MMR-x86_64.AppImage
Icon=$HOME/.local/share/icons/bg-tracker.svg
Categories=Game;
Terminal=false
EOF
```
"BG Tracker" then shows up in your app list; on GNOME right-click it and choose
**Pin to Dash**. (Gear Lever, on Flathub, can do the same for any AppImage.)

## Permissions: what to allow and why

### Reading the game's memory (recommended)

HDT and Firestone read a few things straight out of Hearthstone's memory, because
the game doesn't write them to its log: the lobby's tribes, every player's name,
which portrait you're hovering, which screen you're on and your exact rating after a
game. This tracker does the same. Under Proton/Wine, Hearthstone is a normal Linux
process, so its memory can be read through `/proc/<pid>/mem`. It is **read-only**;
nothing is ever written to the game.

Linux only allows one program to read another program's memory when the kernel
setting `kernel.yama.ptrace_scope` is `0`. Check yours:

```sh
cat /proc/sys/kernel/yama/ptrace_scope
```

If it prints `1` (or more), allow it permanently with:

```sh
echo 'kernel.yama.ptrace_scope = 0' | sudo tee /etc/sysctl.d/60-bg-tracker.conf
sudo sysctl --system
```

What this means: any program running as your user can then read the memory of your
other programs (many distros ship with `0` already). To undo it, delete
`/etc/sysctl.d/60-bg-tracker.conf` and reboot.

To check that it works, start a Battlegrounds game and run:

```sh
~/Applications/BG_Tracker_MMR-x86_64.AppImage --memory-probe
```

It prints each step and ends with the lobby's tribes and player names.

**Without memory reading** everything still works, with fallbacks: the lobby's
tribes are worked out from the minions you see, ratings are read by hovering a
portrait (the tracker reads the name from the tooltip with OCR) and shown in a
"Lobby MMR" box, and the menu is recognised from the screen.

### Network access

The tracker downloads:
- the Battlegrounds leaderboard (8,000+) from Blizzard's public website, every 5 minutes;
- card data and card images from HearthstoneJSON, and golden card images from
  Firestone's public image server (cached on disk);
- comp guides and hero stats from HSReplay;
- new versions from this repository's GitHub releases.

Nothing about you is uploaded, except what the original project's hero-stats
feature sends to HSReplay to get a trial token (your game account id).

### Hearthstone's log files

The tracker adds a `log.config` to Hearthstone's folder so the game writes
`Power.log`, the same file HDT uses. That's all it changes.

## Using it

### Control bar (top right of the game)

| Button | What it does |
| --- | --- |
| **Turn** | Current turn. |
| **HG** | Hero stats (during hero selection). |
| **CG** | Comp guides (opens the minion list's Comps view). |
| **OP** | Opponents panel with everyone's last boards. |
| **ML** | Minion list on/off. It shares the right side with HG; opening one puts the other away. |
| **MMR** | Opponents' ratings on/off (next to the portraits, or the hover badge and Lobby MMR box). |
| **Tribes** | Tier and tribe next to the portraits on/off (icon style in ⚙). |
| **⇲** | Layout mode: move and resize panels (see below). Click again when done. |
| **↺** | (in layout mode) Put every panel back to its default place and size. |
| **⚙** | Settings window (below). |

In the new look (Obsidian), the control bar gives way to a few buttons at the top
right: **match history**, **hero guide**, **layout mode** (gold while it's on; click
again when done), the **update bell** and the **☰ menu** with everything else
(opponents list, show or hide panels, settings, …). Reorder or hide them in ⚙
Settings → Look & layout.

### Moving and resizing panels

Click **⇲**. Every panel gets a dashed outline and takes the mouse:
- **drag** a panel to move it;
- **scroll the mouse wheel** over a panel to make it bigger or smaller (50%–250%);
- click **↺** to reset everything.

The card preview of the minion list shows a sample card in layout mode, so it can be
moved and resized too.

Layout mode also lists every counter, including the ones with nothing to show yet.
Click one (without dragging) to switch it: **shown → off this game → off for good →
shown**. "Off this game" comes back in the next game; "off for good" is saved.

Click **⇲** again to finish. Positions and sizes are saved per panel and kept relative
to the game window, so they survive restarts and resolution changes. Outside layout
mode, display-only panels let clicks through to the game; the control bar and the
minion list take clicks.

Layout mode currently works on GNOME (the XWayland overlay). On KDE, Sway and
Hyprland the panels sit in their default spots.

### Minion list

Click a tier number, a tribe or a keyword to open that list; click it again to close
it. Hover a minion for the card (normal and golden) and its text. Minions in Bob's
tavern right now are highlighted in gold. Your current tier is underlined.

### Opponents

With memory reading allowed, ratings sit next to the portraits on their own. Without
it, hover a portrait for a moment: the name is read from the tooltip and the rating
appears in a badge and the "Lobby MMR" box. Hovering a portrait also shows that
opponent's last seen board.

Right of each portrait: the player's tavern tier (stars on the shield) and the tribe
most of their board has, with the count. No tribe icon means a tie or a mixed board,
as in the game's tooltip. It's what the game knows from the last fight, so it can be
a turn behind. Shown in solo games; Duos gets only the lobby tribes row for now.

## Settings

Click **⚙** on the control bar (or Settings in the ☰ menu with the Obsidian look).
The settings window has a search field over every setting and a page per area:

- **Look & layout:** Classic or Obsidian, accent colour, snapped column or loose
  panels, tribe style (text, icons, in-game images), keyword style (text, icons),
  what the column shows (in/out tribe rows, deity, anomaly, rating graph), and
  **presets**: save the current settings under a name, or export / import them as a
  file.
- **General:** overall size (Auto / 1x / 2x, applies after a restart, with a Restart
  now button), layout mode and reset.
- **Portraits & lobby:** names and ratings, tier and main tribe, lobby tribes row.
- **Counters:** on/off, look (tiles or pills, names on pills), and every counter
  On / This game / Off ("This game" comes back next game) and **In the block / Own
  place**. Counters in the block move and resize together and close up as they come
  and go; one with its own place is moved and resized on its own in layout mode.
- **Opponents' last boards:** on/off, look (new or classic), click-to-pin, Dark Gift
  marks.
- **Session & odds:** session panel (new recap or classic), last game's warband for
  Thieves, combat odds on/off and style (new box or classic).
- **Minion list:** search hotkey (off by default), Timewarped cards in the tier
  lists, pinned cards.
- **Match history:** open it, read old logs again.
- **App & updates** (automatic updates, links).

Changes apply right away and are saved in `~/bglnx-tracker/layout.json`. The window
stays above the game while open; click back into the game whenever you like.
When a part gets a new look, the old one stays as an option.

![Settings window](docs/images/settings.png)

### Environment variables

Most people never need these. Set them in the environment before starting the
tracker, e.g. `BGT_MINIONS=0 ~/Applications/BG_Tracker_MMR-x86_64.AppImage`.

| Variable | Default | What it does |
| --- | --- | --- |
| `HEARTHSTONE_LOG` | found automatically | Path to Hearthstone's `Logs` folder or `Power.log`, if it's somewhere unusual |
| `BGT_MEMORY` | on | `0` stops reading the game's memory |
| `BGT_MMR` | on | `0` turns ratings off |
| `BGT_REGIONS` | `EU,US,AP` | Leaderboard regions to load; the first wins when names collide |
| `BGT_MINIONS` | on | `0` hides the minion list |
| `BGT_SESSION` | on | `0` hides the session panel |
| `BGT_AUTO_UPDATE` | on | `0` turns off update checks |
| `BGT_QUIT_WITH_GAME` | on | `0` keeps the tracker running after Hearthstone closes |
| `BGT_OVERLAY` | auto | `x11` or `layer-shell`, to override the desktop detection |
| `BGT_MMR_DEBUG` | on | `0` stops saving OCR crops (fallback mode only) |
| `BGT_TESSERACT` | bundled | A different `tesseract` binary for the OCR fallback |

## Files

| Where | What |
| --- | --- |
| `~/bglnx-tracker/layout.json` | Panel positions and sizes, overall size, minion list on/off |
| `~/bglnx-tracker/session.json` | Today's games and ratings |
| `~/bglnx-tracker/cache/` | Leaderboards from the last run (used at start until the new download is done) |
| `~/bglnx-tracker/logs/tracker.log` | Log of this run (`tracker.log.1` is the previous run) |
| `~/bglnx-tracker/mmr-debug/` | OCR crops (fallback mode only) |
| `~/.cache/battlegrounds-tracker/` | Card images |
| `~/.local/share/battlegrounds-tracker/` | Card data, last-board history |

## Troubleshooting

- **Nothing shows in game.** Restart Hearthstone once after the tracker's first run
  (it needs `log.config`). Check `~/bglnx-tracker/logs/tracker.log` for the log path
  it found; set `HEARTHSTONE_LOG` if it's wrong.
- **Ratings only on hover / "Lobby MMR" box / tribes show "?".** Memory reading isn't
  working: see *Permissions*, then run `--memory-probe` in a game.
- **Panels too small or too big.** Use the size button (A/1x/2x) for everything, or
  layout mode (⇲ + mouse wheel) for single panels.
- **Combat odds say "Install Node.js".** Install Node.js 18+ (see *Requirements*).
- **A Hearthstone patch broke something memory-related.** The tracker falls back to the
  OCR/inference paths automatically; open an issue with the `--memory-probe` output.

Useful log lines:
```sh
grep -a -E "Panel size|Memory:|Lobby tribes|MMR:" ~/bglnx-tracker/logs/tracker.log | tail -30
```

## How it works

- **Power.log**: the game's own log, parsed live: boards, stats, tags behind the
  counters, placements, turns. Exact and patch-proof, so it's used wherever possible.
- **Game memory** (read-only): the walk follows Firestone's open-source reader
  ([unity-spy-.net4.5](https://github.com/Zero-to-Heroes/unity-spy-.net4.5), MIT):
  `mono-2.0-bdwgc.dll` → Mono root domain → `Assembly-CSharp` → `GameState`,
  `SceneMgr`, `PlayerLeaderboardManager`.
- **Blizzard's public leaderboard** for ratings (it only lists 8,000+).
- **OCR fallback** (bundled tesseract) on the portrait tooltip and the menu rating,
  using X11 window capture (no screenshots flashing on GNOME).
- **GNOME** has no layer-shell protocol, so there the UI runs under XWayland and places
  its own override-redirect windows above the game.
- Built in Rust with GTK4, packaged as an AppImage by GitHub Actions on every change.

## Building from source

```sh
# Rust (stable), GTK4 and gtk4-layer-shell development packages, tesseract, Node.js 22
cargo build --release
cargo test -- --skip test_default_log_path --test-threads=1
./scripts/build-appimage.sh
```

Releases: add the patch notes under `## v<version>` in `CHANGELOG.md`, bump `version`
in `Cargo.toml` and push to `main`; the workflow in
`.github/workflows/release.yml` builds the AppImage and publishes `v<version>`.
More notes for developers are in [FORK.md](FORK.md) and [docs/](docs/).

## Credits

- **steffektif**: the original [Battlegrounds Tracker for Linux](https://codeberg.org/steffektif/battlegrounds-tracker-linux)
  (MIT), which this fork builds on.
- **[trueneu](https://github.com/trueneu)**: the last-opponent marker (#15), the
  free refresh counter fix (#14), pinning whole groups (#16), the Mission keyword
  (#17), the fodder counter (#18) and the Ancestral Automaton fix (#19), plus bug
  reports, logs and testing that shaped many of the fixes since v0.9.
- **[Tantrum's Battlegrounds Toolkit](https://github.com/RTantrumR/Tantrums-Battlegrounds-Toolkit)**
  (hsbg.cards): ideas behind the settings window and the new look.
- **Firestone / Zero-to-Heroes**: the battle simulator behind the combat odds
  ([@firestone-hs/simulate-bgs-battle](https://www.npmjs.com/package/@firestone-hs/simulate-bgs-battle), MIT),
  the open-source memory reader this one follows
  ([unity-spy-.net4.5](https://github.com/Zero-to-Heroes/unity-spy-.net4.5), MIT, based on
  [UnitySpy](https://github.com/hackf5/unityspy) by **hackf5**), the minion list and
  portrait tag designs, and golden card images.
- **HearthSim** ([HDT](https://github.com/HearthSim/Hearthstone-Deck-Tracker),
  [HSReplay](https://hsreplay.net/), [HearthstoneJSON](https://hearthstonejson.com/)):
  the features that inspired this, card data and art, comp guides and hero stats.
- **Tesseract OCR** (Apache-2.0), **GTK** (LGPL) and the other libraries bundled in the
  AppImage. The full list with licenses is in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
- **Blizzard**: the public leaderboard. Hearthstone® is a trademark of Blizzard
  Entertainment; this project is not affiliated with or endorsed by Blizzard.

## License

MIT, see [LICENSE](LICENSE).
