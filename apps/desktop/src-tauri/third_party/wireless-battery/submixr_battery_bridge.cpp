// Submixr 无线外设电量监测 C ABI 桥接层（2026-12-09）。
// 基于 krisgfx9/Wireless-Device-Battery-Monitor（GNU GPL-3.0）驱动核心封装，
// 将 PollAllDevices() 结果序列化为 UTF-8 JSON 供 Rust 后台低频轮询线程安全消费。

#include <windows.h>
#include <objbase.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#include "src/devices.h"

namespace {

std::string WideToUtf8(const std::wstring& w) {
    if (w.empty()) return {};
    int needed = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    if (needed <= 0) return {};
    std::string out(static_cast<size_t>(needed), '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), needed, nullptr, nullptr);
    return out;
}

void AppendJsonEscaped(std::string& dst, const std::string& s) {
    dst.push_back('"');
    for (unsigned char ch : s) {
        switch (ch) {
            case '"':  dst += "\\\""; break;
            case '\\': dst += "\\\\"; break;
            case '\b': dst += "\\b";  break;
            case '\f': dst += "\\f";  break;
            case '\n': dst += "\\n";  break;
            case '\r': dst += "\\r";  break;
            case '\t': dst += "\\t";  break;
            default:
                if (ch < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned>(ch));
                    dst += buf;
                } else {
                    dst.push_back(static_cast<char>(ch));
                }
                break;
        }
    }
    dst.push_back('"');
}

const char* KindToStr(DeviceKind kind) {
    switch (kind) {
        case DeviceKind::Headset:    return "headset";
        case DeviceKind::Speaker:    return "speaker";
        case DeviceKind::Microphone: return "microphone";
        case DeviceKind::Mouse:      return "mouse";
        case DeviceKind::Keyboard:   return "keyboard";
        case DeviceKind::Gamepad:    return "gamepad";
        case DeviceKind::Phone:      return "phone";
        default:                     return "other";
    }
}

char* AllocCString(const std::string& s) {
    char* ptr = static_cast<char*>(std::malloc(s.size() + 1));
    if (!ptr) return nullptr;
    std::memcpy(ptr, s.data(), s.size());
    ptr[s.size()] = '\0';
    return ptr;
}

}  // namespace

extern "C" {

// 执行一次全量无线外设电量探测，返回堆分配的 UTF-8 JSON 数组（调用方须用 submixr_free_string 释放）。
char* submixr_poll_wireless_batteries_json() {
    HRESULT comHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    bool shouldUninit = (comHr == S_OK || comHr == S_FALSE);

    std::string json;
    json.reserve(4096);
    json.push_back('[');

    try {
        std::vector<DeviceStatus> list = PollAllDevices();
        bool first = true;
        for (const auto& d : list) {
            if (!d.connected || d.unsupported) continue;
            if (d.percent < 0 && d.batteries.empty() && d.levelText.empty()) continue;

            if (!first) json.push_back(',');
            first = false;

            json += "{\"key\":";
            AppendJsonEscaped(json, WideToUtf8(d.key));
            json += ",\"name\":";
            AppendJsonEscaped(json, WideToUtf8(d.name));
            json += ",\"via\":";
            AppendJsonEscaped(json, WideToUtf8(d.via));
            json += ",\"kind\":";
            AppendJsonEscaped(json, KindToStr(d.kind));
            json += ",\"percent\":";
            json += std::to_string(d.percent);
            json += ",\"detail\":";
            AppendJsonEscaped(json, WideToUtf8(d.detail));
            json += ",\"level_text\":";
            AppendJsonEscaped(json, WideToUtf8(d.levelText));
            json += ",\"charging\":";
            json += (d.charging ? "true" : "false");
            json += ",\"full\":";
            json += (d.full ? "true" : "false");
            json += ",\"asleep\":";
            json += (d.asleep ? "true" : "false");
            json += ",\"vid\":";
            json += std::to_string(static_cast<unsigned>(d.vid));
            json += ",\"batteries\":[";
            for (size_t i = 0; i < d.batteries.size(); ++i) {
                const auto& b = d.batteries[i];
                if (i > 0) json.push_back(',');
                json += "{\"name\":";
                AppendJsonEscaped(json, WideToUtf8(b.name));
                json += ",\"percent\":";
                json += std::to_string(b.percent);
                json += ",\"charging\":";
                json += (b.charging ? "true" : "false");
                json += ",\"full\":";
                json += (b.full ? "true" : "false");
                json.push_back('}');
            }
            json += "]}";
        }
    } catch (...) {
        json = "[]";
    }

    if (json.back() != ']') {
        json.push_back(']');
    }

    if (shouldUninit) {
        CoUninitialize();
    }
    return AllocCString(json);
}

void submixr_free_string(char* ptr) {
    if (ptr) {
        std::free(ptr);
    }
}

void submixr_shutdown_wireless_batteries() {
    try {
        ShutdownDevices();
    } catch (...) {
    }
}

}  // extern "C"
