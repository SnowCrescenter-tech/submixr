<script lang="ts">
  /**
   * 麦克风 AI 降噪与 VAD 语音门控参数调节卡片。
   */
  import type { DspSettings, MicChainStatus } from "../../lib/api";
  import { createLatestUpdater } from "../../lib/utils/debounce";

  interface Props {
    settings: DspSettings;
    micStatus: MicChainStatus | null;
    onSettingsUpdated: (next: DspSettings) => void;
    onMicRefresh: () => void;
    onError: (msg: string) => void;
  }

  let { settings, micStatus, onSettingsUpdated, onMicRefresh, onError }: Props = $props();

  // 非响应式 DOM 引用，防止滑块拖动高频重建状态
  // svelte-ignore non_reactive_update
  let mixValueEl: HTMLSpanElement | undefined;
  // svelte-ignore non_reactive_update
  let vadValueEl: HTMLSpanElement | undefined;
  // svelte-ignore non_reactive_update
  let attenValueEl: HTMLSpanElement | undefined;

  const mixUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await apiCallSetDenoise(settings.denoise_enabled, v));
    } catch (e) {
      onError(String(e));
    }
  });

  const vadUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await apiCallSetAdvanced(v, settings.max_attenuation_db));
    } catch (e) {
      onError(String(e));
    }
  });

  const attenUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await apiCallSetAdvanced(settings.vad_threshold, v));
    } catch (e) {
      onError(String(e));
    }
  });

  import { api } from "../../lib/api";

  async function apiCallSetDenoise(enabled: boolean, mix: number) {
    return api.setDenoise(enabled, mix);
  }

  async function apiCallSetAdvanced(vad: number, atten: number) {
    return api.setDenoiseAdvanced(vad, atten);
  }

  $effect(() => {
    return () => {
      mixUpdater.cancel();
      vadUpdater.cancel();
      attenUpdater.cancel();
    };
  });

  async function toggleDenoise(enabled: boolean) {
    try {
      onSettingsUpdated(await api.setDenoise(enabled, settings.denoise_mix));
      onMicRefresh();
    } catch (e) {
      onError(String(e));
    }
  }

  function onMixInput(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const v = Number(input.value);
    input.style.setProperty("--range-pct", `${v}%`);
    if (mixValueEl) mixValueEl.textContent = `${v}%`;
    mixUpdater.scheduleThrottled(v);
  }

  async function onMixChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    mixUpdater.commitNow(v);
  }

  function onVadInput(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const v = Number(input.value);
    input.style.setProperty("--range-pct", `${Math.round((v / 0.95) * 100)}%`);
    if (vadValueEl) vadValueEl.textContent = v <= 0.001 ? "关闭" : `${Math.round(v * 100)}%`;
    vadUpdater.scheduleThrottled(v);
  }

  async function onVadChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    vadUpdater.commitNow(v);
  }

  function onAttenInput(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const v = Number(input.value);
    input.style.setProperty("--range-pct", `${Math.round((v / 40) * 100)}%`);
    if (attenValueEl) attenValueEl.textContent = `${v.toFixed(0)} dB`;
    attenUpdater.scheduleThrottled(v);
  }

  async function onAttenChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    attenUpdater.commitNow(v);
  }
</script>

