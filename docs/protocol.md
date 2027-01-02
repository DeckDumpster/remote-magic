# Protocol

`crates/play` serves the page, manages tables over HTTP, and exchanges live game state over a
WebSocket. Raw record lines (`record::Line`), server seeds, and who holds another player's seat
never leave the server.

## Who is asking

A seat belongs to a person, and no request, answer or address names one by a secret. A browser is
known by the `play_browser` cookie (`HttpOnly`, `SameSite=Lax`) the server sets on one that has
none, and the server keeps only its hash, in the table's seats file and never in the game record.

- **With sign-in** (the `PLAY_OIDC_*` settings of `dumpster-kit-oidc`), the person is the signed-in
  account's `sub`, carried by the kit's session cookie. The kit's `/auth/login`, `/auth/callback`,
  `/auth/logout` and `/signed-out` are served, as are `/healthz`, `/deck` and the files of
  `/page/open/`, and everything else needs a session of an account in
  the required group: without one, a `GET` is sent to sign in (`303`) and back again, and anything
  else is `401`; outside the group, everything is `403` with the kit's "Access denied" page.
- **Without sign-in**, the person is the browser, and the server listens on this machine only.

### An account's seats

With sign-in, one account may hold several seats at a table, and each of its browsers shows one of
them: that is the browser's own seat, which it keeps through reloads, lost connections, restarts
and signing in again. Below, "the caller's seat" is that one. A browser of the account that has no
seat at the table yet has none until it joins: it takes a new seat, or goes back to one the account
holds. Several browsers may show one seat, and going back to a seat takes it from none of them.
Without sign-in a browser has one seat. A table saved before seats had browsers takes every browser
of its accounts as new to it.

Either way, a request or socket whose `Origin` is not the server's own is `403` before anything
else: the origin of `PLAY_OIDC_REDIRECT_URL` with sign-in, this machine's own addresses and port
without.

## What may be kept

A file of the page (`/`, `/table/{join_id}`, `/deck`, `/page/{file}` and `/page/open/{file}`) is sent
with `Cache-Control: private, no-cache`: nothing between the server and the browser keeps a copy, and
the browser asks again before it uses its own. It has an `ETag`, and a request whose `If-None-Match`
names it is `304 Not Modified`, with the same two headers and no body.

Every other answer is `Cache-Control: no-store`, kept by nobody: all under `/api/`, `/healthz`, the
kit's routes, a redirect to sign in, every refusal and "no such file". The server hands out no card
pictures.

## Receiving a deck

Another site, such as deckdumpster, sends a player's deck by opening

`https://play.dumpster.cards/deck#name=<the deck's name>&list=<the list>`

with both values percent-encoded, as by `encodeURIComponent` (a space is `%20`; a `+` is a plus).
`&half=1` marks the deck as a half-deck, which is played together with another; without it a deck is
whole. `&format=` gives the deck's type in deckdumpster's word, such as `commander`, `brawl` or
`standard`, which sets the life of a table its player started; it may be left out.
The list is what the deck box takes (see "Give a seat its deck"), headings and printings included, such as
`1 Cloud, Planet's Champion (FIN) 552`. Everything is after the `#`, so no server is sent it with
the link, and the sender needs no access here.

The page at `/deck` needs no sign-in. It keeps the deck in the browser and goes on to `/`. The
browser keeps the last eight, newest first; the same name sent again replaces the earlier one.

The kept deck remembers whether it is a half, and its type. The deck just sent is then given to the player's seat;
a half is picked there instead, as the first, or as the second where a first is waiting. Where they have one at a waiting table, `/`
goes to the one they had open last; otherwise it opens a new table at once, and the deck is given
there.

The name may be 200 characters and the list 32,000, both after decoding. A longer one, a link
without a name or a list or with either blank, or one that does not decode, is refused on the page
and nothing is kept.

## Reading decks from deckdumpster

With `PLAY_DECKDUMPSTER_URL` set, the page at a waiting table reads the player's decks from there, in
the browser, with the player's own sign-in there (`credentials: "include"`). This server is never
given that sign-in, only a list. What deckdumpster answers, which must let this site's origin read it
with credentials:

- `GET <address>/api/play/decks`: `{ "player": "Ann" | null, "decks": [{ "id": ..., "name": "...", "commander": "..." | null, "cards": 100, "half": false }] }`
- `GET <address>/api/play/decks/{id}`: `{ "name": "...", "list": "...", "half": false, "format": "commander" }`, the list as the deck box takes it

