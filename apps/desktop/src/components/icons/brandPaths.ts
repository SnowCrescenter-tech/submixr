/**
 * Submixr 品牌矢量几何基准（Squircle 外框 + 谐波分流贝塞尔路径）。
 * 集中维护单一真源，避免 BrandIcon / BrandMark / HarmonicGlyph 之间出现控制点漂移。
 */

export const BRAND_SQUIRCLE_PATH =
  "M 156,16 L 356,16 C 442,16 496,70 496,156 L 496,356 C 496,442 442,496 356,496 L 156,496 C 70,496 16,442 16,356 L 16,156 C 16,70 70,16 156,16 Z";

export const BRAND_BACK_CURVE = "M 138,256 C 234,256 244,346 368,346";
export const BRAND_FRONT_CURVE = "M 138,256 C 234,256 244,166 368,166";
export const BRAND_ORB = { cx: 368, cy: 256, r: 29 } as const;

export const HARMONIC_64_BACK_CURVE = "M 10,32 C 28,32 30,50 54,50";
export const HARMONIC_64_FRONT_CURVE = "M 10,32 C 28,32 30,14 54,14";
export const HARMONIC_64_ORB = { cx: 54, cy: 32, r: 4.5 } as const;
