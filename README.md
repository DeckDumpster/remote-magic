# remote-magic

A virtual table for playing Magic: The Gathering live with friends, two to four at a time, with decks from deckdumpster. The players move the cards and run the rules themselves, as they do in person, and talk on whatever they already use.

- [docs/design.md](docs/design.md): what it is, how it works, what was rejected
- [docs/look-and-feel.md](docs/look-and-feel.md): how the page behaves
- [mockup/](mockup/README.md): the approved mock-up, which the page must match

| Path | Holds |
|---|---|
| `crates/record` | the saved game's format, shared with commander-lab |
| `mockup/` | the reference for the page; never shipped |

## Run it on one machine

```sh
cargo run --release -p play
```

Then open <http://127.0.0.1:8080>, start a table, and send its link to the other players. Each seat
belongs to a browser, so a second player on the same machine needs another browser or a private
window. Reading a deck list needs Scryfall; what it answers is kept in `.runtime/cards`.

`bash gate.sh` runs every check, in the image named in `.spira/testenv.toml`. Outside it,
`PLAY_CHROMIUM=/path/to/chrome cargo run --release -p play --example speed` reports what one tap costs
the page at four seats; the mock-up takes about 16 ms.

Everything is Rust, except the page: plain HTML, CSS and JavaScript modules with no build step.

Magic: The Gathering is property of Wizards of the Coast. This is an unofficial fan project, and card pictures load from Scryfall.