`format` is the deck's type, as `&format=` gives it, and may be missing. `half` marks a half-deck; where it is missing it is `false`. The page gives the seat nothing until two
halves are picked, and then both lists at once. Until then the halves are kept in the browser, for
that table.

`401` means the player has not signed in there; the page offers `<address>/auth/login` in a new tab,
and reads again whenever the player comes back to the table's tab. Any other failure is shown as
deckdumpster not being reached. `player` is offered as the seat's name.

## HTTP

All JSON bodies use UTF-8 `application/json`.

### Page

- `GET /` and `GET /table/{join_id}` return the compiled-in HTML page.
- `GET /page/{file}` returns a file of `crates/play/page/`. `features.js` is generated there: it
  imports every module in `page/features/`.

### What a card carries for the page

Two facts on a card, supplied in the starting state and kept with the card across zones, each known
only to those who may know which card it is:

- `pictures`: `{ "art": "<address>", "image": "<address>", "back_art": "<address>", "back": "<address>" }`:
  the art and the full card, then those of the back face (`back_art` and `back` only for two faces).
  A copy of a turned-over card carries the back's as its `art` and `image`.
- `makes`: the mana it can make, such as `["W", "B"]`

The creature types players have given a card are its fact `creature_types`, known to all:
`{ "knight": "Knight" }`, each name in small letters to the name as first given. It stays until
taken off or the card changes zone.

The abilities and effects players have given a card are its fact `markers`, known to all:
`{ "Protection from red": "turn" }`, each name as first given to `"turn"` or `"lasting"`. Names that
differ only in capitals are one: `mark` keeps the wording first given and takes the new duration, and
`unmark` takes it off in any capitals.

### What a view carries for the page

The game's `commanders` fact, known to all, names the commanders everyone knew as the game started:
`{ "<id>": { "name": "<name>", "owner": 0 } }`. A player's `commander_damage` and `commander_tax`
facts count by those ids, and `commander_damage` may be changed by one wherever its card has gone.

Your own player's `tokens` fact, which no other seat is sent, lists what your deck makes:
`[{ "id": "...", "looks": { ... }, "pictures": { ... }, "makes": [] }]`.

### Who the page is for

`GET /api/me`

Response (`200 OK`):
```json
{ "deckdumpster": "https://deckdumpster.example", "table": "/table/<join_id>" }
```
`deckdumpster` is the address decks are read from, or `null` where none is set. `table` is the link
of the waiting table the caller had open last (took a seat at, or opened a connection to), of those
they have a seat at, or `null` where they have a seat at none.

### Create a table

`POST /api/tables`

Request:
```json
{}
```
`name` may be given. Without it the seat goes by the account's name, or where there is none by its place:
`"Player 1"`.

Response (`201 Created`):
```json
{
  "table": "<join_id>",
  "join_link": "/table/<join_id>",
  "seat": 0,
  "seats": [{ "seat": 0, "name": "Alice", "ready": false }],
  "started": false
}
```

Creates a lobby table seated with the creator at seat `0`, at 20 life.

The life is set by the deck of the seat that created the table, each time that seat is given or loses
one, until the game begins: with one list, `commander` is 40, `brawl` 25 and any other `format` 20;
with no `format`, a deck with a commander is 40 and any other 20. Two lists, or no deck, are 20. No
other seat's deck changes it. Once that seat is left, the life stays as it was.

### How long a table waits

A table whose game has not begun is removed once it has gone an hour with no connection from any of
its seats, whether or not the server ran all that time. While one is connected, the server notes it
in the table's file every minute, so a table open when the server stops has its hour from within a
minute of then. One saved before tables were timed has its hour from the first start that finds it.
A table whose game has begun is never removed this way.

A table that is removed, by this or because its last seat was left, is from then on one the server
does not have: `404` everywhere.

### Read lobby info

`GET /api/tables/{join_id}`

Response (`200 OK`):
```json
{
  "table": "<join_id>",
  "life": 40,
  "seats": [{ "seat": 0, "name": "Alice", "ready": true }, { "seat": 1, "name": "Bob", "ready": false }],
  "started": false,
  "you": null,
  "held": []
}
```

