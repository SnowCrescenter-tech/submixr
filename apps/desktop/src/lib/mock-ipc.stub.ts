/**
 * 生产构建专用 Mock IPC 空桩：确保发布包中零模拟数据与全局调试钩子残留。
 */

export async function mockInvoke<T>(cmd: string): Promise<T> {
  throw new Error(`未检测到桌面宿主桥接，无法调用 ${cmd}；请通过 Submixr 桌面程序启动。`);
}

export function isBrowserMock(): boolean {
  return false;
}
