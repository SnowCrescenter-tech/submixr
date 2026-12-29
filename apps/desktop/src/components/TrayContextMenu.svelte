<script lang="ts">
  import { platform } from "../lib/platform";
  /** 常驻菜单按可用能力呈现入口，并支持键盘导航。 */
  import { onMount, tick } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type { AppSettings, BluetoothSinkStatus } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import { onVisibilityChange, visible } from "../lib/ticker";
  import { subscribeBrandIcon, type BrandIconVariant } from "../lib/theme";
  import BrandMark from "./icons/BrandMark.svelte";
  import UiIcon from "./icons/UiIcon.svelte";
  import type { UiIconName } from "./icons/UiIcon.svelte";

  type MenuActionId = "show" | "apps" | "devices" | "bluetooth" | "settings" | "hide" | "quit";

  interface MenuItemDef {
    id: MenuActionId;
    label: string;
    icon: UiIconName;
    danger?: boolean;
    dotTone?: "success" | "accent";
    statusText?: string;
    group: "main" | "system";
  }

  let brandIcon = $state<BrandIconVariant>("dark");
  let version = $state("");
  let settings = $state<AppSettings | null>(null);
  let btStatus = $state<BluetoothSinkStatus | null>(null);
  let focusedIndex = $state(-1);
  let menuContainerEl: HTMLDivElement | undefined = $state();
  let menuItemEls: Array<HTMLButtonElement | undefined> = $state([]);

  $effect(() => {
    return subscribeBrandIcon((v) => {
      brandIcon = v;
    });
  });

  const mainItems = $derived.by<MenuItemDef[]>(() => {
    const items: MenuItemDef[] = [
      { id: "show", label: "显示音量面板", icon: "volume-on", group: "main" },
      { id: "apps", label: "多媒体控制", icon: "sliders", group: "main" },
    ];
    if (settings?.experimental_audio_devices) {
      items.push({ id: "devices", label: "设备管理", icon: "speaker-wave", group: "main" });
    }
    if (platform.bluetoothSink && settings?.experimental_bt_sink) {
      items.push({
        id: "bluetooth",
        label: "蓝牙接收",
        icon: "bluetooth",
        dotTone:
          btStatus?.overall_state === "streaming"
            ? "success"
            : btStatus?.active
              ? "accent"
              : undefined,
        statusText:
          btStatus?.overall_state === "streaming"
            ? "播放中"
            : btStatus?.active
              ? "待命"
              : undefined,
        group: "main",
      });
    }
    items.push({ id: "settings", label: "设置", icon: "settings", group: "main" });
    return items;
  });

  const systemItems: MenuItemDef[] = [
    { id: "hide", label: "隐藏全部窗口", icon: "eye-off", group: "system" },
    { id: "quit", label: "退出 Submixr", icon: "power", danger: true, group: "system" },
  ];

  const allItems = $derived<MenuItemDef[]>([...mainItems, ...systemItems]);

  async function refreshState() {
    try {
      const [ver, cfg, bt] = await Promise.all([
        api.getAppVersion().catch(() => version),
        api.getAppSettings().catch(() => null),
        platform.bluetoothSink ? api.getBtSinkStatus().catch(() => null) : null,
      ]);
      if (ver) version = ver;
      if (cfg) settings = cfg;
      if (bt) btStatus = bt;
    } catch {
      /* ignore */
    }
  }

  function syncHeight() {
    if (BROWSER_MOCK || !menuContainerEl) return;
    // 取 scrollHeight 与实测高度较大值并加 2px 外壳边框余量，避免内容被初始窗口高度截断
    const measured = Math.max(
      menuContainerEl.scrollHeight,
      Math.ceil(menuContainerEl.getBoundingClientRect().height),
    );
    const h = measured + 2;
    if (h >= 120) {
      void api.setTrayMenuHeight(h).catch(() => {});
    }
  }

  function trigger(action: MenuActionId) {
    focusedIndex = -1;
    void api.trayMenuAction(action).catch(() => {});
  }

  function focusItem(idx: number) {
    if (allItems.length === 0) return;
    const clamped = ((idx % allItems.length) + allItems.length) % allItems.length;
    focusedIndex = clamped;
    menuItemEls[clamped]?.focus({ preventScroll: true });
  }

  function scheduleSyncHeight() {
    void tick().then(() => syncHeight());
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      void api.hideTrayMenu().catch(() => {});
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      focusItem(focusedIndex < 0 ? 0 : focusedIndex + 1);
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      focusItem(focusedIndex <= 0 ? allItems.length - 1 : focusedIndex - 1);
      return;
    }
    if (e.key === "Home") {
      e.preventDefault();
      focusItem(0);
      return;
    }
    if (e.key === "End") {
      e.preventDefault();
      focusItem(allItems.length - 1);
      return;
    }
    if ((e.key === "Enter" || e.key === " ") && focusedIndex >= 0 && focusedIndex < allItems.length) {
      // 仅当焦点不在其他按钮上或当前焦点即对应菜单项时触发，防止键盘与鼠标焦点错配
      const activeEl = document.activeElement;
      if (!activeEl || activeEl === document.body || activeEl === menuItemEls[focusedIndex]) {
        e.preventDefault();
        trigger(allItems[focusedIndex].id);
      }
    }
  }

  onMount(() => {
    if (visible() || BROWSER_MOCK) {
      void refreshState();
    }

    const ro = new ResizeObserver(() => {
      if (!visible() && !BROWSER_MOCK) return;
      syncHeight();
    });
    if (menuContainerEl) ro.observe(menuContainerEl);
    if (visible() || BROWSER_MOCK) {
      scheduleSyncHeight();
    }

    const offEvents = subscribeTauriEvents([
      [
        "tray-menu-opened",
        () => {
          focusedIndex = -1;
          void refreshState().then(scheduleSyncHeight);
        },
      ],
      [
        "settings-updated",
        () => {
          if (!visible()) return;
          void api
            .getAppSettings()
            .then((s) => {
              settings = s;
              scheduleSyncHeight();
            })
            .catch(() => {});
        },
      ],
      [
        "bt-sink-updated",
        (payload) => {
          if (!visible()) return;
          if (payload && typeof payload === "object" && "adapter" in payload) {
            btStatus = payload as BluetoothSinkStatus;
          }
        },
      ],
    ]);

    const offVis = onVisibilityChange((v) => {
      if (v) {
        void refreshState().then(scheduleSyncHeight);
      }
    });

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      offVis();
      ro.disconnect();
      offEvents();
      window.removeEventListener("keydown", handleKeyDown);
    };
  });
