# Look and feel

Decided by the owner on the mock-up, 2026-12-31. `mockup/` shows each of these working.

- **It is a table, not a rules engine.** Nothing adds up damage, kills a creature, checks a cost or says what is legal. A button that added up combat damage was built and removed.
- **Cards are stylized**, in the manner of Arena: name, picture, power and toughness, and status are always visible. The full card appears on pointing.
- **A highlight never means "legal to play".** It means pointed at, selected, attacking, blocking, linked or just changed.
- **A board has no zones.** Cards group by kind and use all the free space. Once a player slides a card, every card on that board stays where it was put, a newcomer finds a free place beside its kind, and **Tidy** groups them again. Everyone sees the same arrangement, and each opponent's board is turned to face you.
- **Dragging is exact.** A card lands where it was let go and nothing else moves.
- **Identical lands and tokens share a pile** with a count. Lands of one name are identical whatever their printing: the closed pile shows one picture, and spread out each shows its own. Tokens with different pictures stay apart. A click spreads the pile so each card can be picked, tapped or dragged by itself. Dragging a closed pile moves all of it.
- **A click opens the card's menu** beside the card. Shift-click taps. Cmd-click, or dragging a box, selects several.
- **Undo belongs to the card.** It is in the card's menu and undoes the last thing done to that card, whatever has happened elsewhere since.
- **No messages pop up** about what happened. The log opens on request. A short hint is fine when something cannot be done.
- **Attached cards lie behind their host**, peeking out at the upper right, readable on pointing. They move and turn with it.
- **Combat shows attackers and blockers**, and nothing else.
- **The hand stays tucked away** at the bottom. Reaching for it raises and enlarges the whole arc, which keeps its tilt, curve and overlap. The card pointed at stands upright and whole, large enough to read; those beside it may still be partly below the edge. The raised hand moves with the pointer, one card at a time: the middle of the card that is up stands where it does at rest, so every card can be reached and the middle one is in the middle of the screen. Nothing moves while the pointer stays on one card, and the next comes up equally far to either side, a little past halfway to it.
- **The hand is put in order by dragging** (issue #87). A card dragged sideways moves along the raised hand, with a gap where it would go, and let go there it stays the one that is up until the pointer goes on. Lifted out above the row or well past an end, the hand goes down and the card is dragged as any other: to the board, a pile, or back into the hand at the place pointed at. Let go nowhere, it goes back to where it was. A card that comes to the hand goes to its right end. The order is the player's own: their browser keeps it for each table and seat, nothing is sent, and nobody else can tell.
- **Every player's piles are drawn like your own**: command, graveyard, exile, library, each with its count.
- **Zooming in on a player** gives them the whole top area; the others shrink to strips with portrait, hand count and piles.
- **A counter named as a signed power and toughness** (`+1/+0`, `+0/+1`, `+2/+2`, `−1/−0`) changes the numbers shown by that much for each counter. A typed hyphen is the minus sign. `+1/+1`, `−1/−1`, `+1/+0` and `+0/+1` stand ready in the card's menu.
- **What is given to a card always shows on it.** One with no power and toughness shows the change by itself, signed, such as `+1/+2`, where a creature's numbers stand: this turn's changes and the counters together, and nothing at `+0/+0`. Its damage is a red mark at the other lower corner, and a land's mana symbols move up above it. Pointing says what each is. Set by hand, or made a creature, it shows the usual box with everything counted in.
- **Players can give a card creature types** by any name, in its menu, where a click takes one off. They show as words on the card to every player, not as icons, and stay until taken off. A type too long for the card is cut short there, and pointing lists them all. Cards that differ in them do not share a pile.
- **Players can give a card any ability or effect** by typing its name under **Abilities and effects** in its menu, for whatever the pictured ones do not cover. It is given like them, until end of turn or kept, and those on a card are listed there, where a click takes one off. They show as words on the card to every player, in the purple of anything gained, each outlined if it ends with the turn. One too long is cut short, and pointing lists them all and says how long each lasts. The name of a pictured one, in any capitals, gives that one. Cards that differ in them do not share a pile. The table does nothing with what was typed.
- **Every icon explains itself** on pointing.
- **Every dialog and menu** looks like the rest of the table.
- **A game starts as it does in person.** Everyone rolls a d20, and every player sees all the rolls in the middle of the table; ties for highest roll again. The highest chooses: **Play first** or **Draw first** with two players, and who goes first with more. Anyone may choose for a winner who has lost connection. No hand is dealt until then. The rolls then leave the table, and are read in the log. Nothing is skipped or drawn for anyone on turn 1.
- **The opening hand is looked at large** (issue #54, drawn in `mockup/round-2` at commit cb91e242). The seven lie in the middle of the table, as large as the screen allows, in one row or two, clear of the buttons; pointing at one enlarges it, away from the buttons. **Mulligan** shuffles it back and deals seven, without limit, and nothing is said about putting cards back: that is done from the hand later, with **Library bottom**. **Keep** then waits for the others, and a kept hand may still be given up. The two buttons keep to their places whatever the others do, and what the others have done is said under them. Everyone sees who has kept, who is still choosing, how many mulligans each has taken and who plays first, and nothing else of another hand. Once everyone has kept, turn 1 begins and the cards go down into the hand. Until then nothing else is done but changing a name, taking a player out, Settings and the log.
Asked for on 2027-01-01, after the live site was tried; the mock-up does not show it.

- **Nobody is asked for a name.** Opening a table's link takes a seat at once. The name is the one deckdumpster has, or the account's, or **Player 2** by the seat's place; Settings changes it, and that change is kept.
- **Starting a table asks nothing.** The life everyone begins with follows the deck of the player who started it, until the game begins: Commander 40, Brawl 25, every other type 20, and 20 with no deck yet or two half-decks. The type is the deck's in deckdumpster; without one, as with a pasted list, a deck with a commander is 40 and any other 20. Other players' decks do not change it. The waiting table says the life the game will begin with. A table opened from a finished draft is different: whoever opens it chooses the life on the draft's page, 20 offered, and no deck changes it.
- **A waiting table can be left, and does not wait for ever.** With the last player to leave, or an hour with nobody having it open, it is gone, and its link says so and offers a new one. Whoever leaves is told **You left this table.** and offered a new one, which is not started unasked.
- **Whoever started a waiting table can remove another player from it.** **Remove** stands beside every other seat, their own account's other seats included, and asks once before freeing that seat at once; nobody else sees it. The page of the one removed says so and stays out, though opening the link again lets them take a free seat. If the starter leaves while the table waits, the player who has sat there longest takes over.
- **A waiting table asks which deck.** Your decks in deckdumpster are listed by name with the commander, with a box to filter them when there are many. A click makes your seat ready, and another may be clicked until the game begins. Not signed in there, one button opens its sign-in, and the decks appear on coming back. Where there are none, or deckdumpster can't be reached, a line says so.
- **Play this deck** in deckdumpster makes your seat ready with that deck: at the waiting table you had open last, or else at a new one, opened at once.
- **Pasting is out of the way** under **Paste a list**, which stands open where no deckdumpster is set. It takes a text list or the CSV a deckdumpster deck page downloads, and holds the second deck for Jumpstart. A deck with lines that can't be read is put there with those lines marked.
- **A deck sent from deckdumpster also waits there under Your decks**, by name. A click puts its list in the deck box, or in the second box once that is open and the first is filled. The newest goes into an empty first box by itself. Any deck can be removed.

Asked for in issue #40; the mock-up does not show it.

- **Settings holds what concerns the whole table.** One button on your side of the table, and beside your name while the table waits, opens a menu: your name, sound, every key and what it does, **Leave the table** while it waits, and **Leave the game** and **End the game** once it has begun. Leaving and ending each ask once, and the page says who ended a game. Card actions stay on the cards.

Asked for in issue #56; `mockup/round-2` on the branch `design/opening-hand-and-board` pictures it.

- **Every side is laid out alike.** A player's hand is in the middle of its edge and their cards in play in the middle below it: yours from the bottom, another's a fan of backs from the top with the count under its middle. Portrait, life and name are always at the left: yours at the bottom, another's at the top, as large as yours with two players and smaller on a narrow board.
- **Rows are centred on the board.** A row, like your own hand, moves off the middle only as far as it must to stay clear of the portrait, the piles and the buttons. A board arranged by hand is left as it was put.
- **Nothing of a side overlaps** with three or four players: a long name is cut short and the fan grows narrower. A strip keeps portrait, name, hand and piles from top to bottom.

Asked for in issue #61; the mock-up does not show it.

- **A finger plays as a mouse does**, on an iPad held sideways: a tap opens a card's menu, and a drag moves a card, out of the hand too. A touch the browser cancels puts what was dragged back where it was. A second finger is ignored.
- **A finger held still on a card shows it large**, after a little under half a second, with the lines pointing shows: on a board, on the stack, on top of a pile and in your hand, also when the card is selected. Lifting closes it and does nothing else. Moving before then is a drag.
- **The browser keeps its hands off the table.** No long-press menu, text selection, magnifier, scrolling or zooming starts there.
- A mouse, a trackpad and a hovering pen are as before.

Asked for in issue #67; the mock-up does not show it.

- **A half-deck asks for the other half.** A half is labelled so in the list. With one picked, the list shows only the other halves, and under the box are **First half**, with its name and ✕, and **Second half**, with **Pick another, or Surprise me**. The seat is ready only with both, and the ready line names them; another may be clicked to replace the second. ✕ takes either out, and with none picked the whole list is back. **Surprise me** picks the second at random from the other halves, and with none a line says so. Where no deckdumpster is set, the halves are picked under **Your decks**, and the first one's list stands in the first deck box, to paste the second beside it.

Asked for in issue #92; the branch `design/stack-and-halves` shows it.

- **Attacking taps a creature unless it has vigilance**, printed or given to it, in any capitals. Tapping or untapping an attacker does not end its attack. **Leave combat**, in an attacking card's menu, takes it out of the attack and ends the blocks on it, and can be undone.
