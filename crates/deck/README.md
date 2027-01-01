# deck

From a pasted deck list to cards with pictures, printed details and the tokens they make.

```rust
let scryfall = deck::Scryfall::new("cards");   // answers are kept in this directory
let joined = scryfall.deck(&first)?.join(scryfall.deck(&second)?);
```

A line is a count, a name and optionally a set and number: `4x Lightning Bolt`, `1 Sol Ring (C21) 263`. The headings `Commander`, `Deck` and `Sideboard` say where the lines under them go, and a blank line also ends the commanders. Every wrong line is reported together, with its number. Nothing is checked for legality.

Lookups block, and one `Scryfall` spaces its requests 500 ms apart, so share one. A card already on disk is never asked for again; delete the directory to refresh it.

`tests/answers.json` holds cards as Scryfall's collection endpoint answered on 2026-12-31, less prices, legalities and links.
