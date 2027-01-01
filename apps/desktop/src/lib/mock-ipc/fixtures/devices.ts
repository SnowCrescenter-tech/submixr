/**
 * 浏览器调试与无头 UI 审计专用的虚拟物理设备样本与初始应用配置。
 */
import type { MultiOutStrategy, PhysicalDevice } from "../../api/types";
import { ICON_CHROME, ICON_CLOUDMUSIC, ICON_DISCORD, ICON_SPOTIFY } from "./icons";

export const PHYS_A_ID = "{0.0.0.00000000}.{phys-a-desk}";
export const PHYS_B_ID = "{0.0.0.00000000}.{phys-b-headset}";
export const PHYS_C_ID = "{0.0.0.00000000}.{phys-c-tws}";
export const PHYS_D_ID = "{0.0.0.00000000}.{phys-d-hdmi}";
export const BT_SPEAKER_ID = "{0.0.0.00000000}.{bt-speaker}";
export const BT_MIC_ID = "{0.0.1.00000000}.{bt-mic}";

export const MOCK_PHYS_DEVICES: Array<PhysicalDevice & { online: boolean }> = [
  {
    endpoint_id: PHYS_A_ID,
    friendly_name: "桌面有源音箱 A (Realtek High Definition Audio)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{11111111-1111-1111-1111-111111111111}",
    is_default: true,
    online: true,
  },
  {
    endpoint_id: PHYS_B_ID,
    friendly_name: "有线头戴耳机 B (USB-C DAC Audio)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{22222222-2222-2222-2222-222222222222}",
    is_default: false,
    online: true,
  },
  {
    endpoint_id: PHYS_C_ID,
    friendly_name: "无线蓝牙耳机 C (WH-1000XM5 Stereo)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{33333333-3333-3333-3333-333333333333}",
    is_default: false,
    online: true,
  },
  {
    endpoint_id: PHYS_D_ID,
    friendly_name: "显示器 HDMI 音频 D (NVIDIA Output)",
    format: "48000 Hz / 2ch / Float32",
    container_id: "{44444444-4444-4444-4444-444444444444}",
    is_default: false,
    online: true,
  },
  {
    endpoint_id: BT_SPEAKER_ID,
    friendly_name: "蓝牙音箱 (JBL Charge 5)",
    container_id: "{77777777-7777-7777-7777-777777777777}",
    is_default: false,
    format: "48000 Hz / 2ch / Float32",
    online: false,
  },
];

export interface InternalApp {
  hash: number;
  exe_name: string;
  display_name: string;
  exe_path: string | null;
  icon_data_url: string;
  session_count: number;
  pid: number;
  active: boolean;
  session_volume: number;
  session_muted: boolean;
  assigned_cable: number | null;
  strategy?: MultiOutStrategy;
  desired: Array<{
    endpoint_id: string;
    label: string;
    gain: number;
    muted?: boolean;
    delay_ms: number;
    forceOffline?: boolean;
  }>;
}

export function buildInitialApps(): InternalApp[] {
  return [
    {
      hash: 0xd7a97698,
      exe_name: "Spotify.exe",
      display_name: "Spotify",
      exe_path: "C:\\Program Files\\Spotify\\Spotify.exe",
      icon_data_url: ICON_SPOTIFY,
      session_count: 1,
      pid: 12345,
      active: true,
      session_volume: 0.78,
      session_muted: false,
      assigned_cable: 0,
      desired: [
        { endpoint_id: PHYS_A_ID, label: "桌面有源音箱 A (Realtek High Definition Audio)", gain: 1.0, delay_ms: 0 },
        { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 0.72, delay_ms: 0 },
      ],
    },
    {
      hash: 0x84eb0b2d,
      exe_name: "Discord.exe",
      display_name: "Discord",
      exe_path: "C:\\Users\\Demo\\AppData\\Local\\Discord\\Discord.exe",
      icon_data_url: ICON_DISCORD,
      session_count: 2,
      pid: 23456,
      active: true,
      session_volume: 0.92,
      session_muted: false,
      assigned_cable: 1,
      desired: [
        { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 0.95, delay_ms: 0, forceOffline: true },
        { endpoint_id: PHYS_C_ID, label: "无线蓝牙耳机 C (WH-1000XM5 Stereo)", gain: 0.85, delay_ms: -12 },
      ],
    },
    {
      hash: 0x63e374ef,
      exe_name: "chrome.exe",
      display_name: "Google Chrome",
      exe_path: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
      icon_data_url: ICON_CHROME,
      session_count: 3,
      pid: 34567,
      active: true,
      session_volume: 0.65,
      session_muted: false,
      assigned_cable: 2,
      desired: [
        { endpoint_id: PHYS_B_ID, label: "有线头戴耳机 B (USB-C DAC Audio)", gain: 1.0, delay_ms: 0 },
        { endpoint_id: PHYS_C_ID, label: "无线蓝牙耳机 C (WH-1000XM5 Stereo)", gain: 0.8, delay_ms: 0 },
        { endpoint_id: PHYS_D_ID, label: "显示器 HDMI 音频 D (NVIDIA Output)", gain: 0.5, delay_ms: 15 },
      ],
    },
    {
      hash: 0x41b82901,
      exe_name: "cloudmusic.exe",
      display_name: "网易云音乐",
      exe_path: "C:\\Program Files (x86)\\Netease\\CloudMusic\\cloudmusic.exe",
      icon_data_url: ICON_CLOUDMUSIC,
      session_count: 1,
      pid: 45678,
      active: false,
      session_volume: 0.84,
      session_muted: false,
      assigned_cable: null,
      desired: [],
    },
  ];
}

export function buildMockInputs(defaultInId: string): PhysicalDevice[] {
  return [
    {
      endpoint_id: "{0.0.1.00000000}.{mic-usb}",
      friendly_name: "电容麦 (Shure MV7 USB Audio)",
      format: "48000 Hz / 1ch / Float32",
      container_id: "{55555555-5555-5555-5555-555555555555}",
      is_default: defaultInId === "{0.0.1.00000000}.{mic-usb}",
    },
    {
      endpoint_id: "{0.0.1.00000000}.{mic-array}",
      friendly_name: "阵列麦克风 (Realtek High Definition Audio)",
      format: "48000 Hz / 2ch / Float32",
      container_id: "{66666666-6666-6666-6666-666666666666}",
      is_default: defaultInId === "{0.0.1.00000000}.{mic-array}",
    },
    {
      endpoint_id: BT_MIC_ID,
      friendly_name: "蓝牙耳机麦克风 (WH-1000XM5 Hands-Free)",
      format: "48000 Hz / 1ch / Float32",
      container_id: "{33333333-3333-3333-3333-333333333333}",
      is_default: defaultInId === BT_MIC_ID,
    },
  ];
}
