<script lang="ts">
  /**
   * 麦克风 AI 降噪与 VAD 语音门控参数调节卡片。
   */
  import { api } from "../../lib/api";
  import type { DspSettings, MicChainStatus } from "../../lib/api";
  import { createLatestUpdater } from "../../lib/utils/debounce";
  import UiIcon from "../icons/UiIcon.svelte";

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

  // 当前生效物理麦克风名称，未获取到时兜底展示默认源说明
  const micLabel = $derived(micStatus?.endpoint_label?.trim() || "系统默认物理麦克风");
  const showChainWarning = $derived(
    Boolean(settings.denoise_enabled && micStatus && !micStatus.running),
  );

  const mixUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await api.setDenoise(settings.denoise_enabled, v));
    } catch (e) {
      onError(String(e));
    }
  });

  const vadUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await api.setDenoiseAdvanced(v, settings.max_attenuation_db));
    } catch (e) {
      onError(String(e));
    }
  });

  const attenUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await api.setDenoiseAdvanced(settings.vad_threshold, v));
    } catch (e) {
      onError(String(e));
    }
  });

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
  <div class="flex items-start justify-between gap-3">
    <div class="min-w-0 flex-1">
      <div class="flex flex-wrap items-center gap-2">
        <h3 class="dsp-card-title">AI 降噪</h3>
        {#if settings.denoise_enabled}
          {#if micStatus?.running}
            <span class="chip chip-success tnum">运行中 · 延迟 ≈ 10 ms</span>
          {:else if micStatus && !micStatus.running}
            <span class="chip chip-warning">链路未启动</span>
          {:else}
            <span class="chip chip-success">运行中</span>
          {/if}
        {:else}
          <span class="chip chip-neutral">已关闭 · 零延迟直通</span>
        {/if}
      </div>
      <p class="dsp-subtitle mt-1">
        实时过滤默认物理麦克风杂音并输出至虚拟麦克风 · 当前源：「{micLabel}」
      </p>
    </div>

    <button
      type="button"
      class="swx swx-lg swx-glow mt-0.5 shrink-0"
      role="switch"
      aria-checked={settings.denoise_enabled}
      aria-label="AI 降噪总开关"
      data-testid="settings-denoise-switch"
      onclick={() => toggleDenoise(!settings.denoise_enabled)}
    ></button>
  </div>

  <!-- 2x2 等高参数子卡片：关闭态降低对比度并去饱和，仍允许预先调节参数 -->
  <div
    class="denoise-grid mt-3 grid grid-cols-1 gap-2.5 sm:grid-cols-2"
    class:is-bypassed={!settings.denoise_enabled}
  >
    <div class="denoise-subcard">
      <div>
        <div class="flex items-center justify-between gap-2">
          <span class="dsp-label">降噪强度</span>
          <span bind:this={mixValueEl} class="dsp-value tnum">
            {settings.denoise_mix}%
          </span>
        </div>
        <p class="dsp-hint mt-0.5">调节背景噪声滤除比例</p>
      </div>
      <div class="denoise-ctrl-slot">
        <input
          type="range"
          min="0"
          max="100"
          value={settings.denoise_mix}
          style:--range-pct={`${Math.max(0, Math.min(100, settings.denoise_mix))}%`}
          oninput={onMixInput}
          onchange={onMixChange}
          class="rng w-full"
          aria-label="降噪强度"
        />
      </div>
    </div>

    <div class="denoise-subcard">
      <div>
        <div class="flex items-center justify-between gap-2">
          <span class="dsp-label">语音门控 (VAD)</span>
          <span bind:this={vadValueEl} class="dsp-value tnum">
            {settings.vad_threshold <= 0.001 ? "关闭" : `${Math.round(settings.vad_threshold * 100)}%`}
          </span>
        </div>
        <p class="dsp-hint mt-0.5">低于橙线自动消音</p>
      </div>
      <div class="denoise-ctrl-slot">
        <input
          type="range"
          min="0"
          max="0.95"
          step="0.05"
          value={settings.vad_threshold}
          style:--range-pct={`${Math.round((settings.vad_threshold / 0.95) * 100)}%`}
          oninput={onVadInput}
          onchange={onVadChange}
          class="rng w-full"
          aria-label="语音门控阈值"
        />
      </div>
    </div>

    <div class="denoise-subcard">
      <div>
        <div class="flex items-center justify-between gap-2">
          <span class="dsp-label">静音衰减</span>
          <span bind:this={attenValueEl} class="dsp-value tnum">
            {Math.round(settings.max_attenuation_db)} dB
          </span>
        </div>
        <p class="dsp-hint mt-0.5">无人声时的降噪衰减力度</p>
      </div>
      <div class="denoise-ctrl-slot">
        <input
          type="range"
          min="0"
          max="40"
          step="1"
          value={settings.max_attenuation_db}
          disabled={settings.vad_threshold <= 0.001}
          style:--range-pct={`${Math.round((settings.max_attenuation_db / 40) * 100)}%`}
          oninput={onAttenInput}
          onchange={onAttenChange}
          class="rng w-full"
          aria-label="静音衰减 dB"
        />
      </div>
    </div>

    <div class="denoise-subcard">
      <div>
        <div class="flex items-center justify-between gap-2">
          <span class="dsp-label">实时语音检测</span>
          <span class="dsp-value tnum">
            {micStatus ? `${Math.round(micStatus.last_vad * 100)}%` : "暂无数据"}
          </span>
        </div>
        <p class="dsp-hint mt-0.5">只读 · 人声概率与门控触发线</p>
      </div>
      <div class="denoise-ctrl-slot">
        <div class="vad-track" role="meter" aria-label="实时语音检测概率" aria-valuemin="0" aria-valuemax="100"
          aria-valuenow={Math.round((micStatus?.last_vad ?? 0) * 100)}
          aria-valuetext={micStatus ? undefined : "暂无数据"}>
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
      </div>
    </div>
  </div>

  {#if showChainWarning}
    <div
      class="mt-2.5 flex items-start gap-1.5 rounded-lg border px-2.5 py-2 notice-warn"
      role="status"
    >
      <UiIcon name="warning" size={12} class="mt-0.5 shrink-0 notice-warn-text" />
      <span class="text-[length:var(--text-2xs)] leading-snug notice-warn-text">
        {micStatus?.reason ?? "麦克风链路未启动"}
      </span>
    </div>
  {/if}
</section>

<style>
  .dsp-card-title {
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: var(--tracking-heading);
    color: var(--text-primary);
  }
  .dsp-subtitle {
    font-size: var(--text-2xs);
    line-height: 1.45;
    color: var(--text-tertiary);
  }
  .dsp-label {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-secondary);
  }
  .dsp-hint {
    font-size: var(--text-2xs);
    line-height: 1.35;
    color: var(--text-tertiary);
  }
  .dsp-value {
    font-size: var(--text-xs);
    font-weight: 600;
    text-align: right;
    color: var(--text-primary);
  }

  .denoise-grid {
    transition: opacity var(--dur-fast) var(--ease-apple);
  }
  .denoise-subcard {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--surface-inset);
  }
  .denoise-ctrl-slot {
    display: flex;
    align-items: center;
    height: 18px;
  }

  /* 关闭态整体退后一步并去饱和，但保留滑块可预调能力 */
  .denoise-grid.is-bypassed {
    opacity: 1;
  }
  .denoise-grid.is-bypassed :global(.rng) {
    filter: grayscale(1);
    background: linear-gradient(
      90deg,
      var(--text-disabled) 0%,
      var(--text-disabled) var(--range-pct, 0%),
      var(--control-range-track) var(--range-pct, 0%),
      var(--control-range-track) 100%
    );
  }
  .denoise-grid.is-bypassed .vad-fill,
  .denoise-grid.is-bypassed .vad-marker {
    filter: grayscale(1);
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
