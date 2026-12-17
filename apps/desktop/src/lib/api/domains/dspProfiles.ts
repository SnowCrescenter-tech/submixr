/**
 * 麦克风 AI 降噪、10 段均衡器与设备配方管理 IPC 调用。
 */
import { invoke } from "../transport";
import type { DspSettings, MicChainStatus, ProfileSummary } from "../types";

export const dspProfilesApi = {
  getDspSettings: () => invoke<DspSettings>("get_dsp_settings"),
  setDenoise: (enabled: boolean, mix: number) =>
    invoke<DspSettings>("set_denoise", { enabled, mix }),
  setDenoiseAdvanced: (vadThreshold: number, maxAttenuationDb: number) =>
    invoke<DspSettings>("set_denoise_advanced", { vadThreshold, maxAttenuationDb }),
  setEqEnabled: (enabled: boolean, preampDb: number) =>
    invoke<DspSettings>("set_eq_enabled", { enabled, preampDb }),
  setEqPreamp: (preampDb: number) => invoke<DspSettings>("set_eq_preamp", { preampDb }),
  setEqBand: (index: number, gainDb: number) =>
    invoke<DspSettings>("set_eq_band", { index, gainDb }),
  setEqBands: (gains: number[]) => invoke<DspSettings>("set_eq_bands", { gains }),
  loadEqapoConfig: (text: string) => invoke<string[]>("load_eqapo_config", { text }),
  getMicChainStatus: () => invoke<MicChainStatus>("get_mic_chain_status"),

  listProfiles: () => invoke<ProfileSummary[]>("list_profiles"),
  applyProfile: (name: string) => invoke<string>("apply_profile", { name }),
  saveProfile: (name: string, includeDsp = true, overwrite = false) =>
    invoke<string>("save_profile", { name, includeDsp, overwrite }),
  renameProfile: (oldName: string, newName: string) =>
    invoke<void>("rename_profile", { oldName, newName }),
  duplicateProfile: (sourceName: string, newName?: string) =>
    invoke<string>("duplicate_profile", { sourceName, newName: newName ?? null }),
  exportProfileJson: (name: string) => invoke<string>("export_profile_json", { name }),
  importProfileJson: (jsonText: string) => invoke<string>("import_profile_json", { jsonText }),
  deleteProfile: (name: string) => invoke<void>("delete_profile", { name }),
};
