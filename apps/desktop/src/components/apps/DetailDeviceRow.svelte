<script lang="ts">
  import { platform } from "../../lib/platform";
  /**
   * 应用详情页 · 单个物理输出设备勾选行（含离线态/待驱动态视觉联动、主副设备名拆分、分路音量与防抖延迟步进器）。
   */
  import { splitDeviceName } from "../../lib/utils/format";
  import DeviceIcon from "../icons/DeviceIcon.svelte";
  import { inferDeviceKind } from "../icons/deviceKind";
  import UiIcon from "../icons/UiIcon.svelte";

  const DELAY_MIN_MS = -150;
  const DELAY_MAX_MS = 150;
  const DELAY_STEP_MS = 5;
  const HOLD_INITIAL_DELAY_MS = 360;
  const HOLD_REPEAT_INTERVAL_MS = 75;

  export interface DisplayDeviceRow {
    endpoint_id: string;
    label: string;
    online: boolean;
    isDefault: boolean;
    checked: boolean;
    gain: number;
    muted?: boolean;
    delay_ms: number;
    isFallbackActive: boolean;
  }

  interface Props {
    dev: DisplayDeviceRow;
    sessionVolume: number;
    sessionMuted: boolean;
    desiredCount: number;
    busy: boolean;
    pidZero: boolean;
    driverReady?: boolean;
    waitingDriver?: boolean;
    mirrorRole?: "primary" | "secondary" | null;
    onToggleDevice: (epId: string) => void;
    onTargetGainInput: (epId: string, v: number) => void;
    onTargetGainCommit: (epId: string, v: number) => void;
    onTargetDelayInput: (epId: string, delayMs: number) => void;
    onTargetDelayCommit: (epId: string, delayMs: number) => void;
  }

  let {
    dev,
    sessionVolume,
    sessionMuted,
    desiredCount,
    busy,
    pidZero,
    driverReady = true,
    waitingDriver = false,
    mirrorRole = null,
    onToggleDevice,
    onTargetGainInput,
    onTargetGainCommit,
    onTargetDelayInput,
    onTargetDelayCommit,
  }: Props = $props();

  const nameParts = $derived(splitDeviceName(dev.label));
  const effectivePct = $derived(Math.round((sessionMuted || dev.muted ? 0 : sessionVolume) * dev.gain * 100));
  const gainPct = $derived(Math.round(Math.max(0, Math.min(1, dev.gain)) * 100));
  const isWaitingActive = $derived(dev.checked && dev.online && (waitingDriver || (!driverReady && desiredCount >= 2 && mirrorRole === null)));
  const controlsDisabled = $derived(!dev.online || isWaitingActive);
  const delayTooltip = $derived(
    !dev.online
      ? "设备已断开，重连后可调节延迟"
      : isWaitingActive
        ? "虚拟音频驱动未就绪，驱动恢复后可调节延迟"
        : "点击 ±5ms，支持长按连调或点击数字直接输入",
  );
  const delayPct = $derived(((dev.delay_ms - DELAY_MIN_MS) / (DELAY_MAX_MS - DELAY_MIN_MS)) * 100);

  let delayEditorOpen = $state(false);
  let delayDraft = $state("0");
  let initialDelayOnOpen = 0;
  let delayEditorEl = $state<HTMLDivElement | null>(null);
  let delayInputEl = $state<HTMLInputElement | null>(null);

  let holdStartTimer: number | undefined;
  let holdRepeatTimer: number | undefined;
  let holdDidRepeat = false;

  function clampDelay(ms: number): number {
    if (!Number.isFinite(ms)) return 0;
    return Math.max(DELAY_MIN_MS, Math.min(DELAY_MAX_MS, Math.round(ms)));
  }

  function formatDelayText(ms: number): string {
    if (ms > 0) return `+${ms} ms`;
    if (ms < 0) return `${ms} ms`;
    return "0 ms";
  }

  function clearHoldTimers() {
    if (holdStartTimer !== undefined) {
      window.clearTimeout(holdStartTimer);
      holdStartTimer = undefined;
    }
    if (holdRepeatTimer !== undefined) {
      window.clearInterval(holdRepeatTimer);
      holdRepeatTimer = undefined;
    }
  }

  function applyDelayDelta(delta: number) {
    const next = clampDelay(dev.delay_ms + delta);
    if (next === dev.delay_ms) return;
    onTargetDelayInput(dev.endpoint_id, next);
  }

  function onStepPointerDown(e: PointerEvent, delta: number) {
    if (controlsDisabled || e.button !== 0) return;
    if (delayEditorOpen) closeDelayEditor(true);
    e.preventDefault();
    clearHoldTimers();
    holdDidRepeat = false;
    applyDelayDelta(delta);
    holdStartTimer = window.setTimeout(() => {
      holdDidRepeat = true;
      holdRepeatTimer = window.setInterval(() => {
        applyDelayDelta(delta);
      }, HOLD_REPEAT_INTERVAL_MS);
    }, HOLD_INITIAL_DELAY_MS);
  }

  function onStepPointerEnd() {
    const wasRepeating = holdDidRepeat;
    clearHoldTimers();
    holdDidRepeat = false;
    // 长按连调松手时立刻提交最终延迟；单次短点由外层 150ms 尾部防抖合并连续点击
    if (wasRepeating && !controlsDisabled) {
      onTargetDelayCommit(dev.endpoint_id, dev.delay_ms);
    }
  }

  function onStepClick(event: MouseEvent, delta: number) {
    // 指针已在按下时步进。键盘和辅助技术产生的点击次数为零，不受长按时长影响。
    if (controlsDisabled || event.detail !== 0) return;
    if (delayEditorOpen) closeDelayEditor(true);
    applyDelayDelta(delta);
  }

  function openDelayEditor() {
    if (controlsDisabled) return;
    initialDelayOnOpen = dev.delay_ms;
    delayDraft = String(dev.delay_ms);
    delayEditorOpen = true;
    queueMicrotask(() => {
      delayInputEl?.focus();
      delayInputEl?.select();
    });
  }

  function closeDelayEditor(commit: boolean) {
    if (!delayEditorOpen) return;
    delayEditorOpen = false;
    if (commit) {
      const parsed = Number.parseInt(delayDraft.trim(), 10);
      const next = Number.isFinite(parsed) ? clampDelay(parsed) : dev.delay_ms;
      delayDraft = String(next);
      onTargetDelayCommit(dev.endpoint_id, next);
    } else if (dev.delay_ms !== initialDelayOnOpen) {
      onTargetDelayCommit(dev.endpoint_id, initialDelayOnOpen);
    }
  }

  function onDelayDraftInput(e: Event) {
    const raw = (e.currentTarget as HTMLInputElement).value;
    delayDraft = raw;
    if (raw.trim() === "" || raw.trim() === "-" || raw.trim() === "+") return;
    const parsed = Number.parseInt(raw, 10);
    if (!Number.isFinite(parsed)) return;
    const clamped = clampDelay(parsed);
    onTargetDelayInput(dev.endpoint_id, clamped);
  }

  function onDelayInputKeyDown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      closeDelayEditor(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      closeDelayEditor(false);
    }
  }

  function onMiniSliderInput(e: Event) {
    const val = clampDelay(Number((e.currentTarget as HTMLInputElement).value));
    delayDraft = String(val);
    onTargetDelayInput(dev.endpoint_id, val);
  }

  function onMiniSliderCommit(e: Event) {
    const val = clampDelay(Number((e.currentTarget as HTMLInputElement).value));
    delayDraft = String(val);
    onTargetDelayCommit(dev.endpoint_id, val);
  }

  function resetDelayZero() {
    if (controlsDisabled) return;
    delayDraft = "0";
    onTargetDelayCommit(dev.endpoint_id, 0);
  }

  $effect(() => {
    if (controlsDisabled && delayEditorOpen) {
      delayEditorOpen = false;
    }
  });

  $effect(() => {
    if (!delayEditorOpen) return;
    const handlePointerDown = (ev: PointerEvent) => {
      if (delayEditorEl && !delayEditorEl.contains(ev.target as Node)) {
        closeDelayEditor(true);
      }
    };
    const handleKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        closeDelayEditor(false);
      }
    };
    window.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown);
    };
  });

  $effect(() => {
    return () => {
      clearHoldTimers();
    };
  });
