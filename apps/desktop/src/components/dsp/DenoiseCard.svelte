<script lang="ts">
  /**
   * 麦克风 AI 降噪与 VAD 语音门控参数调节卡片。
   */
  import { untrack } from "svelte";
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

  const idPrefix = $props.id();
  let toggleBusy = $state(false);
  let liveMix = $state(untrack(() => settings.denoise_mix));
  let liveVad = $state(untrack(() => settings.vad_threshold));
  let liveAtten = $state(untrack(() => settings.max_attenuation_db));
  let draggingMix = false;
  let draggingVad = false;
  let draggingAtten = false;

  $effect(() => {
    const incomingMix = settings.denoise_mix;
    const incomingVad = settings.vad_threshold;
    const incomingAtten = settings.max_attenuation_db;
    untrack(() => {
      if (!draggingMix) liveMix = incomingMix;
      if (!draggingVad) liveVad = incomingVad;
      if (!draggingAtten) liveAtten = incomingAtten;
    });
  });

  // 当前生效物理麦克风名称，未获取到时兜底展示默认源说明
  const micLabel = $derived(micStatus?.endpoint_label?.trim() || "系统默认物理麦克风");
  const showChainWarning = $derived(
    Boolean(settings.denoise_enabled && micStatus && !micStatus.running),
  );
  const vadRatio = $derived(
    Math.max(0, Math.min(1, Number.isFinite(micStatus?.last_vad) ? (micStatus?.last_vad ?? 0) : 0)),
  );

  const mixUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await api.setDenoise(settings.denoise_enabled, v));
    } catch (e) {
      liveMix = settings.denoise_mix;
      onError(String(e));
    }
  });

  const vadUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await api.setDenoiseAdvanced(v, liveAtten));
    } catch (e) {
      liveVad = settings.vad_threshold;
      onError(String(e));
    }
  });

  const attenUpdater = createLatestUpdater<number>(80, async (v) => {
    try {
      onSettingsUpdated(await api.setDenoiseAdvanced(liveVad, v));
    } catch (e) {
      liveAtten = settings.max_attenuation_db;
      onError(String(e));
    }
  });

  $effect(() => {
    return () => {
      mixUpdater.flush();
      vadUpdater.flush();
      attenUpdater.flush();
    };
  });

  async function toggleDenoise(enabled: boolean) {
    if (toggleBusy) return;
    toggleBusy = true;
    try {
      onSettingsUpdated(await api.setDenoise(enabled, liveMix));
      onMicRefresh();
    } catch (e) {
      onError(String(e));
    } finally {
      toggleBusy = false;
    }
  }

  function onMixInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingMix = true;
    liveMix = v;
    mixUpdater.scheduleThrottled(v);
  }

  function onMixChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingMix = false;
    liveMix = v;
    mixUpdater.commitNow(v);
  }

  function onVadInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingVad = true;
    liveVad = v;
    vadUpdater.scheduleThrottled(v);
  }

  function onVadChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingVad = false;
    liveVad = v;
    vadUpdater.commitNow(v);
  }

  function onAttenInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingAtten = true;
    liveAtten = v;
    attenUpdater.scheduleThrottled(v);
  }

  function onAttenChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingAtten = false;
    liveAtten = v;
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
      class="swx swx-lg mt-0.5 shrink-0"
      role="switch"
      aria-checked={settings.denoise_enabled}
      aria-label="AI 降噪总开关"
      disabled={toggleBusy}
      data-testid="settings-denoise-switch"
      onclick={() => toggleDenoise(!settings.denoise_enabled)}
    ></button>
  </div>

  <!-- 3 项可调参数与独立只读语音监测条分层排列，关闭态弱化对比度但保留预调能力 -->
  <div
    class="denoise-grid mt-3 grid grid-cols-1 gap-2.5 sm:grid-cols-3"
    class:is-bypassed={!settings.denoise_enabled}
  >
    <div class="denoise-subcard">
      <div>
        <div class="flex items-center justify-between gap-2">
          <label for="{idPrefix}-mix" class="dsp-label">降噪强度</label>
          <span class="dsp-value tnum">
            {Math.round(liveMix)}%
          </span>
        </div>
        <p class="dsp-hint mt-0.5">背景噪声滤除比例</p>
      </div>
      <div class="denoise-ctrl-slot">
        <input
          id="{idPrefix}-mix"
          type="range"
          min="0"
          max="100"
          value={liveMix}
          style:--range-pct={`${Math.max(0, Math.min(100, liveMix))}%`}
          oninput={onMixInput}
          onchange={onMixChange}
          onblur={() => (draggingMix = false)}
          class="rng w-full"
          aria-valuetext={`${Math.round(liveMix)}%`}
        />
      </div>
    </div>

    <div class="denoise-subcard">
      <div>
        <div class="flex items-center justify-between gap-2">
          <label for="{idPrefix}-vad" class="dsp-label">语音门控 (VAD)</label>
          <span class="dsp-value tnum">
            {liveVad <= 0.001 ? "关闭" : `${Math.round(liveVad * 100)}%`}
          </span>
        </div>
        <p class="dsp-hint mt-0.5">低于橙线自动消音</p>
      </div>
      <div class="denoise-ctrl-slot">
        <input
          id="{idPrefix}-vad"
          type="range"
          min="0"
          max="0.95"
          step="0.05"
          value={liveVad}
          style:--range-pct={`${Math.round((liveVad / 0.95) * 100)}%`}
          oninput={onVadInput}
          onchange={onVadChange}
          onblur={() => (draggingVad = false)}
          class="rng w-full"
          aria-valuetext={liveVad <= 0.001 ? "关闭" : `${Math.round(liveVad * 100)}%`}
        />
      </div>
    </div>

    <div class="denoise-subcard">
      <div>
        <div class="flex items-center justify-between gap-2">
          <label for="{idPrefix}-atten" class="dsp-label">静音衰减</label>
          <span class="dsp-value tnum">
            {Math.round(liveAtten)} dB
          </span>
        </div>
        <p class="dsp-hint mt-0.5">无人声时的衰减力度</p>
      </div>
      <div class="denoise-ctrl-slot">
        <input
          id="{idPrefix}-atten"
          type="range"
          min="0"
          max="40"
          step="1"
          value={liveAtten}
          disabled={liveVad <= 0.001}
          style:--range-pct={`${Math.round((liveAtten / 40) * 100)}%`}
          oninput={onAttenInput}
          onchange={onAttenChange}
          onblur={() => (draggingAtten = false)}
          class="rng w-full"
          aria-valuetext={`${Math.round(liveAtten)} dB`}
        />
      </div>
    </div>
  </div>

  <!-- 独立只读实时语音监测条：与可调滑块区清晰分层，杜绝误判可拖动 -->
  <div class="vad-monitor-bar mt-2.5" class:is-bypassed={!settings.denoise_enabled}>
    <div class="flex shrink-0 items-center gap-1.5">
      <span class="dsp-label">实时语音检测</span>
      <span class="dsp-hint">（只读）</span>
    </div>
    <div
      class="vad-track min-w-0 flex-1"
      role="meter"
      aria-label="实时语音检测概率"
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={Math.round(vadRatio * 100)}
      aria-valuetext={micStatus ? `${Math.round(vadRatio * 100)}%` : "暂无数据"}
    >
      <div
        class="vad-fill"
        style:transform={`scaleX(${vadRatio})`}
      ></div>
      {#if liveVad > 0.001}
        <div
          class="vad-marker"
          style:left={`${Math.round(liveVad * 100)}%`}
          title="门控触发线"
        ></div>
      {/if}
    </div>
    <span class="dsp-value tnum w-12 shrink-0">
      {micStatus ? `${Math.round(vadRatio * 100)}%` : "暂无"}
    </span>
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
    min-height: 24px;
  }

  /* 关闭态整体退后一步并去饱和，但保留滑块可预调能力 */
  .denoise-grid.is-bypassed {
    opacity: 0.68;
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
  .vad-monitor-bar {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--surface-inset);
    transition: opacity var(--dur-fast) var(--ease-apple);
  }
  .vad-monitor-bar.is-bypassed {
    opacity: 0.68;
  }
  .vad-monitor-bar.is-bypassed .vad-fill,
  .vad-monitor-bar.is-bypassed .vad-marker {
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
    width: 100%;
    height: 100%;
    border-radius: var(--radius-pill);
    background: var(--color-success);
    transform-origin: left center;
    transition: transform 120ms var(--ease-out-expo);
  }
  .vad-marker {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--color-warning);
  }
</style>
