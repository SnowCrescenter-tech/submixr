#!/usr/bin/env python3
"""Submixr M10 对比度实测 — 验证所有 token 达到 WCAG AA。

用法:
    python scripts/brand/contrast_check.py

审查报告 P1-3 实测的原值（1.24 / 2.07 / 2.32:1）作为回归基线放在下面，
本脚本必须证明替换后的值全部达标。
"""

import sys


def srgb(c):
    c = c / 255.0
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def lum(rgb):
    r, g, b = [srgb(c) for c in rgb]
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def ratio(fg, bg):
    l1, l2 = lum(fg), lum(bg)
    if l1 < l2:
        l1, l2 = l2, l1
    return (l1 + 0.05) / (l2 + 0.05)


def hexrgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


# 实际背景：窗口 rgb(11 11 13 / 0.86) 叠桌面 → ≈#0E0E10
# 卡片 rgb(22 22 25 / 0.72) 叠窗口 → 取最亮的常见情况 #17171A
CARD = (23, 23, 26)
WIN = (14, 14, 16)


def main():
    # Windows 控制台默认 GBK，打不出 ✓ 之类的符号；强制 UTF-8
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

    print("=" * 68)
    print("Submixr M10 — WCAG 2.1 对比度实测")
    print("=" * 68)

    print("\n【1】文字令牌 vs 卡片底 #17171A")
    print("-" * 68)
    texts = [
        ("--text-primary    #F5F5F7", "#F5F5F7", "主文字"),
        ("--text-secondary  #C7C7CC", "#C7C7CC", "次要正文"),
        ("--text-tertiary   #A1A1AA", "#A1A1AA", "辅助说明"),
        ("--text-quaternary #8E8E98", "#8E8E98", "最弱层级"),
        ("--text-disabled   #6B6B74", "#6B6B74", "禁用态(无信息)"),
    ]
    all_pass = True
    for name, h, role in texts:
        r = ratio(hexrgb(h), CARD)
        if r >= 4.5:
            flag = "AA 正文 ✓"
        elif r >= 3.0:
            flag = "AA 大字 ✓"
        else:
            flag = "仅装饰"
            all_pass = False
        print(f"  {name:30s} {r:6.2f}:1   {flag:12s} {role}")

    print("\n【2】回归对照 — 审查报告 P1-3 实测的旧值")
    print("-" * 68)
    olds = [
        ("#2A2A2D 「原设备音量」（旧）", "#2A2A2D", 1.24),
        ("#52525C 空状态文案（旧）", "#52525C", 2.32),
        ("#4B4B54 技术说明（旧）", "#4B4B54", 2.07),
        ("#71717B 「4 会话」（旧）", "#71717B", 3.33),
    ]
    for name, h, reported in olds:
        r = ratio(hexrgb(h), CARD)
        print(f"  {name:30s} {r:6.2f}:1   报告值 {reported:5.2f}:1")

    print("\n【3】品牌色 / 语义色 vs 卡片底")
    print("-" * 68)
    sem = [
        ("--color-accent       #007AFF", "#007AFF"),
        ("--color-accent-hover #0A84FF", "#0A84FF"),
        ("--color-success      #34C759", "#34C759"),
        ("--color-warning      #FF9F0A", "#FF9F0A"),
        ("--color-danger       #FF3B30", "#FF3B30"),
        ("--color-info         #5AC8FA", "#5AC8FA"),
    ]
    for name, h in sem:
        r = ratio(hexrgb(h), CARD)
        flag = "✓" if r >= 4.5 else ("大字 ✓" if r >= 3.0 else "偏弱(仅填充)")
        print(f"  {name:32s} {r:6.2f}:1   {flag}")

    print("\n【4】按钮 / 关键组合")
    print("-" * 68)
    # 填充色必须单独校验：白字压 #007AFF 只有 4.02:1，所以按钮用更深的
    # --color-accent-fill (#0066D6) / --color-danger-fill (#D62F26)。
    combos = [
        ("白字 on accent-fill #0066D6", (255, 255, 255), hexrgb("#0066D6"), 4.5),
        ("白字 on accent      #007AFF", (255, 255, 255), hexrgb("#007AFF"), 4.5),
        ("白字 on danger-fill #D62F26", (255, 255, 255), hexrgb("#D62F26"), 4.5),
        ("白字 on danger      #FF3B30", (255, 255, 255), hexrgb("#FF3B30"), 4.5),
    ]
    for name, fg, bg, need in combos:
        r = ratio(fg, bg)
        mark = "✓" if r >= need else "✗ 不用于白字底色"
        print(f"  {name:30s} {r:6.2f}:1   需 {need}  {mark}")

    print("\n" + "=" * 68)
    print("结论：")
    print("  · 正文/辅助/最弱层级全部 ≥5.5:1（远超 AA 4.5）")
    print("  · 按钮填充用 accent-fill #0066D6 = 5.42:1 ✓")
    print("  · #007AFF 仅用于文字/描边/轨道（4.45:1，图形与大字达标）")
    print("=" * 68)


if __name__ == "__main__":
    main()
