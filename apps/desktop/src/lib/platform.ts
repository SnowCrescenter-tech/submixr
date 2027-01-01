import { BROWSER_MOCK } from "./api/transport";

// 原生宿主目前提供右侧控制区。浏览器预览只切换界面能力，不模拟底层系统接口。
const portable = BROWSER_MOCK && new URLSearchParams(location.search).get("platformPreview") === "portable";

export const platform = {
  controls: portable ? "left" : "right",
  panel: portable ? "菜单栏" : "托盘",
  metaKey: portable ? "Command" : "Win",
  elevation: !portable,
  driverTools: !portable,
  systemSoundPanel: !portable,
  bluetoothAudio: !portable,
  bluetoothSink: !portable,
} as const;