`you` is the caller's own seat, or `null`. `held` lists the seats the caller's account holds while
this browser has none of them, such as `[0, 2]`, and is otherwise empty. `removed` is `true`
(omitted when `false`) when `you` is `null` and this browser's seat was removed while the table
waited, cleared again if the browser takes a seat. The page asks which to go
back to, or whether to take another while there is room; where there is no room and the account
holds one seat, it goes back to it unasked. The names are those the seats go by now. Returns
`404 Not Found` if the table does not exist, and `410 Gone` if it has ended while this server has
run, with who ended it: `{ "seat": 1, "name": "Bob" }`. Never says who holds a seat.

### Join a table

`POST /api/tables/{join_id}/join`

Request, for a new seat:
```json
{}
```
`name` may be given, and is taken as for a new table. Or, to go back to a seat the caller's account
holds:
```json
{ "seat": 1 }
```

Response (`200 OK`):
```json
{
  "table": "<join_id>",
  "join_link": "/table/<join_id>",
  "seat": 1,
  "seats": [{ "seat": 0, "name": "Alice", "ready": false }, { "seat": 1, "name": "Bob", "ready": false }],
  "started": false
}
```

A browser that has a seat here is answered with it, whatever it asks, and with the name the seat
goes by now, also once the table is full or the game has begun.

Otherwise `seat` takes the browser back to that seat, at any time, and is `403 Forbidden` where the
caller does not hold it. Without `seat`, the caller takes the first free seat (`0` to `3`), up to
four seats. Where the account already holds a seat, the new one's name has the first number from 2
that makes a name no seat goes by: `Bob 2`, then `Bob 3`. A seat with no name to number is called by
its place, numbered only if another seat goes by that. This is refused with `409 Conflict` if
the table already has four seats or has already begun, and `400 Bad Request` for an empty name.
`404 Not Found` if no such table exists. Connected lobby sockets receive an updated `lobby` message.

### Leave a waiting table

`POST /api/tables/{join_id}/leave`

No body. Frees the caller's own seat, with its name and deck, and closes that seat's connections.
Another seat of the same account is kept; every browser that showed the one left has none from then.
The other seats keep their numbers, and are sent `lobby`. The last seat to leave takes the table
with it. Response: `204 No Content`. `403 Forbidden` without a seat here, `404 Not Found`, `409
Conflict` once the game has begun.

### Remove a player from a waiting table

`POST /api/tables/{join_id}/remove`

Request:
```json
{ "seat": 1 }
```

Only the seat that started the table—or, once it leaves, the seat that has sat there longest (on a
table saved before seats kept their order, the lowest-numbered seat)—may remove another seat while
the table waits, including another seat of the same account. Reloading or reconnecting does not
change how long a seat has sat, and a starter who leaves and sits down again does not get the right
back. Frees the named seat with its name and deck, drops any list being looked up for it, sends
`removed` to its open connections before closing them, remembers its browsers so a disconnected page
learns it was removed on reconnect, and sends `lobby` to the remaining seats. There is no ban:
opening the link again lets the removed player take a free seat. Response: `204 No Content`.
`400 Bad Request` for the caller's own seat, `403 Forbidden` without a seat here or from a seat that
may not remove, `404 Not Found` for no such table or seat, `409 Conflict` once the game has begun.

### Offer a seat a name

`POST /api/tables/{join_id}/name`

For the caller's own seat: the name another site knows them by.

Request: `{ "name": "Bob" }`. Response: `204 No Content`. The seat takes the name unless its player
has changed it themselves with `rename`, which is kept. A further seat of an account takes it with a
number, the one it has where that is free: `Bob 2`. `400 Bad Request` for an empty name,
`403 Forbidden` without a seat here, `404 Not Found`, `409 Conflict` once the game has begun.

### Give a seat its deck

`POST /api/tables/{join_id}/deck`

For the caller's own seat.

Request: one or two pasted lists, played together as one deck, and `format`, the deck's type, where it is
known (see "Create a table"). A list that is blank does not count as one.
```json
{ "lists": ["Commander\n1 Atraxa, Praetors' Voice\n\nDeck\n99 Forest"] }
```

A list is text, or a CSV: one whose first line is a header naming `Count` and `Name`. Its columns are
found by header, in any order: `Count`, `Name`, `Edition` (the set code), `Collector Number` and
`Zone` (`commander`, `mainboard` or `sideboard`; empty is mainboard). Any other, `Foil` among them,
is ignored. A wrong row is named by the line it starts on.

