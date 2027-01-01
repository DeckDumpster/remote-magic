// Joins the connection to the drawing.
import { connect, seat } from "./connect.js";
import "./features.js";
import { pointed } from "./features/combat.js";
import { shown } from "./lists.js";
import { hint } from "./hint.js";
import { draw, redraw, rename } from "./table.js";

const line = document.querySelector("#line");
const say = (text) => {
  line.textContent = text;
  line.hidden = !text;
};

const show = (view, news) => {
  say("");
  draw(view, news);
};
addEventListener("resize", redraw);

const { join, secret } = seat();
if (secret) connect(join, secret, { show, say, hint, pointed, renamed: rename, shown: (info) => shown.forEach((f) => f(info)) });
else say("This browser has no seat at this table.");
