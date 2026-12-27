export type DeviceKind =
  | "headphones"
  | "speaker"
  | "earbuds"
  | "usb-dac"
  | "display"
  | "virtual-stream"
  | "microphone";

/** 根据 Windows 音频端点友好名称与流向推断设备品类图标 */
export function inferDeviceKind(
  name: string | null | undefined,
  flow?: "render" | "capture",
): DeviceKind {
  if (!name) return flow === "capture" ? "microphone" : "speaker";
  const s = name.toLowerCase();
  if (
    s.includes("submixr") ||
    s.includes("virtual") ||
    s.includes("cable") ||
    s.includes("obs") ||
    s.includes("voicemeeter")
  ) {
    return "virtual-stream";
  }
  if (
    flow === "capture" ||
    s.includes("microphone") ||
    s.includes("mic") ||
    s.includes("麦克风") ||
    s.includes("话筒") ||
    s.includes("电容麦")
  ) {
    if (s.includes("airpods") || s.includes("buds") || s.includes("earbud")) {
      return "earbuds";
    }
    if (s.includes("headset") || s.includes("耳麦")) {
      return "headphones";
    }
    return "microphone";
  }
  // 先识别明确耳塞/真无线关键词，再优先匹配头戴、音箱、声卡与显示器形态，最后才回退通用蓝牙/无线
  if (
    s.includes("airpods") ||
    s.includes("earbud") ||
    s.includes("buds") ||
    s.includes("tws") ||
    s.includes("入耳")
  ) {
    return "earbuds";
  }
  if (
    s.includes("headphone") ||
    s.includes("headset") ||
    s.includes("头戴") ||
    s.includes("耳麦") ||
    s.includes("耳机")
  ) {
    return "headphones";
  }
  if (
    s.includes("speaker") ||
    s.includes("soundbar") ||
    s.includes("音箱") ||
    s.includes("扬声器")
  ) {
    return "speaker";
  }
  if (
    s.includes("usb") ||
    s.includes("dac") ||
    s.includes("fiio") ||
    s.includes("focusrite") ||
    s.includes("scarlett") ||
    s.includes("声卡")
  ) {
    return "usb-dac";
  }
  if (
    s.includes("nvidia") ||
    s.includes("amd") ||
    s.includes("hdmi") ||
    s.includes("display") ||
    s.includes("monitor") ||
    s.includes("显示器")
  ) {
    return "display";
  }
  if (s.includes("bluetooth") || s.includes("无线")) {
    return "earbuds";
  }
  return "speaker";
}