Response (`200 OK`): what this seat is told of its own deck.
```json
{ "commanders": ["Atraxa, Praetors' Voice"], "cards": 100 }
```

The seat's earlier deck is dropped first. A list with mistakes is `422 Unprocessable Entity`, naming
every wrong line of every list (`list` and `line` count from 0 and 1):
```json
{ "wrong": [{ "list": 0, "line": 4, "text": "1 Forset", "reason": "..." }] }
```

Also `502 Bad Gateway` if Scryfall cannot be reached, `400 Bad Request` for no list or more than
two, `403 Forbidden` without a seat here, `404 Not Found`, and `409 Conflict` once the game has begun or if the seat
sent a newer list while this one was being looked up. A list asking for more than 2000 cards has
a wrong line. A seat is
`ready` while it holds a deck. The sideboard is left out of the game.

### Take a deck back

`DELETE /api/tables/{join_id}/deck`

For the caller's own seat, which is not `ready` again until it is given a deck. A list still being
looked up for the seat is dropped. Response: `204 No Content`, also where the seat had no deck.
`403 Forbidden` without a seat here, `404 Not Found`, `409 Conflict` once the game has begun.

### Begin a game

`POST /api/tables/{join_id}/begin`

No body. Any seated player may begin once at least two players are seated and each has a deck. Where
seats that were left have made gaps, the seats are first numbered again from `0` in their order, and
`lobby` tells each connection its number. Commanders start in the
command zone, every other card in its owner's library, and each seat rolls a d20 for who chooses who
goes first; seats tied for highest roll again until one is highest. Nothing is shuffled or dealt yet:
the turn is 0 and nobody is active. Each seat's player fact `tokens`, the tokens its deck makes, is
known only to that seat.

