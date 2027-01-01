/**
 * 系统默认输入/输出音频控制、试听音与端点音量/静音 IPC 调用。
 */
import { invoke } from "../transport";
import type {
  AudioDefaultRole,
  AudioDeviceFlow,
  BluetoothAudioSnapshot,
  EndpointItem,
  ManagedAudioDevicesResponse,
  PhysicalDevice,
  SystemAudioSupport,
} from "../types";

export const systemAudioApi = {
  listBluetoothAudioDevices: () =>
    invoke<BluetoothAudioSnapshot>("list_bluetooth_audio_devices"),
  setBluetoothAudioConnected: (deviceId: string, connected: boolean) =>
    invoke<void>("set_bluetooth_audio_connected", { deviceId, connected }),

  /** 拖动设备音量滑块结束时播放短促测试反馈音 */
  playVolumePreviewTone: (endpointId: string | null) =>
    invoke<boolean>("play_volume_preview_tone", { endpointId }),

  /** 枚举全部物理输出设备（已屏蔽 Submixr 自有虚拟设备） */
  listPhysicalOutputs: () => invoke<PhysicalDevice[]>("list_physical_outputs"),
  /** 枚举全部物理输入设备（已屏蔽 Submixr 自有虚拟麦） */
  listPhysicalInputs: () => invoke<PhysicalDevice[]>("list_physical_inputs"),

  /** 枚举设备管理页全状态音频端点与无线外设电量 */
  listManagedAudioDevices: (
    flow: AudioDeviceFlow,
    includeInactive: boolean,
    refreshBattery = false,
  ) =>
    invoke<ManagedAudioDevicesResponse>("list_managed_audio_devices", {
      flow,
      includeInactive,
      refreshBattery,
    }),

  /** 按角色设置默认音频设备（default / communications / all） */
  setDeviceDefaultRole: (
    endpointId: string,
    flow: AudioDeviceFlow,
    role: AudioDefaultRole,
  ) => invoke<string>("set_device_default_role", { endpointId, flow, role }),

  /** 一键启用或禁用指定物理音频设备 */
  setAudioDeviceEnabled: (endpointId: string, enabled: boolean) =>
    invoke<string>("set_audio_device_enabled", { endpointId, enabled }),

  /** 跳转到 Windows 经典声音控制面板（render=播放页，capture=录制页） */
  openWindowsSoundPanel: (tab: AudioDeviceFlow = "render") =>
    invoke<void>("open_windows_sound_panel", { tab }),

  listOutputEndpoints: () => invoke<EndpointItem[]>("list_output_endpoints"),
  listInputEndpoints: () => invoke<EndpointItem[]>("list_input_endpoints"),
  getDefaultOutput: () => invoke<string | null>("get_default_output"),
  getDefaultInput: () => invoke<string | null>("get_default_input"),
  setDefaultOutput: (endpointId: string) =>
    invoke<string>("set_default_output", { endpointId }),
  setDefaultInput: (endpointId: string) =>
    invoke<string>("set_default_input", { endpointId }),
  setEndpointVolume: (endpointId: string, volume: number) =>
    invoke<number>("set_endpoint_volume", { endpointId, volume }),
  getEndpointVolume: (endpointId: string) =>
    invoke<number>("get_endpoint_volume", { endpointId }),
  setEndpointMute: (endpointId: string, mute: boolean) =>
    invoke<boolean>("set_endpoint_mute", { endpointId, mute }),
  getEndpointMute: (endpointId: string) =>
    invoke<boolean>("get_endpoint_mute", { endpointId }),
  probeSystemAudio: () => invoke<SystemAudioSupport>("probe_system_audio"),
};
