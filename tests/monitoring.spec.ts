import { test, expect } from "@playwright/test";
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const profile = {
      kind: "postgres",
      database: "shop",
      name: "样例库",
      env: "dev",
      port: 5432,
      host: "127.0.0.1",
      username: "fixture",
    };
    let snapshots = 0,
      probes = 0;
    Object.assign(window, {
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, a: any) => {
          if (cmd === "inventory")
            return {
              profiles: [{ id: "pg", remembered: true, profile }],
              drivers: ["postgres"],
              unlocked: [""],
              ops: {
                projects: [],
                links: [],
                assets: [
                  {
                    id: "host",
                    env: "dev",
                    kind: "ssh",
                    project: "",
                    name: "历史主机",
                    host: "example.invalid",
                    user: "fixture",
                    port: 22,
                  },
                  {
                    id: "docker",
                    project: "",
                    env: "dev",
                    kind: "docker",
                    name: "测试引擎",
                    via: "",
                  },
                ],
              },
            };
          if (cmd === "project_status")
            return { configured: true, unlocked: true };
          if (cmd === "monitor_snapshot") {
            if (a.content != null) {
              sessionStorage.setItem("history", a.content);
              return;
            }
            return sessionStorage.getItem("history");
          }
          if (cmd === "site_probe")
            return {
              code: ++probes === 1 ? 503 : 200,
              ms: 34,
              expiry: Date.now() + 90 * 86400000,
            };
          if (cmd === "execute") {
            if (a.action === "catalog")
              return { objects: ["public.users"], views: [], version: "test" };
            if (a.action === "diagnostic")
              return {
                rows: (
                  {
                    sessions: [],
                    health: [["长事务", "16", "80", "秒"]],
                    metrics: [["100", "50", "2", "1", "256"]],
                    replication: [
                      ["发送端 12", "streaming", "sync", "0.002", "20", "—"],
                    ],
                    catalog: [
                      [
                        "字段",
                        "users",
                        "id",
                        a.text === "catalog" && ++snapshots === 1
                          ? "int"
                          : "bigint",
                      ],
                    ],
                  } as any
                )[a.text],
              };
          }
        },
      },
    });
  });
  await page.goto("/");
});
test("复制、健康与结构追踪按历史基线比对", async ({ page }) => {
  await page.getByTitle("样例库", { exact: true }).click({ button: "right" });
  await page
    .locator(".context-actions .ant-menu-item")
    .filter({ hasText: "新建查询" })
    .click();
  await page.getByText("数据库诊断", { exact: true }).click();
  const area = page.locator(".diagnostic");
  await area.getByText("主从复制").click();
  await expect(area.locator("tbody")).toContainText("streaming");
  await area.getByText("健康检查").click();
  await expect(area.locator("tbody")).toContainText("长事务");
  await area.getByText("性能趋势").click();
  await expect(area.locator("tbody")).toContainText("256");
  await area.getByText("结构追踪").click();
  await expect(area).toContainText("1 条字段");
  await area.getByText("保存结构快照").click();
  await area.getByTitle("刷新诊断").click();
  await expect(area.locator("tbody")).toContainText("bigint");
  await expect(area).toContainText("1 项差异");
});
test("网站仅手动启用，异常与恢复事件按环境隔离", async ({ page }) => {
  await page.getByTitle("返回项目概览").click();
  await page.getByRole("button", { name: "监控历史" }).click();
  await page.getByLabel("监控环境").selectOption("dev");
  await page.getByText("网站与证书").click();
  await page
    .getByPlaceholder("https://example.invalid/health")
    .fill("https://example.invalid/health");
  await page.getByText("启用检查").click();
  await expect(page.locator(".center article")).toContainText("HTTP 503");
  await page.getByText("检查全部").click();
  await expect(page.locator(".center article")).toContainText("50.0%");
  await page.getByText("故障时间线").click();
  await expect(page.locator(".center .event")).toHaveCount(2);
  await page.getByLabel("监控环境").selectOption("prod");
  await expect(page.locator(".center .event")).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => sessionStorage.getItem("history")))
    .toContain("已恢复");
  expect(
    await page.evaluate(() => sessionStorage.getItem("history")),
  ).not.toContain("/health");
});

test("重启后趋势、磁盘预测和发布基线不跨环境，过期记录会裁剪", async ({
  page,
}) => {
  await page.evaluate(() => {
    const now = Date.now(),
      minute = 60000;
    const host = { id: "host", env: "dev", kind: "host" };
    const records: any[] = Array.from({ length: 62 }, (_, i) => ({
      ...host,
      at: now - (62 - i) * minute,
      values: [10, 50, 60, 5000 - i, 8000, 0, 0],
    }));
    const container = {
      id: "docker",
      env: "dev",
      kind: "docker",
      tag: "demo-web",
    };
    records.unshift({
      ...container,
      at: now - 8 * 86400000,
      values: [],
      note: "过期事件",
    });
    records.push(
      { ...container, at: now - 4 * minute, values: [5, 10, 20] },
      {
        ...container,
        at: now - 3 * minute,
        kind: "release",
        values: [],
        note: "样例发布",
      },
      { ...container, at: now - 2 * minute, values: [15, 20, 40] },
      { ...container, at: now - minute, env: "prod", values: [999, 999, 999] },
    );
    sessionStorage.setItem("history", JSON.stringify(records));
  });
  await page.reload();
  await page.getByTitle("返回项目概览").click();
  await page.getByRole("button", { name: "监控历史" }).click();
  await page.getByLabel("监控环境").selectOption("dev");
  await page.getByLabel("历史资源").selectOption("host");
  await expect(page.locator(".center")).toContainText("天后写满");
  await page.getByText("发布对比").click();
  const table = page.locator(".center tbody");
  await expect(table).toContainText("5.00 (1)");
  await expect(table).toContainText("15.00 (1)");
  await expect(table).not.toContainText("999");
  await expect
    .poll(() => page.evaluate(() => sessionStorage.getItem("history")))
    .not.toContain("过期事件");
});
