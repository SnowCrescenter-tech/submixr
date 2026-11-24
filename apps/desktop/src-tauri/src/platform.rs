//! Windows 平台基础工具集（宽字符、COM 守卫、注册表、进程/提权、本地时间）。
//!
//! 统一消除跨模块重复的 Win32/COM/Process 样板代码。

pub mod com;
pub mod process;
pub mod registry;
pub mod time;
pub mod win_str;
