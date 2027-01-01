// The mock-up's six sounds, off each time the page opens.

// From one pitch to another, in seconds, as a kind of wave.
const TONES = { tap: [900, 500, 0.05, "triangle"], land: [170, 60, 0.16, "sine"], move: [500, 260, 0.1, "sine"], die: [220, 50, 0.35, "sawtooth"], hurt: [140, 60, 0.2, "square"], gain: [520, 880, 0.18, "sine"] };
let audio = null;
const last = {};

export const isOn = () => audio !== null;
// Switched on by a click, without which a browser plays nothing.
export function toggle() {
  audio = audio ? null : new AudioContext();
  sound("gain");
}

export function sound(kind) {
  if (!audio || audio.currentTime - (last[kind] ?? -1) < 0.06) return;
  const now = (last[kind] = audio.currentTime), [a, b, d, type] = TONES[kind], o = audio.createOscillator(), g = audio.createGain();
  o.type = type;
  o.frequency.setValueAtTime(a, now);
  o.frequency.exponentialRampToValueAtTime(b, now + d);
  g.gain.setValueAtTime(type === "sine" ? 0.16 : 0.05, now);
  g.gain.exponentialRampToValueAtTime(0.001, now + d);
  o.connect(g).connect(audio.destination);
  o.start();
  o.stop(now + d);
}
