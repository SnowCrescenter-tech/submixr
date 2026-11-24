//! 本地时间与时间戳读取辅助。

/// 返回本地精确时间三元组：`(YYYYMMDD, "YYYY-MM-DD HH:MM:SS.mmm", "YYYYMMDD-HHMMSS")`。
#[cfg(windows)]
#[must_use]
pub fn local_date_and_timestamp() -> (String, String, String) {
    use windows::Win32::System::SystemInformation::GetLocalTime;

    // SAFETY: `GetLocalTime` 无指针入参，按值返回 `SYSTEMTIME`。
    let st = unsafe { GetLocalTime() };
    let date = format!("{:04}{:02}{:02}", st.wYear, st.wMonth, st.wDay);
    let compact = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    );
    let ts = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    );
    (date, ts, compact)
}

/// 返回本地精确时间三元组（非 Windows 环境占位实现）。
#[cfg(not(windows))]
#[must_use]
pub fn local_date_and_timestamp() -> (String, String, String) {
    (
        "19700101".to_string(),
        "1970-01-01 00:00:00.000".to_string(),
        "19700101-000000".to_string(),
    )
}

/// 返回当前 Unix 纪元毫秒数，常用于生成唯一临时文件名后缀。
#[must_use]
pub fn unix_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