</script>

<div
  class="target-row"
  class:target-row-selected={dev.checked && dev.online && !isWaitingActive}
  class:target-row-waiting={isWaitingActive}
  class:target-row-offline={dev.checked && !dev.online}
  data-testid="detail-device-{dev.endpoint_id}"
>
  <label class="flex cursor-pointer items-center justify-between gap-2.5">
    <div class="flex min-w-0 flex-1 items-center gap-2.5">
      <input
        type="checkbox"
        class="cbx"
        class:cbx-muted={dev.checked && (!dev.online || isWaitingActive)}
        checked={dev.checked}
        disabled={busy || pidZero}
        title={dev.checked && !dev.online ? "点击取消勾选以移除已断开设备" : undefined}
        onchange={(e) => {
          (e.currentTarget as HTMLInputElement).checked = dev.checked;
          onToggleDevice(dev.endpoint_id);
        }}
      />
      <span class="inline-flex shrink-0" style:opacity={dev.online ? 1 : 0.55}>
        <DeviceIcon kind={inferDeviceKind(dev.label)} size={14} />
      </span>
      <div class="dev-name-group" title={dev.label}>
        <span
          class="dev-name-primary"
          style:color={dev.online ? "var(--text-primary)" : "var(--text-secondary)"}
        >
          {nameParts.primary}
        </span>
        {#if nameParts.detail}
          <span class="dev-name-detail">{nameParts.detail}</span>
        {/if}
      </div>
    </div>

    <div class="flex shrink-0 items-center gap-1.5">
      {#if dev.isDefault}
        <span class="chip chip-neutral">系统默认</span>
      {/if}
      {#if dev.isFallbackActive}
        <span class="chip chip-warning">回退生效中</span>
      {/if}
      {#if !dev.online}
        <span class="chip chip-warning">
          <UiIcon name="link-off" size={10} />
          <span>已断开 · 等待重连</span>
        </span>
      {:else if dev.checked}
        {#if isWaitingActive}
          <span class="chip chip-warning">待驱动就绪</span>
        {:else if mirrorRole === "primary"}
          <span class="chip chip-accent">原生直出</span>
        {:else if dev.muted}
          <span class="chip chip-warning" title={`可在${platform.panel}解除该分路的静音`}>分路已静音</span>
        {:else if mirrorRole === "secondary"}
          <span class="chip chip-success">镜像输出</span>
        {:else}
          <span class="chip chip-success">输出中</span>
        {/if}
      {/if}
    </div>
  </label>

  {#if dev.checked}
    {#if mirrorRole === "primary"}
      <div
        class="mt-2 border-t pt-2 pl-6 text-[length:var(--text-2xs)]"
        style:border-color="var(--border-subtle)"
        style:color="var(--text-tertiary)"
      >
        正在该设备原生直出（由上方应用总音量直接控制，Submixr 从此设备实时拷贝声音至其余镜像副设备）
      </div>
    {:else}
      <div
        class="mt-1.5 flex flex-col gap-1 pl-6"
        style:border-color="var(--border-subtle)"
      >
        <div class="flex items-center gap-2.5">
          <span class="w-16 shrink-0 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
            分路音量
          </span>
          <input
            type="range"
            min="0"
            max="1"
            step="0.01"
            value={dev.gain}
            disabled={controlsDisabled}
            style:--range-pct={`${gainPct}%`}
            oninput={(e) => onTargetGainInput(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            onchange={(e) => onTargetGainCommit(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            class="rng min-w-0 flex-1"
            class:rng-inactive={controlsDisabled}
            aria-label="{nameParts.primary} 独立输出音量"
          />
          <span
            class="tnum w-10 shrink-0 text-right text-[length:var(--text-xs)] font-semibold"
            style:color={controlsDisabled ? "var(--text-tertiary)" : "var(--text-primary)"}
          >
            {gainPct}%
          </span>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2 text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
          <span class="tnum">
            实际输出：{!dev.online ? "已断开" : isWaitingActive ? "待驱动就绪" : dev.muted ? `分路已静音，可在${platform.panel}解除` : `${effectivePct}%`}
          </span>

          {#if desiredCount >= 2}
            <div class="delay-control-wrap" bind:this={delayEditorEl}>
              <span>延迟微调</span>

              <div
                class="delay-stepper"
                class:delay-stepper-disabled={controlsDisabled}
                title={delayTooltip}
              >
                <button
                  type="button"
                  class="delay-step-btn"
                  disabled={controlsDisabled || dev.delay_ms <= DELAY_MIN_MS}
                  aria-label="减少 5 毫秒延迟"
                  title={controlsDisabled ? delayTooltip : "减少 5 ms（支持长按连调）"}
                  onpointerdown={(e) => onStepPointerDown(e, -DELAY_STEP_MS)}
                  onpointerup={onStepPointerEnd}
                  onpointerleave={onStepPointerEnd}
                  onpointercancel={onStepPointerEnd}
                  onclick={(event) => onStepClick(event, -DELAY_STEP_MS)}
                >
                  -
                </button>

                {#if delayEditorOpen && !controlsDisabled}
                  <div class="delay-input-box">
                    <input
                      bind:this={delayInputEl}
                      type="number"
                      min={DELAY_MIN_MS}
                      max={DELAY_MAX_MS}
                      step="1"
                      value={delayDraft}
                      class="delay-step-input tnum"
                      aria-label="输入延迟毫秒数（-150 至 150）"
                      oninput={onDelayDraftInput}
                      onkeydown={onDelayInputKeyDown}
                    />
                    <span class="delay-input-unit">ms</span>
                  </div>
                {:else}
                  <button
                    type="button"
                    class="delay-step-val tnum"
                    class:delay-step-val-active={dev.delay_ms !== 0 && !controlsDisabled}
                    class:delay-step-val-zero={dev.delay_ms === 0 || controlsDisabled}
                    disabled={controlsDisabled}
                    title={delayTooltip}
                    aria-label="当前延迟 {formatDelayText(dev.delay_ms)}，点击编辑"
                    onclick={openDelayEditor}
                  >
                    {formatDelayText(dev.delay_ms)}
                  </button>
                {/if}

                <button
                  type="button"
                  class="delay-step-btn"
                  disabled={controlsDisabled || dev.delay_ms >= DELAY_MAX_MS}
                  aria-label="增加 5 毫秒延迟"
                  title={controlsDisabled ? delayTooltip : "增加 5 ms（支持长按连调）"}
                  onpointerdown={(e) => onStepPointerDown(e, DELAY_STEP_MS)}
                  onpointerup={onStepPointerEnd}
                  onpointerleave={onStepPointerEnd}
                  onpointercancel={onStepPointerEnd}
                  onclick={(event) => onStepClick(event, DELAY_STEP_MS)}
                >
                  +
                </button>
              </div>

              {#if delayEditorOpen && !controlsDisabled}
                <div class="delay-popover" role="dialog" aria-label="延迟滑块微调">
                  <div class="delay-popover-head">
                    <span class="tnum delay-popover-val">{formatDelayText(dev.delay_ms)}</span>
                    <button
                      type="button"
                      class="delay-reset-btn"
                      disabled={dev.delay_ms === 0}
                      onclick={resetDelayZero}
                    >
                      归零
                    </button>
                  </div>
                  <input
                    type="range"
                    min={DELAY_MIN_MS}
                    max={DELAY_MAX_MS}
                    step="1"
                    value={dev.delay_ms}
                    style:--range-pct={`${delayPct}%`}
                    class="rng rng-compact delay-mini-slider"
                    aria-label="拖动调节延迟毫秒数"
                    oninput={onMiniSliderInput}
                    onchange={onMiniSliderCommit}
                  />
                  <div class="delay-popover-scale tnum">
                    <span>-150</span>
                    <span>0 ms</span>
                    <span>+150</span>
                  </div>
                </div>
              {/if}
            </div>
          {/if}
        </div>
      </div>
    {/if}
  {/if}
</div>

<style>
  /* 选中在线行：克制的极淡微蓝底 + 极细淡灰蓝边，告别刺眼亮蓝框 */
  .target-row.target-row-selected {
    background: rgba(59, 130, 246, 0.08);
    border-color: rgba(147, 197, 253, 0.18);
    box-shadow: none;
  }

  :global(:root[data-theme="light"]) .target-row.target-row-selected {
    background: #f4f8ff;
    border-color: rgba(59, 130, 246, 0.2);
  }

  /* 离线与待驱动行：采用中性底色 + 左侧 3px 琥珀细竖条，不套整块土黄底与黄框 */
  .target-row.target-row-offline,
  .target-row.target-row-waiting {
    position: relative;
    background: var(--surface-inset);
    border-color: var(--border-subtle);
    box-shadow: none;
  }

  .target-row.target-row-offline::before,
  .target-row.target-row-waiting::before {
    content: "";
    position: absolute;
    left: -1px;
    top: -1px;
    bottom: -1px;
    width: 3px;
    border-radius: var(--radius-md) 0 0 var(--radius-md);
    background: var(--color-warning);
    pointer-events: none;
  }

  .target-row.target-row-waiting::before {
    opacity: 0.72;
  }

  /* 断开或待驱动时复选框降饱和变中性灰，仍保持可点击取消勾选 */
  .cbx.cbx-muted:checked {
    background: var(--text-disabled);
    border-color: var(--text-disabled);
  }

  .cbx.cbx-muted:checked:hover:not(:disabled) {
    background: var(--text-tertiary);
    border-color: var(--text-tertiary);
  }

  /* 断开或待驱动时滑块轨道降饱和变中性灰，圆点停留在原记忆位置 */
  .rng.rng-inactive {
    opacity: 0.72;
    background: linear-gradient(
      90deg,
      var(--msl-vol-muted-bg) 0%,
      var(--msl-vol-muted-bg) var(--range-pct, 0%),
      var(--control-range-track) var(--range-pct, 0%),
      var(--control-range-track) 100%
    );
  }

  .rng.rng-inactive::-webkit-slider-thumb {
    background: radial-gradient(
      circle,
      var(--msl-thumb-core-muted) 0%,
      var(--msl-thumb-core-muted) 34%,
      var(--control-thumb) 39%,
      var(--control-thumb) 100%
    );
    box-shadow: var(--shadow-switch-thumb);
  }

  /* 设备主名与去括号驱动名并排，窄屏优先收缩驱动名避免型号折断 */
  .dev-name-group {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    min-width: 0;
    flex: 1;
    overflow: hidden;
  }

  .dev-name-primary {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .dev-name-detail {
    flex: 0 999 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--text-2xs);
    font-weight: 400;
    color: var(--text-tertiary);
  }

  /* 标准延迟步进器与紧凑迷你滑块浮层 */
  .delay-control-wrap {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
  }

  .delay-stepper {
    display: inline-flex;
    align-items: center;
    height: 24px;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-xs);
    background: var(--surface-control);
    overflow: hidden;
  }

  .delay-stepper-disabled {
    opacity: 0.52;
    border-color: var(--border-subtle);
    background: var(--surface-inset);
  }

  .delay-step-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 100%;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: 13px;
    font-weight: 600;
    line-height: 1;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple);
  }

  .delay-step-btn:hover:not(:disabled) {
    background: var(--surface-inset-hover);
    color: var(--text-primary);
  }

  .delay-step-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .delay-step-val {
    min-width: 56px;
    height: 100%;
    padding: 0 7px;
    border: none;
    border-left: 1px solid var(--border-subtle);
    border-right: 1px solid var(--border-subtle);
    background: transparent;
    text-align: center;
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    line-height: 22px;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple);
  }

  .delay-step-val:hover:not(:disabled) {
    background: var(--surface-inset-hover);
  }

  .delay-step-val:disabled {
    cursor: not-allowed;
  }

  .delay-step-val-zero {
    color: var(--text-tertiary);
    font-weight: 500;
  }

  .delay-step-val-active {
    color: var(--color-accent-text);
    font-weight: 600;
  }

  .delay-input-box {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    min-width: 56px;
    height: 100%;
    padding: 0 5px;
    border-left: 1px solid var(--border-subtle);
    border-right: 1px solid var(--border-subtle);
    background: var(--surface-inset);
  }

  .delay-step-input {
    width: 34px;
    height: 100%;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    font-weight: 600;
    text-align: right;
    outline: none;
    -moz-appearance: textfield;
    appearance: textfield;
  }

  .delay-step-input::-webkit-inner-spin-button,
  .delay-step-input::-webkit-outer-spin-button {
    -webkit-appearance: none;
    margin: 0;
  }

  .delay-input-unit {
    color: var(--text-tertiary);
    font-size: 10px;
    line-height: 1;
    user-select: none;
  }

  .delay-popover {
    position: absolute;
    right: 0;
    bottom: calc(100% + 6px);
    z-index: 35;
    width: 196px;
    padding: 8px 10px 7px;
    border: 1px solid var(--border-float);
    border-radius: var(--radius-sm);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
  }

  .delay-popover-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 6px;
  }

  .delay-popover-val {
    font-size: var(--text-2xs);
    font-weight: 600;
    color: var(--text-primary);
  }

  .delay-reset-btn {
    padding: 1px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-xs);
    background: var(--surface-control);
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: 10px;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple);
  }

  .delay-reset-btn:hover:not(:disabled) {
    background: var(--surface-control-hover);
    color: var(--text-primary);
  }

  .delay-reset-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .delay-mini-slider {
    display: block;
    width: 100%;
  }

  .delay-popover-scale {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: 4px;
    font-size: 10px;
    color: var(--text-tertiary);
  }
</style>
