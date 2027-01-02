// Aurora "sweeping second" background, kept in sync with
// BuiltinTheme::Aurora in src-tauri/src/compositor.rs.
//
// The backend renders this background into RGB565 with 4x4 Bayer dithering before
// drawing the dial, ticks and clock. Reproduce the same pixels here so the classic
// theme preview shows the same ribbons and colour tones as the physical screen.

const AURORA_SIZE = 480;

// Must match BAYER_4X4 in src-tauri/src/compositor.rs.
const BAYER_4X4 = [
  [0, 8, 2, 10],
  [12, 4, 14, 6],
  [3, 11, 1, 9],
  [15, 7, 13, 5],
];

function quantizeRgb565(red, green, blue, x, y) {
  const threshold = BAYER_4X4[y & 3][x & 3];
  const r = Math.max(0, Math.min(255, Math.round(red)));
  const g = Math.max(0, Math.min(255, Math.round(green)));
  const b = Math.max(0, Math.min(255, Math.round(blue)));
  // floor(channel / 255 * (levels - 1) + threshold / 16), in integer arithmetic.
  const r5 = Math.min(31, Math.floor((r * 496 + threshold * 255) / 4080));
  const g6 = Math.min(63, Math.floor((g * 1008 + threshold * 255) / 4080));
  const b5 = Math.min(31, Math.floor((b * 496 + threshold * 255) / 4080));
  return [
    (r5 << 3) | (r5 >> 2),
    (g6 << 2) | (g6 >> 4),
    (b5 << 3) | (b5 >> 2),
  ];
}

/**
 * Fill an RGBA buffer with the static aurora background (before the dial overlay).
 * @param {Uint8ClampedArray} data RGBA pixel buffer, length = width * height * 4
 * @param {number} width
 * @param {number} height
 */
export function fillAuroraBackground(data, width = AURORA_SIZE, height = AURORA_SIZE) {
  if (width <= 0 || height <= 0 || data.length < width * height * 4) {
    throw new Error('Invalid aurora background buffer');
  }

  for (let y = 0; y < height; y++) {
    const v = y / height;
    const dy = v - 0.5;
    const rowOffset = y * width * 4;
    for (let x = 0; x < width; x++) {
      const u = x / width;
      const dx = u - 0.5;
      const wave1 = Math.sin(u * 4.2 + v * 1.4) * 0.16 + 0.42;
      const band1 = Math.exp(-Math.pow((v - wave1) * 5.2, 2));
      const wave2 = Math.cos(u * 3.1 - v * 1.1 + 1.8) * 0.14 + 0.6;
      const band2 = Math.exp(-Math.pow((v - wave2) * 4.5, 2));
      const vig = Math.max(0.45, Math.min(1, 1 - Math.sqrt(dx * dx + dy * dy) * 0.65));
      const r = (10 + band1 * 22 + band2 * 95) * vig;
      const g = (18 + band1 * 185 + band2 * 105) * vig;
      const b = (36 + band1 * 210 + band2 * 225) * vig;
      const [r8, g8, b8] = quantizeRgb565(r, g, b, x, y);
      const offset = rowOffset + x * 4;
      data[offset] = r8;
      data[offset + 1] = g8;
      data[offset + 2] = b8;
      data[offset + 3] = 255;
    }
  }
}
