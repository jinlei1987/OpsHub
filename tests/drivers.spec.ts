import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const profile = {
      kind: "mysql",
      name: "订单库",
      host: "127.0.0.1",
      port: 3306,
      env: "prod",
      database: "shop",
      username: "operator",
      server: "",
      tls: false,
    };
    const builtin = {
      id: "",
      name: "MySQL Connector/J",
      driverClass: "com.mysql.cj.jdbc.Driver",
      version: "9.1.0",
    };
    const custom = { ...builtin, id: "a".repeat(64), version: "8.0.33" };
    const items = [builtin];
    let defaultId = "";
    let drop = () => {};
    let pending = custom;
    Object.assign(window, {
      isTauri: true,
      simulateDrop: () => drop(),
      __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
      __TAURI_INTERNALS__: {
        transformCallback: (cb: () => void) => {
          drop = cb;
          return 1;
        },
        unregisterCallback: () => {},
        invoke: async (cmd: string, args: any) => {
          switch (cmd) {
            case "plugin:event|listen":
              return 1;
            case "plugin:event|unlisten":
              return;
            case "inventory":
              return structuredClone({
                profiles: [{ id: "p", profile, remembered: false }],
                drivers: ["mysql", "mongo", "redis"],
                ops: {
                  projects: [{ id: "p", name: "测试项目" }],
                  assets: [],
                  links: [],
                },
              });
            case "driver_list":
              return structuredClone({
                items:
                  args.kind === "gbase8a" ? items.filter((d) => d.id) : items,
                defaultId,
                downloadable: args.kind === "mysql",
              });
            case "driver_versions":
              if (args.kind !== "mysql") break;
              return {
                coordinate: "com.mysql:mysql-connector-j",
                versions: [
                  { version: "9.1.0", recommended: true },
                  { version: "8.0.33", recommended: false },
                ],
              };
            case "driver_download":
              if (
                args.kind !== "mysql" ||
                args.source !== "aliyun" ||
                !args.progress
              )
                throw Error("参数错误");
              pending = {
                ...builtin,
                id: "b".repeat(64),
                version: args.version,
                source: `maven.aliyun.com · com.mysql:mysql-connector-j:${args.version} · 与内置校验值一致`,
              };
              return {
                token: "fixture",
                info: pending,
                file: `mysql-connector-j-${args.version}.jar`,
              };
            case "driver_download_cancel":
              return;
            case "driver_inspect":
              pending = custom;
              return {
                token: "fixture",
                info: custom,
                file: args.dropped ? "dropped.jar" : "chosen.jar",
              };
            case "driver_import":
              if (args.token !== "fixture") throw Error();
              items.push(pending);
              return pending.id;
            case "driver_default":
              defaultId = args.id;
              return;
            case "driver_remove":
              if (defaultId !== args.id)
                items.splice(
                  items.findIndex((d) => d.id === args.id),
                  1,
                );
              return;
            case "driver_test":
              if (args.id) return { driver: "Connector/J" };
              if (args.kind === "oracle" && args.id === "")
                return { driver: "oracle.jdbc.OracleDriver" };
              break;
            case "driver_scan":
              return { token: "fixture", info: custom, file: "scanned.jar" };
            case "update_connection":
              if (
                args.id !== "p" ||
                args.password !== "fixture" ||
                args.profile.driverId ||
                args.profile.host !== "localhost"
              )
                throw Error("参数错误");
              Object.assign(profile, args.profile);
              return;
            case "execute":
              if (args.action === "catalog")
                return { objects: [], version: "test" };
          }
          throw Error("未知请求");
        },
      },
    });
  });
  await page.goto("/");
  await expect(page.getByTitle("订单库")).toBeVisible();
});

