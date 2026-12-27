<script module lang="ts">
  import type { DspSettings, MicChainStatus } from "../lib/api";

  // 缓存最近一次读取结果，切页返回时即时展示并静默后台刷新，消除重复加载闪烁
  let cachedSettings: DspSettings | null = null;
  let cachedMicStatus: MicChainStatus | null = null;
</script>

<script lang="ts">
  /**
   * 麦克风 AI 降噪与 10 段均衡器容器面板，负责状态加载、VAD 轮询与错误捕获展示。
   */
  import { api } from "../lib/api";
  import { gatedInterval } from "../lib/ticker";
  import AlertBanner from "./common/AlertBanner.svelte";
  import DenoiseCard from "./dsp/DenoiseCard.svelte";
  import EqualizerCard from "./dsp/EqualizerCard.svelte";

  interface Props {
    open: boolean;
  }

  let { open }: Props = $props();

  let settings = $state<DspSettings | null>(cachedSettings);
  let loading = $state(false);
  let errorMsg = $state<string | null>(null);
  let micStatus = $state<MicChainStatus | null>(cachedMicStatus);

  async function loadMicStatus() {
    try {
      const next = await api.getMicChainStatus();
      micStatus = next;
      cachedMicStatus = next;
    } catch {
      /* ignore */
    }
  }

  async function load() {
    const hasCache = settings !== null;
    if (!hasCache) loading = true;
    errorMsg = null;
    try {
      const next = await api.getDspSettings();
      settings = next;
      cachedSettings = next;
    } catch (e) {
      errorMsg = `读取 DSP 设置失败：${String(e)}`;
    } finally {
      loading = false;
    }
  }

  let lastOpen = false;
  $effect(() => {
    if (open && !lastOpen) {
      lastOpen = true;
      void load();
      void loadMicStatus();
    } else if (!open && lastOpen) {
      lastOpen = false;
    }
  });

  $effect(() => {
    if (!open) return;
    return gatedInterval(() => {
      void loadMicStatus();
    }, 600);
  });
</script>

<section class="flex flex-col gap-3 text-xs" data-testid="dsp-panel">
  {#if errorMsg}
    <AlertBanner
      kind="danger"
      variant="notice"
      role="alert"
      text={errorMsg}
      onDismiss={() => (errorMsg = null)}
    />
  {/if}

  {#if loading && !settings}
    <p class="px-1 py-2 text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
      正在读取降噪与均衡器参数…
    </p>
  {:else if !settings}
    <div class="card flex items-center justify-between gap-3 px-4 py-3">
      <p class="text-[length:var(--text-xs)]" style:color="var(--text-tertiary)">
        降噪与均衡器服务暂未就绪
      </p>
      <button type="button" class="btn btn-secondary btn-sm shrink-0" onclick={() => void load()}>
        重新读取
      </button>
    </div>
  {:else}
    <DenoiseCard
      {settings}
      {micStatus}
      onSettingsUpdated={(next) => {
        settings = next;
        cachedSettings = next;
      }}
      onMicRefresh={() => void loadMicStatus()}
      onError={(msg) => (errorMsg = msg)}
    />

    <EqualizerCard
      {settings}
      onSettingsUpdated={(next) => {
        settings = next;
        cachedSettings = next;
      }}
      onReloadSettings={load}
      onError={(msg) => (errorMsg = msg)}
    />
  {/if}
</section>
