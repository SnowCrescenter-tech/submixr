// 在截图之前设置状态。仅操作开发服务的内存数据。
async (sc) => {
  const { api, BROWSER_MOCK } = await import("/src/lib/api.ts");
  if (!BROWSER_MOCK || window.__TAURI_INTERNALS__) throw new Error("仅允许在浏览器模拟环境执行");
  const get = (id) => document.querySelector(`[data-testid="${CSS.escape(id)}"]`);
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const assert = (value, message) => { if (!value) throw new Error(message); };
  const until = async (test, message) => {
    for (let i = 0; i < 100; i++) {
      if (test()) return;
      await wait(20);
    }
    throw new Error(message);
  };
  if (sc.id.startsWith("resize-")) {
    assert(innerWidth === sc.w && devicePixelRatio === sc.dpr, "视口或缩放不符");
    return `宽 ${innerWidth}，设备像素比 ${devicePixelRatio}`;
  }
  if (sc.id.startsWith("portable")) {
    document.documentElement.style.setProperty("--font-sans", "system-ui, sans-serif");
    await document.fonts.ready;
    assert(get("ws-theme-toggle").getBoundingClientRect().right < get("ws-top-nav").getBoundingClientRect().left,
      "控制区与导航重叠");
    const prohibited = ["btn-restart-admin", "privilege-badge-user", "switch-autostart-admin",
      "settings-driver-health-card", "btn-open-win-sound", "ws-nav-bluetooth", "devices-tab-bluetooth"];
    assert(!prohibited.some(get), "缺少平台能力时仍在呈现专用操作");
    assert(!window.__mockCalls.some(({ cmd }) =>
      ["get_driver_health", "get_virtual_audio_status", "get_bt_sink_status",
        "list_bluetooth_audio_devices"].includes(cmd)), "查询了不支持的能力");
    return "左侧控制区、系统字体与能力缺失检查通过";
  }
  if (sc.id === "promoted-features") {
    const settings = await api.getAppSettings();
    assert(!settings.experimental_bt_sink && !settings.experimental_audio_devices && !settings.bt_sink_enabled,
      "测试初始状态应保持旧版开关与接收服务关闭");
    assert(get("ws-nav-devices") && get("ws-nav-bluetooth"), "默认入口未显示");
    assert(get("settings-experimental-card") && get("settings-experimental-empty"), "缺少实验区域空状态");
    assert(!get("switch-experimental-bt-sink") && !get("switch-experimental-audio-devices"), "旧开关仍在界面显示");
    await api.setBtSinkActive(true);
    await api.setExperimentalBtSink(false);
    await api.setExperimentalAudioDevices(false);
    assert((await api.getBtSinkStatus()).active, "旧版开关影响接收服务");
    await api.setBtSinkActive(false);
    get("ws-nav-devices").click();
    await until(() => get("device-battery-pill"), "默认电量不可见");
    get("ws-nav-bluetooth").click();
    await until(() => get("ws-nav-bluetooth")?.getAttribute("aria-current") === "page", "接收页跳转失败");
    assert(!(await api.getBtSinkStatus()).active, "打开页面不应开启蓝牙接收");
    return "正式入口、实验区域、旧接口兼容与接收启停通过";
  }
  if (sc.id === "bluetooth-audio-controls") {
    const card = (id) => document.querySelector('[data-testid="bluetooth-device-card"][data-device-id="' + id + '"]');
    const action = (id, verb) => card(id)?.querySelector('[data-testid="btn-' + verb + '-bluetooth"]');
    const audioCalls = () => window.__mockCalls.filter(({ cmd }) => cmd === "set_bluetooth_audio_connected");
    const headset = "bt-headset", speaker = "bt-speaker";
    const playback = get("devices-tab-render");
    playback.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    await until(() => action(headset, "disconnect") && action(speaker, "connect"), "蓝牙键盘导航或设备状态错误");
    assert(document.querySelectorAll('[data-testid="bluetooth-device-card"]').length === 2, "耳机端点未合并");
    const appRoute = async () => (await api.listApps()).find((app) => app.exe_name === "Discord.exe");
    const initial = (await appRoute()).effective_targets[0];
    assert(initial.endpoint_id === card(headset).dataset.endpointId, "预设路由未使用蓝牙耳机");
    const disconnect = action(headset, "disconnect");
    disconnect.click();
    disconnect.click();
    await until(() => action(headset, "connect") && !action(headset, "connect").disabled, "断开后未保留配对");
    assert(audioCalls().length === 1 && audioCalls()[0].args.deviceId === headset, "重复断开或目标错误");
    assert((await appRoute()).route_mode === "fallback", "离线时未回退默认设备");
    action(headset, "connect").click();
    action(speaker, "connect").click();
    await until(() => [headset, speaker].every((id) => action(id, "disconnect") && card(id).querySelector(".msl-bar")),
      "两台设备未独立上线");
    assert(audioCalls().length === 3 && !(await api.getBtSinkStatus()).active, "误操作接收服务或请求次数异常");
    const restored = (await appRoute()).effective_targets[0];
    assert(restored.endpoint_id === initial.endpoint_id && restored.gain === initial.gain && restored.delay_ms === initial.delay_ms,
      "重连后未恢复耳机路由、增益或延迟");
    assert(!window.__mockCalls.some(({ cmd }) => cmd === "set_audio_device_enabled"), "断开蓝牙不应禁用音频端点");
    get("devices-tab-capture").click();
    const mic = () => document.querySelector('[data-testid="managed-device-card"][data-device-id="bt-headset"]');
    await until(mic, "录音端点未与耳机关联");
    mic().querySelector(".device-toggle-btn").click();
    await until(() => mic()?.querySelector('[data-testid="btn-disconnect-bluetooth"]'), "录音页缺少快捷操作");
    get("devices-tab-bluetooth").click();
    await until(() => card(speaker)?.querySelector(".msl-bar") && card(headset)?.querySelector(".msl-bar"), "切页后未恢复音量条");
    await wait(350);
    return "键盘切换、多端点合并、断开防重、保留配对、并发连接及麦克风快捷操作通过";
  }
  if (sc.id === "bluetooth-audio-recovery") {
    get("devices-tab-bluetooth").click();
    const speaker = () => document.querySelector('[data-device-id="bt-speaker"]');
    const button = (name) => speaker()?.querySelector('[data-testid="btn-' + name + '-bluetooth"]');
    await until(() => button("connect") && !button("connect").disabled, "音箱不可连接");
    const change = api.setBluetoothAudioConnected;
    api.setBluetoothAudioConnected = async () => { throw new Error("蓝牙连接超时"); };
    button("connect").click();
    await until(() => document.body.innerText.includes("蓝牙连接超时") && !button("connect")?.disabled,
      "请求超时后未提示或未恢复操作");
    assert(button("connect") && !speaker().querySelector(".msl-bar"), "连接失败后误报音箱已经上线");
    api.setBluetoothAudioConnected = change;
    // 模拟从 Windows 设置里切换连接。应用的设备页只能通过系统事件得知变化。
    await change("bt-speaker", true);
    await until(() => button("disconnect") && speaker().querySelector(".msl-bar"), "未同步系统连接事件");
    await change("bt-speaker", false);
    await until(() => button("connect") && !speaker().querySelector(".msl-bar"), "未同步系统断开事件");
    const start = window.__mockCalls.length;
    window.dispatchEvent(new CustomEvent("submixr-mock:routes-updated", { detail: "sessions" }));
    await wait(300);
    assert(!window.__mockCalls.slice(start).some(({ cmd }) => cmd === "list_bluetooth_audio_devices"),
      "仅应用会话变化时重复读取蓝牙");
    get("btn-refresh-devices").click();
    await until(() => !document.body.innerText.includes("蓝牙连接超时"), "刷新后未清除提示");
    return "超时提示、失败恢复、系统连接状态同步和无关事件过滤通过";
  }
  if (sc.id === "bluetooth-audio-unavailable") {
    const { devices } = await api.listBluetoothAudioDevices();
    api.listBluetoothAudioDevices = async () => ({
      radio_available: false,
      devices: devices.map((device) => ({ ...device, connected: false, endpoint_ids: [] })),
    });
    get("devices-tab-bluetooth").click();
    await until(() => get("bluetooth-unavailable") && get("btn-bluetooth-settings-fallback"), "未提供系统设置入口");
    assert(!get("btn-connect-bluetooth") && !get("btn-disconnect-bluetooth"), "蓝牙关机时仍能发出连接操作");
    get("btn-bluetooth-settings-fallback").click();
    await until(() => window.__mockCalls.some(({ cmd }) => cmd === "open_bt_system_settings"), "系统蓝牙设置未打开");
    return "蓝牙关闭时保留配对记录，替换为系统设置入口";
  }
  if (sc.id === "dropdown") {
    const trigger = get("settings-cable-count-select-trigger");
    trigger.focus();
    trigger.click();
    await wait(100);
    trigger.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    await wait(120);
    assert(document.querySelector(".sel-menu"), "下拉菜单未展开");
    return "最小窗口展开通道菜单";
  }
  if (sc.id === "picker") {
    get("grid-output-trigger-Discord.exe").click();
    await until(() => get("grid-output-picker")?.open, "快捷选择未展开");
    return "多选清单含离线目标";
  }
  const refresh = () => document.querySelector('[aria-label="刷新应用列表"]').click();
  if (sc.id === "long-muted") {
    const read = api.listApps;
    api.listApps = async () => (await read()).map((app) => app.exe_name === "Discord.exe" ? {
      ...app, display_name: "录音工作站与多声道混音监听".repeat(6), session_muted: true,
    } : app);
    refresh();
    await until(() => document.body.innerText.includes("录音工作站"), "未展示长名称");
    return "长应用名与静音并列";
  }
  if (sc.id === "retry") {
    await until(() => get("workspace-load-error"), "首次读取失败未提示");
    assert(get("apps-load-state") && !get("apps-empty-state"), "首次错误被误报为空列表");
    window.__mockAppsEmpty(true);
    get("workspace-load-error").querySelector("button").click();
    await until(() => get("apps-empty-state") && !get("workspace-load-error"), "重试后未显示真实空列表");
    assert(!get("apps-clear-search-btn"), "真实空列表误报搜索无结果");
    window.__mockAppsEmpty(false);
    refresh();
    await until(() => get("apps-list-view"), "应用列表未恢复");
    const input = get("apps-search-input");
    input.value = "找不到的测试应用";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await until(() => get("apps-clear-search-btn"), "搜索无结果未提示");
    get("apps-clear-search-btn").click();
    await until(() => get("apps-list-view"), "清空搜索未恢复");
    return "首次失败、重试、空列表及搜索无结果状态正确";
  }
  if (sc.id === "detail-order") {
    const rows = () => [...document.querySelectorAll(".target-row")];
    const order = () => rows().map((row) => row.dataset.testid).join("|");
    const initial = order();
    const app = (await api.listApps()).find((a) => a.exe_name === "Discord.exe");
    assert(rows()[0].dataset.testid === "detail-device-" + app.effective_targets[0].endpoint_id,
      "当前输出未排在首行");
    assert(rows()[0].getBoundingClientRect().bottom <= innerHeight, "首屏看不到当前输出控件");
    const toggle = rows().map((row) => row.querySelector("input[type=checkbox]")).find((box) => !box.checked);
    toggle.click();
    await until(() => toggle.checked && !toggle.disabled, "新增设备未生效");
    assert(initial === order(), "新增设备后列表跳位");
    toggle.click();
    await until(() => !toggle.checked && !toggle.disabled, "取消选择未生效");
    assert(initial === order(), "取消设备后列表跳位");
    return "首行显示实际输出设备，勾选及取消保持原位";
  }
  if (sc.id === "meter-recovery") {
    const { clearMeterPeaks, ingestMeterFrame, outputPeak, micPeak, sessionPeak, POLL_MS } =
      await import("/src/lib/telemetry.ts?isolated");
    const frame = (seq) => {
      const data = new DataView(new ArrayBuffer(24));
      data.setUint32(0, seq, true);
      data.setFloat32(4, 0.25, true);
      data.setFloat32(8, 0.5, true);
      data.setUint32(12, 1, true);
      data.setUint32(16, 12, true);
      data.setFloat32(20, 0.75, true);
      return ingestMeterFrame(data.buffer);
    };
    assert(frame(0xffffffff) && frame(0) && !frame(0) && !frame(0xffffffff), "回绕或旧帧判断错误");
    assert(outputPeak() === 0.25 && micPeak() === 0.5 && sessionPeak(12) === 0.75, "峰值串台");
    clearMeterPeaks();
    assert(!outputPeak() && !micPeak() && !sessionPeak(12), "停止后旧峰值仍可读取");
    assert(!frame(0) && !frame(0xffffffff) && frame(1), "清空峰值时丢失消费序号");
    await wait(POLL_MS * 4);
    assert(!outputPeak() && !sessionPeak(12), "断流后仍保留旧峰值");
    assert(frame(2) && outputPeak() === 0.25, "断流恢复未唤醒");
    return "电平序号回绕、乱序、断流衰减与恢复通过";
  }
  if (sc.id === "bluetooth-resume") {
    const { decodeMeterFrame } = await import("/src/lib/telemetry.ts");
    const source = (await api.listApps()).find(app => app.is_bluetooth);
    assert(source, "已连接的设备缺少蓝牙音源");
    const meter = () => get("bt-source-meter");
    const hasPeak = async () => decodeMeterFrame(await api.pollMeter()).sessions
      .some(row => row.hash === source.hash && row.peak > 0);
    const row = () => get("bt-device-row");
    assert(meter() && await hasPeak(), "音源未生成独立电平");
    row().querySelector("button").click();
    await until(() => !meter() && row().innerText.includes("就绪"), "断开后未清除旧音源控件");
    assert(!await hasPeak(), "断开后仍保留旧音源电平");
    row().querySelector("button").click();
    await until(() => meter() && row().innerText.includes("已连接") && !row().querySelector("button").disabled,
      "重新连接后未恢复独立音量");
    assert(await hasPeak(), "重新连接后没有电平");
    // 连接提示刚挂载时仍处于透明的起始帧，待淡入完成后再审计文字对比度。
    await until(() => {
      const toast = get("toast-item");
      return toast?.innerText.includes("蓝牙音频已连接") && getComputedStyle(toast).opacity === "1" &&
        !toast.getAnimations().length;
    }, "蓝牙重连成功提示未完整显示");
    return "蓝牙独立电平、断开清理与重新连接通过";
  }
  if (sc.id === "meter-scheduling") {
    const { meterStore, POLL_MS } = await import("/src/lib/telemetry.ts");
    const original = api.pollMeter;
    const originalStream = api.streamMeter;
    const display = (show) => {
      window.__run = window.__visible = show;
      if (show) window.__scheduleTick();
      else if (window.__rafId) {
        cancelAnimationFrame(window.__rafId);
        window.__rafId = 0;
      }
      for (const notify of [...window.__visListeners]) notify(show);
    };
    const levels = () => [...document.querySelectorAll(".msl-level")];
    const silent = () => levels().every(el => el.style.transform === "scaleX(0)");
    let calls = 0;
    let release;
    let slow = false;
    const checkFirstPoll = (start) => {
      const requests = window.__mockCalls.slice(start).filter(call => call.cmd === "poll_meter");
      assert(requests[0]?.args?.fresh === true, "恢复首帧未要求重新采样");
      assert(requests.slice(1).every(call => !call.args?.fresh), "连续取帧时重复请求强制采样");
    };
    api.pollMeter = async (fresh) => {
      calls++;
      if (!slow) return original(fresh);
      return new Promise(resolve => { release = resolve; });
    };
    try {
      display(false);
      const initial = window.__mockCalls.length;
      display(true);
      display(true);
      await until(() => levels().length > 1 && !silent(), "电平未开始显示");
      const first = window.__frames;
      const start = calls;
      const t0 = performance.now();
      await wait(POLL_MS * 12);
      const polls = calls - start;
      const frames = window.__frames - first;
      assert(polls > 3 && polls <= Math.ceil((performance.now() - t0) / POLL_MS) + 1, "窗口重复轮询");
      assert(frames > 2 && frames <= polls + 2, "同一份采样触发持续重绘");
      checkFirstPoll(initial);

      const readApps = api.listApps;
      const changed = () => window.dispatchEvent(new CustomEvent("submixr-mock:apps-updated"));
      const app = (await readApps()).find(row => row.exe_name === "Discord.exe");
      const row = () => get("app-row-Discord.exe");
      try {
        api.listApps = async () => [{ ...app, hash: 0, session_count: 0, active: false,
          has_session: false, session_state: "standby" }];
        changed();
        await until(() => levels().length === 1 && row()?.querySelector("input[type=range]")?.disabled,
          "未进入待机应用列表");
        const last = calls;
        await wait(POLL_MS * 3);
        row().click();
        await until(() => get("detail-session-volume")?.querySelector("input")?.disabled, "未进入待机详情");
        await wait(POLL_MS * 3);
        assert(calls === last, "待机列表或详情仍在取帧");
        const restarted = window.__mockCalls.length;
        api.listApps = readApps;
        changed();
        await until(() => calls > last && !silent(), "待机转有声时未恢复");
        checkFirstPoll(restarted);
        get("detail-back-btn").click();
        await until(() => levels().length > 1 && !silent(), "未回到列表");
      } finally {
        api.listApps = readApps;
      }

      slow = true;
      await until(() => release, "未进入慢请求");
      const blocked = calls;
      await until(silent, "取帧阻塞后电平没有衰减");
      await wait(800);
      const settled = window.__frames;
      await wait(POLL_MS * 4);
      assert(window.__frames === settled && calls === blocked, "静音未休眠或慢请求堆积");
      display(false);
      const seq = meterStore.seq;
      release(await original());
      await wait(POLL_MS * 3);
      assert(meterStore.seq === seq && calls === blocked && window.__frames === settled,
        "隐藏后仍在取帧或接收过期结果");
      slow = false;
      const restored = window.__mockCalls.length;
      display(true);
      await until(() => !silent(), "恢复后电平未唤醒");
      checkFirstPoll(restored);
      get("ws-nav-settings").click();
      await until(() => !levels().length, "设置页仍保留电平条");
      assert(!meterStore.outputPeak && !meterStore.micPeak && !meterStore.sessions.size,
        "最后一条电平卸载后仍保留旧峰值");
      const unloaded = calls;
      await wait(POLL_MS * 4);
      assert(calls === unloaded, "最后一条电平卸载后仍在轮询");

      const focusStart = window.__mockCalls.length;
      await Promise.all([api.setMeterFocus("a", null), api.setMeterFocus("a", null)]);
      await api.setMeterFocus("a", null);
      await api.setMeterFocus("a", "b");
      const focus = window.__mockCalls.slice(focusStart).filter(call => call.cmd === "set_meter_focus");
      assert(focus.length === 2 && focus[1].args.inputId === "b", "重复监测请求未合并或输入切换丢失");
      await api.setMeterFocus(null, null);

      // 让旧请求跨过一次定时轮询和窗口隐藏，确认恢复后的新状态不会被覆盖。
      const readMic = api.getMicChainStatus;
      const sample = await readMic();
      let micCalls = 0;
      let finishOld;
      api.getMicChainStatus = async () => {
        if (++micCalls === 1) return new Promise(resolve => { finishOld = resolve; });
        return { ...sample, endpoint_label: "恢复后的输入" };
      };
      try {
        get("settings-tab-denoise").click();
        await until(() => finishOld, "降噪页未立即获取麦克风状态");
        await wait(700);
        assert(micCalls === 1, "重复首帧或慢请求堆积");
        display(false);
        display(true);
        const fresh = () => get("dsp-panel")?.innerText.includes("恢复后的输入");
        await until(fresh, "重显后没有立即恢复麦克风状态");
        finishOld({ ...sample, endpoint_label: "过期的输入" });
        await wait(50);
        assert(fresh(), "迟到的麦克风状态覆盖了新状态");
      } finally {
        api.getMicChainStatus = readMic;
      }
      const remounted = window.__mockCalls.length;
      get("ws-nav-apps").click();
      await until(() => levels().length && !silent(), "回到应用列表后未重新取帧");
      checkFirstPoll(remounted);
      display(false);
      const streams = [];
      api.streamMeter = (send, end, idle, sources) => {
        const stream = { send, end, idle, sources, closed: false };
        streams.push(stream);
        return () => { stream.closed = true; };
      };
      const beforeStream = calls;
      display(true);
      display(true);
      assert(streams.length === 1, "重复创建电平通道");
      const sources = streams[0].sources;
      assert(sources.sessions && !sources.output && !sources.mic, "应用列表不应订阅麦克风或输出端点");
      streams[0].send(await original(true));
      await until(() => !silent(), "通道首帧未显示");
      const zeroFrame = async () => {
        const frame = await original();
        const bytes = new DataView(frame);
        bytes.setFloat32(4, 0, true);
        bytes.setFloat32(8, 0, true);
        for (let offset = 20; offset < frame.byteLength; offset += 8) bytes.setFloat32(offset, 0, true);
        streams[0].send(frame);
      };
      await zeroFrame();
      assert(!streams[0].idle(), "峰值尚在衰减时不应合并帧");
      for (let i = 0; i < 50 && !streams[0].idle(); i++) {
        await wait(POLL_MS);
        await zeroFrame();
      }
      assert(streams[0].idle() && silent(), "峰值归零后未进入空闲状态");
      const atRest = window.__frames;
      await wait(POLL_MS * 3);
      await zeroFrame();
      assert(!streams[0].closed && window.__frames === atRest, "静音保活引发断流或重绘");
      streams[0].send(await original());
      await until(() => !silent(), "静音后首个有声帧未及时唤醒电平");
      assert(calls === beforeStream, "通道正常时仍在单帧轮询");
      display(false);
      display(true);
      const last = meterStore.seq;
      streams[0].send(await original());
      streams[0].end();
      assert(streams[0].closed && !streams[1].closed && meterStore.seq === last && calls === beforeStream,
        "旧通道的帧或关闭通知干扰了恢复后的窗口");
      streams[1].send(await original());
      streams[1].end();
      await until(() => streams[1].closed && calls > beforeStream, "断流没有回退到逐帧读取");
      display(false);
      const beforeStall = calls;
      display(true);
      await until(() => streams[2].closed && calls > beforeStall, "通道无响应后未能主动恢复");
      return `多条电平共用 ${polls} 次取帧与 ${frames} 次绘制，阻塞、隐藏和页面切换通过`;
    } finally {
      display(false);
      api.pollMeter = original;
      api.streamMeter = originalStream;
    }
  }
  if (sc.id === "failure") {
    api.listPhysicalOutputs = async () => { throw new Error("模拟输出读取失败"); };
    refresh();
    await until(() => get("workspace-load-error"), "未提示输出设备读取失败");
    assert(get("apps-list-view"), "局部错误清空了应用列表");
    return "单项错误保留应用列表";
  }
  if (sc.id === "observers") {
    // 只跟踪测试启动后新建的观察器，切换分类时也要计入 disconnect。
    const Native = window.ResizeObserver;
    const tracked = new Map();
    window.ResizeObserver = class extends Native {
      observe(node, options) {
        if (!tracked.has(this)) tracked.set(this, new Set());
        tracked.get(this).add(node);
        super.observe(node, options);
      }
      unobserve(node) {
        tracked.get(this)?.delete(node);
        super.unobserve(node);
      }
      disconnect() {
        tracked.delete(this);
        super.disconnect();
      }
    };
    try {
      get("view-mode-grid").click();
      await until(() => get("apps-grid-view"), "网格未加载");
      const targets = () => [...tracked.values()].flatMap((set) => [...set]);
      const before = targets().length;
      assert(before > 1, "没有捕获滚动区观察器");
      for (let i = 0; i < 20; i++) {
        const input = get("apps-search-input");
        input.value = i % 2 ? "" : "Discord";
        input.dispatchEvent(new Event("input", { bubbles: true }));
        await wait(12);
        assert(targets().every((node) => node.isConnected), "仍在观察已移除的节点");
      }
      assert(targets().length === before, "搜索后观察目标数增长");
      get("ws-nav-settings").click();
      for (const tab of ["engine", "general", "appearance", "general"]) {
        await wait(50);
        get("settings-tab-" + tab).click();
      }
      await wait(80);
      assert(targets().every((node) => node.isConnected), "设置切换未清理观察器");
      get("ws-nav-apps").click();
      await wait(160);
      assert(targets().length === before, "返回应用列表后观察器未收敛");
      return `20 次筛选与 4 次设置切换，观察目标 ${before} → ${targets().length}，已移除节点为零`;
    } finally {
      window.ResizeObserver = Native;
    }
  }
  if (sc.id === "scene-roundtrip") {
    const name = "回归测试方案";
    const fill = (input, value) => {
      input.value = value;
      input.dispatchEvent(new Event("input", { bubbles: true }));
    };
    const open = () => get("profile-menu-btn").click();
    const panel = () => get("profile-popover-menu");
    const row = () => panel().querySelector('[aria-label="' + name + '"]');
    open();
    await until(() => get("scene-item-row"), "场景清单未加载");
    get("scene-save-trigger").click();
    await wait(20);
    const form = get("scene-save-form");
    fill(form.querySelector("input"), name);
    await wait(20);
    form.querySelector(".btn-primary").click();
    await wait(120);
    if (!panel()) open();
    await until(row, "保存后找不到方案");
    // 捕获复制内容，避免实际读写剪贴板。
    let json = "";
    Object.defineProperty(navigator, "clipboard", {
      configurable: true, value: { writeText: async (text) => { json = text; } },
    });
    row().querySelector('[data-testid="scene-more-btn"]').click();
    await wait(20);
    const copy = [...get("scene-context-menu").querySelectorAll("button")].find((b) => b.innerText.includes("分享"));
    copy.click();
    await until(() => json, "分享配置未导出");
    assert(JSON.parse(json).name === name, "导出方案错误");
    panel().querySelector('[title^="导入分享配置"]').click();
    await wait(20);
    const importForm = get("scene-import-form");
    const submit = async (value) => {
      fill(importForm.querySelector("textarea"), value);
      await wait(20);
      importForm.querySelector(".btn-primary").click();
      await wait(100);
    };
    await submit("{");
    assert(panel().querySelectorAll('[role="alert"]').length === 1, "失败提示丢失或重复");
    await submit(json);
    assert(panel().innerText.includes(name + " (导入)"), "重试导入失败");
    row().querySelector("button").click();
    await until(() => !panel() && get("profile-menu-btn").innerText.includes(name), "应用后方案名未更新");
    await wait(200);
    get("app-row-Discord.exe").click();
    await wait(50);
    get("detail-back-btn").click();
    await wait(80);
    assert(get("profile-menu-btn").innerText.includes(name), "从详情返回丢失方案");
    return "保存、分享、错误重试、导入及应用后返回通过";
  }
  if (sc.id === "refresh") {
    get("profile-menu-btn").click();
    await until(() => get("scene-item-row"), "未加载场景");
    const calls = window.__mockCalls;
    const start = calls.length;
    get("scene-item-row").querySelector("button").click();
    await until(() => calls.slice(start).some((v) => v.cmd === "list_apps"), "应用后未刷新");
    await wait(160);
    const expected = ["apply_profile", "refresh_sessions", "get_app_settings", "list_apps",
      "list_physical_outputs", "get_matrix_status", "get_virtual_audio_status", "get_bt_sink_status"];
    const counts = expected.map((cmd) => calls.slice(start).filter((v) => v.cmd === cmd).length);
    assert(counts.every((count) => count === 1), `场景调用数异常 ${counts}`);
    const routeUpdate = detail => window.dispatchEvent(new CustomEvent("submixr-mock:routes-updated", { detail }));
    const beforeSessions = calls.length;
    const countSince = cmd => calls.slice(beforeSessions).filter(v => v.cmd === cmd).length;
    routeUpdate("sessions");
    routeUpdate("sessions");
    await until(() => countSince("get_matrix_status"), "会话变更未刷新通道");
    assert(countSince("list_physical_outputs") === 0 && countSince("list_apps") === 1,
      "纯会话变更重复枚举了设备或遗漏应用");
    await wait(80);
    routeUpdate("sessions");
    routeUpdate();
    routeUpdate("sessions");
    await until(() => countSince("list_physical_outputs"), "合并事件时丢失设备变更");
    await wait(80);
    assert(countSince("list_physical_outputs") === 1 && countSince("list_apps") === 2,
      "会话和设备合并刷新次数异常");
    const read = api.listApps;
    let resume;
    let seen = 0;
    api.listApps = async () => {
      const index = ++seen;
      const rows = await read();
      if (index === 1) await new Promise((resolve) => { resume = resolve; });
      return rows.map((app) => ({ ...app, display_name: index === 1 ? "过期结果" : "最新结果" }));
    };
    const update = () => window.dispatchEvent(new CustomEvent("submixr-mock:apps-updated"));
    update();
    await until(() => resume, "未发出局部读取");
    update();
    update();
    resume();
    await wait(8);
    assert(!document.body.innerText.includes("过期结果"), "显示了旧快照");
    await until(() => document.body.innerText.includes("最新结果"), "未追补最新结果");
    assert(seen === 2, "重复读取应用");
    api.listApps = read;
    update();
    await wait(120);
    return "应用方案 1 次，扫描与六项读取各 1 次。在途连发两次变更只补读一次，无旧结果回写";
  }
  throw new Error("缺少场景断言");
}