<section class="card p-4">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="flex min-w-0 items-center gap-2">
      <h3 class="dsp-card-title">AI 降噪</h3>
      {#if settings.denoise_enabled}
        <span class="chip chip-success">运行中</span>
      {:else}
        <span class="chip chip-neutral">已关闭</span>
      {/if}
    </div>
    <button
      type="button"
      class="swx swx-lg swx-glow"
      role="switch"
      aria-checked={settings.denoise_enabled}
      aria-label="AI 降噪总开关"
      data-testid="settings-denoise-switch"
      onclick={() => toggleDenoise(!settings.denoise_enabled)}
    ></button>
  </div>

  <div class="mt-3 grid grid-cols-1 gap-2.5 sm:grid-cols-2">
    <div class="rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
      <div class="flex items-center justify-between gap-2">
        <span class="dsp-label">降噪强度</span>
        <span bind:this={mixValueEl} class="dsp-value tnum">
          {settings.denoise_mix}%
        </span>
      </div>
      <input
        type="range"
        min="0"
        max="100"
        value={settings.denoise_mix}
        disabled={!settings.denoise_enabled}
        style:--range-pct={`${Math.max(0, Math.min(100, settings.denoise_mix))}%`}
        oninput={onMixInput}
        onchange={onMixChange}
        class="rng mt-2.5 w-full"
        aria-label="降噪强度"
      />
    </div>

    <div class="rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
      <div class="flex items-center justify-between gap-2">
        <span class="dsp-label">语音门控 (VAD)</span>
        <span bind:this={vadValueEl} class="dsp-value tnum">
          {settings.vad_threshold <= 0.001 ? "关闭" : `${Math.round(settings.vad_threshold * 100)}%`}
        </span>
      </div>
      <input
        type="range"
        min="0"
        max="0.95"
        step="0.05"
        value={settings.vad_threshold}
        disabled={!settings.denoise_enabled}
        style:--range-pct={`${Math.round((settings.vad_threshold / 0.95) * 100)}%`}
        oninput={onVadInput}
        onchange={onVadChange}
        class="rng mt-2.5 w-full"
        aria-label="语音门控阈值"
      />
    </div>

    <div class="rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
      <div class="flex items-center justify-between gap-2">
        <span class="dsp-label">静音衰减</span>
        <span bind:this={attenValueEl} class="dsp-value tnum">
          {Math.round(settings.max_attenuation_db)} dB
        </span>
      </div>
      <input
        type="range"
        min="0"
        max="40"
        step="1"
        value={settings.max_attenuation_db}
        disabled={!settings.denoise_enabled || settings.vad_threshold <= 0.001}
        style:--range-pct={`${Math.round((settings.max_attenuation_db / 40) * 100)}%`}
        oninput={onAttenInput}
        onchange={onAttenChange}
        class="rng mt-2.5 w-full"
        aria-label="静音衰减 dB"
      />
    </div>

    <div class="flex flex-col justify-between rounded-lg px-3 py-2.5" style:background="var(--surface-inset)">
      <div class="flex items-center justify-between gap-2">
        <span class="dsp-label">实时语音检测</span>
        <span class="dsp-value tnum">
          {micStatus ? `${Math.round(micStatus.last_vad * 100)}%` : "0%"}
        </span>
      </div>

      <div class="vad-track mt-2" aria-label="实时语音检测概率指示条">
        <div
          class="vad-fill"
          style:width={`${Math.round((micStatus?.last_vad ?? 0) * 100)}%`}
        ></div>
        {#if settings.vad_threshold > 0.001}
          <div
            class="vad-marker"
            style:left={`${Math.round(settings.vad_threshold * 100)}%`}
            title="门控触发线"
          ></div>
        {/if}
      </div>

      <div class="mt-1.5 text-[length:var(--text-2xs)]">
        {#if settings.denoise_enabled && micStatus?.running}
          <span class="tnum" style:color="var(--color-success-text)">
            延迟 ≈ 10 ms
          </span>
        {:else if settings.denoise_enabled && micStatus && !micStatus.running}
          <span style:color="var(--color-warning-text)">
            {micStatus.reason ?? "麦克风链路未启动"}
          </span>
        {:else}
          <span style:color="var(--text-tertiary)">关闭时零延迟直通</span>
        {/if}
      </div>
    </div>
  </div>
</section>

<style>
  .dsp-card-title {
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: var(--tracking-heading);
    color: var(--text-primary);
  }
  .dsp-label {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-secondary);
  }
  .dsp-value {
    font-size: var(--text-xs);
    font-weight: 600;
    text-align: right;
    color: var(--text-primary);
  }
  .vad-track {
    position: relative;
    height: 7px;
    width: 100%;
    overflow: hidden;
    border-radius: var(--radius-pill);
    background: var(--meter-track-bg);
  }
  .vad-fill {
    height: 100%;
    border-radius: var(--radius-pill);
    background: var(--color-success);
    transition: width 120ms ease-out;
  }
  .vad-marker {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--color-warning);
  }
</style>
