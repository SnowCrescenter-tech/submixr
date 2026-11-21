<script lang="ts">
  /**
   * 托盘浮窗（PRD §5.3）：380px 定宽。
   *
   * 结构：
   * - 顶部主设备区：默认输出下拉 + 主音量 + 静音 + 3px 电平条
   *                  + 默认麦克风 + 闭麦 + AI 降噪开关 + 输入电平
   * - 中部应用列表（每个卡片自带「输出到」下拉）
   * - 底部工具栏：配方切换 + 路由抽屉按钮 + 设置
   *
   * ⚠ 性能：一切动画挂在 lib/ticker.ts 的受控循环上。
   *   本组件不自己调 requestAnimationFrame。
   *
   * ⚠ M8 接线原则：**每个控件都必须真的连到后端**。
   *   早期版本里主音量/静音/设备下拉只改本地变量（拖了不生效），
   *   这是最差的体验 —— 用户以为在控制，其实什么都没发生。
   *
   * ★ 所有状态都从后端读回，不自己猜：
   *   - `setXxx` 返回值是**读回值**（后端设置后立即读回比对）
   *   - 每秒 reload 时同步系统当前默认设备和音量
   *     → 用户去 Windows 设置改了，Submixr 会跟上（双向同步）
   */
  import { api } from "../lib/api";
  import type { AppRow, EndpointItem, ProfileSummary, SystemAudioSupport } from "../lib/api";
  import { gatedInterval } from "../lib/ticker";
  import { ingestMeterFrame, POLL_MS } from "../lib/telemetry";
  import AppCard from "./AppCard.svelte";
  import MeterBar from "./MeterBar.svelte";
  import Onboarding from "./Onboarding.svelte";

  interface Props {
    /** 抽屉是否展开（决定浮窗宽度 380/720） */
    drawerOpen: boolean;
    onToggleDrawer?: () => void;
  }

  let { drawerOpen, onToggleDrawer }: Props = $props();

  let apps = $state<AppRow[]>([]);
  let showOnboarding = $state(false);
  let loadError = $state<string | null>(null);
  let perf = $state<string>("");

  // ---- M8：系统音频控制面状态 ----
  /** 全部输出端点（含虚拟线缆和物理设备） */
  let outputs = $state<EndpointItem[]>([]);
  /** 全部输入端点（麦克风） */
  let inputs = $state<EndpointItem[]>([]);
  /** 当前**系统**默认输出设备 ID */
  let defOutId = $state<string | null>(null);
  /** 当前**系统**默认输入设备 ID */
  let defInId = $state<string | null>(null);
  /** 默认输出端点的主音量（0..1），从后端读回 */
  let outVolume = $state(1);
  /** 默认输出端点是否静音 */
  let outMuted = $state(false);
  /** 默认输入端点是否静音（闭麦） */
  let inMuted = $state(false);
  /** `IPolicyConfig` 能力（不可用时说明原因） */
  let sysAudio = $state<SystemAudioSupport | null>(null);
  /** 操作失败的提示（不能静默吞掉） */
  let actionError = $state<string | null>(null);
  /** 正在执行的操作（防重复点击） */
  let busy = $state(false);
  /** 降噪是否开启 */
  let denoiseOn = $state(false);

  // ---- M9：配方状态 ----
  /** 配方菜单是否展开 */
  let profileMenuOpen = $state(false);
  /** 全部配方（内置 + 用户保存） */
  let profiles = $state<ProfileSummary[]>([]);
  /** 当前激活的配方名（仅 UI 记忆，不持久化） */
  let activeProfile = $state<string | null>(null);
  /** 应用/保存操作进行中 */
  let profileBusy = $state(false);
  /** 应用配方后后端返回的**逐项读回结果** */
  let profileResult = $state<string | null>(null);

  /** 展开/收起配方菜单（首次展开时拉列表）。 */
  async function toggleProfileMenu() {
    profileMenuOpen = !profileMenuOpen;
    if (profileMenuOpen) {
      profileResult = null;
      await reloadProfiles();
    }
  }

  /** 拉配方列表。 */
  async function reloadProfiles() {
    try {
      profiles = await api.listProfiles();
    } catch (e) {
      profileResult = `读取配方失败：${e}`;
    }
  }

  /**
   * 应用配方。
   *
   * 后端返回的是**逐项读回结果**，直接展示 ——
   * 用户能看到「降噪 100% ✅（读回 100）」这种实证，
   * 而不是一个笼统的"已应用"。
   */
  async function applyProfile(name: string) {
    profileBusy = true;
    profileResult = null;
    try {
      const detail = await api.applyProfile(name);
      profileResult = detail;
      activeProfile = name;
      // 应用后立刻拉一次当前状态，让顶部控件跟着变
      await reload();
      await api.getDspSettings().then((d) => (denoiseOn = d.denoise_enabled)).catch(() => {});
    } catch (e) {
      profileResult = `应用失败：${e}`;
    } finally {
      profileBusy = false;
    }
  }

  /** 保存当前状态为新配方。 */
  async function saveCurrentAsProfile() {
    const name = prompt("配方名称：");
    if (!name || !name.trim()) return;
    profileBusy = true;
    try {
      const path = await api.saveProfile(name.trim());
      profileResult = `已保存到 ${path}`;
      await reloadProfiles();
    } catch (e) {
      profileResult = `保存失败：${e}`;
    } finally {
      profileBusy = false;
    }
  }

  /** 删除用户配方。 */
  async function removeProfile(name: string) {
    if (!confirm(`删除配方「${name}」？`)) return;
    profileBusy = true;
    try {
      await api.deleteProfile(name);
      if (activeProfile === name) activeProfile = null;
      profileResult = `已删除「${name}」`;
      await reloadProfiles();
    } catch (e) {
      profileResult = `删除失败：${e}`;
    } finally {
      profileBusy = false;
    }
  }

  /**
   * 同步系统当前默认设备与音量。
   *
   * ★ 这是「双向同步」的关键：用户在 Windows 设置里改了默认设备，
   *   Submixr 的下拉框要在 1 秒内跟上，否则用户会看到不一致的状态。
   */
  async function syncSystemState() {
    try {
      const [dOut, dIn] = await Promise.all([api.getDefaultOutput(), api.getDefaultInput()]);
      defOutId = dOut;
      defInId = dIn;

      if (dOut) {
        // 拖动中不覆盖音量，否则滑块会被同步值抢回去（手感问题）
        const [v, m] = await Promise.all([
          api.getEndpointVolume(dOut).catch(() => null),
          api.getEndpointMute(dOut).catch(() => null),
        ]);
        if (v !== null && !isDragging) outVolume = v;
        if (m !== null) outMuted = m;
      }
      if (dIn) {
        inMuted = await api.getEndpointMute(dIn).catch(() => false);
      }
    } catch {
      /* 同步失败不打断 UI */
    }
  }

  // ---- 数据加载（**不是**每帧！）----
  async function reload() {
    try {
      // ⚠ 只用零 WASAPI 开销的接口：list_apps 读会话快照（Rust 侧 2s 枚举一次）
      const a = await api.listApps();
      apps = a;
      loadError = null;
      await syncSystemState();

      // 引导状态跟随后端真相（双向同步）
      //
      // # 为什么放在 reload 里而不是只在挂载时拉一次
      //
      // 挂载时拉一次是**单向**的（M9 修的真实 bug）：
      // `if (!done) showOnboarding = true;` 一旦置 true 就再无代码改回。
      // 后果：引导完成后覆盖层不消失，`--ui-audit` 永远截到引导页。
      //
      // 放进每秒的 reload 后，无论 Rust 侧何时把状态改成 completed
      // （用户点完成 / 审查模式主动跳过），1 秒内都会收敛到正确值。
      //
      // 成本：一次布尔 IPC/秒。相比每秒已有的 list_apps + 音量读回，
      // 可忽略。
      api
        .onboardingCompleted()
        .then((done) => {
          showOnboarding = !done;
        })
        .catch(() => {});
    } catch (e) {
      loadError = String(e);
    }
  }

  /** 重新枚举设备（只在打开面板/点刷新时调，会做 WASAPI 枚举） */
  async function refreshEndpoints() {
    try {
      const [o, i] = await Promise.all([api.listOutputEndpoints(), api.listInputEndpoints()]);
      outputs = o;
      inputs = i;
    } catch (e) {
      actionError = `枚举设备失败：${e}`;
    }
  }

  // ---- M11：重新检测应用（真枚举，不是读快照）----
  /** 正在检测（防重复点击） */
  let redetecting = $state(false);

  /**
   * 主动让 Rust 侧**重新枚举音频会话**，再拉快照。
   *
   * # 为什么不能只调 `reload()`
   *
   * `reload()` 走的是 `list_apps` —— 它读的是**已有的会话快照**
   * （Rust 侧每 2 秒自己枚举一次，零 WASAPI 开销）。
   * 所以「重新检测应用」按钮旧实现只是**把同一份旧快照又读了一遍**，
   * 用户点了之后立刻新开的播放器仍然不出现 —— 这就是"点了没反应"。
   *
   * `refresh_sessions` 才是真的触发一次全量枚举（实测约 6.6ms），
   * 然后返回活跃会话数。这才是"重新检测"该做的事。
   */
  async function redetectApps() {
    if (redetecting) return;
    redetecting = true;
    actionError = null;
    try {
      const n = await api.refreshSessions();
      await reload();
      if (n === 0) {
        actionError = "已重新检测，当前没有应用在发声。播放任意音频后会自动出现。";
      }
    } catch (e) {
      actionError = `重新检测失败：${e}`;
    } finally {
      redetecting = false;
    }
  }

  // ---- M8：各操作 ----

  /** 切换系统默认输出设备 */
  async function onSelectOutput(e: Event) {
    const id = (e.currentTarget as HTMLSelectElement).value;
    if (!id || id === defOutId) return;
    busy = true;
    actionError = null;
    try {
      // 后端返回**读回值**：用它更新 UI，而不是假设成功
      defOutId = await api.setDefaultOutput(id);
      await syncSystemState();
    } catch (err) {
      actionError = `切换默认设备失败：${err}`;
    } finally {
      busy = false;
    }
  }

  /** 切换系统默认输入设备 */
  async function onSelectInput(e: Event) {
    const id = (e.currentTarget as HTMLSelectElement).value;
    if (!id || id === defInId) return;
    busy = true;
    actionError = null;
    try {
      defInId = await api.setDefaultInput(id);
      await syncSystemState();
    } catch (err) {
      actionError = `切换默认麦克风失败：${err}`;
    } finally {
      busy = false;
    }
  }

  // ---- 主音量：防抖 ----
  //
  // ⚠ 拖动中每帧调用会以 60Hz 穿越 COM 边界（实测会把 UI 线程拖慢）。
  //   用 80ms 防抖：拖动时只在停顿后发一次，松手（change）立即发最后值。
  let isDragging = false;
  let volTimer: ReturnType<typeof setTimeout> | null = null;

  function onVolumeInput(e: Event) {
    const v = Number((e.currentTarget as HTMLInputElement).value) / 100;
    outVolume = v; // 本地立即反馈，保证滑块跟手
    isDragging = true;
    if (volTimer) clearTimeout(volTimer);
    volTimer = setTimeout(() => void commitVolume(v), 80);
  }

  function onVolumeCommit() {
    isDragging = false;
    if (volTimer) clearTimeout(volTimer);
    void commitVolume(outVolume);
  }

  async function commitVolume(v: number) {
    if (!defOutId) return;
    try {
      outVolume = await api.setEndpointVolume(defOutId, v); // 用读回值校正
    } catch (err) {
      actionError = `设置音量失败：${err}`;
    }
  }

  /** 静音/取消静音默认输出 */
  async function toggleMute() {
    if (!defOutId) return;
    try {
      outMuted = await api.setEndpointMute(defOutId, !outMuted);
    } catch (err) {
      actionError = `静音失败：${err}`;
    }
  }

  /** 闭麦/取消闭麦默认输入 */
  async function toggleMicMute() {
    if (!defInId) return;
    try {
      inMuted = await api.setEndpointMute(defInId, !inMuted);
    } catch (err) {
      actionError = `闭麦失败：${err}`;
    }
  }

  /** AI 降噪开关（走 M5 已有的 DSP 设置） */
  async function toggleDenoise() {
    try {
      const cur = await api.getDspSettings();
      denoiseOn = (await api.setDenoise(!cur.denoise_enabled, cur.denoise_mix)).denoise_enabled;
    } catch (err) {
      actionError = `降噪开关失败：${err}`;
    }
  }

  $effect(() => {
    reload();
    void refreshEndpoints();
    api.probeSystemAudio().then((s) => (sysAudio = s)).catch(() => {});
    api.getDspSettings().then((d) => (denoiseOn = d.denoise_enabled)).catch(() => {});
    // 首次配置是否需要引导
    //
    // ★ 必须**双向**同步这个状态（M9 修的真实 bug）
    //
    // 原来是单向的：`if (!done) showOnboarding = true;`
    // 一旦置为 true 就再没有代码把它改回 false。
    //
    // 后果：
    // 1. 引导完成后覆盖层不会消失（用户要重开程序才看到主界面）
    // 2. `--ui-audit` 截到的永远是引导页，审查 agent 看不到真实主界面
    //
    // 改为每次都按后端真实值同步，两个方向都对。
    api.onboardingCompleted().then((done) => {
      showOnboarding = !done;
    });
    // ⚠ 必须用「可见性门控」的定时器：窗口隐藏时完全停表。
    //   裸 setInterval 在隐藏窗口里照样跑（实测常驻 CPU 0.078% → 10.3%）。
    const stop = gatedInterval(reload, 1000);
    return stop;
  });

  // ---- 电平帧：由 `telemetry.ts` 模块级轮询写入普通对象 ----
  //
  // ★ 这里**故意没有任何峰值状态**。
  //
  // 原实现是 `let outPeak = $state(0)` + 每帧 `outPeak = f.outputPeak`：
  // 60Hz 写 `$state` 会让 Svelte 重算 `$derived` 并对整棵组件树做 DOM diff
  // —— `MeterBar.svelte` 文件头记录的实测后果是 **104% 单核**。
  // 只是因为峰值恒为 0 时 diff 无变化，这个 bug 一直被掩盖。
  //
  // 现在：数据进 `meterStore`（普通对象），`MeterBar` 自己 `onTick` 读并发
  // 直写 `element.style`。**两者都不经过响应式系统**。
  //
  // 轮询本身也搬进了 `telemetry.ts`（`ingestMeterFrame`），
  // 避免「多个消费者各自轮询」把 IPC 打爆。
  $effect(() => {
    // 受可见性门控：窗口隐藏时完全停表（铁律：隐藏态 CPU 红线）
    const stop = gatedInterval(() => {
      api.pollMeter().then(ingestMeterFrame).catch(() => {
        /* 轮询失败不影响 UI */
      });
    }, POLL_MS);
    return stop;
  });

  // 性能自证（每 5s 刷一次显示）
  $effect(() => {
    const stop = gatedInterval(async () => {
      try {
        const p = await api.getPerf();
        perf = `fps ${(window as any).__fps ?? 0} · 帧 ${p.telemetry.frames_sent}`;
      } catch {
        /* ignore */
      }
    }, 5000);
    return stop;
  });

  async function onOnboardingDone(ms: number) {
    showOnboarding = false;
    await reload();
    console.info(`[onboarding] 耗时 ${ms}ms`);
  }

  const volPct = $derived(Math.round(outVolume * 100));
