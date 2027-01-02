# The approved mock-up

One Commander turn to click through, at a table of two, three or four. It is the reference for how the real page looks and behaves. It is never shipped: there is no server behind it, and its rival players are scripted.

    python3 -m http.server 8090 --bind 127.0.0.1 --directory mockup   # then open http://localhost:8090

**Crowded** fills the boards, **Try** lists eleven things to do, **Keys** lists every control. `?pace=0.15` shortens the scripted waits.

| File | Holds |
|---|---|
| `table.js` | the state, every action, undo. Replaced by the Rust table |
| `cards.js` | drawing one card: name, picture, power and toughness, icons, counters, tooltips |
| `page.js` | boards, piles, hand, menus, dragging, arrows, motion, and the scripted rivals |
| `style.css` | every colour, size and effect |
| `cards.json` | the cards it uses, from Scryfall, written by `fetch_cards.mjs` |
| `check*.mjs` | browser checks of the behaviour. They need Node and Playwright and are not part of the gate; read them as a list of what must keep working |

## Drafting

`draft/` is the approved mock-up of drafting, with sample cards: `python3 -m http.server 8092 --bind 127.0.0.1 --directory mockup/draft`. `docs/drafting.md` is its design. `rules.js` holds every draft, `check-rules.mjs` plays thousands of them, `page.js` and `style.css` are the pages, and `shots/` are pictures of them.
