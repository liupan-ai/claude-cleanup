// 生成最小可用的应用图标：icon.png (256x256) 与 icon.ico（内嵌 PNG）
// 仅使用 Node 内置模块，无第三方依赖。
import { deflateSync, crc32 } from "node:zlib";
import { writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src-tauri", "icons");
mkdirSync(outDir, { recursive: true });

const SIZE = 256;

// 像素绘制：深色圆角方块底 + 中间亮色"扫帚/清除"几何图形
function px(x, y) {
  // 背景：透明（圆角外）
  const r = 48; // 圆角半径
  const inCorner =
    (x < r && y < r && (x - r) ** 2 + (y - r) ** 2 > r * r) ||
    (x >= SIZE - r && y < r && (x - (SIZE - r)) ** 2 + (y - r) ** 2 > r * r) ||
    (x < r && y >= SIZE - r && (x - r) ** 2 + (y - (SIZE - r)) ** 2 > r * r) ||
    (x >= SIZE - r && y >= SIZE - r && (x - (SIZE - r)) ** 2 + (y - (SIZE - r)) ** 2 > r * r);
  if (inCorner) return [0, 0, 0, 0];

  // 底色 #24283b
  let c = [0x24, 0x28, 0x3b, 0xff];

  // 圆形徽章 #7aa2f7
  const cx = SIZE / 2, cy = SIZE / 2, R = 88;
  const d2 = (x - cx) ** 2 + (y - cy) ** 2;
  if (d2 <= R * R) c = [0x7a, 0xa2, 0xf7, 0xff];

  // 斜向"擦除"条 #1f2335（模拟清理划痕）
  const band = Math.abs((x - cx) - (y - cy));
  if (d2 <= R * R && band < 18) c = [0x1f, 0x23, 0x35, 0xff];

  return c;
}

// 组装 PNG 扫描线（每行前置 filter=0）
const raw = Buffer.alloc(SIZE * (SIZE * 4 + 1));
let o = 0;
for (let y = 0; y < SIZE; y++) {
  raw[o++] = 0;
  for (let x = 0; x < SIZE; x++) {
    const [r, g, b, a] = px(x, y);
    raw[o++] = r; raw[o++] = g; raw[o++] = b; raw[o++] = a;
  }
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body) >>> 0);
  return Buffer.concat([len, body, crc]);
}

const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(SIZE, 0);
ihdr.writeUInt32BE(SIZE, 4);
ihdr[8] = 8;  // bit depth
ihdr[9] = 6;  // color type RGBA
const png = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  chunk("IHDR", ihdr),
  chunk("IDAT", deflateSync(raw, { level: 9 })),
  chunk("IEND", Buffer.alloc(0)),
]);
writeFileSync(join(outDir, "icon.png"), png);

// ICO：Vista+ 支持直接内嵌 PNG 数据
const icoHeader = Buffer.alloc(6);
icoHeader.writeUInt16LE(0, 0); // reserved
icoHeader.writeUInt16LE(1, 2); // type = icon
icoHeader.writeUInt16LE(1, 4); // count
const entry = Buffer.alloc(16);
entry[0] = 0; // 256
entry[1] = 0; // 256
entry[2] = 0; // palette
entry[3] = 0; // reserved
entry.writeUInt16LE(1, 4);  // planes
entry.writeUInt16LE(32, 6); // bpp
entry.writeUInt32LE(png.length, 8);
entry.writeUInt32LE(6 + 16, 12); // offset
writeFileSync(join(outDir, "icon.ico"), Buffer.concat([icoHeader, entry, png]));

console.log("icons written:", outDir);
