<script lang="ts">
  /**
   * 自定义主题自适应下拉选择器（彻底替换原生 <select>，解决 WebView2 深/浅色白字白底问题）。
   * - 使用高不透明 var(--surface-float) 浮层，严禁叠加 backdrop-filter（遵守单层玻璃原则）
   * - 自动检测视口上下空间并在空间不足时向上翻转与钳位 max-height，避免窗口内溢出截断
   * - 支持键盘上下方向键、Enter 与 Escape 完整无障碍交互
   */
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

  const listboxId = $props.id();
  let open = $state(false);
  let openUp = $state(false);
  let maxHeightPx = $state(200);
  let menuLeftPx = $state(0);
  let menuWidthPx = $state(180);
  let menuTopPx = $state<number | null>(null);
  let menuBottomPx = $state<number | null>(null);
  let focusedIdx = $state(-1);
  let wrapEl: HTMLDivElement | undefined = $state();
  let triggerEl: HTMLButtonElement | undefined = $state();
  let menuEl: HTMLDivElement | undefined = $state();

  const VIEWPORT_MARGIN = 12;
  const TRIGGER_GAP = 5;
  const MAX_MENU_HEIGHT = 240;
  const MIN_USABLE_HEIGHT = 44;

  const selectedOption = $derived(options.find((o) => o.value === value) ?? null);
  const triggerFullTitle = $derived(
    selectedOption
      ? selectedOption.sublabel
        ? `${selectedOption.label} · ${selectedOption.sublabel}`
        : selectedOption.label
      : placeholder,
  );

  function computePosition(): boolean {
    if (!triggerEl) return false;
    const rect = triggerEl.getBoundingClientRect();
    // 触发器已滚出可视区域时通知外层自动关闭菜单
    if (rect.width <= 0 || rect.bottom <= 0 || rect.top >= window.innerHeight) {
      return false;
    }

    const availWidth = Math.max(120, window.innerWidth - VIEWPORT_MARGIN * 2);
    const width = Math.min(rect.width, availWidth);
    const left = Math.max(
      VIEWPORT_MARGIN,
      Math.min(rect.left, window.innerWidth - VIEWPORT_MARGIN - width),
    );
    menuWidthPx = Math.round(width);
    menuLeftPx = Math.round(left);

    const spaceBelow = Math.max(0, window.innerHeight - rect.bottom - TRIGGER_GAP - VIEWPORT_MARGIN);
    const spaceAbove = Math.max(0, rect.top - TRIGGER_GAP - VIEWPORT_MARGIN);
    if (Math.max(spaceBelow, spaceAbove) < MIN_USABLE_HEIGHT) {
      return false;
    }
    const desired = Math.min(Math.max(options.length, 1) * 34 + 10, MAX_MENU_HEIGHT);

    // 严格保留 12px 视口呼吸边距防止底部裁切，空间极窄时不展开成不可读缝隙
    if (spaceBelow >= desired || spaceBelow >= spaceAbove) {
      openUp = false;
      menuTopPx = Math.round(rect.bottom + TRIGGER_GAP);
      menuBottomPx = null;
      maxHeightPx = Math.floor(Math.min(MAX_MENU_HEIGHT, spaceBelow));
    } else {
      openUp = true;
      menuTopPx = null;
      menuBottomPx = Math.round(window.innerHeight - rect.top + TRIGGER_GAP);
      maxHeightPx = Math.floor(Math.min(MAX_MENU_HEIGHT, spaceAbove));
    }
    return true;
  }

  function toggleMenu() {
    if (disabled) return;
    if (open) {
      open = false;
      return;
    }
    if (!computePosition()) return;
    const idx = options.findIndex((o) => o.value === value && !o.disabled);
    focusedIdx = idx >= 0 ? idx : options.findIndex((o) => !o.disabled);
    open = true;
  }

  // 使用未受 transform 缩放影响的布局坐标移动菜单内部滚动位置，避免缩放动画期误判与祖先滚动。
  $effect(() => {
    if (!menuEl || !open || focusedIdx < 0 || maxHeightPx <= 0) return;
    const item = menuEl.children[focusedIdx] as HTMLElement | undefined;
    if (!item) return;
    const itemTop = item.offsetTop;
    const itemBottom = itemTop + item.offsetHeight;
    const viewTop = menuEl.scrollTop;
    const viewBottom = viewTop + menuEl.clientHeight;
    if (itemTop < viewTop) {
      menuEl.scrollTop = Math.max(0, itemTop - 4);
    } else if (itemBottom > viewBottom) {
      menuEl.scrollTop = itemBottom - menuEl.clientHeight + 4;
    }
  });

  function pick(opt: SelectOption) {
    if (opt.disabled) return;
    open = false;
    triggerEl?.focus({ preventScroll: true });
    onSelect(opt.value);
  }

  function onTriggerKeyDown(e: KeyboardEvent) {
    if (disabled) return;
    if (e.key === "Tab") {
      open = false;
      return;
    }
    if (e.key === "Escape" && open) {
      e.preventDefault();
      e.stopPropagation();
      open = false;
      return;
    }
    const jump = e.key === "Home" || e.key === "End";
    if (jump || e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) {
        toggleMenu();
        if (!jump || !open) return;
      }
      const step = e.key === "ArrowDown" || e.key === "Home" ? 1 : -1;
      const start = jump ? (step > 0 ? -1 : options.length) : focusedIdx;
      for (let i = 1; i <= options.length; i++) {
        const cand = (start + step * i + options.length) % options.length;
        if (!options[cand].disabled) {
          focusedIdx = cand;
          break;
        }
      }
    } else if ((e.key === "Enter" || e.key === " ") && open) {
      e.preventDefault();
      const target = options[focusedIdx];
      if (target) pick(target);
    } else if (open && e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const char = e.key.toLowerCase();
      for (let i = 1; i <= options.length; i++) {
        const cand = (Math.max(focusedIdx, 0) + i) % options.length;
        if (!options[cand].disabled && options[cand].label.trim().toLowerCase().startsWith(char)) {
          focusedIdx = cand;
          break;
        }
      }
    }
  }

  $effect(() => {
    if (!open) return;
    // 捕获阶段监听外部点击，避免被 MeterSlider 等内部 stopPropagation 拦截导致菜单不关闭
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (wrapEl && target && !wrapEl.contains(target)) {
        open = false;
      }
    };
    const onWindowEscape = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        open = false;
        triggerEl?.focus({ preventScroll: true });
      }
    };
    const onResize = () => {
      if (!computePosition()) open = false;
    };
    // 捕获阶段监听所有祖先滚动容器（如 ScrollFadeArea），菜单自身内部滚动忽略
    const onScroll = (e: Event) => {
      const target = e.target as Node | null;
      if (menuEl && target && menuEl.contains(target)) return;
      if (!computePosition()) open = false;
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onWindowEscape, true);
    window.addEventListener("resize", onResize);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onWindowEscape, true);
      window.removeEventListener("resize", onResize);
      window.removeEventListener("scroll", onScroll, true);
    };
  });
