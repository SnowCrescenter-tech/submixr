<script lang="ts">
  /**
   * 自定义主题自适应下拉选择器（彻底替换原生 <select>，解决 WebView2 深/浅色白字白底问题）。
   * - 使用高不透明 var(--surface-float) 浮层，严禁叠加 backdrop-filter（遵守单层玻璃原则）
   * - 自动检测视口上下空间并在空间不足时向上翻转与钳位 max-height，避免窗口内溢出截断
   * - 支持键盘上下方向键、Enter 与 Escape 完整无障碍交互
   */
  import { tick } from "svelte";
  import DeviceIcon from "./icons/DeviceIcon.svelte";
  import type { DeviceKind } from "./icons/deviceKind";
  import UiIcon from "./icons/UiIcon.svelte";

  export interface SelectOption {
    value: string;
    label: string;
    sublabel?: string;
    iconKind?: DeviceKind;
    badge?: string;
    disabled?: boolean;
  }

  interface Props {
    options: SelectOption[];
    value: string | null;
    placeholder?: string;
    disabled?: boolean;
    ariaLabel: string;
    testId?: string;
    onSelect: (value: string) => void;
  }

  let {
    options,
    value,
    placeholder = "请选择设备",
    disabled = false,
    ariaLabel,
    testId,
    onSelect,
  }: Props = $props();

  let open = $state(false);
  let openUp = $state(false);
  let maxHeightPx = $state(200);
  let focusedIdx = $state(-1);
  let wrapEl: HTMLDivElement | undefined = $state();
  let triggerEl: HTMLButtonElement | undefined = $state();

  const selectedOption = $derived(options.find((o) => o.value === value) ?? null);

  function computeDirection() {
    if (!triggerEl) return;
    const rect = triggerEl.getBoundingClientRect();
    const spaceBelow = window.innerHeight - rect.bottom - 10;
    const spaceAbove = rect.top - 10;
    const desired = Math.min(options.length * 36 + 12, 220);
    if (spaceBelow >= desired || spaceBelow >= spaceAbove) {
      openUp = false;
      maxHeightPx = Math.max(96, Math.min(240, spaceBelow));
    } else {
      openUp = true;
      maxHeightPx = Math.max(96, Math.min(240, spaceAbove));
    }
  }

  async function toggleMenu() {
    if (disabled) return;
    if (open) {
      open = false;
      return;
    }
    computeDirection();
    const idx = options.findIndex((o) => o.value === value && !o.disabled);
    focusedIdx = idx >= 0 ? idx : options.findIndex((o) => !o.disabled);
    open = true;
    await tick();
  }

  function pick(opt: SelectOption) {
    if (opt.disabled) return;
    open = false;
    onSelect(opt.value);
  }

  function onTriggerKeyDown(e: KeyboardEvent) {
    if (disabled) return;
    if (e.key === "Escape" && open) {
      e.preventDefault();
      open = false;
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) {
        void toggleMenu();
        return;
      }
      const step = e.key === "ArrowDown" ? 1 : -1;
      for (let i = 1; i <= options.length; i++) {
        const cand = (focusedIdx + step * i + options.length) % options.length;
        if (!options[cand]?.disabled) {
          focusedIdx = cand;
          break;
        }
      }
    } else if (e.key === "Enter" && open && focusedIdx >= 0) {
      e.preventDefault();
      const target = options[focusedIdx];
      if (target) pick(target);
    }
  }

  $effect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (wrapEl && target && !wrapEl.contains(target)) {
        open = false;
      }
    };
    const onWindowEscape = (e: KeyboardEvent) => {
      if (e.key === "Escape") open = false;
    };
    const onResize = () => computeDirection();
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onWindowEscape);
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onWindowEscape);
      window.removeEventListener("resize", onResize);
    };
  });
</script>

<div bind:this={wrapEl} class="sel-wrap" data-testid={testId}>
  <button
    bind:this={triggerEl}
    type="button"
    class="sel-trigger"
    {disabled}
    aria-label={ariaLabel}
    aria-haspopup="listbox"
    aria-expanded={open}
    data-testid={testId ? `${testId}-trigger` : undefined}
    onclick={toggleMenu}
    onkeydown={onTriggerKeyDown}
  >
    <span class="flex min-w-0 flex-1 items-center gap-2">
      {#if selectedOption?.iconKind}
        <DeviceIcon kind={selectedOption.iconKind} size={13} />
      {/if}
      <span class="truncate" style:color={selectedOption ? "var(--text-primary)" : "var(--text-tertiary)"}>
        {selectedOption ? selectedOption.label : placeholder}
      </span>
    </span>
    <span class="shrink-0" style:color="var(--text-tertiary)">
      <UiIcon name={open ? "chevron-up" : "chevron-down"} size={12} />
    </span>
  </button>

  {#if open}
    <div
      class="sel-menu {openUp ? 'sel-menu-up' : 'sel-menu-down'}"
      style:max-height={`${maxHeightPx}px`}
      role="listbox"
      aria-label={ariaLabel}
      data-testid={testId ? `${testId}-menu` : undefined}
    >
      {#if options.length === 0}
        <div class="px-2.5 py-2 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
          当前没有可用设备
        </div>
      {:else}
        {#each options as opt, i (opt.value)}
          <button
            type="button"
            class="sel-item"
            class:sel-item-active={opt.value === value}
            class:sel-item-focused={i === focusedIdx}
            disabled={opt.disabled}
            role="option"
            aria-selected={opt.value === value}
            data-testid={testId ? `${testId}-opt-${i}` : undefined}
            onclick={() => pick(opt)}
          >
            {#if opt.iconKind}
              <DeviceIcon kind={opt.iconKind} size={13} />
            {/if}
            <div class="min-w-0 flex-1">
              <div class="truncate">{opt.label}</div>
              {#if opt.sublabel}
                <div class="truncate text-[length:var(--text-2xs)]" style:color="var(--text-tertiary)">
                  {opt.sublabel}
                </div>
              {/if}
            </div>
            {#if opt.badge}
              <span class="chip chip-neutral">{opt.badge}</span>
            {/if}
            {#if opt.value === value}
              <UiIcon name="check" size={12} class="shrink-0" />
            {/if}
          </button>
        {/each}
      {/if}
    </div>
  {/if}
</div>
