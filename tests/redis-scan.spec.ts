import { test, expect } from "@playwright/test";
test("Redis 层级目录与查询游标独立，空批次可以继续，去重且不丢精度", async ({
  page,
}) => {
  await page.addInitScript(() => {
    const cursor = "18446744073709551614";
    Object.assign(window, {
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, a: any) => {
          if (cmd === "inventory")
            return {
              profiles: [
                {
                  id: "r",
                  profile: {
                    kind: "redis",
                    name: "缓存",
                    host: "example.invalid",
                    port: 6379,
                    env: "local",
                    database: "0",
                    username: "",
                  },
                },
              ],
              drivers: ["redis"],
            };
          if (cmd === "database_admin") {
            (window as any).lastAdmin = a.action;
            return { kind: "string", expires: "3600", revision: "tested" };
          }
          if (cmd === "redis_member_update") {
            (window as any).memberChange = a.change;
            return;
          }
          if (cmd === "redis_detail")
            return {
              kind: "hash (只读)",
              ttl: -1,
              value: null,
              size: 24,
              expires: -1,
              page: {
                entries: [["a · b", "c · d"], null],
                rows: [],
                next: "0",
              },
            };
          if (cmd !== "execute") return;
          if (a.action === "catalog")
            return {
              version: "Redis",
              objects: ["app:v1:a", "app:v1:b"],
              redisCursor: cursor,
            };
          if (a.action === "redis_inspect")
            return a.text === "keys"
              ? {
                  rows: [["sample-key", 128, 55]],
                  count: 1,
                  ttl: [0, 1, 0, 0, 0],
                }
              : { rows: [["used_memory", 100]] };
          if (a.action === "redis_scan") {
            const [c, pattern] = JSON.parse(a.text);
            if (pattern !== "*" || ![cursor, "1"].includes(c)) throw "游标错误";
            return {
              columns: ["Key"],
              rows: c === "1" ? [["app:v1:b"], ["app:v1:c"]] : [],
              redisCursor: c === "1" ? null : "1",
              more: c !== "1",
            };
          }
          return {
            columns: ["Key"],
            rows: [["app:v1:b"]],
            more: true,
            redisCursor: cursor,
          };
        },
      },
    });
  });
  await page.goto("/");
  await page.getByTitle("缓存", { exact: true }).click();
  await page.getByTitle("app:", { exact: true }).click();
  await page.getByTitle("app:v1:", { exact: true }).click();
  const next = page.getByText("继续扫描键空间", { exact: true });
  await next.click();
  await next.click();
  await expect(next).toHaveCount(0);
  await expect(page.getByTitle("预览 app:v1:c")).toBeVisible();
  await expect(page.getByTitle("预览 app:v1:b")).toHaveCount(1);
  await page.getByText("新建 Key", { exact: true }).click();
  await page.getByPlaceholder("新键名 · 不覆盖已有键").fill("dev:demo");
  await page.getByPlaceholder("初始值或首个成员").fill("demo");
  await page.locator(".ant-modal .ant-btn-primary").click();
  await expect(page.locator(".ant-modal")).toContainText("继续确认");
  await page.locator(".ant-modal .ant-btn-default").click();
  expect(await page.evaluate(() => (window as any).lastAdmin)).toBe(
    "redis_plan",
  );
  await page.getByText("Redis 诊断", { exact: true }).click();
  const diagnostics = page.locator(".ant-drawer:visible");
  await expect(diagnostics).toContainText("used_memory");
  await diagnostics.getByText("大 Key 与过期分布", { exact: true }).click();
  await diagnostics.getByText("读取大 Key 与过期分布", { exact: true }).click();
  await expect(diagnostics).toContainText("sample-key");
  await expect(diagnostics).toContainText("不足 1 分钟 · 1");
  await diagnostics.locator(".ant-drawer-close").click();
  await page.locator(".play").click();
  const more = page.getByText("继续扫描", { exact: true });
  await more.click();
  await more.click();
  await expect(more).toHaveCount(0);
  await expect(page.locator("footer.pages")).toContainText("共 2 行");
  await page.getByText("管理键", { exact: true }).first().click();
  await page.locator(".ant-modal select").selectOption("redis_expire");
  await page.locator(".ant-modal input[type=number]").fill("120");
  await page.locator(".ant-modal .ant-btn-primary").click();
  await expect(page.locator(".ant-modal")).toContainText("120 秒后过期");
  await page.locator(".ant-modal .ant-btn-default").click();
  expect(await page.evaluate(() => (window as any).lastAdmin)).toBe(
    "redis_plan",
  );
  await page.getByText("详情", { exact: true }).first().click();
  const modal = page.locator(".ant-modal");
  await expect(modal.locator(".members button")).toHaveCount(1);
  await modal.getByText("编辑", { exact: true }).click();
  await expect(modal.getByLabel("Redis 成员值")).toHaveValue("c · d");
  await modal.getByLabel("Redis 成员值").fill("new");
  await modal.getByText("预览修改").click();
  await expect(modal).toContainText("a · b");
  await expect(modal).toContainText("new");
  await expect(modal.locator(".ant-btn-primary")).toBeDisabled();
  expect(
    await page.evaluate(() => (window as any).memberChange),
  ).toBeUndefined();
  await modal.getByPlaceholder("当前连接密码").fill("fixture");
  await modal.locator(".ant-btn-primary").click();
  await expect
    .poll(() => page.evaluate(() => (window as any).memberChange))
    .toMatchObject({
      kind: "hash",
      key: "a · b",
      before: "c · d",
      after: "new",
      expires: -1,
    });
});
