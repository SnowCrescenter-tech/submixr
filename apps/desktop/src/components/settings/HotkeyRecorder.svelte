<script module lang="ts">
  import { api } from "../../lib/api";

  // 跨实例引用计数，彻底消除从录制器 A 直接点击录制器 B 时的全局热键挂起竞态
  let hotkeySuspendCount = 0;

  function acquireHotkeySuspend(): void {
    hotkeySuspendCount += 1;
    if (hotkeySuspendCount === 1) {
      void api.setHotkeysSuspended(true).catch(() => {});
    }
  }

  function releaseHotkeySuspend(): void {
    if (hotkeySuspendCount <= 0) return;
    hotkeySuspendCount -= 1;
    if (hotkeySuspendCount === 0) {
      void api.setHotkeysSuspended(false).catch(() => {});
    }
  }
</script>

<script lang="ts">
  import { platform } from "../../lib/platform";
  /**
   * 行内全局快捷键录制器：点击进入录制态并临时暂停系统级热键捕获，按下组合键即完成绑定。
   * 兼容后端 `hotkeys.rs` 支持的修饰键（Ctrl / Alt / Shift）与主键集合（字母、数字、F1-F24、Pause、小键盘及常用符号键）。
   */
  import { onDestroy } from "svelte";
  import UiIcon from "../icons/UiIcon.svelte";

  interface Props {
    value: string;
    disabled?: boolean;
    ariaLabel: string;
    testId?: string;
    presets?: string[];
    onChange: (nextValue: string) => void;
  }

  let {
    value,
    disabled = false,
    ariaLabel,
    testId = "hotkey-recorder",
    presets = [],
    onChange,
  }: Props = $props();

  const idPrefix = $props.id();
  let recording = $state(false);
  let heldMods = $state<string[]>([]);
  let hint = $state<string | null>(null);
  let rootEl: HTMLDivElement | undefined = $state();
  let triggerEl: HTMLButtonElement | undefined = $state();
  // 记录当前实例是否已向模块引用计数申请挂起热键，确保任何退出路径（含销毁）都成对释放
  let suspendedBySelf = false;

  const MODIFIER_CODES = new Set([
    "ControlLeft",
    "ControlRight",
    "AltLeft",
    "AltRight",
    "ShiftLeft",
    "ShiftRight",
    "MetaLeft",
    "MetaRight",
  ]);

  const EXTENDED_CODE_MAP: Record<string, string> = {
    Pause: "Pause",
    Insert: "Insert",
    Delete: "Delete",
    Home: "Home",
    End: "End",
    PageUp: "PageUp",
    PageDown: "PageDown",
    ScrollLock: "ScrollLock",
    PrintScreen: "PrintScreen",
    Space: "Space",
    ArrowUp: "Up",
    ArrowDown: "Down",
    ArrowLeft: "Left",
    ArrowRight: "Right",
    NumpadMultiply: "NumpadMultiply",
    NumpadAdd: "NumpadAdd",
    NumpadSubtract: "NumpadSubtract",
    NumpadDecimal: "NumpadDecimal",
    NumpadDivide: "NumpadDivide",
    Minus: "Minus",
    Equal: "Equal",
    BracketLeft: "BracketLeft",
    BracketRight: "BracketRight",
    Semicolon: "Semicolon",
    Quote: "Quote",
    Comma: "Comma",
    Period: "Period",
    Slash: "Slash",
    Backquote: "Backquote",
    Backslash: "Backslash",
  };

  const KEYCAP_DISPLAY_MAP: Record<string, string> = {
    MINUS: "-",
    EQUAL: "=",
    EQUALS: "=",
    BRACKETLEFT: "[",
    BRACKETRIGHT: "]",
    SEMICOLON: ";",
    QUOTE: "'",
    COMMA: ",",
    PERIOD: ".",
    SLASH: "/",
    BACKQUOTE: "`",
    BACKSLASH: "\\",
    PAGEUP: "PgUp",
    PAGEDOWN: "PgDn",
    INSERT: "Ins",
    DELETE: "Del",
    PRINTSCREEN: "PrtSc",
    SCROLLLOCK: "ScrLk",
    NUMPADADD: "Num +",
    NUMPADSUBTRACT: "Num -",
    NUMPADMULTIPLY: "Num *",
    NUMPADDIVIDE: "Num /",
    NUMPADDECIMAL: "Num .",
    ARROWUP: "Up",
    ARROWDOWN: "Down",
    ARROWLEFT: "Left",
    ARROWRIGHT: "Right",
  };

  const valueTokens = $derived.by(() => {
    const raw = value.trim();
    if (!raw) return [];
    return raw
      .split("+")
      .map((part) => part.trim())
      .filter(Boolean)
      .map(formatKeycapLabel);
  });

  function formatKeycapLabel(token: string): string {
    const up = token.toUpperCase();
    if (up === "CTRL" || up === "CONTROL") return "Ctrl";
    if (up === "ALT") return "Alt";
    if (up === "SHIFT") return "Shift";
    if (KEYCAP_DISPLAY_MAP[up]) return KEYCAP_DISPLAY_MAP[up];
    const numpadMatch = /^NUMPAD([0-9])$/.exec(up);
    if (numpadMatch) return `Num ${numpadMatch[1]}`;
    return token;
  }

  function mapEventCodeToToken(code: string): string | null {
    const letter = /^Key([A-Z])$/.exec(code);
    if (letter) return letter[1];

    const digit = /^Digit([0-9])$/.exec(code);
    if (digit) return digit[1];

    const fnKey = /^F([1-9]|1[0-9]|2[0-4])$/.exec(code);
    if (fnKey) return `F${fnKey[1]}`;

    const numpadDigit = /^Numpad([0-9])$/.exec(code);
    if (numpadDigit) return `Numpad${numpadDigit[1]}`;

    return EXTENDED_CODE_MAP[code] ?? null;
  }

  function isStandaloneKey(token: string): boolean {
    return /^F([1-9]|1[0-9]|2[0-4])$/.test(token) || token === "Pause";
  }

  function collectModifiers(e: KeyboardEvent): string[] {
    const mods: string[] = [];
    if (e.ctrlKey) mods.push("Ctrl");
    if (e.altKey) mods.push("Alt");
    if (e.shiftKey) mods.push("Shift");
    return mods;
  }

  function suspendGlobalHotkeys() {
    if (suspendedBySelf) return;
    suspendedBySelf = true;
    acquireHotkeySuspend();
  }

  function resumeGlobalHotkeys() {
    if (!suspendedBySelf) return;
    suspendedBySelf = false;
    releaseHotkeySuspend();
  }

  function startRecording() {
    if (disabled) return;
    recording = true;
    heldMods = [];
    hint = null;
    suspendGlobalHotkeys();
    triggerEl?.focus();
  }

  function stopRecording() {
    recording = false;
    heldMods = [];
    hint = null;
    resumeGlobalHotkeys();
  }

  function toggleRecording() {
    if (disabled) return;
    if (recording) {
      stopRecording();
    } else {
      startRecording();
    }
  }

  function commitValue(nextValue: string) {
    stopRecording();
    if (nextValue !== value) {
      onChange(nextValue);
    }
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (!recording) return;

    // 放行单独 Tab / Shift+Tab，使纯键盘用户能移入“取消”与“常用预设”按钮
    if (e.code === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey) {
      return;
    }

    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return;

    if (e.code === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      stopRecording();
      return;
    }

    if (e.metaKey) {
      hint = `暂不支持 ${platform.metaKey} 键，请使用 Ctrl / Alt / Shift 组合`;
      heldMods = collectModifiers(e);
      return;
    }

    const mods = collectModifiers(e);
    if (MODIFIER_CODES.has(e.code)) {
      heldMods = mods;
      hint = null;
      return;
    }

    const token = mapEventCodeToToken(e.code);
    if (!token) {
      hint = "不支持该按键，请改用字母、数字、功能键或常用符号键";
      return;
    }

    if (mods.length === 0 && !isStandaloneKey(token)) {
      hint = "非功能键需搭配 Ctrl / Alt / Shift 组合使用";
      return;
    }

    const combo = [...mods, token].join("+");
    commitValue(combo);
  }

  function handleKeyUp(e: KeyboardEvent) {
    if (!recording) return;
    heldMods = collectModifiers(e);
  }

  function handleRootFocusOut(e: FocusEvent) {
    if (!recording) return;
    const next = e.relatedTarget as Node | null;
    if (next && rootEl?.contains(next)) return;
    stopRecording();
  }

  function handleClear(e: MouseEvent) {
    e.stopPropagation();
    if (disabled) return;
    commitValue("");
  }

  onDestroy(() => {
    resumeGlobalHotkeys();
  });
