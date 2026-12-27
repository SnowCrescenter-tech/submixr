<script lang="ts">
  /**
   * 麦克风 10 段参量均衡器、平滑响应曲线、可调预放大与 EqualizerAPO 导入卡片。
   */
  import { tick, untrack } from "svelte";
  import { api } from "../../lib/api";
  import type { DspSettings } from "../../lib/api";
  import { toast } from "../../lib/toast";
  import { createKeyedUpdater, createLatestUpdater } from "../../lib/utils/debounce";
  import { clampRange, formatSignedDb } from "../../lib/utils/format";
  import { createSvgId } from "../icons/svgId";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    settings: DspSettings;
    onSettingsUpdated: (next: DspSettings) => void;
    onReloadSettings: () => Promise<void>;
    onError: (msg: string) => void;
  }

  let { settings, onSettingsUpdated, onReloadSettings, onError }: Props = $props();

  const TRACK_HEIGHT = 144;
  const THUMB_RADIUS = 7;
  const HALF_TRAVEL = TRACK_HEIGHT / 2 - THUMB_RADIUS; // 65px 精准锚定 14x14px 圆形节点圆心
  const CURVE_WIDTH = 1000;
  const MAX_IMPORT_BYTES = 512 * 1024;

  const PRESETS: Record<string, number[]> = {
    平直: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    流行: [1.5, 2.5, 2, 1, 0, -0.5, 0.5, 1.5, 2, 1.5],
    古典: [2, 2.5, 1.5, 0.5, -0.5, -1, -0.5, 1, 2, 2.5],
    人声: [-2, -1, 0.5, 2, 3, 3, 2.5, 1, 0, -1],
  };

  const idPrefix = $props.id();
  const curveStrokeId = createSvgId("eq-curve-stroke");
  const areaFillId = createSvgId("eq-area-fill");

  let liveGains = $state<number[]>([]);
  let livePreamp = $state(0);
  let draggingBand = $state<number | null>(null);
  let draggingPreamp = $state(false);
  let toggleBusy = $state(false);
  let presetBusy = $state(false);
  let activeRangeMax = $state<12 | 24>(12);
  let activePreampMax = $state<12 | 20>(12);

  let eqapoFormOpen = $state(false);
  let eqapoDraft = $state("");
  let eqapoApplying = $state(false);
  let eqapoDragOver = $state(false);
  let warnings = $state<string[]>([]);
  let eqapoTextareaEl: HTMLTextAreaElement | undefined = $state();
  let eqapoFileInputEl: HTMLInputElement | undefined = $state();

  // 同步外部配置到本地实时渲染数组，使用 untrack 避免读写同一状态引发自触发循环
  $effect(() => {
    const incoming = settings.band_gains;
    const peak = Math.max(0, ...incoming.map((g) => Math.abs(g)));
    untrack(() => {
      if (draggingBand === null || liveGains.length !== incoming.length) {
        liveGains = [...incoming];
      } else {
        liveGains = incoming.map((v, idx) => (idx === draggingBand ? liveGains[idx] : v));
      }

      if (peak > 12) {
        activeRangeMax = 24;
      } else if (draggingBand === null) {
        activeRangeMax = 12;
      }
    });
  });

  // 同步外部 Preamp 值，超 ±12 dB 时自动扩展至 ±20 dB 量程防止截断
  $effect(() => {
    const incoming = settings.preamp_db;
    untrack(() => {
      if (!draggingPreamp) {
        livePreamp = incoming;
      }
      if (Math.abs(incoming) > 12) {
        activePreampMax = 20;
      } else if (!draggingPreamp) {
        activePreampMax = 12;
      }
    });
  });

  const anyPresetActive = $derived(
    Object.keys(PRESETS).some((name) => isPresetActive(name)),
  );

  // 将 10 段增益实时映射为 SVG 坐标点，列无 gap 均分确保圆心横向像素级精确对齐
  const curvePoints = $derived.by(() => {
    const n = liveGains.length;
    if (n === 0) return [] as Array<{ x: number; y: number }>;
    const step = CURVE_WIDTH / n;
    return liveGains.map((db, idx) => {
      const norm = clampRange(db / activeRangeMax, -1, 1);
      return {
        x: Number(((idx + 0.5) * step).toFixed(2)),
        y: Number((TRACK_HEIGHT / 2 - norm * HALF_TRAVEL).toFixed(2)),
      };
    });
  });

  // 使用 Catmull-Rom 转三次贝塞尔平滑路径，并钳位控制点防止极端峰谷过冲
  const curvePaths = $derived.by(() => {
    const pts = curvePoints;
    if (pts.length === 0) return { line: "", area: "" };
    if (pts.length === 1) {
      const p = pts[0];
      return {
        line: `M 0 ${p.y} L ${CURVE_WIDTH} ${p.y}`,
        area: `M 0 ${p.y} L ${CURVE_WIDTH} ${p.y} L ${CURVE_WIDTH} ${TRACK_HEIGHT / 2} L 0 ${TRACK_HEIGHT / 2} Z`,
      };
    }

    const minY = 4;
    const maxY = TRACK_HEIGHT - 4;
    let d = `M ${pts[0].x} ${pts[0].y}`;
    for (let i = 0; i < pts.length - 1; i++) {
      const p0 = pts[Math.max(0, i - 1)];
      const p1 = pts[i];
      const p2 = pts[i + 1];
      const p3 = pts[Math.min(pts.length - 1, i + 2)];

      const cp1x = p1.x + (p2.x - p0.x) / 6;
      const cp1y = clampRange(p1.y + (p2.y - p0.y) / 6, minY, maxY);
      const cp2x = p2.x - (p3.x - p1.x) / 6;
      const cp2y = clampRange(p2.y - (p3.y - p1.y) / 6, minY, maxY);

      d += ` C ${cp1x.toFixed(2)} ${cp1y.toFixed(2)}, ${cp2x.toFixed(2)} ${cp2y.toFixed(2)}, ${p2.x} ${p2.y}`;
    }

    const zeroY = TRACK_HEIGHT / 2;
    const last = pts[pts.length - 1];
    const area = `${d} L ${last.x} ${zeroY} L ${pts[0].x} ${zeroY} Z`;
    return { line: d, area };
  });

  // Preamp 横向双向滑块渐变定位（以 50% 为 0 dB 中位向两侧延展着色）
  const preampFillStyle = $derived.by(() => {
    const norm = clampRange(livePreamp / activePreampMax, -1, 1);
    const pos = 50 + norm * 50;
    if (Math.abs(livePreamp) < 0.05) {
      return `background: var(--control-range-track);`;
    }
    const start = Math.min(50, pos).toFixed(2);
    const end = Math.max(50, pos).toFixed(2);
    const fillColor = livePreamp > 0 ? "var(--color-warning)" : "var(--color-accent)";
    return `background: linear-gradient(90deg, var(--control-range-track) 0%, var(--control-range-track) ${start}%, ${fillColor} ${start}%, ${fillColor} ${end}%, var(--control-range-track) ${end}%, var(--control-range-track) 100%);`;
  });

  const bandUpdater = createKeyedUpdater<number, number>(80, async (index, gainDb) => {
    try {
      onSettingsUpdated(await api.setEqBand(index, gainDb));
    } catch (e) {
      if (settings.band_gains[index] !== undefined) {
        liveGains[index] = settings.band_gains[index];
      }
      onError(String(e));
    }
  });

  const preampUpdater = createLatestUpdater<number>(80, async (preampDb) => {
    try {
      onSettingsUpdated(await api.setEqPreamp(preampDb));
    } catch (e) {
      livePreamp = settings.preamp_db;
      onError(String(e));
    }
  });

  $effect(() => {
    return () => {
      bandUpdater.flushAll();
      preampUpdater.flush();
    };
  });

  async function toggleEq(enabled: boolean) {
    if (toggleBusy) return;
    toggleBusy = true;
    try {
      onSettingsUpdated(await api.setEqEnabled(enabled, livePreamp));
    } catch (e) {
      onError(String(e));
    } finally {
      toggleBusy = false;
    }
  }

  function barScaleY(db: number): number {
    // 严格锚定至 144px 轨道与 14px 圆形节点的真实物理圆心位移，走纯合成层 scaleY
    if (Math.abs(db) < 0.05) return 0;
    const norm = Math.min(Math.abs(db) / activeRangeMax, 1);
    const halfRatio = (norm * HALF_TRAVEL) / (TRACK_HEIGHT / 2);
    const clamped = Number(Math.min(1, halfRatio).toFixed(4));
    return db >= 0 ? -clamped : clamped;
  }

  function onBandKeyDown(index: number, e: KeyboardEvent) {
    if (e.key === "Backspace" || e.key === "Delete" || e.key === "0") {
      e.preventDefault();
      resetBand(index);
    }
  }

  function onPreampKeyDown(e: KeyboardEvent) {
    if (e.key === "Backspace" || e.key === "Delete" || e.key === "0") {
      e.preventDefault();
      resetPreamp();
    }
  }

  function onBandInput(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingBand = index;
    liveGains[index] = v;
    bandUpdater.scheduleThrottled(index, v);
  }

  function onBandChange(index: number, e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    liveGains[index] = v;
    draggingBand = null;
    if (Math.max(0, ...liveGains.map((g) => Math.abs(g))) <= 12) {
      activeRangeMax = 12;
    }
    bandUpdater.commitNow(index, v);
  }

  function resetBand(index: number) {
    if (!settings.eq_enabled) return;
    liveGains[index] = 0;
    draggingBand = null;
    if (Math.max(0, ...liveGains.map((g) => Math.abs(g))) <= 12) {
      activeRangeMax = 12;
    }
    bandUpdater.commitNow(index, 0);
  }

  function onPreampInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    draggingPreamp = true;
    livePreamp = v;
    preampUpdater.scheduleThrottled(v);
  }

  function onPreampChange(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value);
    livePreamp = v;
    draggingPreamp = false;
    if (Math.abs(v) <= 12) {
      activePreampMax = 12;
    }
    preampUpdater.commitNow(v);
  }

  function resetPreamp() {
    if (!settings.eq_enabled) return;
    livePreamp = 0;
    draggingPreamp = false;
    activePreampMax = 12;
    preampUpdater.commitNow(0);
  }

  async function applyPreset(name: string) {
    const gains = PRESETS[name];
    if (!gains || presetBusy || !settings.eq_enabled) return;
    presetBusy = true;
    const previous = [...liveGains];
    liveGains = [...gains];
    try {
      onSettingsUpdated(await api.setEqBands(gains));
    } catch (e) {
      liveGains = previous;
      onError(String(e));
    } finally {
      presetBusy = false;
    }
  }

  async function openEqapoForm() {
    eqapoFormOpen = true;
    await tick();
    eqapoTextareaEl?.focus();
  }

  async function readConfigFile(file: File) {
    if (file.size > MAX_IMPORT_BYTES) {
      toast.warn("配置文件超过 512 KB，请确认是否为 EqualizerAPO 文本配置");
      return;
    }
    try {
      const content = await file.text();
      if (!content.trim()) {
        toast.warn("所选配置文件内容为空");
        return;
      }
      eqapoDraft = content;
      await tick();
      eqapoTextareaEl?.focus();
      toast.info(`已载入「${file.name}」，点击应用即可生效`);
    } catch (e) {
      toast.error(`读取配置文件失败：${String(e)}`);
    }
  }

  function onEqapoDragOver(e: DragEvent) {
    e.preventDefault();
    if (e.dataTransfer) {
      e.dataTransfer.dropEffect = "copy";
    }
    eqapoDragOver = true;
  }

  function onEqapoDragLeave(e: DragEvent) {
    const box = e.currentTarget as HTMLElement;
    const related = e.relatedTarget as Node | null;
    if (!related || !box.contains(related)) {
      eqapoDragOver = false;
    }
  }

  async function onEqapoDrop(e: DragEvent) {
    e.preventDefault();
    eqapoDragOver = false;
    const file = e.dataTransfer?.files?.[0];
    if (!file) return;
    await readConfigFile(file);
  }

  async function onEqapoFileChange(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    await readConfigFile(file);
  }

  async function submitEqapo() {
    const text = eqapoDraft.trim();
    if (!text || eqapoApplying) return;
    eqapoApplying = true;
    try {
      warnings = await api.loadEqapoConfig(text);
      await onReloadSettings();
      eqapoFormOpen = false;
      eqapoDraft = "";
      if (warnings.length === 0) {
        toast.ok("已应用 EqualizerAPO 均衡配置");
      }
    } catch (e) {
      warnings = [String(e)];
    } finally {
      eqapoApplying = false;
    }
  }

  function isPresetActive(name: string): boolean {
    const target = PRESETS[name];
    if (!target || target.length !== liveGains.length) return false;
    return target.every((v, idx) => Math.abs(v - liveGains[idx]) < 0.05);
  }

  function barColor(db: number): string {
    return db >= 0 ? "var(--color-warning)" : "var(--color-accent)";
  }

  function fmtFreq(hz: number): string {
    return hz >= 1000 ? `${hz / 1000}k` : `${hz}`;
  }

  function fmtPreamp(db: number): string {
    if (Math.abs(db) < 0.05) return "0.0 dB";
    return `${db > 0 ? "+" : ""}${db.toFixed(1)} dB`;
  }
