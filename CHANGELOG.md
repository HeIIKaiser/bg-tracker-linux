# Patch notes

The tracker updates itself; these are the changes in each version.

## v0.12.3 (2026-12-25)

- **Minion list width is a setting** (Settings → Minion list → Size), and the new
  look's list starts wider than before. The card pictures on each row grow and shrink
  with it, so names keep their room; long names shorten instead of stretching the list.
  Thanks trueneu (#21).
- **Timewarped tab shows the current pool first.** The card list has every Timewarped
  card ever made; the tracker now remembers which ones show up in your games (older
  logs included) and lists those first, with the rest behind "Not seen in your games
  lately". Timewarped cards under the tier lists are only the ones seen lately. Rows
  drop the "Timewarped" in front of each name; the hourglass already says it.
- Fix: a won game could be saved as 2nd. When the game reported the win, the
  leaderboard sometimes hadn't moved you to 1st yet; a win now always counts as 1st.

## v0.12.2 (2026-12-24)

- Fix: the panels still disappeared during the last fight. The hold from v0.12.1
  started only once the end was shown, but the panels already hid when the log had
  the result; it now starts with the result. Without memory reading the panels stay
  for 60 seconds.

## v0.12.1 (2026-12-24)

- **No spoilers at the end of a game.** The tracker knows the result before the last
  fight has played out. The panels now stay up, unchanged, until you leave the game
  screen: the column and session don't show your placement or MMR change, and the
  names, ratings, tier shields and minion list don't disappear early. Without memory
  reading, they stay for 45 seconds after the result.

## v0.12.0 (2026-12-23)

### A new look, Obsidian (optional, off for now)

The new look is **hidden in the settings for now** while it gets more testing: the
tracker keeps its classic look until you switch it on in ⚙ Settings →
**Look & layout** → Look → **Obsidian**. You can switch back at any time, and almost
every part of it can be turned on or off on its own. Feedback is very welcome on
GitHub.

- **One column next to the leaderboard**: the turn, the lobby's tribes (the ones in
  the game, and on a second row the ones that are out), your **deity** in Aberration
  lobbies (C'Thun, N'Zoth or Y'Shaarj) with what it does, the **anomaly** with its
  text when there is one, and your **session**: rating, a **rating graph**, and your
  last games with hero, place and MMR gained or lost (hover one for its final
  warband). Prefer separate panels? Settings → Panels → Loose.
- **Buttons at the top right**: match history, hero guide, layout mode, the update
  bell and the **☰ menu** (opponents list, reset session, search, show or hide
  panels, reset panel positions, settings, patch notes, GitHub and Ko-fi). Reorder
  them or switch any of them off in Settings; a switched-off button moves into the
  menu.
- **A narrower minion list** with its buttons in tidy rows: tiers, card lists,
  tribes, and the keywords in two rows of seven. Tribe buttons as text, icons or the
  in-game images, keyword buttons as text or icons (Settings → Minion list).
- **Names and ratings** line up on their right edge, a bit further off the heroes'
  faces, and the **tier shields and tribes** next to them have no box behind them.
  How solid both backgrounds are is up to you (Settings → Portraits & lobby).
- Separate styles for tribes (text, icons, in-game images) and keywords (text, icons),
  and an accent colour.

### New for everyone

- **Search in the minion list.** Click the field and type a name, tribe, keyword or
  `t4`; the list filters as you type. A hotkey (F2–F9) can open it from the game too;
  it's off by default (Settings → Minion list).
- **Trinkets, Dark Gifts and Timewarped** tabs in the minion list. The Trinkets tab
  also lists yours and the ones seen on opponents. Timewarped minions and spells can
  also show under their tier, marked with an hourglass.
- **Pin a last-seen board**: click an opponent's portrait and their board stays up
  (click again or ✕ to close; clicks go through to the game). The board lists the
  trinkets their fights have shown, and minions with a **Dark Gift** get a purple mark
  (hover it for the gift). In the new look, portraits get a small gold badge with how
  many trinkets you've seen.
- **Match history**: your last 200 games with your rating over time and, for each
  game, the best turn, damage dealt and taken per fight, when you reached each tier,
  triples and the final board (Settings → Match history, or its button in the new
  look). Games from Hearthstone's older logs are read in once, in the background.
- **Patch notes inside the app** (Settings → App & updates, or the bell in the new
  look), with a restart button once an update is ready.
- **Settings**: a search field over every setting, **presets** you can save and switch
  between, and **export / import** of all settings to a file (to keep, or to share).
  In the new look, an option hides counters while they're at 0.
- Fix: the rating change of a game could go missing when the game showed your new
  rating before the tracker had stored the game.

### Thanks

From **trueneu** (#16–#19), thanks again for the contributions:

- **Mission** keyword in the minion list.
- **Pin whole groups**: right-click a tier, tribe or keyword in the minion list.
- **Fodders next refresh** counter: the fodder added to each of your next three
  refreshes.
- **Ancestral Automaton** counter fixed; it now counts every Automaton summon.

## v0.11.6 (2026-12-21)

From trueneu — thanks for the first contributions!

- **Last opponent marker** (#15): small crossed swords next to the portrait of the
  opponent you fought last (handy with Tess). Switch it off in ⚙ Settings →
  Portraits & lobby; move and resize it in layout mode.
- **Free refresh counter fixed** (#14): it now shows every free refresh, including
  the ones from the 1-cost tavern spell (Leaf Through the Pages), which were missed.

Also in this version:

- **Tier 7 is always in the minion list.** It used to show only in games where the
  tavern itself goes up to 7, but cards, heroes and anomalies bring tier 7 minions
  into many other games. The 7 button (with its minions and tavern spells) is now
  always there; its tooltip says when this game's tavern stops at 6.
- **The odds box's damage numbers follow the damage cap** (solos). Damage dealt and
  taken, and the lethal chances, now use the cap the game itself has in place:
  5 for the first turns, then 10, then 15, and no cap once four players are left.
  Before, they showed the full board damage (e.g. 41 where the game deals 15).

## v0.11.5 (2026-12-18)

Shop rings (the pinning preview) — thanks to trueneu for the Varden log:

- **Tavern spells count in the shop row.** The log calls them `BATTLEGROUND_SPELL`,
  which the tracker didn't know, so the spell Bob offers was left out and every ring
  sat half a card off. If you moved the rings to make up for that, use **Settings →
  Reset rings** once after updating.
- **Rings on the first turn.** The animations' copy of the log starts each game a
  second time a moment later; that wiped what the tracker knew about Bob, so there
  were no rings until the second shop. The game now starts once.
- Varden Dawngrasp's frozen copy is a minion like any other in Bob's row, so with
  the two fixes above its ring (and the ones next to it) land where they should.
- **Clear pins** button in the minion list (next to the tribes, shown while
  something is pinned): unpins every minion and tribe in one click.

- **The session recap stays up for as long as you're in Battlegrounds**: in a game
  and in the Battlegrounds menu (lobby, queue), not only during games.

Layout mode (⇲):

- The "your warband last game" window now shows up in layout mode too (your last
  game, or a sample before your first), so it can be moved and resized any time.
- The last-seen board comes back if something hid it while layout mode is on
  (issue #13), and the tracker log notes where it was put, to help track down
  setups where it doesn't appear.

## v0.11.4 (2026-12-18)

- **Fixed: triples showed under tier 1 for everyone.** The log keeps an opponent at
  tier 1 until you fight them, and that stale tier was used. Triples now count for
  the tier the game shows on their portrait (tiers only go up, so the highest one
  seen wins).

## v0.11.3 (2026-12-18)

- **The last-seen board pops up for opponents you haven't fought yet**, with their
  tier timeline, triples per tier and main tribe, and "Not fought yet" where the
  board goes. Before, hovering them showed nothing: the log only learns about an
  opponent once you fight them, the game itself knows them all from the start.
- Triples per tier now count for every opponent, fought or not.

## v0.11.2 (2026-12-18)

- **Fixed: no menu, no odds and empty last-seen boards for a whole session** (issue
  #11, and the cause behind #8). If the tracker started after Hearthstone but before
  its first game — which is exactly what the restart after an auto-update does —
  it never finished its start-up and treated the whole session as if it were
  reading an old game: the game never "started", so the menu (top right) and the
  odds box stayed hidden, and boards were read too early (empty). Restarting the
  tracker by hand during a game hid the problem.

## v0.11.1 (2026-12-18)

- **Triples per tier** (issue #10). The tier timeline on the last-seen board shows
  how many triples a player made at each tier, under the turn they reached it.
- **The last-seen board can be moved and resized** (issue #13). In layout mode (⇲)
  it shows with the last board you looked at (or a sample): drag it, and use the
  mouse wheel to make it bigger or smaller, like the other panels.
- **Faster start** (issue #12). The overlays no longer wait for the leaderboard
  download or the daily card list download:
  - the leaderboard downloads in the background, several pages at a time, and
    the copy from the last run (up to 2 days old) is used until it's done;
  - the regular refresh every 5 minutes no longer pauses the overlays either;
  - with an older card list on disk the start waits at most 3 seconds for the new
    one, then goes on and finishes the download in the background. A failed
    download also falls back to the saved list now.
- **Last-seen boards are kept again** (issues #8, #11). Since v0.11.0 a fight with no
  odds (your own side empty, Duos, half a board) also lost the opponent's board, so
  hovering them showed nothing. Their board is now kept whenever it can be read,
  odds or not.
- **One fight per turn, also late in a game.** Later in a game the game decides a
  fight before the previous one has finished playing on screen, and the tracker
  counted the replay as a second fight: turn numbers doubled, the odds box was asked
  for a fight that was already over and could vanish mid-fight. Phases now follow
  the game itself; the animations only decide when the odds box flips back.
- **A game ends once.** The final fight still playing on screen no longer restarts
  "combat" after the result, which ended the game a second time.
- **Losing the final shows 2nd**, not 1st (the leaderboard updates after the result).
- **Starting the tracker between games** (including the restart after an update) no
  longer treats the last finished game as still running.
- In Duos the odds box says odds aren't available yet instead of disappearing.
- **The odds history file no longer grows forever.** `~/bglnx-tracker/odds-history.jsonl`
  keeps the last 1000 fights (about 100 KB), trimmed at the start of each game, with
  the percentages rounded to one decimal.

## v0.11.0 (2026-12-17)

**Combat odds overhaul.** Every change was checked by replaying 4 real games
(46 fights) and comparing the odds with how each fight really ended.

- **New simulator with this season's cards.** The odds now use the latest Firestone
  simulator (2.1.4), which knows the current card pool. The one used before (July
  2026) had no code for the two newest card sets, about 45% of the minions in those
  games, so they fought as plain bodies.
- **The card list stays current.** The simulator's card list used to be only as new
  as the tracker release, and the odds stop on a card they don't know, so a patch
  could switch them off until the next update. The tracker now downloads the latest
  list daily (its own card list too, instead of weekly).
- **Fights are read at the right moment every time.** In about 1 fight in 7 the game
  builds the boards later than usual; the tracker then read them after
  start-of-combat effects had already happened. It now waits for the game's own
  "fight set up" signal (what HDT uses).
- **Much fuller fight input**, matching what HDT and Firestone send:
  - the opponent's minions' enchantments (they were always missing, so the simulator
    added some aura buffs a second time);
  - per-game counters for both players: undead attack, blood gems, beetles, whelps,
    growing ooze, tavern spells, battlecries and more (the opponent's were empty);
  - the correct tavern tier and health for both players (the opponent's tier was
    always 1);
  - minion details (divine shield charges, Resilient, the values some cards store);
  - the lobby's tribes and anomaly, and your secrets.
- **Fixed: Vanessa the Ringleader's opening pick became "your hero".** For the rest of
  that game the tracker thought you were playing a minion (wrong health and tier).
- **No more odds from half-read boards.** If the boards can't be read in full, the
  odds box stays empty for that fight instead of guessing.
- **A warning when the odds can't be sure:** "⚠ Opponent has a secret" (secrets are
  hidden until they trigger) or "⚠ Few simulations finished". When the opponent's
  secret triggers, the odds re-run with it.
- **No more odds jumping mid-fight.** The old mid-fight re-run used a mix of the
  finished and the replaying fight and could show wild numbers; it's off.
- **The tracker checks itself.** Every fight's odds and real result go to
  `~/bglnx-tracker/odds-history.jsonl`, and the log keeps a running score, so wrong
  odds can be traced.

## v0.10.6 (2026-12-16)

- **Fixed: the folded odds box showed up as an empty little square** whenever one of
  the numbers was under 1% or over 99% (most fights have a tie chance under 1%). It
  now reads e.g. "Odds 62.0% · <1% · 37.6%" as intended.

## v0.10.5 (2026-12-16)

- **Combat odds are much more accurate.** The odds were often wildly off because the
  tracker read the boards too late: by then the game had already written the whole
  fight to its log, so it simulated against the minions left alive at the end (often
  just 1-2 on the opponent's side). It now takes both boards at the moment the fight
  is set up, before anything happens. Replaying 4 games of real logs, the fights
  where the real result had been given under a 15% chance went from 13 of 45 to 2 of
  38. The opponents' last boards (hover a portrait) are full boards for the same reason.
- **Hero powers are now sent to the simulator** (they were always empty), so heroes
  whose power acts in combat are simulated properly.
- **The final fight is no longer spoiled.** The game decides the result long before
  the fight has played out on screen (30-60+ seconds of animations); the tracker
  used to hide the odds, ratings and minion list right away, giving the result
  away. It now waits until the fight has finished playing.
- **Fixed: the odds box was off-centre** after folding or unfolding it.

## v0.10.4 (2026-12-16)

- **Line up the shop rings yourself**: if the rings around pinned cards don't sit on
  the cards on your screen, open layout mode while Bob's shop is up. Every card gets
  a ring and a gold **Shop row** bar appears under them: drag the bar to move all the
  rings, scroll on it to make the row (ring size and spacing) bigger or smaller, in
  small steps. Settings → Minion list → **Reset rings** puts them back.

## v0.10.3 (2026-12-16)

- **Check for updates now**: Settings → App & updates has a "Check now" button that
  shows what it found (up to date, downloading, installed), and a "Restart now"
  button once a new version is installed. Automatic checks still run on start and
  every 30 minutes.

## v0.10.2 (2026-12-16)

- **Test feature: rings around pinned cards in Bob's shop** (off by default; Settings
  → Minion list). Right-click a minion or a tribe heading in the minion list to pin
  it, or pin a comp's core cards from its guide; pinned cards in the shop get a gold
  ring. Layout mode rings every shop card so the positions can be checked. Feedback
  welcome, especially with fast rolling.

- **Fixed: tier and tribe badges covered the end of the rating tag** (the rank). The
  badges now sit right of the widest name/rating tag.
- **Fixed: the last board could be Bob's shop instead of the opponent's board.**
  Found in your game logs: at the moment a fight starts, Bob's shop minions are
  still on the table under the same owner as the opponent's fight board, and the
  tracker sometimes saved those. Only the minions created for the fight count now.
  This also made combat odds wrong in those fights.
- **Fixed: some opponents' boards were never saved** (e.g. Genn in one game, "0
  minions" for 3 seconds); when the usual lookup finds nothing in a fight, every
  minion that isn't yours is now taken as theirs.
- **Fixed: last boards for dead players could stay old.** A fight against a dead
  player's ghost uses a different hero, so their board wasn't recorded; it is now
  (the board they died with). Combat odds against ghosts use the same fix.
- A board recorded before the opponent's minions had arrived (empty) no longer
  replaces the last real one.

## v0.10.1 (2026-12-15)

- **Fixed: the last-board hover could show the wrong player's board** (an old one,
  or a board for someone you hadn't fought yet; issues #7 and #8). Two ways of
  telling which portrait you hover were fighting each other, and the one based on
  the log's leaderboard order lags behind the screen. The game's own answer (from
  memory) is now the only one used when it's available, and the fallback uses the
  game's current order.
- **Triples** in the last-board hover now come from the game log for every player
  (the game's memory only had them for portraits you had hovered).
- `--memory-find-field`: finds which part of the game holds something (for reading
  your recent games from the Battlegrounds menu next).

## v0.10.0 (2026-12-14)

- **Settings window** (⚙ on the control bar, replaces A/1x/2x), laid out like the
  hsbg.cards toolkit: General, Portraits & lobby, Counters, Opponents' last boards,
  Minion list, Session & odds, App & updates. Every overlay can be switched off,
  every counter set to On / This game / Off, and changes apply right away.
- **New look for the last-board hover**: dark and gold like the rest, the player's
  name and rating, HP, how old the board is, a **tier timeline** (the turn they
  reached each tier), their triples and main tribe. The old look stays as an option.
- **Pill counters** (option): round pills with just the picture and number, names
  optional.
- **New odds box** at the top (like HDT/Firestone/hsbg.cards): win / tie / loss with
  a bar, your and their average damage, and both lethal chances. Click to fold it.
  The classic panel stays as an option.
- **Session recap** left of the leaderboard: rating at the start of the session and
  now, and your last games (hero, place, rating change). **Hover a game for its final
  warband.** Your last 20 games are kept.
- **Last game's warband** shows while a Timewarped Thief (at 20/20) or Master Thief
  is offered or in your hand.
- **Counters move as one block**; any counter can get its **own place** instead
  (settings → Counters), then it's moved and resized on its own.
- **Tavern tier and main tribe next to every portrait**, like hsbg.cards: a tier
  shield, and the tribe the player's board leans on with how many of it (a pirate
  icon and "5"). The game shows this on hover; now it's always there. Needs memory
  reading; solo games only for now.
- **Lobby tribes row** at the top-left: the five tribes in this game.
- **Pick your icon style** in settings: card art, letters or symbols. The new
  **Tribes** button turns tiers and tribes on the portraits on and off.
- **Tier progression** in the last-board hover: the turn each opponent reached each
  tavern tier ("T2 turn 2 · T3 turn 4 · T4 turn 6"), like HDT and Firestone.
- **Counters redone as separate tiles** with card pictures instead of one box of text.
- **Every counter can be switched off on its own**, for this game or for good, in
  settings or in layout mode (⇲), where all counters show and a click switches one.
- **Gold spent** counters: this turn (Lovesick Balladist's buff) and this game
  (Thorim, the 45-gold Timewarp hero).
- `--memory-probe` also prints each portrait's tier, tribe counts and triples;
  `--memory-find` lists the game's classes by name (to find the menu's recent games).

## v0.9.0 (2026-12-14)

- **Eco keyword** in the minion list: cards that make you richer rather than stronger
  (gold, cheaper or free refreshes, extra cards or bodies, sell value, stealing from
  the tavern), tavern spells included. Will be tweaked; tell us if a card is missing
  or shouldn't be there.
- **Card preview can be moved and resized**: in layout mode (⇲) a sample card shows
  next to the minion list, so it can be dragged and resized with the mouse wheel.
- **Duos, first part**:
  - Duos games are detected automatically.
  - The minion list shows Duos-only cards in Duos and leaves them out in solo.
  - Ratings come from the Duos leaderboard and are listed in the Lobby MMR box.
  - Combat odds are switched off in Duos for now instead of showing wrong numbers.

## v0.8.7 (2026-12-06)

- Credits for everything the tracker builds on or bundles, in the README and in
  `THIRD_PARTY_NOTICES.md`; the AppImage now carries the license notices.

## v0.8.6

- Restarting the tracker mid-game no longer loses your name or the counters
  (spell damage, gold next turn, ...) until they next change.

## v0.8.5

- Name and rating tags show on every portrait on current game clients (the
  leaderboard is now read the way Firestone does).

## v0.8.4

- Name and rating tags over the top of each leaderboard portrait, like Firestone.

## v0.8.3

- Only one tracker can run at a time; copies no longer pile up after restarts.

## v0.8.2

- Every portrait gets a label (rating, under 8,000, or name unknown).
- **MMR** button on the control bar turns ratings off and on.

## v0.8.1

- **Resize single panels**: mouse wheel over a panel in layout mode (⇲).
- README for users, MIT license.

## v0.8.0

- Player names, the hovered portrait, the current screen and your rating after
  each game are read from the game's memory: all ratings show at once, with no
  hovering or screen reading.
- **CG** opens the comp guides in the minion list's Comps view, with tier, tribe,
  difficulty and art.

## v0.7.2

- The last seen board is drawn like the game's board: art, stats, tier, golden
  frame, taunt, divine shield, reborn, venom, windfury.
- The size button applies after restarts; restarting no longer crashes.

## v0.7.1

- The minion list and the hero/comp guides take turns instead of overlapping.

## v0.7.0

- The lobby's tribes are read from the game's memory (`--memory-probe` checks it).

## v0.6.1

- Hovering a minion in the list shows the full card and its golden version.

## v0.6.0

- **Minion list** (ML): tavern tiers grouped by tribe, tribes and keywords grouped by
  tier, tavern spells, comp guides with their minions, Bob's current shop highlighted.

## v0.5.0

- Last seen board when hovering an opponent's portrait.
- Panels can be moved (layout mode, ⇲) and remember their place.
- 2x size on 4K screens, with a size button (A / 1x / 2x).

## v0.4.x

- **Counters**: Blood Gem, tavern spell, Elemental, Pirate and Volumizer buffs, gold
  next turn, free refreshes, fodders in the next refresh, "this game" tallies.
- **Session panel**: today's games, top-4s, average placement, rating at the start
  vs now, last game's change (read from the Battlegrounds menu).
- Game ends, placements and your own name detected reliably; faster self-updates.

## v0.3.0 (2026-12-05)

- Opponents' MMR on portrait hover (name read from the tooltip, rating from
  Blizzard's leaderboard) and the Lobby MMR box.
- Works on GNOME; quits when Hearthstone closes; updates itself from GitHub releases.
