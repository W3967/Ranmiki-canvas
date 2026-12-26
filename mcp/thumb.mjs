// P025 · MCP 缩略图：纯 JS 解码 PNG/JPEG → 最长边 720 → 无损 WebP
//
// 为什么不用 sharp / libvips / canvas：
//   MCP server 是 `node mcp/star-canvas-mcp.mjs` 直接拉起的，Windows 上不能假设
//   本机有可用的 native addon。这里只用 Node 内置的 zlib，零 npm 依赖。
//
// 输出约定对齐 src-tauri/src/media.rs：
//   路径  <boardId>/thumb/<nodeId>.webp
//   尺寸  最长边 ≤ 720，不放大
//   编码  无损 WebP（前端 <img src={convertFileSrc(...)}> 能直接显示）
//
// 解不开的格式（GIF / AVIF / 损坏字节 / 渐进 JPEG 等）抛错，由调用方按 P021
// 退回 thumb_blob_key = NULL，不让 add_image_node 失败。

import { deflateSync, inflateSync } from "node:zlib";

export const THUMB_MAX_DIM = 720;

export function makeThumbnail(original, maxDim = THUMB_MAX_DIM) {
  const img = decodeImage(original);
  const scaled = scaleToMax(img, maxDim);
  return encodeWebpLossless(scaled);
}

export function decodeImage(buf) {
  if (!buf || buf.length < 8) throw new Error("图片字节太短");
  if (buf[0] === 0x89 && buf[1] === 0x50 && buf[2] === 0x4e && buf[3] === 0x47) {
    return decodePng(buf);
  }
  if (buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff) {
    return decodeJpeg(buf);
  }
  throw new Error("缩略图只解码 PNG / JPEG");
}

export function readWebpSize(buf) {
  if (buf.length < 30) return null;
  if (buf.toString("ascii", 0, 4) !== "RIFF" || buf.toString("ascii", 8, 12) !== "WEBP") {
    return null;
  }
  const chunk = buf.toString("ascii", 12, 16);
  if (chunk === "VP8L" && buf.length >= 25 && buf[20] === 0x2f) {
    const b1 = buf[21];
    const b2 = buf[22];
    const b3 = buf[23];
    const b4 = buf[24];
    return {
      w: 1 + (((b2 & 0x3f) << 8) | b1),
      h: 1 + (((b4 & 0x0f) << 10) | (b3 << 2) | ((b2 & 0xc0) >> 6)),
    };
  }
  if (chunk === "VP8X" && buf.length >= 30) {
    return { w: 1 + buf.readUIntLE(24, 3), h: 1 + buf.readUIntLE(27, 3) };
  }
  if (chunk === "VP8 " && buf.length >= 30) {
    for (let i = 20; i + 9 < buf.length; i += 1) {
      if (buf[i] === 0x9d && buf[i + 1] === 0x01 && buf[i + 2] === 0x2a) {
        return {
          w: buf.readUInt16LE(i + 3) & 0x3fff,
          h: buf.readUInt16LE(i + 5) & 0x3fff,
        };
      }
    }
  }
  return null;
}

function scaleToMax(img, maxDim) {
  const { width, height } = img;
  const longest = Math.max(width, height);
  if (!(longest > maxDim)) return img;
  const scale = maxDim / longest;
  const w = Math.max(1, Math.round(width * scale));
  const h = Math.max(1, Math.round(height * scale));
  return { width: w, height: h, rgba: resampleBilinear(img, w, h) };
}

function resampleBilinear(img, dw, dh) {
  const { width: sw, height: sh, rgba: src } = img;
  const dst = Buffer.alloc(dw * dh * 4);
  for (let y = 0; y < dh; y += 1) {
    const fy = ((y + 0.5) * sh) / dh - 0.5;
    const y0 = Math.max(0, Math.floor(fy));
    const y1 = Math.min(sh - 1, y0 + 1);
    const wy = fy - y0;
    for (let x = 0; x < dw; x += 1) {
      const fx = ((x + 0.5) * sw) / dw - 0.5;
      const x0 = Math.max(0, Math.floor(fx));
      const x1 = Math.min(sw - 1, x0 + 1);
      const wx = fx - x0;
      const i00 = (y0 * sw + x0) * 4;
      const i10 = (y0 * sw + x1) * 4;
      const i01 = (y1 * sw + x0) * 4;
      const i11 = (y1 * sw + x1) * 4;
      const o = (y * dw + x) * 4;
      for (let c = 0; c < 4; c += 1) {
        const v0 = src[i00 + c] * (1 - wx) + src[i10 + c] * wx;
        const v1 = src[i01 + c] * (1 - wx) + src[i11 + c] * wx;
        dst[o + c] = Math.round(v0 * (1 - wy) + v1 * wy);
      }
    }
  }
  return dst;
}

