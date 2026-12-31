// Regenerate docs/atlas.ico with Node 24, using built-ins only.
// Small rasterizer for atlas-icon.svg's rounded rectangles, translated
// polygons and vertical gradients. Keep these in sync when editing the SVG.
import { readFileSync, writeFileSync } from 'node:fs';
import { crc32, deflateSync } from 'node:zlib';

const svg = readFileSync(new URL('../docs/atlas-icon.svg', import.meta.url), 'utf8');
const rgb = hex => [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16));
const rects = [...svg.matchAll(/<rect .*?width="(\d+)".*?rx="(\d+)" fill="(.*?)"/g)]
  .map(([, width, radius, color]) => ({ half: width / 2, radius: +radius, color: rgb(color) }))
  .reverse();
const [, dx, dy] = svg.match(/translate\((\d+) (\d+)\)/);
const polygons = [...svg.matchAll(/<polygon fill="(.*?)" points="(.*?)"/g)].reverse()
  .map(([, fill, points]) => {
    const vertices = points.split(' ').map(pair => pair.split(',').map(Number));
    const ys = vertices.map(v => v[1]);
    const top = Math.min(...ys);
    const height = Math.max(...ys) - top;
    if (fill.startsWith('#')) return { vertices, color: () => rgb(fill) };
    const gradient = svg.split('id="' + fill.slice(5, -1) + '"')[1].split('</linearGradient>')[0];
    const stops = [...gradient.matchAll(/<stop (?:offset="(.*?)" )?stop-color="(.*?)"/g)]
      .map(([, t, color]) => ({ t: Number(t ?? 0), color: rgb(color) }));
    function color(y) {
      const t = (y - top) / height;
      const i = stops.findIndex((s, i) => i > 0 && t <= s.t);
      const a = stops[i - 1], b = stops[i];
      return a.color.map((v, c) => v + (b.color[c] - v) * (t - a.t) / (b.t - a.t));
    }
    return { vertices, color };
  });

function sample(x, y) {
  const u = x - dx, v = y - dy;
  for (const { vertices, color } of polygons) {
    let inside = false;
    let [a, b] = vertices.at(-1);
    for (const [i, j] of vertices) {
      if ((j > v) !== (b > v) && u < i + (a - i) * (v - j) / (b - j)) inside = !inside;
      a = i;
      b = j;
    }
    if (inside) return color(v);
  }
  for (const { half, radius, color } of rects) {
    const d = p => Math.max(0, Math.abs(p - 60) - half + radius);
    if (d(x) ** 2 + d(y) ** 2 <= radius ** 2) return color;
  }
}

function chunk(type, data) {
  const chunk = Buffer.alloc(12 + data.length);
  chunk.writeUInt32BE(data.length);
  chunk.write(type, 4);
  data.copy(chunk, 8);
  chunk.writeUInt32BE(crc32(chunk.subarray(4, -4)), chunk.length - 4);
  return chunk;
}

function png(size) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(size);
  header.writeUInt32BE(size, 4);
  header.set([8, 6], 8);
  const data = Buffer.alloc(size * (1 + 4 * size));
  const n = size <= 48 ? 12 : 4;
  let offset = 0;
  for (let y = 0; y < size; y++) {
    offset++; // filter 0
    for (let x = 0; x < size; x++) {
      const sum = [0, 0, 0];
      let covered = 0;
      for (let j = 0; j < n; j++) {
        for (let i = 0; i < n; i++) {
          const color = sample((x + (i + 0.5) / n) * 120 / size, (y + (j + 0.5) / n) * 120 / size);
          if (!color) continue;
          for (let c = 0; c < 3; c++) sum[c] += color[c];
          covered++;
        }
      }
      for (const v of sum) data[offset++] = Math.round(v / (covered || 1));
      data[offset++] = Math.round(255 * covered / (n * n));
    }
  }
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', header),
    chunk('IDAT', deflateSync(data, { level: 9 })), chunk('IEND', Buffer.alloc(0))]);
}

const sizes = [16, 24, 32, 48, 64, 128, 256];
const directory = Buffer.alloc(6 + 16 * sizes.length);
directory.set([0, 0, 1, 0, sizes.length, 0]);
let offset = directory.length;
const images = sizes.map((size, i) => {
  const image = png(size);
  const entry = 6 + 16 * i;
  directory.set([size & 255, size & 255, 0, 0, 1, 0, 32, 0], entry);
  directory.writeUInt32LE(image.length, entry + 8);
  directory.writeUInt32LE(offset, entry + 12);
  offset += image.length;
  return image;
});
writeFileSync(new URL('../docs/atlas.ico', import.meta.url), Buffer.concat([directory, ...images]));
