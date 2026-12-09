// Submixr 轻量适配桩文件（2026-12-09）：
// 适配自 krisgfx9/Wireless-Device-Battery-Monitor (GPL-3.0)，Submixr 不使用上游诊断报告模块。
#pragma once

#include <string>

namespace report {

inline std::wstring DumpExtras() {
    return L"";
}

}  // namespace report