// --- PNG --------------------------------------------------------------------

function decodePng(buf) {
  if (buf.length < 24 || buf.toString("ascii", 12, 16) !== "IHDR") {
    throw new Error("PNG 缺少 IHDR");
  }
  const width = buf.readUInt32BE(16);
  const height = buf.readUInt32BE(20);
  const bitDepth = buf[24];
  const colorType = buf[25];
  const compression = buf[26];
  const filter = buf[27];
  const interlace = buf[28];
  if (compression !== 0 || filter !== 0) throw new Error("不支持的 PNG 压缩/过滤方法");
  if (!(width > 0 && height > 0 && width <= 100000 && height <= 100000)) {
    throw new Error("PNG 尺寸不合法");
  }
  if (![1, 2, 4, 8, 16].includes(bitDepth)) throw new Error("不支持的 PNG 位深");

  let offset = 8;
  const idat = [];
  let palette = null;
  let trns = null;
  while (offset + 12 <= buf.length) {
    const len = buf.readUInt32BE(offset);
    const type = buf.toString("ascii", offset + 4, offset + 8);
    const dataStart = offset + 8;
    const dataEnd = dataStart + len;
    if (dataEnd + 4 > buf.length) throw new Error("PNG chunk 截断");
    if (type === "PLTE") palette = buf.subarray(dataStart, dataEnd);
    else if (type === "tRNS") trns = buf.subarray(dataStart, dataEnd);
    else if (type === "IDAT") idat.push(buf.subarray(dataStart, dataEnd));
    else if (type === "IEND") break;
    offset = dataEnd + 4;
  }
  if (idat.length === 0) throw new Error("PNG 缺少 IDAT");
  const inflated = inflateSync(Buffer.concat(idat));

  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[colorType];
  if (!channels) throw new Error(`不支持的 PNG 颜色类型 ${colorType}`);
  if (colorType === 3 && !palette) throw new Error("索引 PNG 缺少 PLTE");

  const rgba = Buffer.alloc(width * height * 4);
  if (interlace === 0) {
    decodePngPass(inflated, 0, width, height, bitDepth, colorType, channels, palette, trns, rgba, width);
  } else if (interlace === 1) {
    decodePngAdam7(inflated, width, height, bitDepth, colorType, channels, palette, trns, rgba);
  } else {
    throw new Error("不支持的 PNG 隔行方式");
  }
  return { width, height, rgba };
}

const ADAM7 = [
  [0, 0, 8, 8],
  [4, 0, 8, 8],
  [0, 4, 4, 8],
  [2, 0, 4, 4],
  [0, 2, 2, 4],
  [1, 0, 2, 2],
  [0, 1, 1, 2],
];

function decodePngAdam7(inflated, width, height, bitDepth, colorType, channels, palette, trns, rgba) {
  let srcOff = 0;
  for (const [x0, y0, dx, dy] of ADAM7) {
    const pw = Math.ceil((width - x0) / dx);
    const ph = Math.ceil((height - y0) / dy);
    if (pw <= 0 || ph <= 0) continue;
    const pass = Buffer.alloc(pw * ph * 4);
    srcOff = decodePngPass(
      inflated,
      srcOff,
      pw,
      ph,
      bitDepth,
      colorType,
      channels,
      palette,
      trns,
      pass,
      pw,
    );
    for (let y = 0; y < ph; y += 1) {
      for (let x = 0; x < pw; x += 1) {
        const si = (y * pw + x) * 4;
        const di = ((y0 + y * dy) * width + (x0 + x * dx)) * 4;
        pass.copy(rgba, di, si, si + 4);
      }
    }
  }
}

function decodePngPass(
  inflated,
  srcOff,
  width,
  height,
  bitDepth,
  colorType,
  channels,
  palette,
  trns,
  rgba,
  strideWidth,
) {
  const bitsPerPixel = channels * bitDepth;
  const rowBytes = Math.ceil((width * bitsPerPixel) / 8);
  const bpp = Math.max(1, Math.ceil(bitsPerPixel / 8));
  let prev = Buffer.alloc(rowBytes);
  for (let y = 0; y < height; y += 1) {
    if (srcOff + 1 + rowBytes > inflated.length) throw new Error("PNG 像素数据不够");
    const filterType = inflated[srcOff];
    srcOff += 1;
    const row = Buffer.from(inflated.subarray(srcOff, srcOff + rowBytes));
    srcOff += rowBytes;
    unfilterPngRow(filterType, row, prev, bpp);
    writePngRowRgba(row, width, bitDepth, colorType, channels, palette, trns, rgba, y, strideWidth);
    prev = row;
  }
  return srcOff;
}