test("Oracle 扫描自动选用可加载的驱动，首次发现外部包要确认", async ({
  page,
}) => {
  await page.getByTitle("新建连接", { exact: true }).first().click();
  await page.locator(".kinds").getByText("Oracle", { exact: true }).click();
  await expect(page.getByRole("spinbutton", { name: /端口/ })).toHaveValue(
    "1521",
  );
  await expect(page.getByPlaceholder("例如 ORCLPDB1")).toBeVisible();
  await page.getByText("服务名 (Service Name)", { exact: true }).click();
  await page
    .locator(".ant-select-item-option:visible")
    .getByText("SID", { exact: true })
    .click();
  await expect(
    page.getByPlaceholder("例如 ORCL", { exact: true }),
  ).toBeVisible();
  const manage = () => page.getByRole("button", { name: "管理驱动" }).click();
  await manage();
  await page.getByText("自动扫描").click();
  await expect(
    page.getByText("已加载并选用 oracle.jdbc.OracleDriver"),
  ).toBeVisible();
  await page.getByText("使用此版本").click();
  await page.getByText("GBase 8a", { exact: true }).click();
  await manage();
  await page.getByText("自动扫描").click();
  await expect(page.locator(".manager")).toContainText("scanned.jar");
  await expect(page.getByText("信任并加载")).toBeVisible();
  await expect(page.getByText("创建并连接")).toBeDisabled();
});

test("预检、取消、拖入确认、测试、设默认和移除本机版本", async ({ page }) => {
  const selected = page.locator(".driver-field .ant-select-selection-item");
  const create = () =>
    page.getByTitle("新建连接", { exact: true }).first().click();
  const manage = () => page.getByRole("button", { name: "管理驱动" }).click();
  const manager = page.locator(".manager");
  const custom = manager.locator("article").filter({ hasText: "自定义" });
  await create();
  await expect(selected).toHaveText("9.1.0 · 内置");
  await expect(page.getByRole("button", { name: "管理驱动" })).toHaveText(
    "管理",
  );
  await page.locator(".ant-modal").screenshot({
    path: ".test-results/new-connection.png",
    animations: "disabled",
  });
  await selected.click();
  await expect(page.locator(".ant-select-item-option:visible")).toContainText(
    "默认",
  );
  await page.keyboard.press("Escape");
  await expect(page.locator(".ant-select-item-option:visible")).toHaveCount(0);
  await expect(selected).toHaveText("9.1.0 · 内置");
  await selected.click();
  await page.locator(".ant-select-item-option:visible").click();
  await manage();
  await manager.locator(".dropzone").click();
  await expect(manager).toContainText("chosen.jar");
  await manager.getByText("取消导入").click();
  await expect(custom).toHaveCount(0);
  await page.evaluate(() => (window as any).simulateDrop());
  await expect(manager).toContainText("dropped.jar");
  await expect(manager).toContainText("SHA-256");
  await manager.getByText("信任并加载").click();
  await expect(custom).toContainText("8.0.33");
  await custom.getByText("测试加载").click();
  await expect(page.getByText("加载成功 · Connector/J")).toBeVisible();
  await custom.getByText("设为默认").click();
  await expect(custom.locator("strong")).toContainText("默认");
  await expect(custom.getByRole("button", { name: /移\s*除/ })).toBeDisabled();
  await page.screenshot({ path: ".test-results/drivers.png" });
  await custom.getByText("使用此版本").click();
  await expect(selected).toHaveText("8.0.33 · 自定义");
  await page
    .locator(".ant-modal:visible")
    .first()
    .locator(".ant-modal-close")
    .click();
  await expect(selected).toHaveCount(0);
  await create();
  await expect(selected).toHaveText("8.0.33 · 自定义");
  await page
    .locator(".ant-modal:visible")
    .first()
    .locator(".ant-modal-close")
    .click();
  await expect(selected).toHaveCount(0);
  await page.getByTitle("订单库").click({ button: "right" });
  await page
    .locator(".context-actions .ant-menu-item")
    .filter({ hasText: "编辑连接" })
    .click();
  await expect(selected).toContainText("内置");
  await manage();
  await manager.locator("article").first().getByText("设为默认").click();
  await custom.getByRole("button", { name: /移\s*除/ }).click();
  await manager.getByText("确认移除").click();
  await expect(custom).toHaveCount(0);
  await expect(manager.locator("article")).toHaveCount(1);
});

