# Look and feel

Decided by the owner on the mock-up, 2026-12-31. `mockup/` shows each of these working.

- **It is a table, not a rules engine.** Nothing adds up damage, kills a creature, checks a cost or says what is legal. A button that added up combat damage was built and removed.
- **Cards are stylized**, in the manner of Arena: name, picture, power and toughness, and status are always visible. The full card appears on pointing.
- **A highlight never means "legal to play".** It means pointed at, selected, attacking, blocking, linked or just changed.
- **A board has no zones.** Cards group by kind and use all the free space. Once a player slides a card, every card on that board stays where it was put, a newcomer finds a free place beside its kind, and **Tidy** groups them again. Everyone sees the same arrangement, and each opponent's board is turned to face you.
- **Dragging is exact.** A card lands where it was let go and nothing else moves.
- **Identical lands and tokens share a pile** with a count. A click spreads the pile so each card can be picked, tapped or dragged by itself. Dragging a closed pile moves all of it.
- **A click opens the card's menu** beside the card. Shift-click taps. Cmd-click, or dragging a box, selects several.
- **Undo belongs to the card.** It is in the card's menu and undoes the last thing done to that card, whatever has happened elsewhere since.
- **No messages pop up** about what happened. The log opens on request. A short hint is fine when something cannot be done.
- **Attached cards lie behind their host**, peeking out at the upper right, readable on pointing. They move and turn with it.
- **Combat shows attackers and blockers**, and nothing else.
- **The hand stays tucked away** at the bottom. Reaching for it opens the whole hand, large enough to read.
- **Every player's piles are drawn like your own**: command, graveyard, exile, library, each with its count.
- **Zooming in on a player** gives them the whole top area; the others shrink to strips with portrait, hand count and piles.
- **A counter named as a signed power and toughness** (`+1/+0`, `+0/+1`, `+2/+2`, `−1/−0`) changes the numbers shown by that much for each counter. A typed hyphen is the minus sign. `+1/+1`, `−1/−1`, `+1/+0` and `+0/+1` stand ready in the card's menu.
- **Players can give a card creature types** by any name, in its menu, where a click takes one off. They show as words on the card to every player, not as icons, and stay until taken off. A type too long for the card is cut short there, and pointing lists them all. Cards that differ in them do not share a pile.
- **Every icon explains itself** on pointing.
- **Every dialog and menu** looks like the rest of the table.
- **A game starts as it does in person.** Everyone rolls a d20, and every player sees all the rolls in the middle of the table; ties for highest roll again. The highest chooses: **Play first** or **Draw first** with two players, and who goes first with more. Anyone may choose for a winner who has lost connection. No hand is dealt until then. The rolls then leave the table, and are read in the log. Nothing is skipped or drawn for anyone on turn 1.
- **A deck sent from deckdumpster waits under Your decks**, by name, where a table waits to begin. A click puts its list in the deck box, or in the second box once that is open and the first is filled. The newest goes into an empty first box by itself. Nothing is sent until **Use this deck**. Any deck can be removed.

Asked for in issue #40; the mock-up does not show it.

- **Settings holds what concerns the whole table.** One button on your side of the table, and beside your name while the table waits, opens a menu: your name, sound, every key and what it does, **Leave the game** and **End the game**. Leaving and ending each ask once, and the page says who ended a game. Card actions stay on the cards.
