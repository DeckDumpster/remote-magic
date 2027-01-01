# Working here

Read `docs/design.md` and `docs/look-and-feel.md` first. Where things differ, `look-and-feel.md` wins, then the mock-up, then `design.md`. If you change a page, open the mock-up beside it: `mockup/README.md` says how.

- **No rules engine.** Nothing is refused because Magic forbids it, and nothing is worked out for the players.
- **Hidden cards stay hidden.** Anything sent to a seat, including refusals, log text and ids, must tell it only what it may know.
- **`crates/record` does not change.** What it has no field for goes in `facts`.
- **Everything can be undone.** A new action joins the random test.
- **Rust, except the page**, which is plain HTML, CSS and JavaScript modules: no framework, no build step, no Node. Browser tests are Rust with `chromiumoxide`, as in `crates/margin-ui/tests` of `DeckDumpster/margin`. `mockup/check*.mjs` won't run here; port the checks an issue names.
- **Chance and time come in** through a seed and a clock, so a test repeats exactly. Tests never use the network.
- **Stay in this repository.** Do not touch a production host, runners, secrets, sign-in settings or a sibling repository, and do not change `.github/` unless the issue says to. If something needs one of these, say so on the issue.