function unfilterPngRow(type, row, prev, bpp) {
  if (type === 0) return;
  for (let i = 0; i < row.length; i += 1) {
    const a = i >= bpp ? row[i - bpp] : 0;
    const b = prev[i];
    const c = i >= bpp ? prev[i - bpp] : 0;
    let v = row[i];
    if (type === 1) v = (v + a) & 255;
    else if (type === 2) v = (v + b) & 255;
    else if (type === 3) v = (v + Math.floor((a + b) / 2)) & 255;
    else if (type === 4) v = (v + paeth(a, b, c)) & 255;
    else throw new Error(`未知 PNG 过滤器 ${type}`);
    row[i] = v;
  }
}

function paeth(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

function samplePng(row, index, bitDepth) {
  if (bitDepth === 8) return row[index];
  if (bitDepth === 16) return row[index * 2];
  const bitIndex = index * bitDepth;
  const byte = row[bitIndex >> 3];
  const shift = 8 - bitDepth - (bitIndex & 7);
  const mask = (1 << bitDepth) - 1;
  return (byte >> shift) & mask;
}

function scaleSample(v, bitDepth) {
  if (bitDepth === 8) return v;
  if (bitDepth === 16) return v;
  const max = (1 << bitDepth) - 1;
  return Math.round((v * 255) / max);
}

function writePngRowRgba(row, width, bitDepth, colorType, channels, palette, trns, rgba, y, strideWidth) {
  for (let x = 0; x < width; x += 1) {
    const o = (y * strideWidth + x) * 4;
    if (colorType === 0) {
      const g = scaleSample(samplePng(row, x, bitDepth), bitDepth);
      rgba[o] = g;
      rgba[o + 1] = g;
      rgba[o + 2] = g;
      rgba[o + 3] = 255;
      if (trns && trns.length >= 2) {
        const key = bitDepth === 16 ? trns.readUInt16BE(0) >> 8 : trns[1] ?? trns[0];
        if (g === key) rgba[o + 3] = 0;
      }
    } else if (colorType === 2) {
      const r = scaleSample(samplePng(row, x * 3, bitDepth), bitDepth);
      const g = scaleSample(samplePng(row, x * 3 + 1, bitDepth), bitDepth);
      const b = scaleSample(samplePng(row, x * 3 + 2, bitDepth), bitDepth);
      rgba[o] = r;
      rgba[o + 1] = g;
      rgba[o + 2] = b;
      rgba[o + 3] = 255;
      if (trns && trns.length >= 6) {
        const kr = trns[1];
        const kg = trns[3];
        const kb = trns[5];
        if (r === kr && g === kg && b === kb) rgba[o + 3] = 0;
      }
    } else if (colorType === 3) {
      const idx = samplePng(row, x, bitDepth);
      const p = idx * 3;
      if (p + 2 >= palette.length) throw new Error("PNG 调色板索引越界");
      rgba[o] = palette[p];
      rgba[o + 1] = palette[p + 1];
      rgba[o + 2] = palette[p + 2];
      rgba[o + 3] = trns && idx < trns.length ? trns[idx] : 255;
    } else if (colorType === 4) {
      const g = scaleSample(samplePng(row, x * 2, bitDepth), bitDepth);
      const a = scaleSample(samplePng(row, x * 2 + 1, bitDepth), bitDepth);
      rgba[o] = g;
      rgba[o + 1] = g;
      rgba[o + 2] = g;
      rgba[o + 3] = a;
    } else {
      rgba[o] = scaleSample(samplePng(row, x * 4, bitDepth), bitDepth);
      rgba[o + 1] = scaleSample(samplePng(row, x * 4 + 1, bitDepth), bitDepth);
      rgba[o + 2] = scaleSample(samplePng(row, x * 4 + 2, bitDepth), bitDepth);
      rgba[o + 3] = scaleSample(samplePng(row, x * 4 + 3, bitDepth), bitDepth);
    }
  }
}

/** 测试用：写一张 8-bit RGBA PNG。 */
export function encodePngRgba(width, height, rgba) {
  const raw = Buffer.alloc((width * 4 + 1) * height);
  for (let y = 0; y < height; y += 1) {
    const rowStart = y * (width * 4 + 1);
    raw[rowStart] = 0;
    rgba.copy(raw, rowStart + 1, y * width * 4, (y + 1) * width * 4);
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const chunks = [
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", deflateSync(raw)),
    pngChunk("IEND", Buffer.alloc(0)),
  ];
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), ...chunks]);
}

