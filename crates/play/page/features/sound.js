// The switch for sound, on your side of the table.
import { drawn } from "../lists.js";
import * as sound from "../sound.js";
import { redraw } from "../table.js";
import { tip } from "../text.js";

const svg = (d) => `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;
const SPEAKER = "M4 9v6h4l5 4V5L8 9Z";
const look = () => {
  const on = sound.isOn(), says = on ? "Sound is on" : "Sound is off";
  return `<button id="sound" class="icon" aria-label="${says}" aria-pressed="${on}" ${tip(says, `Click to turn it ${on ? "off" : "on"}`)}>${svg(SPEAKER + (on ? "M16 9c1.5 2 1.5 4 0 6M19 6c3 4 3 8 0 12" : "M16 9l6 6M22 9l-6 6"))}</button>`;
};

drawn.push(() => {
  const side = document.querySelector("#me section"), was = side.querySelector("#sound");
  if (was?.getAttribute("aria-pressed") === String(sound.isOn())) return;
  was?.remove();
  side.insertAdjacentHTML("beforeend", look());
});

addEventListener("click", (event) => {
  if (!event.target.closest("#sound")) return;
  sound.toggle();
  redraw();
});
