<script lang="ts">
  /**
   * 美术级自定义系统托盘右键菜单（`?view=tray-menu`）。
   *
   * 彻底替代 Windows 旧式 Win32 右键菜单，完全融入 Submixr 奢石凹面微色阶与双色主题体系，
   * 支持纯 SVG 矢量图标、实验性入口动态同步、键盘导航与紧致高度自动贴合。
   */
  import { onMount } from "svelte";
  import { api, BROWSER_MOCK } from "../lib/api";
  import type { AppSettings, BluetoothSinkStatus } from "../lib/api";
  import { subscribeTauriEvents } from "../lib/tauri-events";
  import { onVisibilityChange, visible } from "../lib/ticker";
  import { subscribeBrandIcon, type BrandIconVariant } from "../lib/theme";
  import BrandIcon from "./icons/BrandIcon.svelte";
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
      items.push({ id: "devices", label: "音频设备管理", icon: "speaker-wave", group: "main" });
    }
    if (settings?.experimental_bt_sink) {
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
        api.getBtSinkStatus().catch(() => null),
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

  function handleKeyDown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      void api.hideTrayMenu().catch(() => {});
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      focusedIndex = (focusedIndex + 1) % allItems.length;
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      focusedIndex = focusedIndex <= 0 ? allItems.length - 1 : focusedIndex - 1;
      return;
    }
    if (e.key === "Enter" && focusedIndex >= 0 && focusedIndex < allItems.length) {
      e.preventDefault();
      trigger(allItems[focusedIndex].id);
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
      requestAnimationFrame(() => syncHeight());
    }

    const offEvents = subscribeTauriEvents([
      [
        "tray-menu-opened",
        () => {
          focusedIndex = -1;
          void refreshState().then(() => requestAnimationFrame(syncHeight));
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
              requestAnimationFrame(syncHeight);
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
        void refreshState().then(() => requestAnimationFrame(syncHeight));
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
  class="tray-menu-root flex w-full flex-col gap-1 p-1.5 select-none"
  role="menu"
  aria-label="Submixr 托盘菜单"
  data-testid="tray-context-menu"
>
  <!-- 顶部扁平品牌标题栏（去除突兀嵌套凹盒，版本号弱化为轻量文本） -->
  <div class="flex items-center justify-between gap-2 px-2 py-1.5">
    <div class="flex min-w-0 items-center gap-2">
      <BrandIcon variant={brandIcon} size={17} />
      <span
        class="truncate text-[length:var(--text-xs)] font-semibold tracking-tight"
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
  </div>

  <div class="tray-menu-sep" role="separator"></div>

  <!-- 主导航菜单组 -->
  <div class="flex flex-col gap-0.5">
    {#each mainItems as item, idx (item.id)}
      <button
        type="button"
        role="menuitem"
        class="tray-menu-item"
        class:tray-menu-item-focused={focusedIndex === idx}
        data-testid="tray-item-{item.id}"
        onmouseenter={() => (focusedIndex = idx)}
        onmouseleave={() => (focusedIndex = -1)}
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
  </div>

  <div class="tray-menu-sep" role="separator"></div>

  <!-- 系统与退出菜单组 -->
  <div class="flex flex-col gap-0.5">
    {#each systemItems as item, offset (item.id)}
      {@const idx = mainItems.length + offset}
      <button
        type="button"
        role="menuitem"
        class="tray-menu-item"
        class:tray-menu-item-danger={item.danger}
        class:tray-menu-item-focused={focusedIndex === idx}
        data-testid="tray-item-{item.id}"
        onmouseenter={() => (focusedIndex = idx)}
        onmouseleave={() => (focusedIndex = -1)}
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
    height: 30px;
    padding: 0 9px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font-family: var(--font-sans);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-instant) var(--ease-apple),
      color var(--dur-instant) var(--ease-apple),
      box-shadow var(--dur-instant) var(--ease-apple),
      transform var(--dur-instant) ease-out;
  }

  .tray-menu-item:hover,
  .tray-menu-item-focused {
    background: var(--surface-inset);
    box-shadow: var(--shadow-inset-well);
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
    transition: color var(--dur-instant) var(--ease-apple);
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
    box-shadow: none;
    color: var(--color-danger-text);
  }

  .tray-menu-item-danger:hover .tray-menu-icon,
  .tray-menu-item-danger.tray-menu-item-focused .tray-menu-icon {
    color: var(--color-danger-text);
  }

  .tray-menu-sep {
    height: 1px;
    margin: 2px 6px;
    background: var(--border-default);
  }
</style>
