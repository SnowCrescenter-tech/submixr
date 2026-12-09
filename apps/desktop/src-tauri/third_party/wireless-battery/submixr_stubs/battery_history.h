// Submixr 轻量适配桩文件（2026-12-09）：
// 适配自 krisgfx9/Wireless-Device-Battery-Monitor (GPL-3.0)，用于在不引入上游 GUI/历史落盘模块的情况下编译驱动核心。
#pragma once

#include <set>
#include <string>

namespace battery_history {

inline const std::set<std::wstring>& KeysAtStartup() {
    static const std::set<std::wstring> kEmpty;
    return kEmpty;
}

}  // namespace battery_history
