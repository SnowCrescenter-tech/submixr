// 仅在本地开发服务的模拟页面运行。每个用例由审计脚本重新加载，禁止向原生后端写入。
async (scenario) => {
  const { api, BROWSER_MOCK } = await import("/src/lib/api.ts");
  if (!BROWSER_MOCK || window.__TAURI_INTERNALS__) throw new Error("交互回归仅限浏览器模拟环境");

  const wait = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
  const get = (id) => document.querySelector(`[data-testid="${CSS.escape(id)}"]`);
  const check = (ok, message) => { if (!ok) throw new Error(message); };
  async function until(test, message) {
    const deadline = performance.now() + 3000;
    while (!test()) {
      check(performance.now() < deadline, message);
      await wait(20);
    }
  }
  async function key(key, shiftKey = false) {
    document.activeElement.dispatchEvent(new KeyboardEvent("keydown", {
      key, shiftKey, bubbles: true, cancelable: true,
    }));
    await wait();
  }
  function input(el, value) {
    el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
  }
  const row = async (exe) => (await api.listApps()).find((app) => app.exe_name === exe);
  const original = { ...api };
  try {
    if (scenario === "apps") {
      const exe = "Discord.exe";
      const card = () => get("app-row-" + exe);
      const more = () => get("app-more-btn-" + exe);
      const menu = () => get("app-context-menu-" + exe);
      const trigger = async () => {
        more().dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
        await wait();
        more().click();
        await wait();
      };
      input(get("apps-search-input"), "Discord");
      await wait();
      card().click();
      await wait();
      get("detail-back-btn").click();
      await wait();
      check(get("apps-search-input").value === "Discord" && document.activeElement === card(),
        "F04 返回列表后丢失搜索或焦点");
      await trigger();
      check(menu(), "F05 更多菜单未打开");
      await trigger();
      check(!menu(), "F05 重复点击未收起菜单");

      // Discord 样本同时含离线设备、非默认增益与延迟。
      const before = await row(exe);
      await trigger();
      get("blacklist-app-btn-" + exe).click();
      await until(() => get("hide-app-dialog")?.open, "F01 未显示隐藏确认");
      get("hide-app-dialog").querySelector('[value="cancel"]').click();
      await wait(50);
      check(card() && !!(await row(exe)), "F01 取消后仍隐藏");
      await trigger();
      get("blacklist-app-btn-" + exe).click();
      await until(() => get("hide-app-dialog")?.open, "F01 二次确认未打开");
      get("detail-confirm-blacklist-btn").click();
      await until(() => !card() && document.querySelector(".toast-action-btn"), "F01 隐藏后无撤销入口");
      document.querySelector(".toast-action-btn").click();
      await until(card, "F01 撤销后应用未恢复");
      const after = await row(exe);
      check(before.multi_out_strategy === after.multi_out_strategy &&
        JSON.stringify(before.desired_targets) === JSON.stringify(after.desired_targets),
        "F01 撤销未还原全部路由参数");

      const opener = get("profile-menu-btn");
      opener.focus();
      opener.click();
      await until(() => get("profile-popover-menu")?.contains(document.activeElement), "F11 打开后焦点未进入抽屉");
      const first = document.activeElement;
      await key("Tab", true);
      check(get("profile-popover-menu").contains(document.activeElement) && document.activeElement !== first,
        "F11 反向切换未回到抽屉末项");
      await key("Tab");
      check(document.activeElement === first, "F11 正向切换未回到抽屉首项");
      await key("Escape");
      check(!get("profile-popover-menu") && document.activeElement === opener, "F11 关闭未恢复焦点");

      api.listApps = async () => { throw new Error("模拟应用列表暂时不可用"); };
      document.querySelector('[aria-label="刷新应用列表"]').click();
      await until(() => get("workspace-load-error"), "F07 读取失败未提示");
      check(card() && !get("apps-empty-state"), "F07 后台刷新失败清空了列表");
      api.listApps = original.listApps;
      get("workspace-load-error").querySelector("button").click();
      await until(() => !get("workspace-load-error") && card(), "F07 重试未恢复");
      return "搜索返回、菜单、隐藏撤销、抽屉焦点与刷新重试通过";
    }

    if (scenario === "grid") {
      const calls = [];
      let fail = false;
      api.setAppCustomRoute = async (...args) => {
        calls.push(args);
        if (fail) throw new Error("模拟设备断开");
        return original.setAppCustomRoute(...args);
      };
      const dialog = () => get("grid-output-picker");
      async function open(exe = "Spotify.exe") {
        get("grid-output-trigger-" + exe).click();
        await until(() => dialog()?.open, "V05 设备清单未打开");
      }
      const toggle = async (index) => {
        dialog().querySelectorAll("input")[index].click();
        await wait();
      };
      const selected = () => Array.from(dialog().querySelectorAll("input:checked"), (el) => el.value);
      const closed = () => until(() => !dialog(), "V05 设备清单未关闭");
      await open();
      const initial = selected();
      check(initial.length === 2, "V05 初始勾选不一致");
      await toggle(2);
      dialog().querySelector(".btn-secondary").click();
      await closed();
      await open();
      check(selected().length === 2, "V05 取消后保留了草稿");
      await toggle(0);
      dialog().dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
      await closed();
      check(!calls.length, "V05 取消或外部关闭仍写入");
      await open();
      await toggle(2);
      await toggle(0);
      const draft = selected();
      check(!calls.length && draft.includes(initial[1]), "V05 勾选立即写入或丢失未操作的设备");
      get("grid-output-apply").click();
      get("grid-output-apply").click();
      await closed();
      check(calls.length === 1 && JSON.stringify(calls[0][2]) === JSON.stringify(draft), "V05 未正确合并提交");
      await open();
      await toggle(1);
      get("grid-output-apply").click();
      await closed();
      const one = await row("Spotify.exe");
      check(one.route_mode === "multi" && one.assigned_cable !== null && one.effective_targets.length === 1,
        "V05 单设备样本未保留虚拟通道");
      check(get("app-tile-Spotify.exe").querySelector(".chip").innerText === "定向",
        "V02 减至单设备后定向输出误标为系统默认");
      await open();
      await toggle(2);
      get("grid-output-apply").click();
      await closed();
      check((await row("Spotify.exe")).route_mode === "default", "V05 全取消未回到系统默认");
      await open("Discord.exe");
      await toggle(0);
      fail = true;
      get("grid-output-apply").click();
      await until(() => dialog()?.querySelector('[role="alert"]'), "V05 写入失败未提示");
      check(selected().length === 3, "V05 写入失败丢失草稿");
      fail = false;
      get("grid-output-apply").click();
      await closed();
      const discord = await row("Discord.exe");
      check(discord.desired_targets.length === 3 && discord.desired_targets.some((t) => !t.online),
        "V05 重试丢失离线设备");
      await open("chrome.exe");
      await toggle(0);
      // 直接修改模拟后端，检验用户提交时客户端仍持有旧快照的冲突保护。
      await original.setAppCustomRoute("chrome.exe", null, []);
      get("grid-output-apply").click();
      await until(() => dialog()?.querySelector('[role="alert"]'), "V05 未检测配置冲突");
      check((await row("chrome.exe")).desired_targets.length === 0, "V05 旧草稿覆盖了新路由");
      dialog().querySelector(".btn-secondary").click();
      await closed();
      return "多选、取消、一次提交、全取消、离线保留、重试与冲突保护通过";
    }

    if (scenario === "engine") {
      const trigger = get("settings-cable-count-select-trigger");
      trigger.focus();
      trigger.click();
      await wait();
      const menu = document.querySelector(".sel-menu");
      const visible = () => {
        const active = document.getElementById(trigger.getAttribute("aria-activedescendant"));
        check(active, "F06 缺少当前活动选项");
        const rect = active.getBoundingClientRect();
        const bounds = menu.getBoundingClientRect();
        check(rect.top >= bounds.top && rect.bottom <= bounds.bottom &&
          active.contains(document.elementFromPoint(rect.left + 8, rect.top + 8)), "F06 活动项滚出或被遮挡");
        return active.innerText;
      };
      await key("Home");
      check(visible().startsWith("2 "), "F06 未定位到首项");
      for (let i = 3; i <= 12; i++) {
        await key("ArrowDown");
        check(visible().startsWith(i + " "), "F06 方向键未移到第 " + i + " 条通道");
      }
      await key("Escape");
      check(!menu.isConnected && trigger.innerText.includes("4 "), "F06 取消后配置改变");
      trigger.click();
      await wait();
      await key("End");
      await key("Enter");
      await until(() => trigger.innerText.includes("12 "), "F06 末项提交失败");
      return "首尾定位、逐项可见、取消及确认通过";
    }

    if (scenario === "appearance") {
      const auto = get("settings-icon-auto");
      const colors = root => [...root.querySelectorAll("stop")].map(el => el.getAttribute("stop-color")).join();
      const dark = colors(get("settings-icon-dark"));
      const light = colors(get("settings-icon-light"));
      const verify = () => {
        const left = auto.querySelector(".icon-split-left");
        const right = auto.querySelector(".icon-split-right");
        check(left && right && dark !== light && colors(left) === dark && colors(right) === light,
          "自动图标未使用左深右浅的原图");
        const rect = left.getBoundingClientRect();
        check(rect.width === 40 && rect.left === right.getBoundingClientRect().left &&
          getComputedStyle(left).clipPath.startsWith("inset(0px 50% 0px 0px") &&
          getComputedStyle(right).clipPath.startsWith("inset(0px 0px 0px 50%"), "自动图标未左右等分");
      };
      auto.click();
      verify();
      for (const theme of ["light", "dark"]) {
        get("settings-theme-" + theme).click();
        await until(() => get("settings-brand-icons").innerText.includes(theme === "light" ? "陶瓷白" : "黑曜石"),
          "图标未跟随主题");
        verify();
      }
      for (const id of ["default", "auto"]) {
        get("settings-icon-" + id).click();
        await until(() => get("settings-icon-" + id).ariaPressed === "true", "无法切换图标");
      }
      return "自动跟随、原图左右等分及手动选择通过";
    }

    if (scenario === "blacklist") {
      const exe = "RtkAudUService64.exe";
      const search = () => get("input-blacklist-exe");
      const box = name => get("checkbox-blacklist-" + name);
      const entries = async () => (await api.getAppSettings()).blacklisted_apps.map(n => n.toLowerCase());
      const initial = await entries();
      const viewport = get("settings-panel").querySelector(".scroll-fade-viewport");
      const top = viewport.scrollTop;
      const closed = () => until(() => !get("blacklist-dialog"), "黑名单窗口未关闭");
      await until(() => box(exe), "缺少运行中的进程");
      get("blacklist-running-toggle").click();
      await wait();
      check(!box(exe)?.offsetHeight, "进程未折叠");
      input(search(), "realtek");
      await until(() => box(exe)?.offsetHeight, "无法按软件名称搜索并展开");
      box(exe).click();
      get("btn-cancel-blacklist").click();
      await closed();
      check((await entries()).join() === initial.join() && viewport.scrollTop === top,
        "取消黑名单编辑时修改了数据或常规页位置");
      get("btn-manage-blacklist").click();
      await until(() => box(exe), "进程列表未重新加载");
      check(!box(exe).checked, "取消后仍保留勾选草稿");
      box(exe).click();
      input(search(), "Test-Manual.exe");
      await wait();
      await key("Enter");
      await until(() => box("Test-Manual.exe")?.checked, "手动录入失败");
      get("blacklist-selected-only").click();
      await wait();
      check(!box("Spotify.exe") && box(exe)?.checked, "仅看已选无效");
      get("btn-apply-blacklist").click();
      await closed();
      const saved = await entries();
      check(saved.includes(exe.toLowerCase()) && saved.includes("test-manual.exe") &&
        saved.length === initial.length + 2, "批量保存失败");
      const undo = document.querySelectorAll(".toast-action-btn");
      check(undo.length === 1, "批量隐藏应只有一个撤销入口");
      undo[0].click();
      await until(() => get("blacklist-count-chip").innerText.startsWith(initial.length + " "), "批量撤销未恢复全部项目");
      check((await entries()).join() === initial.join(), "批量撤销修改了原有黑名单");
      get("btn-clear-blacklist").click();
      await wait();
      check(get("btn-confirm-clear-blacklist") && (await entries()).length === initial.length, "缺少清空二次确认");
      return "黑名单独立滚动、搜索、展开、勾选、手动添加、取消、批量保存和撤销通过";
    }

    if (scenario === "general") {
      const viewport = () => get("settings-panel").querySelector(".scroll-fade-viewport");
      for (const section of ["denoise", "general"]) {
        await until(() => viewport().scrollHeight > viewport().clientHeight, "F12 等待分类加载后仍无法滚动");
        viewport().scrollTop = viewport().scrollHeight;
        check(viewport().scrollTop > 0, "F12 样本无法滚动");
        get("settings-tab-" + section).click();
        await wait();
        check(viewport().scrollTop === 0, "F12 切换设置分类后滚动位置未重置");
      }
      for (const id of ["apps", "settings"]) {
        const current = get("ws-nav-" + id);
        current.click();
        await wait(400);
        const ref = get("ws-nav-" + (id === "apps" ? "settings" : "apps"));
        const style = getComputedStyle(current);
        const normal = getComputedStyle(ref);
        const ink = get("ws-top-nav").querySelector(".tab-ink").getBoundingClientRect();
        const rect = current.getBoundingClientRect();
        check(parseFloat(style.fontSize) > parseFloat(normal.fontSize) && +style.fontWeight > +normal.fontWeight &&
          ink.width > 0 && Math.abs(ink.left + ink.width / 2 - rect.left - rect.width / 2) < 1,
          "主导航字号、字重或底部高光未跟随选中项");
      }
      return "常规与音效设置互切滚动归零、主导航切换与高光居中通过";
    }

    if (scenario === "detail") {
      const plus = () => document.querySelector(".delay-stepper:not(.delay-stepper-disabled) button:last-child");
      const read = () => parseInt(plus().parentElement.querySelector(".delay-step-val").innerText, 10);
      const writes = [];
      api.setAppTargetDelay = (...args) => {
        writes.push(args[2]);
        return original.setAppTargetDelay(...args);
      };
      const initial = read();
      plus().click();
      await wait();
      get("detail-back-btn").click();
      await until(() => writes.length && get("app-row-Discord.exe"), "F10 快速离页未提交");
      get("app-row-Discord.exe").click();
      await until(plus, "F10 无法重进详情");
      check(read() === initial + 5 && writes[0] === read(), "F10 快速离页未保存末次短点");
      plus().dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));
      await wait(640);
      const held = read();
      plus().dispatchEvent(new PointerEvent("pointerup", { button: 0, bubbles: true }));
      plus().dispatchEvent(new MouseEvent("click", { detail: 1, bubbles: true }));
      await wait(200);
      check(held > initial + 10 && read() === held && writes.at(-1) === held, "F10 长按松手步进错误");
      plus().click();
      await until(() => writes.at(-1) === held + 5, "F10 键盘等价点击未步进 5 毫秒");
      for (const event of ["blur", "hide"]) {
        const before = read();
        plus().dispatchEvent(new PointerEvent("pointerdown", { button: 0, bubbles: true }));
        await until(() => read() >= before + 10, "F10 未进入持续步进");
        if (event === "blur") window.dispatchEvent(new Event("blur"));
        else for (const notify of [...window.__visListeners]) notify(false);
        const stopped = read();
        await wait(220);
        check(read() === stopped && writes.at(-1) === stopped, "F10 失焦或隐藏后仍在步进");
        if (event === "hide") for (const notify of [...window.__visListeners]) notify(true);
      }
      return "快速离页、长按松手、失焦与隐藏停止步进通过";
    }

    if (scenario === "tray-menu") {
      const items = [...get("tray-context-menu").querySelectorAll('[role="menuitem"]')];
      check(get("tray-item-devices"), "托盘菜单缺少正式设备管理入口");
      check(get("tray-item-bluetooth")?.innerText.includes("播放中"), "右键菜单缺少蓝牙播放状态");
      check(items.every(item => item.offsetHeight === 33), "右键菜单行高异常");
      const before = window.__mockCalls.length;
      for (const notify of [...window.__visListeners]) notify(true);
      await wait(100);
      const refreshes = cmd => window.__mockCalls.slice(before).filter(item => item.cmd === cmd).length;
      check(!refreshes("get_app_settings") && refreshes("get_bt_sink_status") === 1
        && !refreshes("get_app_version"), "右键菜单重复查询或未刷新");
      const calls = [];
      api.trayMenuAction = async action => { calls.push(action); };
      api.hideTrayMenu = async () => { calls.push("close"); };
      await key("Home");
      check(document.activeElement === items[0], "菜单首页键未选中首项");
      await key("ArrowUp");
      check(document.activeElement === items.at(-1), "菜单向上未循环至末项");
      await key("ArrowDown");
      check(document.activeElement === items[0], "菜单向下未循环至首项");
      await key("Enter");
      await key("Escape");
      check(calls.join() === "show,close", "菜单确认或关闭命令异常");
      return "蓝牙状态、菜单行高、跨组键盘导航与命令通过";
    }

    if (scenario === "popover") {
      const count = window.__mockCalls.length;
      for (const event of ["routes-updated", "apps-updated", "settings-updated"]) {
        window.dispatchEvent(new CustomEvent("submixr-mock:" + event));
      }
      await wait(200);
      check(!window.__mockCalls.slice(count).some(({ cmd }) => cmd === "get_app_settings"),
        "浮窗仍在查询旧实验开关");
      for (const cmd of ["get_popover_mixer_snapshot", "get_bt_sink_status"]) {
        check(window.__mockCalls.slice(count).filter((item) => item.cmd === cmd).length === 1,
          "E02 托盘通知未合并 " + cmd);
      }
      check(!window.__mockCalls.slice(count).some(item => item.cmd === "probe_system_audio"),
        "浮窗重复探测进程级系统音频能力");
      const spotify = () => row("Spotify.exe");
      const before = await spotify();
      const branches = document.querySelectorAll('[data-app="Spotify.exe"][data-scope="branch"]');
      check(branches.length === 2, "V01 缺少独立分路");
      const slider = branches[1].querySelector('input[type="range"]');
      const mute = branches[1].querySelector("button[aria-pressed]");
      const scope = branches[1].querySelector(".scope-hint");
      const defaultButton = branches[1].closest("section").querySelector(".device-set-default-btn");
      // 只比较同一设备内的相邻行，避免把设备卡片的间距算进应用行距。
      const appRow = '[data-testid="popover-app-row"]';
      const next = document.querySelector(`${appRow} + ${appRow}`);
      check(next, "托盘样本缺少相邻应用行");
      const rect = next.getBoundingClientRect();
      const step = rect.top - next.previousElementSibling.getBoundingClientRect().top;
      check(Math.abs(rect.height - 36) < 1 && Math.abs(step - 36) < 1,
        `托盘双行布局异常，行高 ${rect.height}px，行距 ${step}px`);
      const group = next.closest("section");
      for (const selector of ['input[type="range"]', '.tnum']) {
        const right = group.querySelector(selector).getBoundingClientRect().right;
        check([...group.querySelectorAll(appRow + " " + selector)].every(el =>
          Math.abs(el.getBoundingClientRect().right - right) < 1), "托盘滑轨或百分比未与主音量右对齐");
      }
      const name = branches[1].querySelector(".truncate");
      check(name?.textContent.trim() === before.display_name &&
        name.getBoundingClientRect().bottom <= slider.getBoundingClientRect().top + slider.offsetHeight / 2,
        "托盘应用名未位于音量条上方");
      // 用同一托盘的主题变量解析实际颜色，避免把工作区色值或特定主题写死。
      const sample = document.createElement("span");
      sample.style.color = "var(--text-tertiary)";
      branches[1].append(sample);
      const tertiary = getComputedStyle(sample).color;
      sample.remove();
      check(getComputedStyle(name).color === tertiary, "托盘应用名未使用三级文字色");
      if (matchMedia("(hover: hover) and (pointer: fine)").matches) {
        const idleHint = document.querySelector(`${appRow}:not(:hover, :focus-within) .scope-hint`);
        check(idleHint?.getBoundingClientRect().width === 0, "未悬停时音量范围提示仍占用应用名宽度");
      }
      slider.focus();
      check(scope?.textContent.includes("分路音量") && scope.offsetWidth > 0 && getComputedStyle(scope).opacity === "1" &&
        getComputedStyle(defaultButton).opacity === "1", "键盘调音时缺少作用范围或默认设备操作");
      const calls = [];
      api.setAppTargetGain = (...args) => {
        calls.push(args);
        return original.setAppTargetGain(...args);
      };
      const start = slider.value;
      slider.dispatchEvent(new WheelEvent("wheel", { deltaX: 25, deltaY: 0, bubbles: true, cancelable: true }));
      await wait(80);
      check(slider.value === start && !calls.length, "F03 横向滚动误调音量");
      for (let i = 0; i < 20; i++) {
        input(slider, ((60 - i * 2) / 100).toFixed(2));
        await wait(16);
      }
      check(calls.length > 0 && calls[0][2] !== 0.22, "F02 拖动中未提交中间值");
      slider.dispatchEvent(new Event("change", { bubbles: true }));
      await until(() => calls.at(-1)?.[2] === 0.22, "F02 未提交松手值");
      const after = await spotify();
      const [first, second] = after.desired_targets;
      check(after.session_volume === before.session_volume && first.gain === before.desired_targets[0].gain &&
        second.gain === 0.22 && calls.every((args) => args[1] === second.endpoint_id), "V01 分路音量串改");
      mute.click();
      await until(() => mute.ariaPressed === "true", "V01 分路静音未生效");
      const muted = await spotify();
      check(!muted.session_muted && !muted.desired_targets[0].muted && muted.desired_targets[1].muted,
        "V01 分路静音影响整个应用或其他设备");
      mute.click();
      await until(() => mute.ariaPressed === "false", "V01 无法解除静音");
      const restored = (await spotify()).desired_targets[1];
      check(!restored.muted && restored.gain === 0.22, "V01 解除静音未恢复增益");
      const session = document.querySelector('[data-scope="session"]');
      session?.querySelector('input[type="range"]')?.focus();
      check(session?.innerText.includes("应用总音量"),
        "V01 直出行未明确音量范围");
      return "托盘双行布局、提示显隐、通知合并、横滑、连续调音、松手提交、分路隔离和静音恢复通过";
    }
    throw new Error("未知交互检查场景：" + scenario);
  } finally {
    Object.assign(api, original);
  }
}
