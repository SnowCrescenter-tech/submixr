//! Windows 计划任务 XML 构建与读取解析工具。

use std::path::Path;

use crate::app_settings::normalize_delay_secs;

/// 内部解析的计划任务 XML 状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskXmlInfo {
    /// 是否设置了 `HighestAvailable` 最高可用权限级别。
    pub run_as_admin: bool,
    /// 开机登录触发延迟秒数（0 / 15 / 30）。
    pub delay_secs: u32,
}

/// XML 特殊字符转义。
#[must_use]
pub fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 生成符合 Task Scheduler 1.2 规范的任务 XML（UTF-16 文本内容）。
#[must_use]
pub fn build_task_xml(
    exe_path: &Path,
    user_id: &str,
    run_as_admin: bool,
    delay_secs: u32,
) -> String {
    let delay = normalize_delay_secs(delay_secs);
    let run_level = if run_as_admin {
        "HighestAvailable"
    } else {
        "LeastPrivilege"
    };
    let delay_xml = if delay > 0 {
        format!("\n      <Delay>PT{delay}S</Delay>")
    } else {
        String::new()
    };
    let escaped_user = escape_xml_text(user_id);
    let escaped_cmd = escape_xml_text(&exe_path.to_string_lossy());
    let work_dir = exe_path
        .parent()
        .map(|p| escape_xml_text(&p.to_string_lossy()))
        .unwrap_or_default();

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <RegistrationInfo>\r\n\
    <Author>Submixr</Author>\r\n\
    <Description>Submixr 音频控制中心开机自启动任务</Description>\r\n\
  </RegistrationInfo>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <Enabled>true</Enabled>{delay_xml}\r\n\
      <UserId>{escaped_user}</UserId>\r\n\
    </LogonTrigger>\r\n\
  </Triggers>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <UserId>{escaped_user}</UserId>\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>{run_level}</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <AllowHardTerminate>true</AllowHardTerminate>\r\n\
    <StartWhenAvailable>true</StartWhenAvailable>\r\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
    <IdleSettings>\r\n\
      <StopOnIdleEnd>false</StopOnIdleEnd>\r\n\
      <RestartOnIdle>false</RestartOnIdle>\r\n\
    </IdleSettings>\r\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
    <Enabled>true</Enabled>\r\n\
    <Hidden>false</Hidden>\r\n\
    <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
    <WakeToRun>false</WakeToRun>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>7</Priority>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>\"{escaped_cmd}\"</Command>\r\n\
      <Arguments>--autostart</Arguments>\r\n\
      <WorkingDirectory>{work_dir}</WorkingDirectory>\r\n\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    )
}

/// 解析 `schtasks /Query /XML` 输出字节流（自动识别 UTF-16LE BOM / 无 BOM UTF-16 与 UTF-8）。
#[must_use]
pub fn decode_schtasks_output(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.len() >= 4 && bytes[1] == 0 && bytes[3] == 0 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// 提取 XML 中 `<Tag>...</Tag>` 内容。
fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim())
}

/// 从任务 XML 解析运行权限级别与延迟秒数。
#[must_use]
pub fn parse_task_xml(xml: &str) -> TaskXmlInfo {
    let run_as_admin = extract_xml_tag(xml, "RunLevel")
        .map(|v| v.eq_ignore_ascii_case("HighestAvailable"))
        .unwrap_or(false);
    let raw_delay = extract_xml_tag(xml, "Delay")
        .and_then(|v| {
            let trimmed = v.trim();
            let inner = trimmed
                .strip_prefix("PT")
                .or_else(|| trimmed.strip_prefix("pt"))?;
            let digits = inner
                .strip_suffix('S')
                .or_else(|| inner.strip_suffix('s'))?;
            digits.parse::<u32>().ok()
        })
        .unwrap_or(0);
    let delay_secs = if raw_delay == 0 {
        0
    } else {
        normalize_delay_secs(raw_delay)
    };
    TaskXmlInfo {
        run_as_admin,
        delay_secs,
    }
}

/// 按 UTF-16LE BOM 格式把计划任务 XML 写入临时文件，满足 `schtasks /Create /XML` 编码要求。
pub(super) fn write_utf16_le_bom(path: &Path, content: &str) -> Result<(), String> {
    let mut bytes = Vec::with_capacity(2 + content.len() * 2);
    bytes.push(0xFF);
    bytes.push(0xFE);
    for unit in content.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|e| format!("写入计划任务配置失败：{e}"))
}