function pngChunk(type, data) {
  const out = Buffer.alloc(12 + data.length);
  out.writeUInt32BE(data.length, 0);
  out.write(type, 4, 4, "ascii");
  data.copy(out, 8);
  const crc = crc32(out.subarray(4, 8 + data.length));
  out.writeUInt32BE(crc, 8 + data.length);
  return out;
}

const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) c = CRC_TABLE[(c ^ buf[i]) & 255] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

// --- JPEG（基线顺序 DCT） ---------------------------------------------------

function decodeJpeg(buf) {
  const st = { buf, i: 2 };
  const qt = [];
  const htDC = [];
  const htAC = [];
  let frame = null;
  let restartInterval = 0;

  while (st.i < buf.length) {
    if (buf[st.i] !== 0xff) {
      st.i += 1;
      continue;
    }
    while (st.i < buf.length && buf[st.i] === 0xff) st.i += 1;
    if (st.i >= buf.length) break;
    const marker = buf[st.i];
    st.i += 1;
    if (marker === 0xd8 || marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) continue;
    if (marker === 0xd9) break;
    if (st.i + 2 > buf.length) throw new Error("JPEG 段截断");
    const len = buf.readUInt16BE(st.i);
    if (len < 2 || st.i + len > buf.length) throw new Error("JPEG 段长度非法");
    const data = buf.subarray(st.i + 2, st.i + len);
    st.i += len;

    if (marker === 0xdb) readDqt(data, qt);
    else if (marker === 0xc4) readDht(data, htDC, htAC);
    else if (marker === 0xdd) restartInterval = data.readUInt16BE(0);
    else if (marker === 0xc0 || marker === 0xc1) frame = readSof(data);
    else if (marker === 0xc2) throw new Error("暂不解码渐进 JPEG");
    else if (marker === 0xda) {
      if (!frame) throw new Error("JPEG 缺少 SOF");
      const scan = readSos(data, frame);
      const entropy = buf.subarray(st.i);
      return decodeJpegScan(frame, scan, entropy, qt, htDC, htAC, restartInterval);
    }
  }
  throw new Error("JPEG 缺少图像数据");
}

function readDqt(data, qt) {
  let i = 0;
  while (i < data.length) {
    const info = data[i];
    i += 1;
    const id = info & 15;
    const prec = info >> 4;
    const table = new Int32Array(64);
    for (let k = 0; k < 64; k += 1) {
      table[k] = prec ? data.readUInt16BE(i + k * 2) : data[i + k];
    }
    i += prec ? 128 : 64;
    qt[id] = table;
  }
}

function readDht(data, htDC, htAC) {
  let i = 0;
  while (i < data.length) {
    const info = data[i];
    i += 1;
    const cls = info >> 4;
    const id = info & 15;
    const counts = data.subarray(i, i + 16);
    i += 16;
    let total = 0;
    for (let k = 0; k < 16; k += 1) total += counts[k];
    const symbols = data.subarray(i, i + total);
    i += total;
    const table = buildJpegHuffman(counts, symbols);
    if (cls === 0) htDC[id] = table;
    else htAC[id] = table;
  }
}

function buildJpegHuffman(counts, symbols) {
  const table = [];
  let code = 0;
  let si = 0;
  for (let len = 1; len <= 16; len += 1) {
    for (let n = 0; n < counts[len - 1]; n += 1) {
      table.push({ code, len, symbol: symbols[si] });
      si += 1;
      code += 1;
    }
    code <<= 1;
  }
  return table;
}

function readSof(data) {
  const precision = data[0];
  if (precision !== 8) throw new Error("只解码 8-bit JPEG");
  const height = data.readUInt16BE(1);
  const width = data.readUInt16BE(3);
  const n = data[5];
  if (!(width > 0 && height > 0) || n < 1 || n > 4) throw new Error("JPEG 尺寸/分量非法");
  const comps = [];
  let maxH = 1;
  let maxV = 1;
  for (let i = 0; i < n; i += 1) {
    const id = data[6 + i * 3];
    const hv = data[7 + i * 3];
    const h = hv >> 4;
    const v = hv & 15;
    const q = data[8 + i * 3];
    maxH = Math.max(maxH, h);
    maxV = Math.max(maxV, v);
    comps.push({ id, h, v, q, pred: 0 });
  }
  return { width, height, comps, maxH, maxV };
}

