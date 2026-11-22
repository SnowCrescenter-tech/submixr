let counter = 0;

/** 生成同页绝不冲突的 SVG <defs> ID 前缀 */
export function createSvgId(prefix: string): string {
  counter += 1;
  return `${prefix}-${counter}`;
}