Until the choice, the view's `opening` fact, known to all, holds the rolls, one list of `[seat, roll]`
for each time dice were rolled, and who chooses:
```json
{ "rounds": [[[0, 17], [1, 17]], [[0, 4], [1, 12]]], "winner": 1 }
```
The choice is the action `{ "first": <seat> }`: libraries are shuffled, each seat is dealt seven
cards, and the fact is gone. With two seats the page offers it as
**Play first** (the winner's own seat) or **Draw first** (the other). The winner chooses; any other
seat may only while the winner has no connection, and is otherwise refused `not_yours_to_choose`.
A `rename`, and putting one back, works before it as at any time. Every other action before it is refused `choose_first`, and a second choice `already_chosen`. Neither
a roll nor the choice can be put back.

From the choice until turn 1 the turn is still 0 and nobody is active, and the view's `first_hands`
fact, known to all, says who was chosen, who has kept and how many mulligans each has taken:
```json
{ "first": 1, "kept": [0], "mulligans": { "1": 2 } }
```
Each seat answers with `"mulligan"` or `"keep"`, and may take a mulligan after keeping, which is then
to be done again. Turn 1 begins, and the fact is gone, when every seat still in has kept: the seat
chosen is active, or if it is out, the next still in. While the hands are kept, only those two, a
`rename`, an `out` and an `undo` are taken; anything else is refused `keep_first`, and `keep` or
`mulligan` from a seat that is out `out_of_game`. An `undo` puts back a `rename` or an `out`; putting
back the `out` that began the game brings the player back and leaves the game begun. Neither `keep`
nor `mulligan` can be put back: asking to, also while the hands are kept, is refused as for any line
in `stays`. Once the game has begun both are refused `game_begun`.

Response (`200 OK`):
```json
{ "started": true }
```

Returns `403 Forbidden` without a seat here and `409 Conflict` if fewer than two players are
seated, a seat has no deck, or the game has already begun. Connected sockets receive a `snapshot` message.

## WebSocket

`GET /api/tables/{join_id}/ws`, for the caller's own seat.

Rejected before upgrade with `403 Forbidden` without a seat here, and `404 Not Found` if the table
does not exist or has ended. One seat may hold several open connections at once; every
connection for that seat receives its updates.

All WebSocket frames are UTF-8 JSON text objects tagged by `"type"`.

### Client -> Server

Every client message carries a numeric `"id"` echoed back in its answer.

#### `begin`
```json
{ "type": "begin", "id": 1 }
```
Begins the game from the lobby once at least two seats are filled and each has a deck.

#### `act`
```json
{
  "type": "act",
  "id": 2,
  "last_seq": 1,
  "action": { "card": { "cards": [10], "change": { "tap": true } } }
}
```
- `last_seq`: the latest line number (`seq`) this page has heard.
- `action`: a serialized `table::Action` (`snake_case` variants):
  - `{ "move": { "from": { "cards": [...] } | { "top": { "seat": 0, "count": 1 } }, "to": { "seat": 0, "zone": "battlefield", "place": "top" | "bottom" | { "nth": 0 } | { "spot": { "at": [0.5, 0.5], "others": [] } }, "tapped": false, "face_down": false } } }`
  - `{ "card": { "cards": [...], "change": { "tap": true } | { "counter": { "name": "+1/+1", "delta": 1 } } | { "mark": { "name": "Flying", "until_end_of_turn": false } } | { "unmark": { "name": "Flying" } } | { "add_type": { "name": "Knight" } } | { "remove_type": { "name": "Knight" } } | { "note": "text" } | { "set_pt": ["3", "3"] } | { "boost": { "power": 2, "toughness": 2 } } | { "damage": 2 } | "turn_over" | { "face_down": true } | { "control": 1 } | { "attach": { "object": 5 } | { "player": 1 } | null } | { "take_off": [0.5, 0.5] } } }`
  - `{ "combat": { "attack": { "cards": [...], "target": { "player": 1 } | { "object": 5 } } } | { "block": { "cards": [...], "attacker": 5 } } | { "unblock": { "cards": [...] } } | "end" }`
  - `{ "make": { "token": { "seat": 0, "looks": { ... }, "count": 1 } } | { "deck_token": { "seat": 0, "token": "<id from your tokens>", "count": 1 } } | { "copy": { "seat": 0, "of": 5, "count": 1 } } | { "emblem": { "seat": 0, "name": "...", "text": "...", "count": 1 } } }`
  - `{ "player": { "life": { "seat": 0, "delta": -3 } } | { "counter": { "seat": 0, "name": "poison", "delta": 1 } } | { "commander_damage": { "seat": 1, "commander": 5, "delta": 3 } } | { "commander_tax": { "commander": 5, "delta": 2 } } | { "out": { "seat": 1 } } }`
  - `{ "rename": "Bobby" }`: changes the acting seat's own name. Spaces around it are cut off; an empty
    name is refused as `empty_name`, and the name already held changes and logs nothing. It can be
    put back like a player change, and is refused then as `changed_again` if the name has changed
    since. Lines from before it keep the name used then. This one action is also taken in the lobby,
    where it is saved with the table, gets no log line and is told to all in `lobby`
  - `"next_turn"`
  - `{ "chance": { "die": { "sides": 20 } } | "coin" | { "random_card": { "seat": 0, "zone": "hand" } } }`
  - `{ "undo": { "line": 3, "only": [5] } }` (`only` optional / `null` for the whole line)
  - `{ "look": { "count": 3 } }` (`count` optional / `null` for the whole library)
  - `{ "send": { "cards": [[5, "top"], [6, "bottom"]] } }` (`dest`: `"top"`, `"bottom"`, `"hand"`, `"graveyard"`, `"exile"`, `"battlefield"`)
  - `"reveal"`
  - `{ "stop": "battlefield" | "stack" | "hand" | "rest" }`
  - `{ "show": { "what": "hand" | "library" | { "cards": [...] }, "to": 1 } }` (`to` optional / `null` for everyone)
  - `{ "shuffle": 0 }`
  - `{ "first": 0 }`: who goes first, as under "Begin a game"
  - `"mulligan"`: shuffles the acting seat's opening hand back and deals it seven, as under "Begin a
    game". One log line, naming no card, and no `moves`; it cannot be undone
  - `"keep"`: keeps the acting seat's opening hand. One log line; a hand already kept changes
    nothing and logs nothing
  - `{ "slide": { "seat": 0, "cards": [[5, [0.2, 0.4]]], "others": [[6, [0.5, 0.5]]] } }`: cards of `seat`'s board, each to its own spot, which lie on top. `others` is where that board's other cards are drawn, kept if it is not yet arranged
  - `{ "tidy": 0 }`: takes every card of that seat's board off its spot
  - `{ "point": { "card": 10, "at": { "player": 1 } | { "object": 5 } } }`: changes nothing; each seat that can see both ends is told in `pointed`

**Clashes and own quick actions:**
- If the acting seat's own earlier actions after `last_seq` gave a card a new object id, and the
  seat may know both ids and no other seat changed that card, the server remaps the old id to the
  current id so quick actions from one player never clash with each other.
- `next_turn` is refused as `clash` (`"the turn has already passed"`) if another seat passed the
  turn after `last_seq`, so that two players passing it for one who is away pass it once.
- Any card not visible to the seat now is refused as `no_such_card` (whether it changed, left, was
  forgotten in a pick, or never existed).
- If another seat changed a card that this action changes or aims at (such as an attachment's host,
  attack target, blocked attacker or copy source) after `last_seq`—excluding pure pile-place
  shifts—the action is refused with reason `clash`.
- Card counters clash between seats; player changes (`life`, player counters, commander damage,
  commander tax, `out`) never clash.

#### `undo_info`
```json
{ "type": "undo_info", "id": 3, "card": 10 }
```
Asks what Undo would put back on `card`: the line number and its text for this seat, or why it
cannot be undone.

#### `end`
```json
{ "type": "end", "id": 4, "how": "conceded" }
```
(`how` is optional and defaults to `"finished"`.) Any player still in the game may end it at any
time; a player who is out may only once nobody is still in. Appends a final state snapshot and an
`end` event line whose facts say `how` and `by` which seat, compresses the record to `{id:05}.game.gz` via a temporary file and
rename, removes the running and seat files, and notifies every connected seat.

#### `pong`
```json
{ "type": "pong" }
```
Answers a `ping`. It carries no `id` and gets no reply.

### Lost connections

The server sends each connection a `ping` every 5 seconds, and closes one it has heard nothing from
for 15. A page that has heard nothing for 15 seconds takes its connection as lost, and opens another
a second later, asking `GET /api/tables/{join_id}` first: `410` means the game has ended, and says who ended it; `404` that the server does
not have the table. For a game the page says so while it goes on trying, as a damaged one may be
repaired; a table that was still waiting is gone, so the page says so, offers a new one and stops.
An answer whose `you` is `null` means the seat was left—or removed, when `removed` is `true`—which
the page says, and it stops. What was sent and not answered is not sent again; the `snapshot` on
return shows whether it counted.

### Server -> Client

#### `ping`
```json
{ "type": "ping" }
```
Asks for a `pong`.

#### `away`
```json
{ "type": "away", "seats": [1] }
```
The seats with no connection at all. Sent to a connection to a running game after its `snapshot`,
and to every connection when the list changes.

#### `lobby`
Sent on connect before the game starts and broadcast whenever a player joins, leaves, is removed,
or a seat's deck changes. `yours` is the receiving seat's own deck, as the deck endpoint answers
it, or `null`. `can_remove` is `true` only for the seat that may remove other seats.
```json
{
  "type": "lobby",
  "table": "<join_id>",
  "life": 40,
  "you": 0,
  "yours": null,
  "can_remove": true,
  "seats": [{ "seat": 0, "name": "Alice", "ready": false }, { "seat": 1, "name": "Bob", "ready": false }],
  "started": false
}
```

#### `removed`
Sent to every open connection of a seat that was removed from a waiting table, before the server
closes them.
```json
{ "type": "removed" }
```

#### `snapshot`
Sent on connect to a running game (including reconnects and extra tabs) and when a lobby game
begins. Holds the seat's entire `record::View` and complete per-seat log so far.
```json
{
  "type": "snapshot",
  "seq": 3,
  "view": {
    "you": 0,
    "moment": { "turn": 1, "active": 0, "step": "", "priority": null },
    "players": { "0": { "...": "..." }, "1": { "...": "..." } },
    "objects": { "10": { "...": "..." } },
    "unseen": [{ "zone": "library", "owner": 0, "count": 99 }],
    "facts": {}
  },
  "log": [
    { "seq": 2, "text": "You tapped Bear", "by": 0 },
    { "seq": 3, "text": "You put back ...", "by": 0, "undoes": 2 }
  ]
}
```
`by` is the seat that acted, which the text already names. `undoes` is included on undo log entries
and omitted otherwise. Each entry also names its kind in `event` (`"die_roll"`, `"next_turn"`, ...);
an `out` entry names the `player` taken out, and `turned` is `true` where a new turn began with it.

Each log entry may also carry, omitted when false or empty:
- `cards`: ids of the cards the line changed, of those the seat saw then and has not lost track of.
  In a `snapshot` each is the id the card has now, as far as the seat may follow it; in an `update`
  it is the id the line left, and later `moves` say how it changes.

`snapshot` and `update` carry two lists of line numbers, each as it stands and omitted when empty:
- `undone`: the lines that have been put back whole.
- `stays`: the lines that can never be put back, such as a shuffle, a mulligan, a hand kept, a die
  roll, the
  rolls and the choice of who goes first, or a
  draw from a library shuffled since.

#### `update`
Broadcast to every connection of each seat after an action is written and synced to disk. Holds
only what changed in that seat's view, that seat's log line, and moved cards.
```json
{
  "type": "update",
  "seq": 4,
  "delta": {
    "moment": { "...": "..." },
    "players": { "0": { "...": "..." } },
    "objects": { "12": { "...": "..." } },
    "gone": [10],
    "unseen": [{ "zone": "hand", "owner": 0, "count": 1 }],
    "facts": {}
  },
  "log": { "seq": 4, "text": "You moved Bear onto the battlefield", "by": 0 },
  "moves": [
    {
      "from_id": 10,
      "to_id": 12,
      "from": { "zone": "hand", "seat": 0 },
      "to": { "zone": "battlefield", "seat": 0 }
    }
  ],
  "shown": { "by": 0, "kind": "hand" | "library" | "cards", "cards": [10] }
}
```
- Empty fields in `delta`, empty `moves`, and absent `pointed`/`shown` are omitted.
- `pointed`, `{ "from": 10, "to": { "player": 1 } | { "object": 5 } }`, comes only with a line that
  pointed, and only to a seat that can see both ends.
- `shown` is included only on a `show` event and only for the seat(s) the cards were shown to (never
  for the seat that showed them or any seat not named), listing only card ids visible to that seat.
- Applying `delta` to the seat's previous `View` reproduces `state.seen_by(seat)` exactly.
- In each `moves` entry:
  - `from_id` is included only if this seat saw the card before and did not lose track of it in a
    pick.
  - `to_id` is included only if this seat sees the card after.
  - Both `from_id` and `to_id` appear together only when this seat may know both.
  - `from` / `to` hold `{ "zone": "<zone_kind>", "seat": <seat>, "edge"?: "top" | "bottom" }`. For
    a library, `edge` is at most `"top"` or `"bottom"` (never a numeric index) and is omitted when
    the seat cannot know which end it left or reached.

#### `reply`
Sent only to the connection that sent `begin`, `act`, `end`, or an unreadable message.

Accepted:
```json
{ "type": "reply", "id": 2, "ok": true, "seq": 4 }
```

Refused (always includes the seat's current `seq` and `view` once the game has started):
```json
{
  "type": "reply",
  "id": 2,
  "ok": false,
  "reason": "clash",
  "message": "another player changed that card",
  "seq": 4,
  "view": { "...": "..." }
}
```
Fixed server refusal reasons (in addition to `table::Refusal` snake_case codes):
- `clash`: `"another player changed that card"`
- `save_failed`: `"could not save the action"`
- `bad_message`: `"could not read that message"` (sent with `id` omitted if none could be parsed)
- `not_started`: `"the game has not begun yet"`
- `already_started`: `"the game has already begun"`
- `not_enough_players`: `"at least two players are needed to begin"`
- `not_ready`: `"every player needs a deck before the game begins"`
- `not_in_game`: `"a player who is out may not end the game while others play"`
- `game_ended`: `"the game has ended"`
- `not_yours_to_choose`: `"the winner of the roll chooses who goes first"`

#### `undo_info`
Sent only to the connection that sent `undo_info`.

Undoable:
```json
{ "type": "undo_info", "id": 3, "ok": true, "line": 2, "text": "You tapped Bear" }
```

Not undoable:
```json
{
  "type": "undo_info",
  "id": 3,
  "ok": false,
  "reason": "no_such_card",
  "message": "there is no such card"
}
```

#### `ended`
Broadcast to every connected seat once the game has ended and been compressed to `.game.gz`. `by`
is the seat that ended it and the name it had then.
```json
{ "type": "ended", "seq": 10, "how": "finished", "by": { "seat": 1, "name": "Bob" } }
```
Any subsequent action on an open connection is refused with `game_ended`.