</script>

<div
  bind:this={menuContainerEl}
  class="tray-menu-root flex max-h-screen w-full flex-col gap-1 overflow-y-auto p-1.5 select-none"
  data-testid="tray-context-menu"
>
  <!-- 顶部扁平品牌标题栏置于 role="menu" 外，保证菜单 ARIA 树纯净 -->
  <header class="flex shrink-0 items-center justify-between gap-2 px-2.5 py-2">
    <div class="flex min-w-0 items-center gap-2">
      <BrandMark variant={brandIcon} size={18} />
      <span
        class="truncate text-[length:var(--text-sm)] font-semibold tracking-tight"
        style:color="var(--text-primary)"
      >
        Submixr
      </span>
    </div>
    {#if version}
      <span class="tnum shrink-0 text-[length:var(--text-2xs)] font-medium" style:color="var(--text-tertiary)">
        v{version}
      </span>
    {/if}
  </header>

  <hr class="tray-menu-sep" aria-hidden="true" />

  <div class="flex flex-col gap-0.5" role="menu" aria-label={`Submixr ${platform.panel}菜单`}>
    <!-- 主导航菜单组 -->
    {#each mainItems as item, idx (item.id)}
      <button
        bind:this={menuItemEls[idx]}
        type="button"
        role="menuitem"
        tabindex={focusedIndex === idx || (focusedIndex < 0 && idx === 0) ? 0 : -1}
        class="tray-menu-item"
        class:tray-menu-item-focused={focusedIndex === idx}
        data-testid="tray-item-{item.id}"
        onfocus={() => (focusedIndex = idx)}
        onmouseenter={() => (focusedIndex = idx)}
        onclick={() => trigger(item.id)}
      >
        <span class="tray-menu-icon">
          <UiIcon name={item.icon} size={14} />
        </span>
        <span class="min-w-0 flex-1 truncate text-left">{item.label}</span>
        {#if item.dotTone === "success"}
          <span class="flex shrink-0 items-center gap-1 text-[length:var(--text-2xs)] font-medium" style:color="var(--color-success-text)">
            <span class="h-1.5 w-1.5 rounded-full" style:background="var(--color-success)"></span>
            {#if item.statusText}<span>{item.statusText}</span>{/if}
          </span>
        {:else if item.dotTone === "accent"}
          <span class="flex shrink-0 items-center gap-1 text-[length:var(--text-2xs)] font-medium" style:color="var(--color-accent-text)">
            <span class="h-1.5 w-1.5 rounded-full" style:background="var(--color-accent)"></span>
            {#if item.statusText}<span>{item.statusText}</span>{/if}
          </span>
        {/if}
      </button>
    {/each}

    <hr class="tray-menu-sep" aria-hidden="true" />

    <!-- 系统与退出菜单组 -->
    {#each systemItems as item, offset (item.id)}
      {@const idx = mainItems.length + offset}
      <button
        bind:this={menuItemEls[idx]}
        type="button"
        role="menuitem"
        tabindex={focusedIndex === idx ? 0 : -1}
        class="tray-menu-item"
        class:tray-menu-item-danger={item.danger}
        class:tray-menu-item-focused={focusedIndex === idx}
        data-testid="tray-item-{item.id}"
        onfocus={() => (focusedIndex = idx)}
        onmouseenter={() => (focusedIndex = idx)}
        onclick={() => trigger(item.id)}
      >
        <span class="tray-menu-icon">
          <UiIcon name={item.icon} size={14} />
        </span>
        <span class="min-w-0 flex-1 truncate text-left">{item.label}</span>
      </button>
    {/each}
  </div>
</div>

<style>
  .tray-menu-root {
    background: var(--surface-card);
    height: fit-content;
    box-sizing: border-box;
  }

  .tray-menu-item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 31px;
    padding: 0 10px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-primary);
    font-family: var(--font-sans);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition: transform var(--dur-instant) var(--ease-out-expo);
  }

  /* 键盘与高频菜单选焦零延迟瞬切，避免 90ms 颜色拖尾 */
  .tray-menu-item:hover,
  .tray-menu-item-focused {
    background: var(--surface-menu-hover);
    border: none;
    box-shadow: none;
    color: var(--text-primary);
  }

  .tray-menu-item:active {
    transform: scale(0.985);
  }

  .tray-menu-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .tray-menu-item:hover .tray-menu-icon,
  .tray-menu-item-focused .tray-menu-icon {
    color: var(--color-accent-text);
  }

  .tray-menu-item-danger {
    color: var(--color-danger-text);
  }

  .tray-menu-item-danger .tray-menu-icon {
    color: var(--color-danger-text);
  }

  .tray-menu-item-danger:hover,
  .tray-menu-item-danger.tray-menu-item-focused {
    background: var(--color-danger-soft);
    border: none;
    box-shadow: none;
    color: var(--color-danger-text);
  }

  .tray-menu-item-danger:hover .tray-menu-icon,
  .tray-menu-item-danger.tray-menu-item-focused .tray-menu-icon {
    color: var(--color-danger-text);
  }

  .tray-menu-sep {
    height: 1px;
    margin: 3px 6px;
    border: 0;
    background: var(--border-subtle);
  }

  /* 两组共用键盘导航容器，补回原来两组之间各 2px 的留白。 */
  [role="menu"] > .tray-menu-sep {
    margin-block: 5px;
  }
</style>
