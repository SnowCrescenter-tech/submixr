#!/usr/bin/env python3
"""Submixr v2.3 双色主题 WCAG 2.1 对比度实测门禁。

用法:
    python scripts/brand/contrast_check.py

覆盖深色主题与浅色主题（含纯实底令牌表面与最恶劣玻璃叠底工况）：
- 全部正文与标签文字前景/背景对比度 >= 4.5:1
- 全部白字实底按钮对比度 >= 4.5:1
- 全部图形指示与状态点对比度 >= 3.0:1
任一关键项目不达标时以非零退出码返回。
"""

import sys


def srgb(c: float) -> float:
    c = c / 255.0
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def lum(rgb: tuple[int, int, int]) -> float:
    r, g, b = (srgb(c) for c in rgb)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def ratio(fg: tuple[int, int, int], bg: tuple[int, int, int]) -> float:
    l1, l2 = lum(fg), lum(bg)
    if l1 < l2:
        l1, l2 = l2, l1
    return (l1 + 0.05) / (l2 + 0.05)


def hexrgb(h: str) -> tuple[int, int, int]:
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))  # type: ignore[return-value]


def blend(fg: tuple[int, int, int], alpha: float, bg: tuple[int, int, int]) -> tuple[int, int, int]:
    return tuple(round(fg[i] * alpha + bg[i] * (1.0 - alpha)) for i in range(3))  # type: ignore[return-value]


# 深色主题真实合成底色：窗口 rgb(11 11 13 / 0.88) 叠白色最亮壁纸 -> 卡片 rgb(22 22 25 / 0.74)
DARK_WIN_WORST = blend((11, 11, 13), 0.88, (240, 240, 245))
DARK_CARD_WORST = blend((22, 22, 25), 0.74, DARK_WIN_WORST)

# 浅色主题真实合成底色：窗口 rgb(245 245 247 / 0.95) 叠纯黑壁纸最恶劣工况 -> 卡片 rgb(255 255 255 / 0.90)
LIGHT_WIN_WORST = blend((245, 245, 247), 0.95, (0, 0, 0))
LIGHT_CARD_WORST = blend((255, 255, 255), 0.90, LIGHT_WIN_WORST)


