// 从仓库根目录运行 node --test apps\desktop\tests\volume.test.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { setImmediate } from "node:timers/promises";
import ts from "typescript";

// 兼容项目支持的 Node.js 20，直接加载现有 TypeScript 源码，无需启动桌面宿主。
const source = await readFile(new URL("../src/lib/utils/volume.ts", import.meta.url), "utf8");
const { outputText } = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
});
const { createVolumeUpdater } = await import(`data:text/javascript;base64,${Buffer.from(outputText).toString("base64")}`);

test("逆序完成和重复关闭都不会误删其它读取的覆盖值", () => {
  const updater = createVolumeUpdater(async () => true, assert.fail);
  const first = updater.beginRead();
  updater.acceptRemote("输出", 0.2);
  const second = updater.beginRead();
  assert.equal(first.get("输出"), 0.2);
  assert.equal(second.get("输出"), undefined);
  updater.acceptRemote("输出", 0.4);
  second.close();
  second.close();
  updater.acceptRemote("输出", 0.6);
  assert.equal(first.get("输出"), 0.6);
  assert.equal(second.get("输出"), 0.4);
  first.close();
});

test("连续拖动时，在途写入优先，确认后使用设备返回的最终音量", async (t) => {
  globalThis.window = { clearTimeout };
  t.after(() => { delete globalThis.window; });
  const writes = [];
  const updater = createVolumeUpdater(
    () => new Promise((resolve) => writes.push(resolve)),
    assert.fail,
  );
  const first = updater.beginRead();
  updater.commitNow(1, 0.3);
  const second = updater.beginRead();
  updater.commitNow(1, 0.7);
  assert.equal(updater.acceptRemote(1, 0.2), false);
  assert.equal(first.get(1), 0.7);
  first.close();
  writes[0](0.31);
  await setImmediate();
  assert.equal(second.get(1), 0.7);
  writes[1](0.71);
  await setImmediate();
  assert.equal(second.get(1), 0.71);
  assert.equal(updater.acceptRemote(1, 0), true);
  assert.equal(second.get(1), 0);
  second.close();
});

test("读取失败和页面卸载后都停止接收音量，较新的读取仍可用", async () => {
  const updater = createVolumeUpdater(async () => true, assert.fail);
  const failed = updater.beginRead();
  const active = updater.beginRead();
  await assert.rejects(async () => {
    try {
      await Promise.reject(new Error("读取失败"));
    } finally {
      failed.close();
    }
  }, /读取失败/);
  updater.acceptRemote("输出", 0.4);
  assert.equal(failed.get("输出"), undefined);
  assert.equal(active.get("输出"), 0.4);
  updater.dispose();
  updater.acceptRemote("输出", 0.9);
  assert.equal(active.get("输出"), 0.4);
  active.close();
});

test("多轮交错刷新后，已结束的读取不再接收跨窗口音量", () => {
  const updater = createVolumeUpdater(async () => true, assert.fail);
  const finished = [];
  for (let i = 0; i < 3000; i++) {
    const first = updater.beginRead();
    const second = updater.beginRead();
    finished.push(first, second);
    const [early, late] = i % 2 ? [first, second] : [second, first];
    early.close();
    updater.acceptRemote("耳机", i % 100 / 100);
    assert.equal(late.get("耳机"), i % 100 / 100);
    late.close();
  }
  updater.acceptRemote("音箱", 0.5);
  assert.equal(finished.filter((read) => read.get("音箱") !== undefined).length, 0);
});