</script>

<section class="card p-4">
  <div class="flex items-start justify-between gap-3">
    <div class="min-w-0 flex-1">
      <div class="flex flex-wrap items-center gap-2">
        <h3 class="dsp-card-title">10 段均衡器</h3>
        {#if settings.eq_enabled}
          <span class="chip chip-success">已开启</span>
        {:else}
          <span class="chip chip-neutral">已关闭</span>
        {/if}
        {#if activeRangeMax === 24}
          <span class="chip chip-neutral tnum">扩展量程 ±24 dB</span>
        {/if}
      </div>
      <p class="dsp-subtitle mt-1">
        麦克风 10 段参量均衡 · 作用于当前麦克风链路（输出至虚拟麦克风）
      </p>
    </div>

    <button
      type="button"
      class="swx swx-lg mt-0.5 shrink-0"
      role="switch"
      aria-checked={settings.eq_enabled}
      aria-label="均衡器开关"
      disabled={toggleBusy}
      onclick={() => toggleEq(!settings.eq_enabled)}
    ></button>
  </div>

  <div class="mt-2.5 flex flex-wrap items-center gap-1.5">
    {#each Object.keys(PRESETS) as name}
      <button
        type="button"
        onclick={() => applyPreset(name)}
        disabled={!settings.eq_enabled || presetBusy}
        class="preset-chip"
        aria-pressed={settings.eq_enabled && isPresetActive(name)}
        title={name === "平直" ? "将所有频段恢复至 0 dB" : `应用「${name}」均衡器预设`}
        class:preset-chip-active={settings.eq_enabled && isPresetActive(name)}
      >
        {name}
      </button>
    {/each}
    {#if settings.eq_enabled && !anyPresetActive}
      <span class="chip chip-accent">自定义曲线</span>
    {/if}
  </div>

  <!-- 10 段参量均衡器矩阵：左侧参考刻度 + SVG 平滑贝塞尔曲线 + 14x14px 圆形节点与双向填充条 -->
  <div
    class="eq-stage-shell mt-3 rounded-xl px-2.5 py-3"
    class:is-disabled={!settings.eq_enabled}
  >
    <div class="eq-matrix-layout">
      <!-- 左侧纵向参考刻度（顶部 +12/+24、中位 0 dB、底部 -12/-24，严格对齐 144px 轨道） -->
      <div class="eq-scale-col" aria-hidden="true">
        <span class="eq-scale-spacer"></span>
        <div class="eq-scale-axis">
          <span class="eq-scale-tick is-top tnum">+{activeRangeMax}</span>
          <span class="eq-scale-tick is-mid tnum">0 dB</span>
          <span class="eq-scale-tick is-bottom tnum">-{activeRangeMax}</span>
        </div>
        <span class="eq-scale-spacer"></span>
      </div>

      <!-- 10 频段均匀网格：列间 0 gap，确保 SVG 节点中心 (i + 0.5) * 100 与滑块像素级重合 -->
      <div class="eq-bands-wrap">
        <!-- 轨道区背景层（贯穿 0 dB 虚线 + 平滑曲线与淡彩渐变面积），固定定位在 144px 轨道带内 -->
        <div class="eq-curve-layer" aria-hidden="true">
          <div class="eq-matrix-zero-line"></div>
          <svg
            class="eq-curve-svg"
            viewBox={`0 0 ${CURVE_WIDTH} ${TRACK_HEIGHT}`}
            preserveAspectRatio="none"
          >
            <defs>
              <linearGradient
                id={curveStrokeId}
                gradientUnits="userSpaceOnUse"
                x1="0"
                y1={THUMB_RADIUS}
                x2="0"
                y2={TRACK_HEIGHT - THUMB_RADIUS}
              >
                <stop offset="0%" stop-color="var(--color-warning)" />
                <stop offset="48%" stop-color="var(--color-warning)" />
                <stop offset="52%" stop-color="var(--color-accent)" />
                <stop offset="100%" stop-color="var(--color-accent)" />
              </linearGradient>
              <linearGradient
                id={areaFillId}
                gradientUnits="userSpaceOnUse"
                x1="0"
                y1={THUMB_RADIUS}
                x2="0"
                y2={TRACK_HEIGHT - THUMB_RADIUS}
              >
                <stop offset="0%" stop-color="var(--color-warning)" stop-opacity="0.2" />
                <stop offset="50%" stop-color="var(--color-warning)" stop-opacity="0.02" />
                <stop offset="50%" stop-color="var(--color-accent)" stop-opacity="0.02" />
                <stop offset="100%" stop-color="var(--color-accent)" stop-opacity="0.2" />
              </linearGradient>
            </defs>
            {#if curvePaths.area}
              <path d={curvePaths.area} fill={`url(#${areaFillId})`} />
            {/if}
            {#if curvePaths.line}
              <path
                d={curvePaths.line}
                fill="none"
                stroke={`url(#${curveStrokeId})`}
                stroke-width="1.75"
                stroke-linecap="round"
                stroke-linejoin="round"
                vector-effect="non-scaling-stroke"
              />
            {/if}
          </svg>
        </div>

        <div class="eq-bands-grid">
          {#each liveGains as gain, i}
            {@const scaleY = barScaleY(gain)}
            <div class="eq-band-col">
              <span
                class="dsp-db tnum"
                role="presentation"
                title="双击或聚焦滑块按 Backspace/0 归零"
                ondblclick={() => resetBand(i)}
                style:color={gain > 0.05
                  ? "var(--color-warning-text)"
                  : gain < -0.05
                    ? "var(--color-accent-text)"
                    : "var(--text-secondary)"}
              >
                {formatSignedDb(gain)}
              </span>

              <div class="eq-fader-stage">
                <div class="eq-vtrack" aria-hidden="true">
                  <div class="eq-vzero"></div>
                  <div
                    class="eq-vfill"
                    style:background={barColor(gain)}
                    style:transform={`scaleY(${scaleY})`}
                  ></div>
                </div>
                <input
                  type="range"
                  min={-activeRangeMax}
                  max={activeRangeMax}
                  step="0.5"
                  value={gain}
                  disabled={!settings.eq_enabled}
                  oninput={(e) => onBandInput(i, e)}
                  onchange={(e) => onBandChange(i, e)}
                  onkeydown={(e) => onBandKeyDown(i, e)}
                  onblur={() => {
                    if (draggingBand === i) draggingBand = null;
                  }}
                  ondblclick={() => resetBand(i)}
                  class="eq-vrange"
                  class:is-boost={gain > 0.05}
                  class:is-cut={gain < -0.05}
                  aria-orientation="vertical"
                  aria-label="{fmtFreq(settings.band_freqs[i])} Hz 增益"
                  aria-valuetext={`${formatSignedDb(gain)} dB`}
                  title="拖动调节增益，双击或按 Backspace / 0 归零"
                />
              </div>

              <span class="dsp-freq tnum">{fmtFreq(settings.band_freqs[i])}</span>
            </div>
          {/each}
        </div>
      </div>
    </div>
  </div>

  <!-- 底部栏：可调节预放大迷你滑块（支持双击归零） + EqualizerAPO 导入触发按钮 -->
  <div
    class="mt-3 flex flex-wrap items-center justify-between gap-2.5 border-t pt-2.5"
    style:border-color="var(--border-subtle)"
  >
    <div
      class="eq-preamp-bar flex flex-wrap items-center gap-2.5"
      class:is-muted={!settings.eq_enabled}
    >
      <label for="{idPrefix}-preamp" class="dsp-label shrink-0">预放大 (Preamp)</label>
      <div class="eq-preamp-slider-wrap">
        <span class="eq-preamp-zero" aria-hidden="true"></span>
        <input
          id="{idPrefix}-preamp"
          type="range"
          min={-activePreampMax}
          max={activePreampMax}
          step="0.5"
          value={livePreamp}
          disabled={!settings.eq_enabled}
          oninput={onPreampInput}
          onchange={onPreampChange}
          onkeydown={onPreampKeyDown}
          onblur={() => (draggingPreamp = false)}
          ondblclick={resetPreamp}
          class="rng eq-preamp-rng"
          class:is-boost={livePreamp > 0.05}
          class:is-cut={livePreamp < -0.05}
          style={preampFillStyle}
          aria-label="预放大增益 (dB)"
          aria-valuetext={`${formatSignedDb(livePreamp)} dB`}
          title="拖动调节预放大，双击或按 Backspace / 0 归零 (0.0 dB)"
          data-testid="eq-preamp-slider"
        />
      </div>
      <span
        class="eq-preamp-val dsp-value tnum"
        role="presentation"
        title="双击归零 (0.0 dB)"
        ondblclick={resetPreamp}
        style:color={livePreamp > 0.05
          ? "var(--color-warning-text)"
          : livePreamp < -0.05
            ? "var(--color-accent-text)"
            : "var(--text-primary)"}
      >
        {fmtPreamp(livePreamp)}
      </span>
    </div>

    {#if !eqapoFormOpen}
      <button
        type="button"
        onclick={openEqapoForm}
        class="btn btn-secondary btn-sm"
        data-testid="eqapo-trigger"
      >
        <UiIcon name="code" size={12} />
        <span>导入 EqualizerAPO 配置</span>
      </button>
    {:else}
      <button
        type="button"
        onclick={() => {
          eqapoFormOpen = false;
          eqapoDraft = "";
          eqapoDragOver = false;
        }}
        class="btn btn-secondary btn-sm"
      >
        <UiIcon name="chevron-up" size={12} />
        <span>收起导入面板</span>
      </button>
    {/if}
  </div>

  {#if eqapoFormOpen}
    <div
      class="eqapo-box mt-2.5"
      class:is-dragover={eqapoDragOver}
      role="region"
      aria-label="EqualizerAPO 配置导入区域"
      ondragover={onEqapoDragOver}
      ondragleave={onEqapoDragLeave}
      ondrop={onEqapoDrop}
    >
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span class="text-[length:var(--text-xs)] font-semibold" style:color="var(--text-secondary)">
          粘贴 EqualizerAPO 配置文本或拖入 .txt 文件
        </span>
        <div class="flex items-center gap-2">
          <input
            bind:this={eqapoFileInputEl}
            type="file"
            accept=".txt,.cfg,.conf,text/plain"
            class="hidden"
            onchange={onEqapoFileChange}
          />
          <button
            type="button"
            class="btn btn-secondary btn-xs"
            onclick={() => eqapoFileInputEl?.click()}
          >
            <UiIcon name="folder" size={11} />
            <span>选择文件</span>
          </button>
        </div>
      </div>
      <textarea
        bind:this={eqapoTextareaEl}
        bind:value={eqapoDraft}
        rows="4"
        aria-label="EqualizerAPO 配置文本"
        class="inpx mt-2 min-h-[112px] font-mono text-[length:var(--text-xs)]"
        placeholder="粘贴 EqualizerAPO 配置文本或拖入 .txt 文件&#10;示例：Preamp: -2.0 dB&#10;Filter 1: ON PK Fc 100 Hz Gain 3.0 dB Q 1.41"
        onkeydown={(e) => {
          if (e.key === "Escape") {
            eqapoFormOpen = false;
            eqapoDraft = "";
            eqapoDragOver = false;
          }
        }}
      ></textarea>
      <div class="mt-2 flex items-center justify-between gap-2">
        <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          {eqapoDragOver ? "松开鼠标以载入配置文件" : "支持拖拽 .txt 文件或粘贴后点击应用"}
        </span>
        <div class="flex items-center gap-1.5">
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            onclick={() => {
              eqapoFormOpen = false;
              eqapoDraft = "";
              eqapoDragOver = false;
            }}
          >
            取消
          </button>
          <button
            type="button"
            class="btn btn-primary btn-sm"
            disabled={!eqapoDraft.trim() || eqapoApplying}
            onclick={submitEqapo}
          >
            {eqapoApplying ? "解析中…" : "应用配置"}
          </button>
        </div>
      </div>
    </div>
  {/if}

  {#if warnings.length > 0}
    <ul class="mt-2 space-y-1 rounded-lg border p-2 notice-warn">
      {#each warnings as w}
        <li class="flex items-start gap-1.5 text-[length:var(--text-2xs)] leading-snug notice-warn-text">
          <UiIcon name="warning" size={11} class="mt-0.5 shrink-0" />
          <span>{w}</span>
        </li>
      {/each}
    </ul>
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
  .dsp-value {
    font-size: var(--text-xs);
    font-weight: 600;
    text-align: right;
    color: var(--text-primary);
  }
  .dsp-freq {
    height: 14px;
    line-height: 14px;
    font-size: var(--text-2xs);
    color: var(--text-tertiary);
  }
  .dsp-db {
    height: 14px;
    line-height: 14px;
    font-size: var(--text-2xs);
    font-weight: 600;
    cursor: default;
    user-select: none;
  }

  .preset-chip {
    padding: 4px 11px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--surface-inset);
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .preset-chip:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }
  .preset-chip-active {
    background: var(--color-accent-soft);
    border-color: var(--color-accent);
    color: var(--color-accent-text);
    font-weight: 600;
  }
  .preset-chip:disabled {
    opacity: 0.42;
    cursor: not-allowed;
  }

  .eq-stage-shell {
    background: var(--surface-inset);
    transition:
      opacity var(--dur-fast) var(--ease-apple),
      filter var(--dur-fast) var(--ease-apple);
  }
  .eq-stage-shell.is-disabled {
    opacity: 0.44;
    filter: saturate(0.25);
  }

  .eq-matrix-layout {
    display: flex;
    align-items: stretch;
    gap: 6px;
  }

  /* 左侧 dB 参考刻度列：上下占位与 14px 读数/频率标签完全一致，确保 0 dB 与中线重合 */
  .eq-scale-col {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 8px;
    width: 28px;
    flex-shrink: 0;
    user-select: none;
  }
  .eq-scale-spacer {
    height: 14px;
    flex-shrink: 0;
  }
  .eq-scale-axis {
    position: relative;
    height: 144px;
    flex-shrink: 0;
  }
  .eq-scale-tick {
    position: absolute;
    right: 2px;
    font-size: 10px;
    line-height: 1;
    color: var(--text-tertiary);
    opacity: 0.72;
    white-space: nowrap;
  }
  .eq-scale-tick.is-top {
    top: 2px;
  }
  .eq-scale-tick.is-mid {
    top: 50%;
    transform: translateY(-50%);
    opacity: 0.88;
  }
  .eq-scale-tick.is-bottom {
    bottom: 2px;
  }

  .eq-bands-wrap {
    position: relative;
    flex: 1;
    min-width: 0;
  }
  /* 精确锚定在 14px(顶部 dB 读数) + 8px(gap) = 22px 偏移处，高度与轨道一致为 144px */
  .eq-curve-layer {
    position: absolute;
    left: 0;
    right: 0;
    top: 22px;
    height: 144px;
    pointer-events: none;
    z-index: 0;
  }
  .eq-matrix-zero-line {
    position: absolute;
    left: 4px;
    right: 4px;
    top: 50%;
    height: 1px;
    border-top: 1px dashed var(--eq-zero-line);
    transform: translateY(-50%);
  }
  .eq-curve-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
  }

  .eq-bands-grid {
    position: relative;
    z-index: 1;
    display: grid;
    grid-template-columns: repeat(10, minmax(0, 1fr));
    gap: 0;
  }
  .eq-band-col {
    display: flex;
    min-width: 0;
    flex-direction: column;
    align-items: center;
    gap: 8px;
  }

  .eq-fader-stage {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 144px;
  }
  .eq-vtrack {
    position: relative;
    width: 5px;
    height: 100%;
    border-radius: var(--radius-pill);
    background: var(--eq-track-bg);
    overflow: hidden;
    pointer-events: none;
  }
  .eq-vzero {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    height: 1.5px;
    transform: translateY(-50%);
    background: var(--eq-zero-line);
  }
  .eq-vfill {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    height: 50%;
    transform-origin: top center;
    border-radius: var(--radius-pill);
  }

  .eq-vrange {
    -webkit-appearance: none;
    appearance: none;
    position: absolute;
    width: 144px;
    height: 24px;
    margin: 0;
    background: transparent;
    transform: rotate(-90deg);
    touch-action: pan-x;
    cursor: pointer;
    outline: none;
  }
  .eq-vrange::-webkit-slider-runnable-track {
    height: 5px;
    background: transparent;
  }
  /* 精致 14x14px 圆形节点推子：释放彩色填充条，悬停放大并呈现柔和光环 */
  .eq-vrange::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 14px;
    height: 14px;
    margin-top: -4.5px;
    border-radius: 50%;
    border: 1px solid var(--border-strong);
    background: radial-gradient(
      circle,
      var(--text-tertiary) 0%,
      var(--text-tertiary) 30%,
      var(--control-thumb) 36%,
      var(--control-thumb) 100%
    );
    box-shadow: var(--shadow-thumb);
    transition:
      transform var(--dur-instant) var(--ease-apple),
      box-shadow var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple);
  }
  .eq-vrange.is-boost::-webkit-slider-thumb {
    border-color: var(--color-warning);
    background: radial-gradient(
      circle,
      var(--color-warning) 0%,
      var(--color-warning) 34%,
      var(--control-thumb) 40%,
      var(--control-thumb) 100%
    );
  }
  .eq-vrange.is-cut::-webkit-slider-thumb {
    border-color: var(--color-accent);
    background: radial-gradient(
      circle,
      var(--color-accent) 0%,
      var(--color-accent) 34%,
      var(--control-thumb) 40%,
      var(--control-thumb) 100%
    );
  }
  .eq-vrange:hover:not(:disabled)::-webkit-slider-thumb {
    transform: scale(1.16);
    box-shadow:
      var(--shadow-thumb),
      0 0 0 4px var(--color-accent-softer);
  }
  .eq-vrange.is-boost:hover:not(:disabled)::-webkit-slider-thumb {
    box-shadow:
      var(--shadow-thumb),
      0 0 0 4px var(--color-warning-soft);
  }
  .eq-vrange:active:not(:disabled)::-webkit-slider-thumb {
    transform: scale(1.2);
    box-shadow: var(--shadow-thumb-active);
  }
  .eq-vrange.is-boost:active:not(:disabled)::-webkit-slider-thumb {
    box-shadow:
      var(--shadow-thumb),
      0 0 0 5px var(--color-warning-soft);
  }
  .eq-vrange:focus-visible::-webkit-slider-thumb {
    box-shadow: var(--focus-ring-soft);
  }
  .eq-vrange:disabled {
    cursor: not-allowed;
  }

  /* 底部预放大横向迷你滑块 */
  .eq-preamp-bar {
    transition: opacity var(--dur-fast) var(--ease-apple);
  }
  .eq-preamp-bar.is-muted {
    opacity: 0.56;
  }
  .eq-preamp-slider-wrap {
    position: relative;
    display: flex;
    align-items: center;
    width: 156px;
    height: 20px;
  }
  .eq-preamp-zero {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 1.5px;
    height: 9px;
    border-radius: 1px;
    background: var(--eq-zero-line);
    transform: translate(-50%, -50%);
    pointer-events: none;
  }
  .eq-preamp-rng {
    position: relative;
    z-index: 1;
    width: 100%;
    height: 4px;
  }
  .eq-preamp-rng::-webkit-slider-runnable-track {
    height: 4px;
  }
  .eq-preamp-rng::-webkit-slider-thumb {
    width: 12px;
    height: 12px;
    margin-top: -4px;
  }
  .eq-preamp-rng.is-boost::-webkit-slider-thumb {
    background: radial-gradient(
      circle,
      var(--color-warning) 0%,
      var(--color-warning) 34%,
      var(--control-thumb) 40%,
      var(--control-thumb) 100%
    );
  }
  .eq-preamp-rng.is-cut::-webkit-slider-thumb {
    background: radial-gradient(
      circle,
      var(--color-accent) 0%,
      var(--color-accent) 34%,
      var(--control-thumb) 40%,
      var(--control-thumb) 100%
    );
  }
  .eq-preamp-val {
    min-width: 50px;
    cursor: default;
    user-select: none;
  }

  .eqapo-box {
    padding: 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--surface-inset);
    transition:
      border-color var(--dur-fast) var(--ease-apple),
      background-color var(--dur-fast) var(--ease-apple);
  }
  .eqapo-box.is-dragover {
    border-color: var(--color-accent);
    background: var(--color-accent-softer);
  }
</style>