</script>

<svelte:window
  onblur={() => {
    if (recording) stopRecording();
  }}
/>

<div
  bind:this={rootEl}
  class="flex flex-col items-end gap-1.5"
  data-testid={testId}
  onfocusout={handleRootFocusOut}
>
  <div class="flex items-center gap-1.5">
    <button
      bind:this={triggerEl}
      type="button"
      class="hotkey-box {recording ? 'hotkey-box-recording' : ''}"
      {disabled}
      aria-label={ariaLabel}
      aria-pressed={recording}
      aria-describedby={recording && hint ? `${idPrefix}-hint` : undefined}
      data-testid="{testId}-trigger"
      onclick={toggleRecording}
      onkeydown={handleKeyDown}
      onkeyup={handleKeyUp}
    >
      {#if recording}
        <span class="hotkey-dot" aria-hidden="true"></span>
        {#if heldMods.length > 0}
          <span class="flex items-center gap-1">
            {#each heldMods as mod (mod)}
              <kbd class="hotkey-cap hotkey-cap-live">{mod}</kbd>
            {/each}
            <span class="text-[length:var(--text-2xs)]" style:color="var(--color-accent-text)">+ …</span>
          </span>
        {:else}
          <span class="truncate text-[length:var(--text-2xs)] font-medium" style:color="var(--color-accent-text)">
            请按下组合键，Esc 取消
          </span>
        {/if}
      {:else if valueTokens.length > 0}
        <span class="flex items-center gap-1">
          {#each valueTokens as cap, idx (`${cap}-${idx}`)}
            {#if idx > 0}
              <span class="text-[length:var(--text-2xs)]" style:color="var(--text-quaternary)">+</span>
            {/if}
            <kbd class="hotkey-cap">{cap}</kbd>
          {/each}
        </span>
      {:else}
        <span class="flex items-center gap-1.5 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
          <UiIcon name="keyboard" size={13} />
          <span>未设置，点击录制</span>
        </span>
      {/if}
    </button>

    {#if recording}
      <button
        type="button"
        class="btn btn-ghost btn-sm shrink-0"
        data-testid="{testId}-cancel"
        onclick={stopRecording}
      >
        取消
      </button>
    {:else if value.trim().length > 0}
      <button
        type="button"
        class="btn btn-ghost btn-icon shrink-0"
        {disabled}
        title="清除快捷键"
        aria-label="清除{ariaLabel}"
        data-testid="{testId}-clear"
        onclick={handleClear}
      >
        <UiIcon name="close" size={12} />
      </button>
    {/if}
  </div>

  {#if recording && hint}
    <span
      id="{idPrefix}-hint"
      role="status"
      aria-live="polite"
      class="text-[length:var(--text-2xs)]"
      style:color="var(--color-warning-text)"
    >
      {hint}
    </span>
  {/if}

  {#if recording && presets.length > 0}
    <div class="flex flex-wrap items-center justify-end gap-1" data-testid="{testId}-presets">
      <span class="text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">常用预设：</span>
      {#each presets as preset (preset)}
        <button
          type="button"
          class="hotkey-preset-btn"
          onclick={() => commitValue(preset)}
        >
          {preset}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .hotkey-box {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 186px;
    max-width: 248px;
    min-height: var(--ctrl-h-md);
    padding: 0 11px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--surface-control);
    box-shadow: var(--shadow-control);
    color: var(--text-primary);
    font-family: var(--font-sans);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-apple),
      border-color var(--dur-fast) var(--ease-apple),
      transform var(--dur-instant) var(--ease-out-expo);
  }

  .hotkey-box:hover:not(:disabled) {
    background: var(--surface-control-hover);
    border-color: var(--border-default);
  }

  .hotkey-box:active:not(:disabled) {
    transform: scale(0.985);
  }

  .hotkey-box:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: 2px;
  }

  .hotkey-box:disabled {
    opacity: 0.48;
    cursor: not-allowed;
  }

  .hotkey-box-recording,
  .hotkey-box-recording:hover:not(:disabled) {
    border-color: var(--color-accent);
    background: var(--color-accent-softer);
    box-shadow: var(--focus-ring-soft);
  }

  .hotkey-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--color-accent);
    flex-shrink: 0;
    animation: hotkey-pulse 1.2s ease-in-out infinite;
  }

  @keyframes hotkey-pulse {
    0%, 100% {
      opacity: 1;
      transform: scale(1);
    }
    50% {
      opacity: 0.4;
      transform: scale(0.82);
    }
  }

  .hotkey-cap {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 20px;
    height: 20px;
    padding: 0 6px;
    border: 1px solid var(--border-default);
    border-radius: 5px;
    background: var(--surface-card);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1;
  }

  .hotkey-cap-live {
    border-color: var(--selected-border);
    background: var(--selected-surface);
    color: var(--color-accent-text);
  }

  .hotkey-preset-btn {
    display: inline-flex;
    align-items: center;
    min-height: 24px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-xs);
    background: var(--surface-control);
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      border-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple),
      transform var(--dur-instant) var(--ease-out-expo);
  }

  .hotkey-preset-btn:hover {
    background: var(--surface-control-hover);
    border-color: var(--border-default);
    color: var(--text-primary);
  }

  .hotkey-preset-btn:active {
    transform: scale(0.97);
  }

  .hotkey-preset-btn:focus-visible {
    outline: 2px solid var(--color-accent);
    outline-offset: 1px;
  }

  @media (prefers-reduced-motion: reduce) {
    .hotkey-dot {
      animation: none;
    }
  }
</style>
