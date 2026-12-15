// Renders the Lucide mode icons to PNGs that make_icons.py packs into .ico files.
// Needs lucide-static and @resvg/resvg-js; run from a folder where they're installed:
//   node render_mode_icons.js <out_dir>
const fs = require("fs");
const path = require("path");
const { Resvg } = require("@resvg/resvg-js");

const out = process.argv[2];
const icons = ["volume-2", "gamepad-2", "headset", "clapperboard", "music"];
const colors = { muted: "#9a978f", accent: "#e2a452" };
const sizes = [16, 20, 24, 30, 32, 40, 48];

const dir = path.join(require.resolve("lucide-static/package.json"), "..", "icons");
fs.mkdirSync(out, { recursive: true });
for (const name of icons) {
  const svg = fs.readFileSync(path.join(dir, name + ".svg"), "utf8");
  for (const [tone, color] of Object.entries(colors)) {
    for (const size of sizes) {
      // Thinner stroke at larger sizes keeps the line weight close to 1.5px.
      const sw = size <= 20 ? 2 : 1.75;
      const s = svg.replace(/currentColor/g, color).replace(/stroke-width="[\d.]+"/, `stroke-width="${sw}"`);
      const png = new Resvg(s, { fitTo: { mode: "width", value: size } }).render().asPng();
      fs.writeFileSync(path.join(out, `${name}_${tone}_${size}.png`), png);
    }
  }
}
console.log("rendered", icons.length * 2 * sizes.length);
