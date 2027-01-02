# A virtual table for Magic with a friend

Approved 2026-12-31. [look-and-feel.md](look-and-feel.md) holds what was decided afterwards on the mock-up, and wins where the two differ.

## Intent

Two to four people open a link, each brings a deck from their own deckdumpster account, and they play a whole game by moving cards. The table knows no rules. Any slip can be put back. Every game is kept in commander-lab's record format.

**Done means** two people finish a real Commander game on it, and commander-lab reads the record, rebuilds every turn from the changes and finds each one matches.

## Non-goals

- Rules: no legality, costs, priority, triggers or combat maths
- Voice, video, chat, matchmaking or spectators
- More than four seats
- Phones, or turns taken hours apart
- A replay screen; the record keeps what one would need

## Playing a game

**Starting.** Start a table, which asks nothing, or open your friend's link, which seats you. Pick one of your decks from deckdumpster, or paste one; **Play this deck** on a deck's page there does both steps. A Jumpstart half-deck asks for its other half: pick a second, or let **Surprise me** pick it, and the seat is ready with both. A pasted list takes a second deck beside it too. The life everyone begins with follows the deck of whoever started the table: Commander 40, Brawl 25, every other type 20. The table puts commanders in the command zone, and everyone rolls for who goes first. Once that is chosen it shuffles and deals seven, and each player keeps that hand or takes a mulligan, as often as they like. Turn 1 begins when everyone has kept; there is no mulligan after that.

**Actions.**

| Action | Covers |
|---|---|
| Move | any cards, from any zone to any place in another: play, discard, search, steal, board wipe |
| Look | the top cards of a library, or all of it; each can then go to the top, bottom, hand, graveyard or exile, in order |
| Reveal until | turns cards over until you stop, then puts the rest on the bottom at random |
| Change a card | tap, counters, markers, a note, power and toughness, attach, turn over, face down |
| Make | tokens from your deck's list, any other token by name, or a copy; any number at once |
| Show | cards to one player or to everyone |
| Shuffle | a library |
| Change a player | life, poison, commander damage from each commander, out of the game |
| Next turn | passes to the next player still in, moves the turn counter and untaps that player's cards |
| Random | a die, a coin, a random card |

- A card that leaves the battlefield goes to its **owner's** zone, even if it was stolen.
- Identical tokens stack, and a stack can be split.
- Casting a commander offers to raise its tax.
- When a player is out, their cards leave the table and the others play on.
- Keywords printed on a card show beside it. Gained ones are markers.

**Putting something back.** Every line in the log has a button that makes the opposite move. A card returns to the library between the cards it lay between, and anything attached is attached again. Later moves do not block this. It refuses only when the same thing has changed again, or that library has been shuffled. It cannot make anyone forget a card they saw.

## The screen

```
┌─────────────────────────────────────────┬──────────┐
│ Friend 40  hand 7  library 92  grave 0  │ card,    │
│ ┌ their battlefield ──────────────────┐ │ large    │
│ │                                     │ │          │
│ ├ yours ──────────────────────────────┤ ├──────────┤
│ │                                     │ │ log, each│
│ └─────────────────────────────────────┘ │ line with│
│ You 40  turn 6  library 90  grave 1     │ put back │
│ [ your hand ]                           │          │
└─────────────────────────────────────────┴──────────┘
```

That is two players. With three or four, your board stays large and the others are smaller; clicking one enlarges it.

Drag to move, or select several and use a key. The page is most of the work, so it starts as a clickable mock-up of one Commander turn, at a two-player and a four-player table.

## How it works

**One server holds the game.** A page sends an action, and the server applies it and saves it before anyone sees the result. If two players act on one card at once, the second action is refused and that page refreshes.

**The record is commander-lab's format, unchanged.** It already holds who may see each card, the order of a library, counters, attachments and life. Screen positions and markers fit in its open-ended facts. Each card's details are the printed ones, and the record says so, because no engine is working out effects.

**Hidden cards stay on the server.** Each player's page gets only the changes in what that player may see, and log lines are written for each player separately. Raw record lines never go to a page.

**A restart loses nothing.** The running game is a plain file, added to after each action. It becomes commander-lab's compressed file when the game ends.

## Where it lives

It is a small Rust service, `play.dumpster.cards`, on the product host beside deckdumpster, with the same sign-in. Its address and sign-in are declared in Terraform. Card pictures come from Scryfall, as on deckdumpster's own pages.

**Play this deck** sends the card names, printings, pictures and tokens. Prices and the rest of the collection stay in deckdumpster.

## What was rejected

| Alternative | What it gives | What it lacks or costs |
|---|---|---|
| **Host Cockatrice's browser version** | Nearly every action above, by its own checklist; replays | Decks are pasted in as text; separate accounts; undo covers draws, not any move; no commander-lab record. Runs as three parts: its server, a database and the page. Not tried |
| **A page inside deckdumpster** | Sign-in and decks already there | The parts of about 820 lines of record code it needs, rewritten in Python; live games inside the site that holds everyone's collections |
| **A rules engine** | Rules | "Feels like Arena" |

Building this is roughly 6,000 lines with tests (my estimate). It runs as one service.

## Tests

- **Nothing leaks.** Random games with every action, at two, three and four seats; what is sent to each player is searched for cards they should not know.
- **Putting back works** after unrelated later moves, for several cards at once, and with attachments.
- **Nothing is lost.** The server is killed partway through saving, restarted, and the game continues.
- **The record is sound.** The whole state is written every turn, and a test fails if nothing was compared.
- **Two browsers, then four,** play a scripted Commander game and a jumpstart game, including both acting at once and one reconnecting.

## Decisions

All by the owner, 2026-12-31.

- **Build it**, rather than host Cockatrice's browser version: for decks in one click, putting back any move, and games commander-lab can read.
- **commander-lab's record format may be public.**
- **Two to four seats.** Allowing for it from the start is cheap; adding it later means redoing the layout. Five or six would need a different screen.
