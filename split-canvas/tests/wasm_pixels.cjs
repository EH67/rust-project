// Run the same ordered log through the browser's WebAssembly ABI and emit RGBA.
const fs = require('node:fs');
(async () => {
  const log = JSON.parse(fs.readFileSync(0, 'utf8'));
  const bytes = fs.readFileSync(process.argv[2]);
  const { instance } = await WebAssembly.instantiate(bytes);
  const w = instance.exports;
  if (!w.canvas_init(1024, 768)) throw Error('canvas allocation failed');
  const colors = { black: 0, red: 1, blue: 2, green: 3, white: 4, yellow: 5, orange: 6, pink: 7, purple: 8, brown: 9, teal: 10 };
  for (const [half, s] of log) {
    if (!w.canvas_stroke(half === 'left' ? 0 : 1, s.start.x, s.start.y, s.end.x, s.end.y, s.width, colors[s.color])) throw Error('stroke rejected');
  }
  process.stdout.write(Buffer.from(w.memory.buffer, w.canvas_pixels(), 1024 * 768 * 4));
})().catch(error => { console.error(error); process.exit(1); });
