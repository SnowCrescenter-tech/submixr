<script lang="ts">
  /**
   * 统一无线设备电量胶囊组件（音频设备与无线外设共用）。
   *
   * 视觉规范：
   * - 纯平语义色阶 + 极细柔和边框，彻底去除内凹阴影；
   * - 统一水平电池矢量图标、充电闪电标识与等宽数字百分比；
   * - 对无线连接通道（via）与设备名称执行裁剪防御，避免空白字符撑乱排版。
   */
  import type { WirelessBatteryInfo } from "../../lib/api";
  import UiIcon from "../icons/UiIcon.svelte";

  type BatteryTone = "ok" | "warn" | "danger" | "muted";

  interface Props {
    battery: WirelessBatteryInfo;
    testId?: string;
    class?: string;
  }

  let { battery, testId, class: className = "" }: Props = $props();

  function translatePartName(raw: string): string {
    const low = raw.trim().toLowerCase();
    if (low === "left" || low === "l") return "左";
    if (low === "right" || low === "r") return "右";
    if (low === "case" || low === "charging case") return "盒";
    return raw.trim();
  }

  function clampPercent(raw: number): number {
    return Number.isFinite(raw) ? Math.max(0, Math.min(100, Math.round(raw))) : 0;
  }

  const effectivePercent = $derived.by((): number | null => {
    if (Number.isFinite(battery.percent) && battery.percent >= 0) {
      return clampPercent(battery.percent);
    }
    const valid = battery.batteries
      .filter((c) => Number.isFinite(c.percent) && c.percent >= 0)
      .map((c) => clampPercent(c.percent));
    if (valid.length > 0) {
      return Math.min(...valid);
    }
    return null;
  });

  const displayText = $derived.by((): string => {
    if (battery.asleep) return "休眠";
    if (battery.batteries.length > 0) {
      const parts = battery.batteries
        .filter((c) => Number.isFinite(c.percent) && c.percent >= 0)
        .map((c) => `${translatePartName(c.name)} ${clampPercent(c.percent)}%`);
      if (parts.length > 0) return parts.join(" · ");
    }
    if (Number.isFinite(battery.percent) && battery.percent >= 0) {
      return `${clampPercent(battery.percent)}%`;
    }
    const levelText = battery.level_text?.trim();
    if (levelText) return levelText;
    const detailText = battery.detail?.trim();
    if (detailText) return detailText;
    return "在线";
  });

  const tone = $derived.by((): BatteryTone => {
    if (battery.asleep) return "muted";
    if (battery.charging || battery.full) return "ok";
    const pct = effectivePercent;
    if (pct === null) return "muted";
    if (pct <= 15) return "danger";
    if (pct <= 30) return "warn";
    return "ok";
  });

  const titleText = $derived.by((): string => {
    const name = battery.name?.trim() || "无线设备";
    const via = battery.via?.trim() || "无线";
    return `${name}（${via}） · ${displayText}${battery.charging ? " · 充电中" : ""}`;
  });
</script>

<span
  class="battery-badge tnum {className}"
  class:battery-badge-ok={tone === "ok"}
  class:battery-badge-warn={tone === "warn"}
  class:battery-badge-danger={tone === "danger"}
  class:battery-badge-muted={tone === "muted"}
  title={titleText}
  data-testid={testId}
>
  <svg
    viewBox="0 0 24 14"
    width="14"
    height="9"
    fill="none"
    aria-hidden="true"
    class="shrink-0"
  >
    <rect
      x="1"
      y="1.5"
      width="18.5"
      height="11"
      rx="2.6"
      stroke="currentColor"
      stroke-width="1.6"
    />
    <rect x="20.8" y="4.8" width="2.2" height="4.4" rx="1" fill="currentColor" />
    {#if effectivePercent !== null && !battery.asleep}
      <rect
        x="3.1"
        y="3.6"
        width={Math.max(1.5, (14.3 * effectivePercent) / 100)}
        height="6.8"
        rx="1.2"
        fill="currentColor"
      />
    {/if}
  </svg>
  {#if battery.charging}
    <UiIcon name="zap" size={10} />
  {/if}
  <span>{displayText}</span>
</span>

<style>
  .battery-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
    height: 22px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: var(--radius-pill);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1;
    white-space: nowrap;
    box-shadow: none;
  }

  .battery-badge-ok {
    background: var(--color-success-soft);
    border-color: var(--border-success);
    color: var(--color-success-text);
  }

  .battery-badge-warn {
    background: var(--color-warning-soft);
    border-color: var(--border-warn);
    color: var(--color-warning-text);
  }

  .battery-badge-danger {
    background: var(--color-danger-soft);
    border-color: var(--border-danger);
    color: var(--color-danger-text);
  }

  .battery-badge-muted {
    background: var(--surface-inset);
    border-color: var(--border-subtle);
    color: var(--text-tertiary);
  }
</style>
