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
  import { api, BROWSER_MOCK } from "../lib/api";
  import { gatedInterval, onVisibilityChange, visible } from "../lib/ticker";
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
  let micStatus = $state.raw<MicChainStatus | null>(cachedMicStatus);

  let micRevision = 0;
  let micPending = false;
  let micActive = false;

  function suspendMicStatus() {
    micActive = false;
    micRevision++;
    micPending = false;
  }

  async function loadMicStatus(refresh = false) {
    // 慢枚举期间不堆积轮询。用户刚切换降噪时，立即读取新状态并丢弃旧结果。
    if (!micActive || (micPending && !refresh)) return;
    const revision = ++micRevision;
    micPending = true;
    try {
      const next = await api.getMicChainStatus();
      if (revision !== micRevision) return;
      micStatus = next;
      cachedMicStatus = next;
    } catch {
      // 暂时不可用时保留最近一次状态，下一轮重试。
    } finally {
      if (revision === micRevision) micPending = false;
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
    } else if (!open && lastOpen) {
      lastOpen = false;
    }
  });

  $effect(() => {
    if (!open) return;
    function poll() {
      micActive = true;
      void loadMicStatus();
    }
    // 原生窗口由可见性定时器立即取首帧，独立浏览器预览没有宿主的显示通知。
    if (BROWSER_MOCK && !visible()) poll();
    const stop = gatedInterval(poll, 600);
    const off = onVisibilityChange((show) => {
      if (!show) suspendMicStatus();
    });
    return () => {
      stop();
      off();
      suspendMicStatus();
    };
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
      onMicRefresh={() => void loadMicStatus(true)}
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
