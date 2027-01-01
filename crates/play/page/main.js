// Joins the connection to the drawing.
import { begin, connect, seat } from "./connect.js";
import "./features.js";
import "./lists.js";
import { hint } from "./hint.js";
import * as lobby from "./lobby.js";
import { draw, redraw, rename } from "./table.js";

const line = document.querySelector("#line");
const say = (text) => {
  line.textContent = text;
  line.hidden = !text;
};

const show = (view) => {
  say("");
  lobby.close();
  draw(view);
};
addEventListener("resize", redraw);

const { join, secret } = seat();
const sit = (secret) => {
  const waiting = (message) => lobby.waiting(message, join, secret, begin);
  connect(join, secret, { show, say, hint, renamed: rename, lobby: waiting });
};
if (!join) lobby.start();
else if (secret) sit(secret);
else lobby.arrive(join, sit, say);