test("原地编辑生产标签的连接，修改目标清空口令并重新验证", async ({ page }) => {
  await page.getByTitle("深色模式").click();
  await page.getByTitle("订单库").click({ button: "right" });
  await page
    .locator(".context-actions .ant-menu-item")
    .filter({ hasText: "编辑连接" })
    .click();
  await expect(page.locator(".driver-field")).toContainText("内置");
  await expect(page.locator(".ant-modal-title")).toHaveText("编辑连接 · MySQL");
  await expect(page.locator(".kinds button")).toHaveCount(0);
  await page.locator(".ant-modal").screenshot({
    path: ".test-results/edit-dark.png",
    animations: "disabled",
  });
  const fields = page.locator(".fields");
  const password = fields.locator("input[type=password]");
  await expect(password).toHaveValue("");
  await fields.getByLabel("连接名称").fill("新订单库");
  await password.fill("fixture");
  await fields.getByLabel("主机").fill("localhost");
  await expect(password).toHaveValue("");
  await page.getByText("保存修改").click();
  await expect(page.locator(".note")).toContainText("请重新输入密码");
  await page.screenshot({ path: ".test-results/edit-connection.png" });
  await password.fill("fixture");
  await page.getByText("保存修改").click();
  await expect(page.getByTitle("新订单库")).toBeVisible();
  await expect(page.getByTitle("订单库", { exact: true })).toHaveCount(0);
});

test("未内置驱动的类型允许导入，也能取消默认并移除最后一个版本", async ({
  page,
}) => {
  await page.getByTitle("新建连接", { exact: true }).first().click();
  await page.getByText("GBase 8a", { exact: true }).click();
  await expect(page.getByText("创建并连接")).toBeDisabled();
  await page.getByRole("button", { name: "管理驱动" }).click();
  const manager = page.locator(".manager");
  await expect(manager).toContainText("尚未安装");
  await manager.locator(".dropzone").click();
  await manager.getByText("信任并加载").click();
  await manager.getByText("设为默认").click();
  await manager.getByText("取消默认").click();
  await manager.getByRole("button", { name: /移\s*除/ }).click();
  await manager.getByText("确认移除").click();
  await expect(manager).toContainText("尚未安装");
  await expect(page.getByText("创建并连接")).toBeDisabled();
});

test("从 Maven 下载：切换镜像、选版本，下载后仍需信任并加载", async ({
  page,
}) => {
  await page.getByTitle("新建连接", { exact: true }).first().click();
  await page.getByRole("button", { name: "管理驱动" }).click();
  const manager = page.locator(".manager");
  await manager.getByRole("button", { name: /从 Maven 下载/ }).click();
  const picked = manager.locator(".ant-select-selection-item");
  await expect(picked.filter({ hasText: "9.1.0（推荐）" })).toBeVisible();
  await expect(manager).toContainText("com.mysql:mysql-connector-j:9.1.0");
  // 默认使用中央仓库，切换镜像后重新读取版本列表。
  await expect(picked.filter({ hasText: "Maven 中央仓库" })).toBeVisible();
  await manager.locator(".ant-select").first().click();
  await page
    .locator(".ant-select-item-option:visible")
    .filter({ hasText: "阿里云镜像" })
    .click();
  await expect(picked.filter({ hasText: "阿里云镜像" })).toBeVisible();
  await manager.getByRole("button", { name: /^\s*下\s*载\s*$/ }).click();
  await expect(manager.getByText("确认信任此 JDBC 驱动？")).toBeVisible();
  await expect(manager).toContainText("mysql-connector-j-9.1.0.jar");
  await expect(manager).toContainText("maven.aliyun.com");
  await expect(manager).toContainText("与内置校验值一致");
  await manager.getByText("信任并加载").click();
  const downloaded = manager.locator("article").filter({ hasText: "bbbbbbbb" });
  await expect(downloaded).toContainText("自定义 · 9.1.0");
  await expect(
    page.locator(".driver-field .ant-select-selection-item"),
  ).toHaveText("9.1.0 · 自定义");
  await downloaded.getByText("测试加载").click();
  await expect(page.getByText("加载成功 · Connector/J")).toBeVisible();
  await manager.screenshot({ path: ".test-results/drivers-maven.png" });
});

