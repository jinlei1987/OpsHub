import { test, expect, type Page } from "@playwright/test";
test.use({ userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)" });
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const calls: any[] = [];
    const assets: any[] = [];
    let version = 0;
    Object.assign(window, {
      isTauri: true,
      calls,
      __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        unregisterCallback: () => {},
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return structuredClone({
              profiles: [],
              drivers: ["mysql", "redis"],
              ops: {
                assets,
                projects: [{ id: "x", name: "堡垒机测试" }],
                links: [],
              },
            });
          if (cmd === "driver_list")
            return { defaultId: "", items: [{ id: "", version: "9.1.0" }] };
          if (cmd === "bastion_sessions") {
            if ((window as any).xshellRoutes && args.source === "tianyue-win")
              return structuredClone((window as any).xshellRoutes);
            if ((window as any).winSSH && args.source === "tianyue-win") {
              return ["Xshell", "PuTTY"].map((asset, i) => ({
                localPort: 50011 + i,
                binding: {
                  gateway: "Bastion",
                  asset,
                  source: args.source,
                  service: "SSH",
                  servicePort: 0,
                  targetId: "live-" + i,
                  session: "live-" + i,
                },
              }));
            }
            version++;
            if (version === 1)
              throw "请在堡垒机打开对应设备的服务，再重试连接。";
            return [
              {
                localPort: (window as any).newPort || 50002,
                binding: {
                  gateway: "demo.invalid",
                  asset: "db.invalid",
                  source: args.source,
                  service: args.kind,
                  servicePort: 3306,
                  targetId: "target",
                  session: String(version),
                },
              },
            ];
          }
          if (cmd === "test_connection") {
            calls.push(args.profile);
            return { version: "demo" };
          }
          if (cmd === "asset_save") {
            const source = assets.find((a) => a.id === args.copyPasswordFrom);
            const autoLogin = !args.forget && (args.secret === "test-only" || !!source?.hasKey);
            Object.assign(window, { autoLogin, copyFrom: args.copyPasswordFrom, emptyInput: args.secret === "" });
            calls.push(args.asset);
            const id = assets.length ? "s" + assets.length : "s";
            assets.push({ ...JSON.parse(JSON.stringify(args.asset)), id, hasKey: autoLogin });
            return id;
          }
          if (cmd === "ssh_open") {
            calls.push({ command: cmd, id: args.id });
            (window as any).plinkOutput = args.output;
            return (window as any).xshellRoutes?.[0].binding ?? null;
          }
          if (cmd === "ssh_connect" && args.management) {
            const w = window as any;
            calls.push({ command: cmd, id: args.id, session: args.session, empty: args.secret === "" });
            if (w.rejectManagement) throw "主机验证已取消或握手失败";
            w.managedOutput = args.output;
            return [w.xshellRoutes[0].binding, "SHA256:test"];
          }
          if (cmd === "ssh_host") {
            calls.push({ command: cmd, session: args.session, action: args.action });
            return { output: "fixture.service loaded active running\n", truncated: false };
          }
          if (cmd === "plugin:event|listen") return 1;
        },
      },
    });
  });
  await page.goto("/");
});
async function selectService(page: Page) {
  const modal = page.locator(".ant-modal:visible");
  await modal.getByText("通过堡垒机", { exact: true }).click();
  await expect(modal.getByRole("alert").first()).toContainText("打开对应设备");
  await modal.getByTitle("重新识别端口").click();
  await modal.locator(".bastion-line .ant-select").last().click();
  await page
    .locator(".ant-select-item-option:visible")
    .filter({ hasText: "db.invalid" })
    .click();
  await expect(modal.locator(".bastion-fields")).toContainText("db.invalid");
}
test("自动识别转发，端口变化后只持久化服务身份", async ({ page }) => {
  await page.getByTitle("新建连接", { exact: true }).click();
  await selectService(page);
  const modal = page.locator(".ant-modal:visible");
  await expect(modal.locator(".ant-input-number")).toHaveCount(0);
  await expect(modal.locator(".bastion-fields")).toContainText("127.0.0.1");
  await expect(modal.locator(".bastion-fields")).toContainText("50002");
  await page.evaluate(() => {
    (window as any).newPort = 50003;
  });
  const button = modal.getByTitle("重新识别端口");
  await button.click();
  await expect(modal.locator(".bastion-fields")).toContainText("50003");
  const box = await button.boundingBox(),
    icon = await button.locator("svg").boundingBox();
  expect(icon!.y).toBeGreaterThanOrEqual(box!.y);
  expect(icon!.y + icon!.height).toBeLessThanOrEqual(box!.y + box!.height);
  await modal.getByText("测试连接", { exact: true }).click();
  await expect(modal).toContainText("连接成功");
  const data = await page.evaluate(() => (window as any).calls[0]);
  expect(data).toMatchObject({
    host: "127.0.0.1",
    port: 0,
    bastion: { targetId: "target" },
  });
  expect(JSON.stringify(data)).not.toContain("5000");
  await page.screenshot({
    animations: "disabled",
    path: ".test-results/bastion.png",
  });
  await modal.getByText("通过堡垒机", { exact: true }).click();
  await expect(modal.locator(".ant-input-number input")).toHaveValue("3306");
});
test("Windows 天玥仅在 SSH 中列出两种客户端，由用户核对端口选择", async ({ page }) => {
  await page.evaluate(() => { (window as any).winSSH = true; });
  await page.getByLabel("当前项目").selectOption("x");
  await page.getByRole("button", { name: "添加SSH 主机" }).first().click();
  const modal = page.locator(".ant-modal:visible");
  await modal.getByText("通过堡垒机", { exact: true }).click();
  const fields = modal.locator(".bastion-fields");
  await expect(fields).toContainText("天玥 · SSH");
  await fields.locator(".ant-select").last().click();
  const options = page.locator(".ant-select-item-option:visible");
  await expect(options).toHaveText([/Xshell.*50011/, /PuTTY.*50012/]);
  await options.filter({ hasText: "PuTTY" }).click();
  await expect(fields).toContainText("50012");
  await expect(fields).not.toContainText("SSH:0");
  await expect(modal).toContainText("Plink · 交互登录");
  await expect(modal.getByPlaceholder("请输入 SSH 密码")).toHaveCount(0);
  await fields.locator(".ant-select").first().click();
  await options.filter({ hasText: "通用实时映射" }).click();
  await expect(fields).not.toContainText("50012");
  await expect(modal.getByPlaceholder("请输入 SSH 密码")).toBeVisible();
});
test("天玥 Plink 独立登录只保存会话标识和用户名", async ({ page }) => {
  await page.evaluate(() => { (window as any).winSSH = true; });
  await page.getByLabel("当前项目").selectOption("x");
  await page.getByRole("button", { name: "添加SSH 主机" }).first().click();
  const modal = page.locator(".ant-modal:visible");
  await modal.getByText("通过堡垒机", { exact: true }).click();
  await modal.locator(".bastion-line .ant-select").last().click();
  await page.locator(".ant-select-item-option:visible").filter({ hasText: "Xshell" }).click();
  await page.getByLabel("资源名称").fill("终端");
  await page.getByLabel("SSH 用户名").fill("tester");
  await modal.getByText("保存并打开终端").click();
  await expect(page.locator(".ant-modal-wrap:visible")).toHaveCount(0);
  const asset = await page.evaluate(() => (window as any).calls[0]);
  expect(asset).toMatchObject({plink:true,user:"tester",host:"127.0.0.1",port:0,bastion:{source:"tianyue-win",asset:"Xshell"}});
  expect(asset.ssh).toBeUndefined();
  expect(JSON.stringify(asset)).not.toContain("50011");
  await expect.poll(() => page.evaluate(() => (window as any).calls[1])).toEqual({ command: "ssh_open", id: "s" });
  await expect(page.locator(".session-state:visible")).toContainText("Plink · 手动登录");
  await page.evaluate(() => {
    const out = (window as any).plinkOutput;
    for (const text of ["FATAL ERROR: Remote side unexpectedly ", "closed network connection", ""])
      out.onmessage(Array.from(new TextEncoder().encode(text)));
  });
  await expect(page.locator(".session-state:visible")).toContainText("已断开");
  await expect(page.locator(".ssh-pane:visible .connected-dot")).toHaveCount(0);
  await expect(page.locator(".ssh-pane:visible .play")).toContainText("连接 SSH");
});
test("Plink 自动登录单独提交密码，切换天玥会话时清空", async ({ page }) => {
  await page.evaluate(() => { (window as any).winSSH = true; });
  await page.getByLabel("当前项目").selectOption("x");
  await page.getByRole("button", { name: "添加SSH 主机" }).first().click();
  const modal = page.locator(".ant-modal:visible");
  await modal.getByText("通过堡垒机", { exact: true }).click();
  const picker = modal.locator(".bastion-line .ant-select").last();
  await picker.click();
  const options = page.locator(".ant-select-item-option:visible");
  await options.filter({ hasText: "Xshell" }).click();
  await page.getByLabel("资源名称").fill("自动登录");
  await page.getByLabel("SSH 用户名").fill("tester");
  await modal.getByText("记住密码并自动登录").click();
  const password = modal.getByLabel("Plink 登录密码");
  await password.fill("test-only");
  await picker.click();
  await options.filter({ hasText: "PuTTY" }).click();
  await expect(password).toHaveValue("");
  await modal.getByText("保存并打开终端").click();
  await expect(modal).toContainText("请为当前天玥会话和账号输入 SSH 密码");
  await password.fill("test-only");
  await modal.getByText("保存并打开终端").click();
  await expect(modal).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).autoLogin)).toBe(true);
  await expect(page.locator(".session-state:visible")).toContainText("Plink · 自动登录");
  expect(JSON.stringify(await page.evaluate(() => (window as any).calls))).not.toContain("test-only");
});
test("复制在线天玥主机另选服务后仅提交原主机 ID，使用副本自动登录", async ({ page }) => {
  await page.evaluate(() => { (window as any).winSSH = true; });
  await page.getByLabel("当前项目").selectOption("x");
  await page.getByRole("button", { name: "添加SSH 主机" }).first().click();
  const modal = page.locator(".ant-modal:visible");
  await modal.getByText("通过堡垒机", { exact: true }).click();
  const picker = modal.locator(".bastion-line .ant-select").last();
  await picker.click();
  const options = page.locator(".ant-select-item-option:visible");
  await options.filter({ hasText: "Xshell" }).click();
  await page.getByLabel("资源名称").fill("网关");
  await page.getByLabel("SSH 用户名").fill("tester");
  await modal.getByText("记住密码并自动登录").click();
  await modal.getByLabel("Plink 登录密码").fill("test-only");
  await modal.getByText("保存并打开终端").click();
  await expect(page.locator(".session-state:visible")).toContainText("自动登录");
  const nodes = page.locator(".resource-node").filter({ hasText: "网关" });
  await nodes.click({ button: "right" });
  await page.locator(".context-actions").getByText("复制主机").click();
  await expect(modal).toContainText("复制 SSH 主机");
  await expect(modal.getByLabel("资源名称")).toHaveValue("网关 副本");
  await expect(modal.getByLabel("SSH 用户名")).toHaveValue("tester");
  await expect(modal).toContainText("天玥 · SSH");
  const pass = modal.getByPlaceholder("留空沿用原主机密码");
  await expect(pass).toHaveValue("");
  await expect(modal).toContainText("副本密码独立加密保存");
  await modal.getByText("记住密码并自动登录").click();
  await expect(pass).toHaveCount(0);
  await modal.getByText("记住密码并自动登录").click();
  await expect(picker).toContainText("选择已打开的设备和服务");
  await modal.getByText("保存并打开终端").click();
  await expect(modal).toContainText("请先选择堡垒机中已打开的服务");
  await picker.click();
  await options.filter({ hasText: "PuTTY" }).click();
  await modal.getByLabel("SSH 用户名").fill("other");
  await expect(pass).toHaveCount(0);
  await modal.getByText("保存并打开终端").click();
  await expect(modal).toContainText("请为当前天玥会话和账号输入 SSH 密码");
  await modal.getByLabel("SSH 用户名").fill("tester");
  await expect(pass).toHaveValue("");
  await pass.fill("replacement");
  await expect(modal).not.toContainText("副本密码独立加密保存");
  await pass.fill("");
  await modal.getByText("保存并打开终端").click();
  await expect(nodes).toHaveCount(2);
  await expect(page.locator(".session-state:visible")).toContainText("Plink · 自动登录");
  const calls = await page.evaluate(() => (window as any).calls);
  expect(calls[2]).toMatchObject({ id: "", project: "x", plink: true, bastion: { session: "live-1" } });
  expect(calls[2]).not.toHaveProperty("hasKey");
  expect(calls[3]).toEqual({ command: "ssh_open", id: "s1" });
  expect(await page.evaluate(() => [(window as any).copyFrom, (window as any).emptyInput])).toEqual(["s", true]);
});
async function openSavedXshell(page: Page) {
  await page.evaluate(() => {
    (window as any).xshellRoutes = [{
      localPort: 51111,
      binding: { source: "tianyue-win", gateway: "192.0.2.1", asset: "192.0.2.21",
        service: "SSH", servicePort: 0, targetId: "stable", session: "first" },
    }];
  });
  await page.getByLabel("当前项目").selectOption("x");
  await page.getByRole("button", { name: "添加SSH 主机" }).first().click();
  const modal = page.locator(".ant-modal:visible");
  await modal.getByText("通过堡垒机", { exact: true }).click();
  await modal.locator(".bastion-line .ant-select").last().click();
  await page.locator(".ant-select-item-option:visible").filter({ hasText: "51111" }).click();
  await expect(modal).toContainText("自动匹配新端口");
  await page.getByLabel("资源名称").fill("自动匹配");
  await page.getByLabel("SSH 用户名").fill("tester");
  await modal.getByText("记住密码并自动登录").click();
  await modal.getByLabel("Plink 登录密码").fill("test-only");
  await modal.getByText("保存并打开终端").click();
  const status = page.locator(".session-state:visible");
  await expect(status).toContainText("Plink · 自动登录");
  return status;
}
test("天玥管理工具独立于原 Plink 标签并复用同一条管理连接", async ({page}) => {
  const status = await openSavedXshell(page);
  const bar = page.locator(".ssh-tools:visible");
  await bar.getByText("服务与端口").click();
  await expect(status).toContainText("天玥 · 管理已连接");
  await expect(page.getByText("fixture.service", {exact: true})).toBeVisible();
  await expect(bar.locator("button:enabled")).toHaveCount(9);
  await page.getByText("监听端口", {exact:true}).click();
  const calls = await page.evaluate(() => (window as any).calls);
  const connects = calls.filter((c:any) => c.command === "ssh_connect");
  expect(connects).toHaveLength(1);
  expect(connects[0]).toMatchObject({id:"s",empty:true});
  expect(calls.filter((c:any)=>c.command==="ssh_host")).toEqual(["services","ports"].map(action=>({
    action,command:"ssh_host",session:connects[0].session,
  })));
  await page.evaluate(() => (window as any).managedOutput.onmessage({end:false}));
  await expect(status).toContainText("已断开");
  await expect(page.locator(".ssh-tray:visible")).toHaveCount(0);
  await expect(page.locator(".session-state").filter({hasText:"Plink · 自动登录"})).toHaveCount(1);
});
test("天玥管理验证被取消时不调用工具或自动重试", async ({page}) => {
  const status = await openSavedXshell(page);
  await page.evaluate(()=>{(window as any).rejectManagement=true});
  await page.locator(".ssh-tools:visible").getByText("服务与端口").click();
  await expect(status).toContainText("已断开");
  await expect(page.locator(".ssh-tray:visible")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).calls.slice(1).map((x:any)=>x.command))).toEqual(["ssh_open","ssh_connect"]);
});
test("天玥掉线只等待同一主机的新映射，不向旧端口重复登录", async ({ page }) => {
  const status = await openSavedXshell(page);
  const fail = () => page.evaluate(() => {
    const output = (window as any).plinkOutput;
    output.onmessage(Array.from(new TextEncoder().encode("FATAL ERROR: Network error: Connection reset")));
    output.onmessage([]);
  });
  await fail();
  await expect(status).toContainText("等待天玥新会话");
  await page.waitForTimeout(3350);
  expect(await page.evaluate(() => (window as any).calls.length)).toBe(2);
  await page.evaluate(() => {
    const row = (window as any).xshellRoutes[0];
    row.localPort = 52222;
    row.binding.session = "next";
  });
  await expect(status).toContainText("Plink · 自动登录", { timeout: 8000 });
  expect(await page.evaluate(() => (window as any).calls.length)).toBe(3);
  await fail();
  await page.getByRole("button", {name:"取消重连"}).click();
  await expect(status).toContainText("已断开");
});
test("SSH 选择会话，Docker 只列同环境堡垒机主机", async ({ page }) => {
  await page.getByLabel("当前项目").selectOption("x");
  await page.getByRole("button", { name: "添加SSH 主机" }).first().click();
  await selectService(page);
  // Docker 需要原生 SSH 主机，Plink 只提供交互终端。
  await page.locator(".ant-modal .ant-select").last().click();
  await page.locator(".ant-select-item-option:visible").filter({ hasText: /^密码$/ }).click();
  await page.getByLabel("资源名称").fill("演示跳板");
  await page.getByLabel("SSH 用户名").fill("demo");
  await page.locator(".ant-modal .ant-btn-primary").click();
  await expect(page.locator(".ant-modal-wrap:visible")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).calls[0])).toMatchObject({
    kind: "ssh",
    port: 0,
    host: "127.0.0.1",
    bastion: { targetId: "target" },
  });
  await page.getByLabel("当前项目").selectOption("");
  await page.getByLabel("当前项目").selectOption("x");
  await page.getByRole("button", { name: "添加Docker" }).first().click();
  await page.getByText("通过堡垒机", { exact: true }).click();
  await page.locator(".ant-modal .ant-select").last().click();
  await expect(page.locator(".ant-select-item-option:visible")).toHaveText([
    "演示跳板 · db.invalid",
  ]);
});
test("模型地址固定回环，只编辑路径", async ({ page }) => {
  await page
    .getByRole("navigation", { name: "主导航" })
    .getByRole("button", { name: "AI 中心", exact: true })
    .click();
  await page.getByRole("button", { name: "添加模型 API" }).click();
  await selectService(page);
  await page.getByLabel("资源名称").fill("模型");
  await page.getByLabel("接口路径").fill("api/v1");
  await page.locator(".ant-modal .ant-btn-primary").click();
  await expect(page.locator(".ant-modal-wrap:visible")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).calls[0])).toMatchObject({
    kind: "model",
    endpoint: "http://127.0.0.1/api/v1",
    bastion: { targetId: "target" },
  });
});
