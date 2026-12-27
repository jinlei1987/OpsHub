import { test, expect } from "@playwright/test";
test("旧项目首次设置，重复访问复用解锁，重开后错误密码不能访问", async ({
  page,
}) => {
  await page.addInitScript(() => {
    let unlocked = false;
    Object.assign(window, {
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return {
              profiles: [
                {
                  id: "db",
                  remembered: true,
                  profile: {
                    kind: "mysql",
                    database: "sample",
                    name: "演练库",
                    host: "localhost",
                    username: "test",
                    port: 3306,
                    env: "local",
                  },
                },
              ],
              drivers: ["mysql"],
            };
          if (cmd === "project_status")
            return {
              configured: !!sessionStorage.getItem("configured"),
              unlocked,
              recovery: true,
            };
          if (cmd === "project_access") {
            if (args.migrate) throw "不能默认导入";
            if (args.password !== "fixture-project") throw "项目密码错误";
            sessionStorage.setItem("configured", "1");
            unlocked = true;
            return { count: 0, recovery: args.setup ? "OH1-fixture" : null };
          }
          if (cmd === "execute") {
            if (!unlocked) throw "PROJECT_LOCKED:";
            return {
              objects: ["sample_table"],
              version: "fixture",
              paging: true,
            };
          }
        },
      },
    });
  });
  await page.goto("/");
  const db = page.getByTitle("演练库", { exact: true });
  await db.click();
  const pass = page.getByLabel("项目密码", { exact: true });
  await pass.fill("fixture-project");
  await page.getByLabel("确认项目密码").fill("incorrect");
  await page.getByText("设置并解锁", { exact: true }).click();
  await expect(page.locator(".ant-modal").getByRole("alert")).toContainText(
    "不一致",
  );
  await page.getByLabel("确认项目密码").fill("fixture-project");
  await page.getByText("设置并解锁", { exact: true }).click();
  const receipt = page.getByLabel("新恢复密钥");
  await expect(receipt).toHaveAttribute("type", "password");
  await expect(receipt).toHaveValue("OH1-fixture");
  const done = page.getByRole("button", { name: /完\s*成/ });
  await expect(done).toBeDisabled();
  await page.getByText("我已单独保存恢复密钥").click();
  await done.click();
  await expect(receipt).toHaveCount(0);
  await expect(pass).toBeHidden();
  await db.click();
  await expect(pass).toBeHidden();
  await page.reload();
  await db.click();
  await pass.fill("incorrect");
  await pass.press("Enter");
  await expect(page.locator(".ant-modal").getByRole("alert")).toContainText(
    "项目密码错误",
  );
  await pass.fill("fixture-project");
  await pass.press("Enter");
  await expect(pass).toBeHidden();
  await page.getByTitle(/^项目管理 · /).click();
  await expect(page.getByText("当前项目已解锁")).toBeVisible();
  await page.getByText("锁定全部项目").click();
  await expect(page.getByText("锁定并重启")).toBeVisible();
});