test("厂商驱动只提示导入，不提供下载入口", async ({ page }) => {
  await page.getByTitle("新建连接", { exact: true }).first().click();
  await page.getByText("GBase 8a", { exact: true }).click();
  await page.getByRole("button", { name: "管理驱动" }).click();
  const manager = page.locator(".manager");
  await expect(manager).toContainText("需从厂商获取后导入");
  await expect(
    manager.getByRole("button", { name: /从 Maven 下载/ }),
  ).toHaveCount(0);
});

test("悬停图标可点击，更多与右键均可移除，取消保留本机连接", async ({
  page,
}) => {
  const node = page.getByTitle("订单库", { exact: true });
  const menu = page.locator(".context-actions");
  await node.hover();
  await page.getByTitle("移除连接", { exact: true }).click();
  const modal = page.locator(".ant-modal:visible");
  await expect(modal).toContainText("数据库内容不变");
  await modal.getByRole("button", { name: /取\s*消/ }).click();
  await expect(modal).toHaveCount(0);
  await page.getByRole("button", { name: "订单库 的连接操作" }).click();
  await menu.getByText("移除连接").click();
  await expect(modal).toContainText("移除连接「订单库」");
  await modal.getByRole("button", { name: /取\s*消/ }).click();
  await expect(modal).toHaveCount(0);
  await node.click({ button: "right" });
  await expect(menu.getByText("移除连接")).toBeVisible();
  await page.keyboard.press("Escape");
  await page
    .locator(".node-name")
    .filter({ hasText: "零售示例" })
    .click({ button: "right" });
  await expect(menu.getByText("新建查询")).toBeVisible();
  await expect(menu.getByText("移除连接")).toHaveCount(0);
});

test("复制同一目标先提示，返回保留表单，不会覆盖原连接", async ({ page }) => {
  await page.getByTitle("订单库", { exact: true }).click({ button: "right" });
  await page.locator(".context-actions").getByText("复制连接").click();
  await page.getByText("创建并连接").click();
  await expect(page.getByText("已有相同的连接")).toBeVisible();
  await page.getByText("返回检查").click();
  await expect(page.locator(".fields").getByLabel("连接名称")).toHaveValue(
    "订单库 副本",
  );
  await expect(page.getByTitle("订单库", { exact: true })).toHaveCount(1);
});

test("移除连接只在确认后通知本机，并从列表消失", async ({ page }) => {
  await page.evaluate(() => {
    const api = (window as any).__TAURI_INTERNALS__;
    const invoke = api.invoke;
    const requests: { id: string; remove: boolean }[] = [];
    (window as any).disconnects = requests;
    api.invoke = async (cmd: string, args: any) => {
      if (cmd === "disconnect") {
        requests.push(args);
        return;
      }
      const result = await invoke(cmd, args);
      if (cmd === "inventory" && requests[0]?.remove)
        result.profiles = result.profiles.filter(
          (c: any) => c.id !== requests[0].id,
        );
      return result;
    };
  });
  const row = page.getByTitle("订单库", { exact: true });
  await row.click({ button: "right" });
  await page.locator(".context-actions").getByText("移除连接").click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("已保存的凭据");
  expect(await page.evaluate(() => (window as any).disconnects)).toEqual([]);
  await dialog.getByRole("button", { name: "移除连接", exact: true }).click();
  await expect(row).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).disconnects)).toEqual([
    { id: "p", remove: true },
  ]);
  await expect(
    page.locator(".node-name").filter({ hasText: "零售示例" }),
  ).toBeVisible();
});