function readSos(data, frame) {
  const n = data[0];
  const scan = [];
  for (let i = 0; i < n; i += 1) {
    const id = data[1 + i * 2];
    const tdta = data[2 + i * 2];
    const comp = frame.comps.find((c) => c.id === id);
    if (!comp) throw new Error("JPEG SOS 分量不存在");
    scan.push({ comp, dc: tdta >> 4, ac: tdta & 15 });
  }
  return scan;
}

function decodeJpegScan(frame, scan, entropy, qt, htDC, htAC, restartInterval) {
  const bits = new JpegBits(entropy);
  const mcuW = frame.maxH * 8;
  const mcuH = frame.maxV * 8;
  const mcusX = Math.ceil(frame.width / mcuW);
  const mcusY = Math.ceil(frame.height / mcuH);
  const planes = frame.comps.map((c) => ({
    w: mcusX * c.h * 8,
    h: mcusY * c.v * 8,
    data: new Int16Array(mcusX * c.h * 8 * mcusY * c.v * 8),
  }));

  let mcuCount = 0;
  for (let my = 0; my < mcusY; my += 1) {
    for (let mx = 0; mx < mcusX; mx += 1) {
      if (restartInterval > 0 && mcuCount > 0 && mcuCount % restartInterval === 0) {
        bits.alignRestart();
        for (const c of frame.comps) c.pred = 0;
      }
      for (const s of scan) {
        const c = s.comp;
        const plane = planes[frame.comps.indexOf(c)];
        const q = qt[c.q];
        const dc = htDC[s.dc];
        const ac = htAC[s.ac];
        if (!q || !dc || !ac) throw new Error("JPEG 缺少量化表或哈夫曼表");
        for (let v = 0; v < c.v; v += 1) {
          for (let h = 0; h < c.h; h += 1) {
            const block = decodeJpegBlock(bits, dc, ac, c);
            dequantIdct(block, q);
            const x0 = (mx * c.h + h) * 8;
            const y0 = (my * c.v + v) * 8;
            for (let y = 0; y < 8; y += 1) {
              for (let x = 0; x < 8; x += 1) {
                plane.data[(y0 + y) * plane.w + (x0 + x)] = block[y * 8 + x];
              }
            }
          }
        }
      }
      mcuCount += 1;
    }
  }

  const rgba = Buffer.alloc(frame.width * frame.height * 4);
  const yPlane = planes[0];
  const cbPlane = planes[1];
  const crPlane = planes[2];
  const yComp = frame.comps[0];
  for (let y = 0; y < frame.height; y += 1) {
    for (let x = 0; x < frame.width; x += 1) {
      const Y = samplePlane(yPlane, x, y, yComp, frame) + 128;
      let r;
      let g;
      let b;
      if (frame.comps.length === 1) {
        r = g = b = Y;
      } else {
        const cb = samplePlane(cbPlane, x, y, frame.comps[1], frame);
        const cr = samplePlane(crPlane, x, y, frame.comps[2], frame);
        r = Y + 1.402 * cr;
        g = Y - 0.344136 * cb - 0.714136 * cr;
        b = Y + 1.772 * cb;
      }
      const o = (y * frame.width + x) * 4;
      rgba[o] = clampByte(r);
      rgba[o + 1] = clampByte(g);
      rgba[o + 2] = clampByte(b);
      rgba[o + 3] = 255;
    }
  }
  return { width: frame.width, height: frame.height, rgba };
}

function samplePlane(plane, x, y, comp, frame) {
  const sx = Math.min(plane.w - 1, Math.floor((x * comp.h) / frame.maxH));
  const sy = Math.min(plane.h - 1, Math.floor((y * comp.v) / frame.maxV));
  return plane.data[sy * plane.w + sx];
}

function clampByte(v) {
  return Math.max(0, Math.min(255, Math.round(v)));
}

class JpegBits {
  constructor(buf) {
    this.buf = buf;
    this.i = 0;
    this.bits = 0;
    this.n = 0;
  }
  fill() {
    while (this.n <= 24 && this.i < this.buf.length) {
      let b = this.buf[this.i];
      this.i += 1;
      if (b === 0xff) {
        const n = this.buf[this.i];
        this.i += 1;
        if (n === 0x00) b = 0xff;
        else {
          this.i -= 2;
          break;
        }
      }
      this.bits = (this.bits << 8) | b;
      this.n += 8;
    }
  }
  readBit() {
    if (this.n === 0) this.fill();
    if (this.n === 0) return 0;
    this.n -= 1;
    return (this.bits >> this.n) & 1;
  }
  readBits(k) {
    let v = 0;
    for (let i = 0; i < k; i += 1) v = (v << 1) | this.readBit();
    return v;
  }
  decodeHuff(table) {
    let code = 0;
    for (let len = 1; len <= 16; len += 1) {
      code = (code << 1) | this.readBit();
      for (const e of table) {
        if (e.len === len && e.code === code) return e.symbol;
      }
    }
    throw new Error("JPEG 哈夫曼解码失败");
  }
  alignRestart() {
    this.n = 0;
    this.bits = 0;
    while (this.i + 1 < this.buf.length) {
      if (this.buf[this.i] === 0xff && this.buf[this.i + 1] >= 0xd0 && this.buf[this.i + 1] <= 0xd7) {
        this.i += 2;
        return;
      }
      this.i += 1;
    }
  }
}

