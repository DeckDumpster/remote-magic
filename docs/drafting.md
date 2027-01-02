# Drafting

Two to four friends draft from one person's deckdumpster cube, together or whenever it suits them. The decks go to a table here, or are saved in deckdumpster and pulled from the cube for a game in person.

`mockup/draft/` is the approved mock-up (`python3 -m http.server 8092 --bind 127.0.0.1 --directory mockup/draft`). Its `rules.js` shows each draft working. Where it and this page differ, this page wins. Its bar at the bottom, its simulated friends and **Build it for me** are not part of the site.

## The drafts

| Draft | Players | How |
|---|---|---|
| Packs | 2 to 4 | Lay out some or all of a cube's packs, at random or chosen by the host. Take them in turns (snake, or round and round), first come first served, or dealt at random. Two each, shuffled together |
| Solomon | 2 | 80 cards, ten rounds of 8. One player makes two piles, the other takes one and then makes the next two |
| Booster draft | 2 to 4 | 3 to 5 boosters each. Take one card and pass the rest: left, right, left |
| Pick-2 | 2 to 4 | The same, taking two cards. The last card of a booster is taken alone |
| Quick draft | 2 or 3 | Each drafts alone against bots, from boosters no one else has, taking one or two cards. Then they play each other |

- **A booster** is 11 commons, 3 uncommons and a rare, or a mythic one time in eight, dealt without putting cards back. A cube makes as many as its cards allow, and a draft asking for more is refused before it starts.
- **Bots are only in a quick draft.** Everywhere else, each seat is someone who will play the deck. Two players have two bots each, three have one each, at 3 boosters a seat. All the boosters are shared out at the start, so no copy is in two decks. A bot takes the rarest card, leaning to the colours it already has.
- **Every draft is saved and can be left.** There is no live mode and there are no timers. People with the page open see each other's moves as they happen; anyone else finds the draft where it stood. Passed boosters queue, so nobody waits for one that is already theirs to pick from.

## Starting, joining, building, playing

- The host picks a cube, a draft and the number of players, and gets a link. Friends sign in as for a table and take a seat. The draft starts when its seats are full, except a quick draft, which starts for each person as they join. The host can free a seat that has made no move.
- A player has one name throughout: the one deckdumpster gives them, as a table does, or else their account's.
- **Drafts under way** lists the caller's, and whose move each waits for.
- After a card draft each player cuts to 40 cards or more, with basic lands worked out from the costs until they change them. Pack drafts skip this.
- **Take it to the table:** the first to press it opens a table, and the others' buttons lead to the same one, each with their own deck. After that game has begun, pressing it opens another.

## How it is made

- **Two crates.** `crates/draft` holds the rules and has no clock, network, files or page in it: a module for each draft, a state, a move by a seat, and what a seat may see. `crates/drafts` holds the addresses and the files, and uses the server's own sign-in. Pages are in `crates/play/page/draft/`. A new way to draft changes none of the table's code.
- **A seat is sent only what it may know**, in every answer, refusal and message. Packs and Solomon are open to everyone in the draft. In the booster kinds a seat knows the booster in front of it, its own cards, and how many cards the others have.
- **The host's browser reads the cube** and hands it over. The server checks its shape and size and keeps its own copy, so a change to the cube does not disturb a draft.
- **Saved after every move**, before anyone sees the result: one file for each draft, with a version number. The backup copies them. A file that can't be read is kept as it is and makes `/healthz` fail, so the deploy is rolled back.
- A draft untouched for 60 days is deleted, and its page says so a week before. A file that can't be read is never deleted.
- `PLAY_DRAFTING=off` hides drafting: its addresses are 404 and nothing links to it. Files are left alone.

## The cube, from deckdumpster

`GET /api/play/cubes` is a list, by name, of `{"id", "name", "packs", "cards"}`: how many packs, and how many held cards in no pack.

`GET /api/play/cubes/{id}`:

```json
{"id": 2, "name": "…", "order": "rarity",
 "packs": [{"id": 15, "name": "…", "description": "…", "cards": [CARD]}],
 "cards": [CARD]}
```

`CARD` is `{"printing", "finish", "count", "deal", "name", "set", "number", "rarity", "type", "cost", "value", "colors", "picture", "back"}`. `count` is the copies held of that printing and finish. `deal` is how many of them a draft may deal: a cube may hold a double-faced card twice, sleeved opposite ways, and its own rule says it is one card. `back` is the other face's picture, or null. Nothing says what a card cost, where it was ordered, or what else holds it.

## The draft, to deckdumpster

deckdumpster refuses a change that comes from another site, so the draft is handed to a page of its own:

`https://<deckdumpster>/draft#<base64url of the UTF-8 JSON below, without padding>`

```json
{"v": 1, "draft": "<the draft's id>", "cube": 2, "kind": "quick", "made": "2027-01-01",
 "players": [{"seat": 0, "name": "…", "packs": [15, 23],
              "main": [["<printing>", "nonfoil", 2]], "side": [], "basics": {"B": 9, "U": 8}}]}
```

- `kind` is `packs`, `solomon`, `booster`, `pick2` or `quick`.
- A pack draft gives `packs` and leaves `main`, `side` and `basics` empty. A card draft does the opposite.
- `players` holds only those whose deck is finished. The same draft is sent again when another finishes.