</script>

<div bind:this={wrapEl} class="sel-wrap" data-testid={testId}>
  <button
    bind:this={triggerEl}
    type="button"
    class="sel-trigger"
    {disabled}
    role="combobox"
    aria-controls={open ? listboxId : undefined}
    aria-activedescendant={open && options[focusedIdx] ? `${listboxId}-${focusedIdx}` : undefined}
    aria-label={ariaLabel}
    aria-haspopup="listbox"
    aria-expanded={open}
    title={triggerFullTitle}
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
    <span class="sel-chevron shrink-0" class:is-open={open} style:color="var(--text-tertiary)">
      <UiIcon name="chevron-down" size={12} />
    </span>
  </button>

  {#if open}
    <div
      bind:this={menuEl}
      id={listboxId}
      class="sel-menu {openUp ? 'sel-menu-up' : 'sel-menu-down'}"
      style:left={`${menuLeftPx}px`}
      style:width={`${menuWidthPx}px`}
      style:top={menuTopPx !== null ? `${menuTopPx}px` : undefined}
      style:bottom={menuBottomPx !== null ? `${menuBottomPx}px` : undefined}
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
            id={`${listboxId}-${i}`}
            tabindex="-1"
            class:sel-item-active={opt.value === value}
            class:sel-item-focused={i === focusedIdx}
            disabled={opt.disabled}
            role="option"
            aria-selected={opt.value === value}
            title={opt.sublabel ? `${opt.label} · ${opt.sublabel}` : opt.label}
            data-testid={testId ? `${testId}-opt-${i}` : undefined}
            onmousedown={(e) => e.preventDefault()}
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