const ZIGZAG = [
  0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13,
  6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38,
  31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

function decodeJpegBlock(bits, dcTable, acTable, comp) {
  const coeff = new Int32Array(64);
  const t = bits.decodeHuff(dcTable);
  const diff = t === 0 ? 0 : jpegReceive(bits, t);
  comp.pred += diff;
  coeff[0] = comp.pred;
  let k = 1;
  while (k < 64) {
    const rs = bits.decodeHuff(acTable);
    const r = rs >> 4;
    const s = rs & 15;
    if (s === 0) {
      if (r === 15) {
        k += 16;
        continue;
      }
      break;
    }
    k += r;
    if (k > 63) break;
    coeff[ZIGZAG[k]] = jpegReceive(bits, s);
    k += 1;
  }
  return coeff;
}

function jpegReceive(bits, s) {
  const v = bits.readBits(s);
  const vt = 1 << (s - 1);
  return v < vt ? v - (1 << s) + 1 : v;
}

function dequantIdct(block, q) {
  const f = new Float64Array(64);
  for (let i = 0; i < 64; i += 1) f[i] = block[i] * q[i];
  const tmp = new Float64Array(64);
  for (let y = 0; y < 8; y += 1) {
    for (let x = 0; x < 8; x += 1) {
      let sum = 0;
      for (let u = 0; u < 8; u += 1) {
        const cu = u === 0 ? Math.SQRT1_2 : 1;
        sum += cu * f[y * 8 + u] * Math.cos(((2 * x + 1) * u * Math.PI) / 16);
      }
      tmp[y * 8 + x] = sum / 2;
    }
  }
  for (let x = 0; x < 8; x += 1) {
    for (let y = 0; y < 8; y += 1) {
      let sum = 0;
      for (let v = 0; v < 8; v += 1) {
        const cv = v === 0 ? Math.SQRT1_2 : 1;
        sum += cv * tmp[v * 8 + x] * Math.cos(((2 * y + 1) * v * Math.PI) / 16);
      }
      block[y * 8 + x] = Math.round(sum / 2);
    }
  }
}

// --- 无损 WebP (VP8L) -------------------------------------------------------

const CODE_LENGTH_ORDER = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

function encodeWebpLossless(img) {
  const { width, height, rgba } = img;
  if (width < 1 || height < 1 || width > 16384 || height > 16384) {
    throw new Error("WebP 尺寸超出 VP8L 范围");
  }
  const bw = new BitWriter();
  bw.writeBits(0x2f, 8);
  bw.writeBits(width - 1, 14);
  bw.writeBits(height - 1, 14);
  let hasAlpha = false;
  for (let i = 3; i < rgba.length; i += 4) {
    if (rgba[i] !== 255) {
      hasAlpha = true;
      break;
    }
  }
  bw.writeBits(hasAlpha ? 1 : 0, 1);
  bw.writeBits(0, 3); // version
  bw.writeBits(0, 1); // no transform
  bw.writeBits(0, 1); // no color cache
  bw.writeBits(0, 1); // no meta Huffman

  const n = width * height;
  const green = new Int32Array(n);
  const red = new Int32Array(n);
  const blue = new Int32Array(n);
  const alpha = new Int32Array(n);
  const freqG = new Int32Array(280);
  const freqR = new Int32Array(256);
  const freqB = new Int32Array(256);
  const freqA = new Int32Array(256);
  for (let i = 0; i < n; i += 1) {
    const o = i * 4;
    red[i] = rgba[o];
    green[i] = rgba[o + 1];
    blue[i] = rgba[o + 2];
    alpha[i] = rgba[o + 3];
    freqG[green[i]] += 1;
    freqR[red[i]] += 1;
    freqB[blue[i]] += 1;
    freqA[alpha[i]] += 1;
  }
  const treeG = buildHuffTree(freqG);
  const treeR = buildHuffTree(freqR);
  const treeB = buildHuffTree(freqB);
  const treeA = buildHuffTree(freqA);
  const treeD = buildHuffTree(singleFreq(40, 0));
  writeHuffTree(bw, treeG);
  writeHuffTree(bw, treeR);
  writeHuffTree(bw, treeB);
  writeHuffTree(bw, treeA);
  writeHuffTree(bw, treeD);

  for (let i = 0; i < n; i += 1) {
    writeHuffSymbol(bw, treeG, green[i]);
    writeHuffSymbol(bw, treeR, red[i]);
    writeHuffSymbol(bw, treeB, blue[i]);
    writeHuffSymbol(bw, treeA, alpha[i]);
  }

  const payload = bw.finish();
  return wrapWebp(payload);
}

function singleFreq(size, symbol) {
  const f = new Int32Array(size);
  f[symbol] = 1;
  return f;
}

function wrapWebp(vp8l) {
  const pad = vp8l.length & 1;
  const riffSize = 4 + 8 + vp8l.length + pad;
  const out = Buffer.alloc(8 + riffSize);
  out.write("RIFF", 0, 4, "ascii");
  out.writeUInt32LE(riffSize, 4);
  out.write("WEBP", 8, 4, "ascii");
  out.write("VP8L", 12, 4, "ascii");
  out.writeUInt32LE(vp8l.length, 16);
  vp8l.copy(out, 20);
  return out;
}

class BitWriter {
  constructor() {
    this.bytes = [];
    this.bitBuf = 0;
    this.bitCount = 0;
  }
  writeBits(value, n) {
    this.bitBuf |= (value & ((1 << n) - 1)) << this.bitCount;
    this.bitCount += n;
    while (this.bitCount >= 8) {
      this.bytes.push(this.bitBuf & 255);
      this.bitBuf >>= 8;
      this.bitCount -= 8;
    }
  }
  finish() {
    if (this.bitCount > 0) this.bytes.push(this.bitBuf & 255);
    return Buffer.from(this.bytes);
  }
}

function buildHuffTree(freqs) {
  const symbols = [];
  for (let i = 0; i < freqs.length; i += 1) {
    if (freqs[i] > 0) symbols.push(i);
  }
  const alphabet = freqs.length;
  const lengths = new Uint8Array(alphabet);
  if (symbols.length === 0) {
    return { alphabet, lengths, codes: new Uint16Array(alphabet), simple: [0] };
  }
  if (symbols.length === 1) {
    return { alphabet, lengths, codes: new Uint16Array(alphabet), simple: [symbols[0]] };
  }
  if (symbols.length === 2) {
    lengths[symbols[0]] = 1;
    lengths[symbols[1]] = 1;
    const codes = canonicalCodes(lengths);
    return { alphabet, lengths, codes, simple: symbols };
  }

  const nodes = symbols.map((s) => ({ s, f: freqs[s], left: null, right: null }));
  while (nodes.length > 1) {
    nodes.sort((a, b) => a.f - b.f || (a.s ?? 1e9) - (b.s ?? 1e9));
    const a = nodes.shift();
    const b = nodes.shift();
    nodes.push({ s: null, f: a.f + b.f, left: a, right: b });
  }
  const walk = (node, depth) => {
    if (node.s !== null) {
      lengths[node.s] = Math.max(1, depth);
      return;
    }
    walk(node.left, depth + 1);
    walk(node.right, depth + 1);
  };
  walk(nodes[0], 0);
  limitHuffmanLengths(lengths, 15);
  const codes = canonicalCodes(lengths);
  return { alphabet, lengths, codes, simple: null };
}

function limitHuffmanLengths(lengths, maxLen) {
  let changed = true;
  while (changed) {
    changed = false;
    for (let i = 0; i < lengths.length; i += 1) {
      if (lengths[i] > maxLen) {
        lengths[i] = maxLen;
        changed = true;
      }
    }
    let kraft = 0;
    for (let i = 0; i < lengths.length; i += 1) {
      if (lengths[i] > 0) kraft += 2 ** (maxLen - lengths[i]);
    }
    const limit = 2 ** maxLen;
    if (kraft <= limit) return;
    // 超了就把最长的码再缩短一档做不到，改为把某个最长码加长（降低 kraft）
    let longest = 0;
    let idx = -1;
    for (let i = 0; i < lengths.length; i += 1) {
      if (lengths[i] > longest) {
        longest = lengths[i];
        idx = i;
      }
    }
    if (idx < 0 || longest >= maxLen) {
      // 已经顶满还超：把出现过的符号全部改成尽量均匀的长度
      const used = [];
      for (let i = 0; i < lengths.length; i += 1) if (lengths[i] > 0) used.push(i);
      const bits = Math.min(maxLen, Math.ceil(Math.log2(used.length)));
      lengths.fill(0);
      for (const s of used) lengths[s] = bits;
      return;
    }
    lengths[idx] += 1;
    changed = true;
  }
}

function canonicalCodes(lengths) {
  const codes = new Uint16Array(lengths.length);
  const blCount = new Int32Array(16);
  for (let i = 0; i < lengths.length; i += 1) {
    if (lengths[i] > 0) blCount[lengths[i]] += 1;
  }
  const next = new Int32Array(16);
  let code = 0;
  for (let bits = 1; bits <= 15; bits += 1) {
    code = (code + blCount[bits - 1]) << 1;
    next[bits] = code;
  }
  for (let i = 0; i < lengths.length; i += 1) {
    const len = lengths[i];
    if (len > 0) {
      codes[i] = next[len];
      next[len] += 1;
    }
  }
  return codes;
}

function writeHuffTree(bw, tree) {
  if (tree.simple) {
    bw.writeBits(1, 1); // simple
    bw.writeBits(tree.simple.length - 1, 1);
    const s0 = tree.simple[0];
    if (s0 < 2) {
      bw.writeBits(0, 1); // 1-bit symbol
      bw.writeBits(s0, 1);
    } else {
      bw.writeBits(1, 1);
      bw.writeBits(s0, 8);
    }
    if (tree.simple.length === 2) bw.writeBits(tree.simple[1], 8);
    return;
  }
  bw.writeBits(0, 1); // normal
  const tokens = encodeCodeLengths(tree.lengths);
  const freq = new Int32Array(19);
  for (const t of tokens) freq[t.sym] += 1;
  const clTree = buildHuffTree(freq);
  // 至少写 4 个 code-length 码长
  let last = 3;
  for (let i = 0; i < 19; i += 1) {
    if (clTree.lengths[CODE_LENGTH_ORDER[i]] !== 0) last = i;
  }
  const numCodeLengths = Math.max(4, last + 1);
  bw.writeBits(numCodeLengths - 4, 4);
  for (let i = 0; i < numCodeLengths; i += 1) {
    bw.writeBits(clTree.lengths[CODE_LENGTH_ORDER[i]], 3);
  }
  // 没有 max_symbol 截断
  bw.writeBits(0, 1);
  for (const t of tokens) {
    writeHuffSymbol(bw, clTree, t.sym);
    if (t.sym === 16) bw.writeBits(t.extra, 2);
    else if (t.sym === 17) bw.writeBits(t.extra, 3);
    else if (t.sym === 18) bw.writeBits(t.extra, 7);
  }
}

function encodeCodeLengths(lengths) {
  const tokens = [];
  let i = 0;
  let prev = 8;
  while (i < lengths.length) {
    const v = lengths[i];
    if (v === 0) {
      let run = 1;
      while (i + run < lengths.length && lengths[i + run] === 0) run += 1;
      let left = run;
      while (left > 0) {
        if (left >= 11) {
          const n = Math.min(138, left);
          tokens.push({ sym: 18, extra: n - 11 });
          left -= n;
        } else if (left >= 3) {
          const n = Math.min(10, left);
          tokens.push({ sym: 17, extra: n - 3 });
          left -= n;
        } else {
          tokens.push({ sym: 0, extra: 0 });
          left -= 1;
        }
      }
      i += run;
      continue;
    }
    if (v === prev) {
      let run = 1;
      while (i + run < lengths.length && lengths[i + run] === prev) run += 1;
      // 先写出第一个（非重复），其余用 16
      tokens.push({ sym: v, extra: 0 });
      let left = run - 1;
      while (left >= 3) {
        const n = Math.min(6, left);
        tokens.push({ sym: 16, extra: n - 3 });
        left -= n;
      }
      while (left > 0) {
        tokens.push({ sym: v, extra: 0 });
        left -= 1;
      }
      i += run;
      continue;
    }
    tokens.push({ sym: v, extra: 0 });
    prev = v;
    i += 1;
  }
  return tokens;
}

function writeHuffSymbol(bw, tree, symbol) {
  if (tree.simple) {
    if (tree.simple.length === 1) return;
    bw.writeBits(symbol === tree.simple[0] ? 0 : 1, 1);
    return;
  }
  const len = tree.lengths[symbol];
  const code = tree.codes[symbol];
  // VP8L：规范码按 MSB first 写入 LSB-first 比特流
  for (let i = len - 1; i >= 0; i -= 1) {
    bw.writeBits((code >> i) & 1, 1);
  }
}