test("忘记密码时核对密钥和新密码，重置后完成原解锁且不自动导入", async ({
  page,
}) => {
  await page.addInitScript(() => {
    // 拦截复制，避免测试接触宿主机剪贴板。
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async (text: string) => {
          if (text !== "OH1-rotated") throw Error("复制的不是新密钥");
          (window as any).copied = true;
        },
      },
    });
    let unlocked = false;
    Object.assign(window, {
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory") return { profiles: [], drivers: [] };
          if (cmd === "project_status")
            return { configured: true, unlocked, recovery: true };
          if (cmd === "project_reset_password") {
            if (
              args.project !== "" ||
              args.recovery !== "OH1-fixture" ||
              args.new !== "fixture-new"
            )
              throw "恢复密钥无效";
            unlocked = true;
            return "OH1-rotated";
          }
          if (cmd === "project_access") throw "不应再次请求密码";
        },
      },
    });
  });
  await page.goto("/");
  const icon = page.getByTitle(/^项目管理 · /);
  await icon.click();
  await page.getByText("解锁当前项目").click();
  await page.getByText("忘记密码？").click();
  const proof = page.getByLabel("项目恢复密钥");
  await proof.fill("wrong");
  await page.getByLabel("新项目密码").fill("fixture-new");
  await page.getByLabel("确认新密码").fill("different");
  const submit = page.getByText("确认重置密码");
  await expect(submit).toBeDisabled();
  await page.getByText(/我确认更换恢复密钥/).click();
  await submit.click();
  await expect(page.locator(".ant-modal").getByRole("alert")).toContainText(
    "不一致",
  );
  await page.getByLabel("确认新密码").fill("fixture-new");
  await submit.click();
  await expect(page.locator(".ant-modal").getByRole("alert")).toContainText(
    "恢复密钥无效",
  );
  await proof.fill(" OH1-fixture ");
  await submit.click();
  await expect(page.getByLabel("新恢复密钥")).toHaveValue("OH1-rotated");
  expect(await page.evaluate(() => (window as any).copied)).toBeUndefined();
  await page.getByRole("button", { name: "复制密钥" }).click();
  expect(await page.evaluate(() => (window as any).copied)).toBe(true);
  await page.keyboard.press("Escape");
  await page.getByText("我已单独保存恢复密钥").click();
  await page.getByRole("button", { name: /完\s*成/ }).click();
  await expect(icon).toHaveAttribute("title", /已解锁/);
  await expect(page.locator(".ant-modal:visible")).toHaveCount(0);
  expect(
    await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
  ).not.toMatch(/OH1-|fixture-new/);
});

test("未启用恢复的旧项目只能先解锁，补领与更换均须验证项目密码", async ({
  page,
}) => {
  await page.addInitScript(() => {
    let unlocked = false,
      recovery = false;
    Object.assign(window, {
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory") return { profiles: [], drivers: [] };
          if (cmd === "project_status")
            return { configured: true, unlocked, recovery };
          if (cmd === "project_access") {
            unlocked = true;
            return { count: 0, recovery: null };
          }
          if (cmd === "project_recovery_issue") {
            if (args.password !== "fixture-pass" || args.replace !== recovery)
              throw "验证失败";
            recovery = true;
            return args.replace ? "OH1-second" : "OH1-first";
          }
        },
      },
    });
  });
  await page.goto("/");
  const icon = page.getByTitle(/^项目管理 · /);
  await icon.click();
  await page.getByText("忘记项目密码").click();
  await expect(page.getByText(/此项目尚未生成恢复密钥/)).toBeVisible();
  await expect(page.getByLabel("新项目密码")).toHaveCount(0);
  await page.getByRole("button", { name: /^返\s*回$/ }).click();
  await icon.click();
  await page.getByText("解锁当前项目").click();
  const pass = page.getByLabel("项目密码", { exact: true });
  await pass.fill("fixture-pass");
  await pass.press("Enter");
  await expect(icon).toHaveAttribute("title", /已解锁/);
  for (const replace of [false, true]) {
    await icon.click();
    await page
      .getByText(replace ? "更换恢复密钥" : "生成恢复密钥", { exact: true })
      .first()
      .click();
    const current = page.getByLabel("当前项目密码");
    await current.fill("fixture-pass");
    const button = page.getByRole("button", {
      name: replace ? "确认更换" : "生成恢复密钥",
      exact: true,
    });
    if (replace) {
      await expect(button).toBeDisabled();
      await page.getByText(/我确认更换恢复密钥/).click();
    }
    await button.click();
    await expect(page.getByLabel("新恢复密钥")).toHaveValue(
      replace ? "OH1-second" : "OH1-first",
    );
    await page.getByText("我已单独保存恢复密钥").click();
    await page.getByRole("button", { name: /完\s*成/ }).click();
  }
});