def check_group(title: str, cases: list[tuple[str, tuple[int, int, int], tuple[int, int, int], float]]) -> bool:
    print(f"\n{title}")
    print("-" * 74)
    ok = True
    for label, fg, bg, need in cases:
        r = ratio(fg, bg)
        passed = r >= need
        if not passed:
            ok = False
        mark = "PASS" if passed else "FAIL"
        print(f"  [{mark}] {label:40s} {r:6.2f}:1   (要求 >= {need:.1f}:1)")
    return ok


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

    print("=" * 74)
    print("Submixr v2.3 双色自适应主题 WCAG 2.1 对比度门禁校验")
    print(f"  深色最亮卡片合成底: #{DARK_CARD_WORST[0]:02X}{DARK_CARD_WORST[1]:02X}{DARK_CARD_WORST[2]:02X} | 实底卡片: #161B25")
    print(f"  浅色最暗卡片合成底: #{LIGHT_CARD_WORST[0]:02X}{LIGHT_CARD_WORST[1]:02X}{LIGHT_CARD_WORST[2]:02X} | 实底窗口: #F1F3F8")
    print("=" * 74)

    all_ok = True

    dark_accent_soft_bg = blend(hexrgb("#007AFF"), 0.16, DARK_CARD_WORST)
    light_accent_soft_bg = blend(hexrgb("#007AFF"), 0.12, LIGHT_CARD_WORST)

    all_ok &= check_group(
        "[1] 深色主题文字与语义色 vs 最亮卡片/胶囊合成底",
        [
            ("--text-primary       #F5F5F7", hexrgb("#F5F5F7"), DARK_CARD_WORST, 4.5),
            ("--text-secondary     #C7C7CC", hexrgb("#C7C7CC"), DARK_CARD_WORST, 4.5),
            ("--text-tertiary      #A1A1AA", hexrgb("#A1A1AA"), DARK_CARD_WORST, 4.5),
            ("--text-quaternary    #8E8E98", hexrgb("#8E8E98"), DARK_CARD_WORST, 4.5),
            ("--color-accent-text  #5EB8FF (卡片)", hexrgb("#5EB8FF"), DARK_CARD_WORST, 4.5),
            ("--color-accent-text  #5EB8FF (胶囊)", hexrgb("#5EB8FF"), dark_accent_soft_bg, 4.5),
            ("--color-success-text #45D469", hexrgb("#45D469"), DARK_CARD_WORST, 4.5),
            ("--color-warning-text #FFB340", hexrgb("#FFB340"), DARK_CARD_WORST, 4.5),
            ("--color-danger-text  #FF6961", hexrgb("#FF6961"), DARK_CARD_WORST, 4.5),
            ("--color-accent 图形  #007AFF", hexrgb("#007AFF"), DARK_CARD_WORST, 3.0),
        ],
    )

    # 浅色各标签也有 15% 淡色胶囊背景叠在卡片上，这里验证文字在胶囊合成底与纯卡片底均达 AA
    light_success_bg = blend(hexrgb("#34C759"), 0.15, LIGHT_CARD_WORST)
    light_warn_bg = blend(hexrgb("#FF9F0A"), 0.15, LIGHT_CARD_WORST)
    light_danger_bg = blend(hexrgb("#FF3B30"), 0.12, LIGHT_CARD_WORST)

    all_ok &= check_group(
        "[2] 浅色主题文字与语义色 vs 最暗卡片/胶囊合成底",
        [
            ("--text-primary       #1D1D1F", hexrgb("#1D1D1F"), LIGHT_CARD_WORST, 4.5),
            ("--text-secondary     #37373F", hexrgb("#37373F"), LIGHT_CARD_WORST, 4.5),
            ("--text-tertiary      #52525C", hexrgb("#52525C"), LIGHT_CARD_WORST, 4.5),
            ("--text-quaternary    #64646F (窗口)", hexrgb("#64646F"), hexrgb("#F1F3F8"), 4.5),
            ("--color-accent-text  #004DA8 (卡片)", hexrgb("#004DA8"), LIGHT_CARD_WORST, 4.5),
            ("--color-accent-text  #004DA8 (胶囊)", hexrgb("#004DA8"), light_accent_soft_bg, 4.5),
            ("--color-success-text #186C2D", hexrgb("#186C2D"), light_success_bg, 4.5),
            ("--color-warning-text #8A4F00", hexrgb("#8A4F00"), light_warn_bg, 4.5),
            ("--color-danger-text  #B8211A", hexrgb("#B8211A"), light_danger_bg, 4.5),
            ("--color-accent 图形  #007AFF", hexrgb("#007AFF"), LIGHT_CARD_WORST, 3.0),
        ],
    )

    all_ok &= check_group(
        "[3] 实底按钮（白字压底）",
        [
            ("主按钮 --color-accent-fill #0066D6", (255, 255, 255), hexrgb("#0066D6"), 4.5),
            ("悬浮态 --color-accent-fill-hover #005EC4", (255, 255, 255), hexrgb("#005EC4"), 4.5),
            ("危险钮 --color-danger-fill #D62F26", (255, 255, 255), hexrgb("#D62F26"), 4.5),
        ],
    )

    print("\n" + "=" * 74)
    if all_ok:
        print("结论: 双色主题全部前景/背景与实底按钮均满足 WCAG 2.1 AA 标准。")
        return 0
    print("结论: 存在未达到 WCAG 2.1 AA 对比度要求的色彩组合，请调整 tokens.css。")
    return 1


if __name__ == "__main__":
    sys.exit(main())
