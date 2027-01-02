// Large card close-up on mouse hover and touch hold, showing both faces of double-faced cards.
// It uses `pointer-events: none` and hides on click so it never gets in the way of choosing.
import { esc } from "../text.js";

const WAIT = 450; // ms before mouse hover opens; a test may set `window.peekWait`
const HOLD = 450; // ms before touch hold opens; a test may set `window.hold`
const SLOP = 10; // px of finger movement that cancels a hold so scrolling still works

const peek = document.querySelector("#peek");
let hovered = null, mouseTimer = 0;
let finger = null, held = false, heldClear = 0;

function face(name, src) {
  return `<div class="card"><b>${esc(name)}</b><img src="${esc(src)}" alt="${esc(name)}"></div>`;
}

function show(el, touch) {
  const front = el.dataset.peek, back = el.dataset.back || "", name = el.dataset.name || "";
  if (!front) return;
  peek.innerHTML = face(name, front) + (back ? face(name, back) : "");
  peek.className = back ? "two" : "";
  peek.hidden = false;
  const r = el.getBoundingClientRect();
  const wide = peek.offsetWidth || Math.min(back ? 540 : 270, innerWidth - 16);
  const tall = peek.offsetHeight || Math.round((wide / (back ? 2 : 1)) * 680 / 488);
  let left, top;
  if (touch) {
    left = Math.max(8, Math.min(innerWidth - wide - 8, (innerWidth - wide) / 2));
    const above = r.top - tall - 16;
    top = Math.max(8, Math.min(innerHeight - tall - 8, above >= 8 ? above : r.bottom + 16));
  } else {
    left = r.right + 12 + wide <= innerWidth ? r.right + 12 : Math.max(8, r.left - wide - 12);
    top = Math.max(8, Math.min(innerHeight - tall - 8, r.top - 40));
  }
  peek.style.left = `${left}px`;
  peek.style.top = `${top}px`;
}

function cancelMouse() {
  clearTimeout(mouseTimer);
  mouseTimer = 0;
  hovered = null;
}

function lift() {
  if (!finger) return;
  clearTimeout(finger.timer);
  if (finger.open) {
    peek.hidden = true;
    clearTimeout(heldClear);
    heldClear = setTimeout(() => (held = false), 400);
  }
  finger = null;
}

export function hidePeek() {
  cancelMouse();
  lift();
  peek.hidden = true;
}

document.addEventListener("pointerover", (event) => {
  if (event.pointerType === "touch") return;
  const at = event.target.closest?.("[data-peek]") ?? null;
  if (at === hovered) return;
  cancelMouse();
  peek.hidden = true;
  if (!at) return;
  hovered = at;
  mouseTimer = setTimeout(() => {
    if (hovered === at && at.isConnected) show(at, false);
  }, window.peekWait ?? WAIT);
});

document.addEventListener("pointerout", (event) => {
  if (event.pointerType === "touch" || !hovered) return;
  if (event.relatedTarget && hovered.contains(event.relatedTarget)) return;
  cancelMouse();
  peek.hidden = true;
});

document.addEventListener("pointerdown", (event) => {
  if (!event.isPrimary) return;
  clearTimeout(heldClear);
  held = false;
  cancelMouse();
  peek.hidden = true;
  if (event.pointerType !== "touch") return;
  lift();
  const on = event.target.closest?.("[data-peek]");
  if (!on) return;
  finger = { id: event.pointerId, x: event.clientX, y: event.clientY, on, open: false };
  finger.timer = setTimeout(() => {
    if (!finger || !finger.on.isConnected) return;
    finger.open = held = true;
    show(finger.on, true);
  }, window.hold ?? HOLD);
});

document.addEventListener("pointermove", (event) => {
  if (event.pointerId === finger?.id && !finger.open && Math.hypot(event.clientX - finger.x, event.clientY - finger.y) >= SLOP) lift();
});

for (const end of ["pointerup", "pointercancel"]) {
  document.addEventListener(end, (event) => event.pointerId === finger?.id && lift());
}

document.addEventListener("click", (event) => {
  if (!held) return;
  held = false;
  event.stopImmediatePropagation();
  event.preventDefault();
}, true);

document.addEventListener("contextmenu", (event) => {
  if (finger && event.target.closest?.("[data-peek]")) event.preventDefault();
});

addEventListener("scroll", () => {
  if (!finger?.open) {
    cancelMouse();
    peek.hidden = true;
  }
}, { passive: true });