async function legacyWorkspace(
  page: import("@playwright/test").Page,
  opened: boolean,
) {
  await page.addInitScript((opened) => {
    let unlocked = opened;
    const state = { unlocks: 0, imports: 0, connected: 0, deny: false };
    Object.assign(window, {
      legacyFixture: state,
      isTauri: true,
      __TAURI_INTERNALS__: {
        invoke: async (cmd: string, args: any) => {
          if (cmd === "inventory")
            return {
              unlocked: opened ? [""] : [],
              drivers: ["mysql"],
              profiles: [
                {
                  id: "legacy",
                  remembered: true,
                  profile: {
                    kind: "mysql",
                    database: "fixture",
                    name: "旧版测试库",
                    host: "localhost",
                    port: 3306,
                    env: "local",
                    username: "test",
                  },
                },
              ],
            };
          if (cmd === "project_status")
            return {
              configured: true,
              recovery: true,
              unlocked,
              legacyCount: 3,
            };
          if (cmd === "project_access") {
            state.unlocks++;
            if (args.password !== "fixture-project" || args.migrate)
              throw "异常解锁";
            unlocked = true;
            return { count: 0, recovery: null };
          }
          if (cmd === "project_import_legacy") {
            if (
              !unlocked ||
              args.project !== "" ||
              Object.keys(args).length !== 1
            )
              throw "导入参数错误";
            state.imports++;
            if (state.deny) throw "未获授权，导入已回退";
            return 3;
          }
          if (cmd === "execute") {
            if (!unlocked) throw "PROJECT_LOCKED:";
            if (!state.imports || state.deny) throw "需要重新认证";
            state.connected++;
            return {
              objects: ["fixture_table"],
              version: "fixture",
              paging: true,
            };
          }
        },
      },
    });
  }, opened);
  await page.goto("/");
}

test("解锁后只提示一次，明确导入后直接继续原连接", async ({ page }) => {
  await legacyWorkspace(page, false);
  await page.getByTitle("旧版测试库", { exact: true }).click();
  const password = page.getByLabel("项目密码", { exact: true });
  await password.fill("fixture-project");
  await password.press("Enter");
  const confirm = page.getByRole("button", { name: "一键导入" });
  await expect(confirm).toBeVisible();
  await expect(page.getByText(/3 项资源曾选择记住密码/)).toBeVisible();
  await expect(password).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).legacyFixture.imports)).toBe(
    0,
  );
  await confirm.click();
  await expect
    .poll(() => page.evaluate(() => (window as any).legacyFixture))
    .toEqual({
      imports: 1,
      unlocks: 1,
      connected: 1,
      deny: false,
    });
  await expect(page.getByPlaceholder("连接密码", { exact: true })).toBeHidden();
});

test("已解锁可跳过，重连不重复提示，锁菜单重试授权不再验密", async ({
  page,
}) => {
  await legacyWorkspace(page, true);
  const db = page.getByTitle("旧版测试库", { exact: true });
  await db.click();
  await page.getByRole("button", { name: "暂不导入" }).click();
  const password = page.getByPlaceholder("连接密码", { exact: true });
  for (let i = 0; i < 2; i++) {
    if (i) await db.click();
    await expect(password).toBeVisible();
    await page.getByRole("button", { name: /取\s*消/ }).click();
    await expect(password).toBeHidden();
  }
  expect(await page.evaluate(() => (window as any).legacyFixture.imports)).toBe(
    0,
  );
  await page.getByTitle(/^项目管理 · /).click();
  await page.getByText("导入旧系统凭据", { exact: true }).click();
  const confirm = page.getByRole("button", { name: "一键导入" });
  await page.evaluate(() => ((window as any).legacyFixture.deny = true));
  await confirm.click();
  await expect(page.locator(".ant-modal").getByRole("alert")).toContainText(
    "导入已回退",
  );
  await page.evaluate(() => ((window as any).legacyFixture.deny = false));
  await confirm.click();
  await expect(confirm).toBeHidden();
  await db.click();
  await expect
    .poll(() => page.evaluate(() => (window as any).legacyFixture))
    .toEqual({
      imports: 2,
      unlocks: 0,
      connected: 1,
      deny: false,
    });
});
