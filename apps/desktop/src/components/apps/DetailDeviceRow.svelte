<script lang="ts">
  import { tick } from "svelte";
  import { platform } from "../../lib/platform";
  import { onVisibilityChange } from "../../lib/ticker";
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
    delayEditorControlled?: boolean;
    onDelayEditorOpenChange?: (open: boolean) => void;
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
    delayEditorControlled,
    onDelayEditorOpenChange,
    onToggleDevice,
    onTargetGainInput,
    onTargetGainCommit,
    onTargetDelayInput,
    onTargetDelayCommit,
  }: Props = $props();

  const nameParts = $derived(splitDeviceName(dev.label));
  const safeSessionVol = $derived(
    Math.max(0, Math.min(1, Number.isFinite(sessionVolume) ? sessionVolume : 0)),
  );
  const safeGain = $derived(Math.max(0, Math.min(1, Number.isFinite(dev.gain) ? dev.gain : 0)));
  const safeDelayMs = $derived(clampDelay(dev.delay_ms));
  const effectivePct = $derived(
    Math.round((sessionMuted || dev.muted ? 0 : safeSessionVol) * safeGain * 100),
  );
  const gainPct = $derived(Math.round(safeGain * 100));
  const isWaitingActive = $derived(dev.checked && dev.online && (waitingDriver || (!driverReady && desiredCount >= 2 && mirrorRole === null)));
  const controlsDisabled = $derived(!dev.online || isWaitingActive);
  const delayTooltip = $derived(
    !dev.online
      ? "设备已断开，重连后可调节延迟"
      : isWaitingActive
        ? "虚拟音频驱动未就绪，驱动恢复后可调节延迟"
        : "点击 ±5ms，支持长按连调或点击数字直接输入",
  );
  const delayPct = $derived(
    Math.max(0, Math.min(100, ((safeDelayMs - DELAY_MIN_MS) / (DELAY_MAX_MS - DELAY_MIN_MS)) * 100)),
  );

  let localDelayEditorOpen = $state(false);
  const delayEditorOpen = $derived(delayEditorControlled ?? localDelayEditorOpen);
  let delayDraft = $state("0");
  let initialDelayOnOpen = 0;
  let delayEditorEl = $state<HTMLDivElement | null>(null);
  let delayPopoverEl = $state<HTMLDivElement | null>(null);
  let delayTriggerBtnEl = $state<HTMLButtonElement | null>(null);
  let delayInputEl = $state<HTMLInputElement | null>(null);
  let popoverLeft = $state(0);
  let popoverTop = $state(0);
  let popoverPlacement = $state<"up" | "down">("up");

  const POPOVER_WIDTH = 204;
  const POPOVER_EST_HEIGHT = 98;
  const POPOVER_GAP = 6;
  const VIEWPORT_MARGIN = 8;

  function setDelayEditorOpen(next: boolean) {
    localDelayEditorOpen = next;
    onDelayEditorOpenChange?.(next);
  }

  function updatePopoverPosition(): boolean {
    if (!delayEditorEl) return false;
    const rect = delayEditorEl.getBoundingClientRect();
    if (rect.bottom < 0 || rect.top > window.innerHeight) {
      return false;
    }
    const popW = delayPopoverEl?.offsetWidth || POPOVER_WIDTH;
    const popH = delayPopoverEl?.offsetHeight || POPOVER_EST_HEIGHT;
    const spaceAbove = rect.top - VIEWPORT_MARGIN;
    const spaceBelow = window.innerHeight - rect.bottom - VIEWPORT_MARGIN;

    if (spaceAbove >= popH + POPOVER_GAP || spaceAbove >= spaceBelow) {
      popoverPlacement = "up";
      popoverTop = Math.max(VIEWPORT_MARGIN, rect.top - popH - POPOVER_GAP);
    } else {
      popoverPlacement = "down";
      popoverTop = Math.min(
        window.innerHeight - popH - VIEWPORT_MARGIN,
        rect.bottom + POPOVER_GAP,
      );
    }

    const desiredLeft = rect.right - popW;
    popoverLeft = Math.max(
      VIEWPORT_MARGIN,
      Math.min(window.innerWidth - popW - VIEWPORT_MARGIN, desiredLeft),
    );
    return true;
  }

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

  async function openDelayEditor() {
    if (controlsDisabled) return;
    initialDelayOnOpen = safeDelayMs;
    delayDraft = String(safeDelayMs);
    updatePopoverPosition();
    setDelayEditorOpen(true);
    await tick();
    updatePopoverPosition();
    delayInputEl?.focus();
    delayInputEl?.select();
  }

  function closeDelayEditor(commit: boolean, restoreFocus = false) {
    if (!delayEditorOpen) return;
    setDelayEditorOpen(false);
    if (commit) {
      const parsed = Number.parseInt(delayDraft.trim(), 10);
      const next = Number.isFinite(parsed) ? clampDelay(parsed) : safeDelayMs;
      delayDraft = String(next);
      onTargetDelayCommit(dev.endpoint_id, next);
    } else if (safeDelayMs !== initialDelayOnOpen) {
      onTargetDelayCommit(dev.endpoint_id, initialDelayOnOpen);
    }
    if (restoreFocus) {
      void tick().then(() => delayTriggerBtnEl?.focus());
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
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") {
      e.preventDefault();
      closeDelayEditor(true, true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeDelayEditor(false, true);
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
      setDelayEditorOpen(false);
    }
  });

  $effect(() => {
    if (!delayEditorOpen) return;
    updatePopoverPosition();
    const handlePointerDown = (ev: PointerEvent) => {
      const target = ev.target as Node | null;
      if (
        target &&
        (delayEditorEl?.contains(target) || delayPopoverEl?.contains(target))
      ) {
        return;
      }
      closeDelayEditor(true, false);
    };
    const handleFocusIn = (ev: FocusEvent) => {
      const target = ev.target as Node | null;
      if (
        target &&
        (delayEditorEl?.contains(target) || delayPopoverEl?.contains(target))
      ) {
        return;
      }
      closeDelayEditor(true, false);
    };
    const handleKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        closeDelayEditor(false, true);
      }
    };
    const handleScrollOrResize = () => {
      if (!updatePopoverPosition()) {
        closeDelayEditor(true, false);
      }
    };
    window.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("focusin", handleFocusIn, true);
    window.addEventListener("keydown", handleKeyDown, true);
    window.addEventListener("scroll", handleScrollOrResize, true);
    window.addEventListener("resize", handleScrollOrResize);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown, true);
      window.removeEventListener("focusin", handleFocusIn, true);
      window.removeEventListener("keydown", handleKeyDown, true);
      window.removeEventListener("scroll", handleScrollOrResize, true);
      window.removeEventListener("resize", handleScrollOrResize);
    };
  });

  $effect(() => {
    // 原生窗口收起或失焦后可能收不到 pointerup，不能让连调继续改写延迟。
    const off = onVisibilityChange((shown) => {
      if (!shown) onStepPointerEnd();
    });
    window.addEventListener("blur", onStepPointerEnd);
    return () => {
      off();
      window.removeEventListener("blur", onStepPointerEnd);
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
        <DeviceIcon kind={inferDeviceKind(dev.label)} size={17} />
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

    <div class="route-state flex shrink-0 items-center gap-1.5">
      {#if dev.isDefault}
        <span class="chip chip-neutral">系统默认</span>
      {/if}
      {#if dev.isFallbackActive}
        <span class="chip chip-warning">回退生效中</span>
      {/if}
      {#if !dev.online}
        <span class="chip chip-warning">
          <UiIcon name="warning" size={15} />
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
        class="route-controls mt-1 flex flex-col gap-1"
      >
        <div class="flex items-center gap-2.5">
          <span class="route-gain-label shrink-0 text-[length:var(--text-sm)]" style:color="var(--text-tertiary)">
            分路音量
          </span>
          <input
            type="range"
            min="0"
            max="1"
            step="0.01"
            value={safeGain}
            disabled={controlsDisabled}
            style:--range-pct={`${gainPct}%`}
            oninput={(e) => onTargetGainInput(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            onchange={(e) => onTargetGainCommit(dev.endpoint_id, Number((e.currentTarget as HTMLInputElement).value))}
            class="rng min-w-0 flex-1"
            class:rng-inactive={controlsDisabled}
            aria-label="{nameParts.primary} 独立输出音量"
            aria-valuetext={`${gainPct}%`}
          />
          <span
            class="tnum w-[var(--volume-value-width)] shrink-0 text-right text-[length:var(--text-base)] font-semibold"
            style:color={controlsDisabled ? "var(--text-tertiary)" : "var(--text-primary)"}
          >
            {gainPct}%
          </span>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2 text-[length:var(--text-sm)]" style:color="var(--text-tertiary)">
          <span
            class="tnum"
            title="实际输出 = 应用总音量 × 本设备分路音量"
          >
            {!dev.online ? "输出已中断，保留音量设置" : isWaitingActive ? "待驱动就绪" : dev.muted ? `分路已静音，可在${platform.panel}解除` : `实际输出 ${effectivePct}%`}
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
                    bind:this={delayTriggerBtnEl}
                    type="button"
                    class="delay-step-val tnum"
                    class:delay-step-val-active={safeDelayMs !== 0 && !controlsDisabled}
                    class:delay-step-val-zero={safeDelayMs === 0 || controlsDisabled}
                    disabled={controlsDisabled}
                    title={delayTooltip}
                    aria-label="当前延迟 {formatDelayText(safeDelayMs)}，点击编辑"
                    aria-haspopup="dialog"
                    aria-expanded={delayEditorOpen}
                    onclick={openDelayEditor}
                  >
                    {formatDelayText(safeDelayMs)}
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
                <div
                  bind:this={delayPopoverEl}
                  class="delay-popover"
                  class:delay-popover-up={popoverPlacement === "up"}
                  class:delay-popover-down={popoverPlacement === "down"}
                  role="dialog"
                  aria-label="延迟滑块微调"
                  style:left={`${popoverLeft}px`}
                  style:top={`${popoverTop}px`}
                >
                  <div class="delay-popover-head">
                    <span class="tnum delay-popover-val">{formatDelayText(safeDelayMs)}</span>
                    <button
                      type="button"
                      class="delay-reset-btn"
                      disabled={safeDelayMs === 0}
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
                    value={safeDelayMs}
                    style:--range-pct={`${delayPct}%`}
                    class="rng rng-compact delay-mini-slider"
                    aria-label="拖动调节延迟毫秒数"
                    aria-valuetext={formatDelayText(safeDelayMs)}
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
  .target-row {
    --route-inset: 26px;
    padding: 12px 0;
    background: transparent;
    border: 0;
    border-top: 1px solid var(--border-default);
    border-radius: 0;
  }
  .target-row .cbx {
    width: 16px;
    height: 16px;
  }
  .target-row .cbx:not(:checked) { border-color: var(--text-tertiary); }
  .route-state .chip {
    padding: 0;
    font-size: var(--text-sm);
    font-weight: 500;
    background: transparent;
  }
  .route-state .chip-success::before {
    content: "";
    width: 6px;
    height: 6px;
    border-radius: var(--radius-pill);
    background: var(--color-success);
  }

  .route-controls {
    padding-left: var(--route-inset);
  }
  .route-gain-label {
    width: calc(var(--detail-rail-start) - var(--route-inset) - var(--detail-gap));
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
  .rng.rng-inactive { opacity: 1; }
  .rng.rng-inactive::-webkit-slider-runnable-track {
    background: var(--control-range-track);
  }
  .rng.rng-inactive::-webkit-slider-thumb {
    background: var(--surface-card);
    border: 2px solid var(--msl-thumb-core-secondary);
    box-shadow: none;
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
    font-size: calc(var(--text-base) + 1px);
    font-weight: 600;
  }

  .dev-name-detail {
    flex: 0 999 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--text-sm);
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
    height: var(--ctrl-h-sm);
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
    width: 29px;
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

  .delay-step-btn:active:not(:disabled) {
    transform: scale(0.95);
  }

  .delay-step-btn:focus-visible,
  .delay-step-val:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: -2px;
  }

  .delay-step-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .delay-step-val {
    min-width: 70px;
    height: 100%;
    padding: 0 7px;
    border: none;
    border-left: 1px solid var(--border-subtle);
    border-right: 1px solid var(--border-subtle);
    background: transparent;
    text-align: center;
    font-family: var(--font-sans);
    font-size: var(--text-sm);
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
    min-width: 70px;
    height: 100%;
    padding: 0 5px;
    border-left: 1px solid var(--border-subtle);
    border-right: 1px solid var(--border-subtle);
    background: var(--surface-inset);
  }

  .delay-input-box:focus-within {
    box-shadow: inset 0 0 0 1.5px var(--color-accent);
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
    font-size: var(--text-2xs);
    line-height: 1;
    user-select: none;
  }

  .delay-popover {
    position: fixed;
    z-index: 135;
    width: 204px;
    padding: 8px 10px 7px;
    border: 1px solid var(--border-float);
    border-radius: var(--radius-sm);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
    opacity: 1;
    transform: scale(1);
    transition:
      transform 150ms var(--ease-out-expo),
      opacity 130ms var(--ease-out-expo);
  }

  .delay-popover-up {
    transform-origin: bottom right;
  }

  .delay-popover-down {
    transform-origin: top right;
  }

  @starting-style {
    .delay-popover {
      opacity: 0;
      transform: scale(0.96);
    }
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
    min-height: 24px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-xs);
    background: var(--surface-control);
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: var(--text-2xs);
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple),
      transform var(--dur-instant) var(--ease-out-expo);
  }

  .delay-reset-btn:hover:not(:disabled) {
    background: var(--surface-control-hover);
    color: var(--text-primary);
  }

  .delay-reset-btn:active:not(:disabled) {
    transform: scale(0.97);
  }

  .delay-reset-btn:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: 1px;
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
    font-size: var(--text-2xs);
    color: var(--text-tertiary);
  }
</style>
