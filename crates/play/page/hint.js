// A short hint, when something cannot be done.
let timer;
export function hint(text) {
  const e = document.querySelector("#toast");
  e.textContent = text;
  e.classList.add("on");
  clearTimeout(timer);
  timer = setTimeout(() => e.classList.remove("on"), 2600);
}
