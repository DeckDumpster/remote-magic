// Making strings safe to put into HTML and CSS.
export const esc = (s) => String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
// A style attribute's picture. A quote or backslash in the address would end the CSS string.
export const picture = (address) => (address ? `background-image:url('${esc(address.replace(/['\\\n]/g, (c) => `%${c.charCodeAt(0).toString(16).padStart(2, "0")}`))}')` : "");
export const PLAYER = ["#f0c565", "#6fb7ff", "#c26bff", "#ff6f7d"];