</script>

<div class="flex h-full w-full overflow-hidden">
  <!-- ===================== 主区 380px ===================== -->
  <div class="flex w-[380px] shrink-0 flex-col">
    {#if showOnboarding}
      <Onboarding onDone={onOnboardingDone} />
    {:else}
      <!-- 顶部主设备区 -->
      <header class="popover-header px-3 pt-2.5 pb-2">
        <!-- 控制面不可用提示（必须说清原因，不能静默灰显） -->
        {#if sysAudio && !sysAudio.available}
          <div class="mb-1.5 rounded-md border px-2 py-1 notice-warn">
            <p class="text-[var(--text-2xs)] leading-snug notice-warn-text">
              默认设备切换不可用：{sysAudio.reason ?? "系统接口未响应"}<br />
              应用音量、分路增益、EQ 不受影响。
            </p>
          </div>
        {/if}

        <!-- 操作错误提示（不静默吞掉） -->
        {#if actionError}
          <div class="mb-1.5 flex items-start gap-1 rounded-md border px-2 py-1"
               style:border-color="rgb(255 59 48 / 0.3)"
               style:background="var(--color-danger-soft)">
            <p class="flex-1 text-[var(--text-2xs)] leading-snug" style:color="var(--color-danger)">
              {actionError}
            </p>
            <button
              class="btn btn-ghost btn-sm shrink-0 p-0"
              onclick={() => (actionError = null)}
              aria-label="关闭错误提示">✕</button>
          </div>
        {/if}

        <!-- ★ 默认输出设备（真的改 Windows 系统默认） -->
        <div class="flex items-center gap-1.5">
          <select
            class="selx"
            aria-label="系统默认输出设备"
            value={defOutId ?? ""}
            disabled={busy || (sysAudio !== null && !sysAudio.available)}
            onchange={onSelectOutput}
          >
            {#if !defOutId}
              <option value="">（无输出设备）</option>
            {/if}
            {#each outputs as o (o.endpoint_id)}
              <option value={o.endpoint_id}>{o.friendly_name}</option>
            {/each}
          </select>

          <button
            class="btn btn-ghost btn-sm"
            class:mute-on={outMuted}
            onclick={toggleMute}
            disabled={!defOutId}
            title={outMuted ? "取消静音" : "静音"}
            aria-label={outMuted ? "取消静音" : "静音"}
          >
            {outMuted ? "🔇" : "🔊"}
          </button>
        </div>

        <!-- ★ 主音量（端点级，真的生效） -->
        <div class="mt-1.5 flex items-center gap-2">
          <input
            type="range"
            class="rng min-w-0 flex-1"
            min="0"
            max="100"
            value={volPct}
            disabled={!defOutId || outMuted}
            oninput={onVolumeInput}
            onchange={onVolumeCommit}
            aria-label="系统主音量"
          />
          <span class="text-[var(--text-2xs)] tabular-nums w-8 text-right"
                style:color="var(--text-tertiary)">{volPct}%</span>
        </div>

        <!-- 3px 输出电平条 -->
        <div class="mt-1.5">
          <MeterBar source="output" height={3} tone="output" />
        </div>

        <!-- 麦克风区 -->
        <div class="mt-2 flex items-center gap-1.5">
          <select
            class="selx"
            aria-label="系统默认麦克风"
            value={defInId ?? ""}
            disabled={busy || (sysAudio !== null && !sysAudio.available)}
            onchange={onSelectInput}
          >
            {#if !defInId}
              <option value="">（无输入设备）</option>
            {/if}
            {#each inputs as i (i.endpoint_id)}
              <option value={i.endpoint_id}>{i.friendly_name}</option>
            {/each}
          </select>

          <button
            class="btn btn-ghost btn-sm"
            class:mute-on={inMuted}
            onclick={toggleMicMute}
            disabled={!defInId}
            title={inMuted ? "取消闭麦" : "闭麦"}
            aria-label={inMuted ? "取消闭麦" : "闭麦"}
          >
            {inMuted ? "🎤✕" : "🎤"}
          </button>

          <!-- ★ 降噪开关：从文字按钮改为 iOS switch（审查 P1-2 的直接修法） -->
          <button
            class="swx"
            role="switch"
            aria-checked={denoiseOn}
            aria-label="AI 降噪"
            onclick={toggleDenoise}
            title="AI 降噪（用到虚拟麦克风链路）"
          ></button>
        </div>

        <div class="mt-1.5">
          <MeterBar source="mic" height={3} tone="mic" />
        </div>
      </header>

      <!-- 中部应用列表 -->
      <main class="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
        {#if loadError}
          <p class="rounded-md border px-2 py-1.5 text-[var(--text-2xs)] notice-warn notice-warn-text">
            {loadError}
          </p>
        {:else if apps.length === 0}
          <!--
            ★ 审查 P2-2 / P2-3：
            原空状态只有一行 2.32:1 的灰字，既看不清也没有任何可做的动作。
            现在给：图标 + 主文案（AA 达标）+ 说明 + 两个引导动作。
          -->
          <div class="empty-state">
            <div class="empty-state-glyph">
              <svg viewBox="0 0 48 48" width="34" height="34" fill="none" aria-hidden="true">
                <rect x="5" y="8" width="17" height="32" rx="5"
                      stroke="currentColor" stroke-width="1.8" stroke-opacity="0.45"/>
                <path d="M11 20h5M11 26h5M11 32h5" stroke="currentColor"
                      stroke-width="1.8" stroke-linecap="round" stroke-opacity="0.28"/>
                <path d="M27 20h16M27 28h16M27 36h16" stroke="currentColor"
                      stroke-width="1.8" stroke-linecap="round" stroke-opacity="0.22"/>
                <circle cx="34" cy="20" r="3.2" fill="currentColor"/>
                <circle cx="30" cy="28" r="3.2" fill="currentColor" fill-opacity="0.55"/>
                <circle cx="37" cy="36" r="3.2" fill="currentColor" fill-opacity="0.3"/>
              </svg>
            </div>
            <p class="empty-state-title">还没有应用在发声</p>
            <p class="empty-state-body">
              打开任意播放器或网页视频，它一出声就会自动出现在这里。
            </p>

            {#if outputs.length >= 2}
              <button
                class="btn btn-primary btn-sm mt-2.5 w-full"
                onclick={onToggleDrawer}
                title="选择要把声音同时送到哪几台设备"
              >
                ⊕ 让两个都出声
              </button>
            {/if}
            <button class="btn btn-secondary btn-sm mt-1 w-full" onclick={redetectApps}>
              {redetecting ? "检测中…" : "重新检测应用"}
            </button>
          </div>
        {:else}
          <div class="space-y-1">
            {#each apps as row (row.hash)}
              <AppCard
                row={row}
                {outputs}
                defaultOutputId={defOutId}
                onChanged={reload}
                onOpenDrawer={onToggleDrawer}
              />
            {/each}
          </div>
        {/if}
      </main>

      <!-- 底部工具栏 -->
      <footer class="relative flex items-center gap-1 border-t px-2.5 py-1.5"
              style:border-color="var(--border-subtle)">
        <button
          class="btn btn-ghost btn-sm"
          class:is-on={profileMenuOpen}
          onclick={toggleProfileMenu}
          title="快速切换配方"
        >
          配方{activeProfile ? ` · ${activeProfile}` : ""}
        </button>

        <!-- 性能自证：默认极淡，但对比度仍 ≥3:1（不承载关键信息） -->
        <span class="min-w-0 flex-1 truncate text-center text-[var(--text-2xs)] tabular-nums"
              style:color="var(--text-quaternary)">
          {perf}
        </span>

        <button
          class="btn btn-ghost btn-sm"
          onclick={() => (showOnboarding = true)}
          title="重新走一遍引导"
          aria-label="重新走一遍引导"
        >
          ?
        </button>

        <button
          class="btn btn-secondary btn-sm"
          onclick={onToggleDrawer}
          title={drawerOpen ? "收起路由抽屉" : "展开路由抽屉"}
          aria-expanded={drawerOpen}
        >
          {drawerOpen ? "<<" : ">>"}
        </button>

        <!--
          配方菜单（M9）：向上弹出

          # 为什么不改动窗口高度

          浮窗高度是固定的 420（tauri.conf.json）。菜单用 absolute 定位 +
          向上展开 + max-h 滚动，不改变布局，也就不影响 --ui-audit 的截图。

          # 为什么点一下要真的有事发生

          这是 M8 遗留的最后一个摆设按钮。现在点了会：
          列出配方 → 点击应用 → **显示后端逐项读回的文本**
        -->
        {#if profileMenuOpen}
          <div class="profile-menu absolute bottom-full left-2 z-20 mb-1 w-[300px]">
            <div class="mb-1 flex items-center justify-between px-1">
              <span class="text-[var(--text-2xs)] font-semibold"
                    style:color="var(--text-tertiary)">切换配方</span>
              <button
                class="btn btn-ghost btn-sm p-0"
                onclick={() => (profileMenuOpen = false)}
                aria-label="关闭配方菜单">✕</button>
            </div>

            {#if profileBusy}
              <p class="px-1 py-2 text-center text-[var(--text-2xs)]"
                 style:color="var(--text-quaternary)">处理中…</p>
            {:else if profiles.length === 0}
              <p class="px-1 py-2 text-center text-[var(--text-2xs)]"
                 style:color="var(--text-quaternary)">没有可用配方</p>
            {:else}
              <div class="max-h-[220px] overflow-y-auto">
                {#each profiles as p}
                  <div class="group flex items-center gap-1 rounded-md px-1.5 py-1 hover:bg-[var(--surface-inset)]">
                    <button
                      class="min-w-0 flex-1 text-left"
                      onclick={() => applyProfile(p.name)}
                      title={p.description}
                    >
                      <span
                        class="block truncate text-[var(--text-2xs)]"
                        style:color={activeProfile === p.name ? "var(--color-accent-hover)" : "var(--text-primary)"}
                      >
                        {p.name}{activeProfile === p.name ? " ✓" : ""}
                      </span>
                      <span class="block truncate text-[8.5px]" style:color="var(--text-tertiary)">
                        {p.description}
                      </span>
                    </button>
                    {#if !p.is_builtin}
                      <button
                        class="shrink-0 text-[var(--text-2xs)] opacity-0 group-hover:opacity-100"
                        style:color="var(--text-quaternary)"
                        onclick={() => removeProfile(p.name)}
                        title="删除此配方"
                      >✕</button>
                    {/if}
                  </div>
                {/each}
              </div>
            {/if}

            <div class="mt-1 border-t pt-1" style:border-color="var(--border-subtle)">
              <button
                class="btn btn-ghost btn-sm w-full justify-start"
                onclick={saveCurrentAsProfile}
              >
                ＋ 保存当前状态为配方…
              </button>
            </div>

            <!-- 应用结果：朴实的多行文本，逐项读回结果直接给用户看 -->
            {#if profileResult}
              <pre
                class="mt-1 max-h-[140px] overflow-y-auto whitespace-pre-wrap rounded-md p-1.5 text-[8.5px] leading-snug"
                style:background="var(--surface-inset)"
                style:color="var(--text-secondary)"
              >{profileResult}</pre>
            {/if}
          </div>
        {/if}
      </footer>
    {/if}
  </div>
</div>

<style>
  /* 顶部主设备区：与下方应用列表之间用一条极细分隔线分段 */
  .popover-header {
    border-bottom: 1px solid var(--border-subtle);
  }

  /* ── 空状态（审查 P2-2 / P2-3）─────────────────────────────
   * 原来只有一行 2.32:1 的灰字，既看不见也没有出路。
   * 现在是：品类图标 + 主文案 + 说明 + 主/次两个动作。 */
  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 22px 14px 18px;
    text-align: center;
  }

  .empty-state-glyph {
    color: var(--color-accent);
    opacity: 0.85;
    margin-bottom: 9px;
  }

  .empty-state-title {
    font-size: var(--text-sm);
    font-weight: 560;
    letter-spacing: var(--tracking-tight);
    color: var(--text-secondary);
  }

  .empty-state-body {
    margin-top: 4px;
    font-size: var(--text-2xs);
    line-height: 1.5;
    color: var(--text-tertiary);
    max-width: 30ch;
  }

  /* ── 配方浮层 ───────────────────────────────────────── */
  .profile-menu {
    padding: 6px;
    border: 1px solid var(--border-default);
    border-radius: var(--radius-card);
    background: var(--surface-float);
    box-shadow: var(--shadow-float);
    /* Apple §12：浮层是唯一的第二层毛玻璃，且与窗口的 blur 错开用量 */
    backdrop-filter: saturate(180%) blur(18px);
    -webkit-backdrop-filter: saturate(180%) blur(18px);
  }

  /* 麦克风静音 / 输出静音：静音态用危险色，明确"这是个异常状态" */
  .mute-on {
    color: var(--color-danger);
  }
  .mute-on:hover:not(:disabled) {
    color: var(--color-danger);
    background: var(--color-danger-soft);
  }
</style>
