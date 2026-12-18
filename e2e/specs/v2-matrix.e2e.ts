import { test, expect } from "@playwright/test";
import { injectV2IpcMocks } from "../helpers/v2-ipc-mock";

const PLATFORMS = [
  { id: "openclaw", label: "OpenClaw", expectedReplyPrefix: "OpenClaw reply to:", allowOpenClawText: true },
  { id: "hermes", label: "Hermes Agent", expectedReplyPrefix: "Hermes reply to:", allowOpenClawText: false },
  { id: "nod", label: "n8n Nod", expectedReplyPrefix: "n8n Nod reply to:", allowOpenClawText: false },
] as const;

const TARGETS = [
  { id: "local", label: "Local", ip: "" },
  { id: "cloud", label: "Remote SSH", ip: "203.0.113.42" },
] as const;

test.describe("Clawnetes V2 Full 3x2 Agent Matrix (Local + Remote SSH)", () => {
  for (const plat of PLATFORMS) {
    for (const target of TARGETS) {
      test(`${plat.label} (${target.label}): 4-stage setup, remote model refresh, deploy, chat, and inspector`, async ({ page }) => {
        await injectV2IpcMocks(page);
        await page.goto("/");

        // Open Setup Studio
        await page.getByTestId("btn-open-setup").click();
        await expect(page.getByTestId("setup-stage-target")).toBeVisible();

        // Stage 1: Select platform + target
        await page.getByTestId(`setup-platform-${plat.id}`).click();
        await page.getByTestId(`setup-target-${target.id}`).click();

        if (target.id === "cloud") {
          await page.getByTestId("input-ssh-ip").fill(target.ip);
          await page.getByTestId("input-ssh-user").fill("ubuntu");
          await page.getByTestId("btn-ssh-test").click();
          await expect(page.getByTestId("ssh-status-ok")).toBeVisible();
        }

        await page.getByTestId("btn-target-next").click();

        // Stage 2: Preflight
        await expect(page.getByTestId("setup-stage-preflight")).toBeVisible();
        if (!plat.allowOpenClawText) {
          await expect(page.getByTestId("v2-setup-studio")).not.toContainText("OpenClaw");
        }
        await page.getByTestId("btn-preflight-next").click();

        // Stage 3: Configure + Remote Model Manifest Refresh + Custom Themed Select
        await expect(page.getByTestId("setup-stage-configure")).toBeVisible();
        await expect(page.locator("select")).toHaveCount(0);
        await page.getByTestId("btn-refresh-models").click();
        await expect(page.getByTestId("manifest-source-badge")).toContainText("2029-10-01");
        await expect(page.getByTestId("manifest-feedback")).toContainText("Updated");
        await page.getByTestId("input-api-key").fill("sk-test-v2-key");
        await page.getByTestId("btn-start-deploy").click();

        // Stage 4: Deploy & verify completion
        await expect(page.getByTestId("setup-stage-deploy")).toBeVisible();
        await expect(page.getByTestId("btn-deploy-open-workspace")).toBeVisible();
        await page.getByTestId("btn-deploy-open-workspace").click();

        // Workspace connected + zero cross-platform copy leak
        await expect(page.getByTestId("v2-workspace")).toBeVisible();
        await expect(page.getByTestId("workspace-status-pill")).toHaveText("Connected");
        if (!plat.allowOpenClawText) {
          await expect(page.getByTestId("v2-workspace")).not.toContainText("OpenClaw");
        }

        // Send a message and verify reply end-to-end
        const prompt = `Hello ${plat.label} on ${target.label}`;
        await page.getByTestId("chat-composer").fill(prompt);
        await page.getByTestId("chat-send").click();
        await expect(
          page.getByTestId("chat-msg-assistant").filter({ hasText: `${plat.expectedReplyPrefix} ${prompt}` }).first(),
        ).toBeVisible();

        // Open Inspector -> Maintenance -> confirm Repair
        await page.getByTestId("btn-toggle-inspector").click();
        await expect(page.getByTestId("v2-inspector")).toBeVisible();
        if (!plat.allowOpenClawText) {
          await expect(page.getByTestId("v2-inspector")).not.toContainText("OpenClaw");
        }
        await page.getByTestId("inspector-tab-maintenance").click();
        await page.getByTestId("maint-trigger-repair").click();
        await page.getByTestId("maint-confirm-repair").click();
        await expect(page.getByTestId("inspector-logs")).toContainText("repair completed");

        // Verify remote SSH commands actually ran for cloud targets
        const calls = await page.evaluate(
          () => (window as unknown as { __V2_INVOKED__: Array<{ cmd: string; args: any }> }).__V2_INVOKED__,
        );
        expect(calls.some((c) => c.cmd === "env_install" && c.args?.platform === plat.id)).toBe(true);
        expect(calls.some((c) => c.cmd === "env_configure" && c.args?.platform === plat.id)).toBe(true);
        if (target.id === "cloud") {
          expect(calls.some((c) => c.cmd === "start_ssh_tunnel")).toBe(true);
          expect(calls.some((c) => c.cmd === "verify_tunnel_connectivity" && c.args?.platform === plat.id)).toBe(true);
        }
      });
    }
  }
});

test.describe("Stopped-Service Recovery, Command Palette & Layout Integrity", () => {
  test("shows 'n8n Nod is stopped' (never OpenClaw) and starts cleanly in one click", async ({ page }) => {
    await injectV2IpcMocks(page, {
      initialStatus: { "openclaw:local": "not_installed", "hermes:local": "stopped", "nod:local": "stopped" },
    });
    await page.goto("/");

    // Switch to n8n Nod
    await page.getByTestId("env-switcher-trigger").click();
    await page.getByTestId("env-option-local-nod").click();

    await expect(page.getByTestId("state-card-title")).toHaveText("n8n Nod is stopped");
    await expect(page.getByTestId("v2-workspace")).not.toContainText("OpenClaw");

    if (process.env.CAPTURE_QA_SHOTS) {
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.getByTestId("theme-dark").click();
      await page.screenshot({ path: `${process.env.CAPTURE_QA_SHOTS}/v2-nod-stopped-dark.png` });
      await page.getByTestId("btn-open-setup").click();
      await page.screenshot({ path: `${process.env.CAPTURE_QA_SHOTS}/v2-setup-dark.png` });
      await page.getByTestId("theme-light").click();
      await page.screenshot({ path: `${process.env.CAPTURE_QA_SHOTS}/v2-setup-light.png` });
      await page.getByTestId("btn-setup-cancel").click();
    }

    // One-click start transitions smoothly to Connected
    await page.getByTestId("btn-state-start-service").click();
    await expect(page.getByTestId("workspace-status-pill")).toHaveText("Connected");
  });

  test("command palette, theme toggle, and sidebar layout have zero horizontal overflow or clipping", async ({ page }) => {
    await injectV2IpcMocks(page, {
      initialStatus: { "openclaw:local": "running", "hermes:local": "running", "nod:local": "running" },
    });
    await page.setViewportSize({ width: 1200, height: 780 });
    await page.goto("/");

    // Check theme switching
    await page.getByTestId("theme-light").click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await page.getByTestId("theme-dark").click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");

    // Command palette switches environment
    await page.getByTestId("btn-open-palette").click();
    await expect(page.getByTestId("v2-command-palette")).toBeVisible();
    await page.getByTestId("palette-input").fill("n8n Nod");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("active-platform-label")).toHaveText("n8n Nod");

    // Assert zero horizontal overflow across shell and sidebar
    const layoutMetrics = await page.evaluate(() => {
      const shell = document.querySelector('[data-testid="v2-app-shell"]') as HTMLElement;
      const sidebar = document.querySelector('[data-testid="v2-sidebar"]') as HTMLElement;
      return {
        shellOverflowX: shell.scrollWidth - shell.clientWidth,
        sidebarOverflowX: sidebar.scrollWidth - sidebar.clientWidth,
      };
    });
    expect(layoutMetrics.shellOverflowX).toBeLessThanOrEqual(1);
    expect(layoutMetrics.sidebarOverflowX).toBeLessThanOrEqual(1);
  });

  test("all dropdowns are custom theme-aware listboxes (zero native <select>) with latest models and search", async ({ page }) => {
    await injectV2IpcMocks(page, {
      initialStatus: { "openclaw:local": "running", "hermes:local": "running", "nod:local": "running" },
    });
    await page.setViewportSize({ width: 1280, height: 820 });
    await page.goto("/");

    // Navigate to Setup Studio -> Configure n8n Nod -> switch provider to Google Gemini
    await page.getByTestId("btn-open-setup").click();
    await page.getByTestId("setup-platform-nod").click();
    await page.getByTestId("btn-target-next").click();
    await page.getByTestId("btn-preflight-next").click();
    await page.getByTestId("btn-toggle-advanced").click();

    // Zero native <select> elements anywhere in the DOM
    await expect(page.locator("select")).toHaveCount(0);

    // Select Google Gemini via custom provider dropdown
    await page.getByTestId("select-provider").click();
    await page.getByRole("option", { name: "Google Gemini" }).click();
    await expect(page.getByTestId("select-provider")).toContainText("Google Gemini");

    // Verify Dark theme popover uses dark surface (#1b1e25 = rgb(27, 30, 37))
    await page.getByTestId("theme-dark").click();
    await page.getByTestId("select-model").click();
    const darkPopover = page.getByTestId("select-model-popover");
    await expect(darkPopover).toBeVisible();
    await expect(darkPopover).toContainText("Gemini 4 Neon");
    await expect(darkPopover).toContainText("Gemini 4 Hydrogen");
    const darkColors = await darkPopover.evaluate((el) => {
      const st = getComputedStyle(el);
      return { bg: st.backgroundColor, fg: st.color };
    });
    expect(darkColors.bg).toBe("rgb(27, 30, 37)");
    expect(darkColors.fg).toBe("rgb(242, 244, 248)");

    if (process.env.CAPTURE_DROPDOWN_SHOTS) {
      await page.screenshot({ path: `${process.env.CAPTURE_DROPDOWN_SHOTS}/v2-dropdown-dark.png` });
    }

    // Search inside popover and select with keyboard
    await page.getByTestId("select-model-search").fill("Hydrogen");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("select-model")).toContainText("Gemini 4 Hydrogen");

    // Verify Light theme popover uses light surface (#ffffff = rgb(255, 255, 255))
    await page.getByTestId("theme-light").click();
    await page.getByTestId("select-model").click();
    const lightPopover = page.getByTestId("select-model-popover");
    await expect(lightPopover).toBeVisible();
    const lightColors = await lightPopover.evaluate((el) => {
      const st = getComputedStyle(el);
      return { bg: st.backgroundColor, fg: st.color };
    });
    expect(lightColors.bg).toBe("rgb(255, 255, 255)");
    expect(lightColors.fg).toBe("rgb(17, 24, 39)");

    if (process.env.CAPTURE_DROPDOWN_SHOTS) {
      await page.screenshot({ path: `${process.env.CAPTURE_DROPDOWN_SHOTS}/v2-dropdown-light.png` });
    }

    await page.keyboard.press("Escape");
    await expect(lightPopover).toBeHidden();

    // Also verify Inspector Settings dropdowns have zero native <select> elements
    await page.getByTestId("btn-setup-cancel").click();
    await page.getByTestId("btn-toggle-inspector").click();
    await page.getByTestId("inspector-tab-settings").click();
    await expect(page.locator("select")).toHaveCount(0);
    await page.getByTestId("inspector-select-model").click();
    await expect(page.getByTestId("inspector-select-model-popover")).toBeVisible();
  });

  test("API key entered for OpenClaw (Gemini 4 Neon) is automatically selectable for n8n Nod without re-entering", async ({ page }) => {
    await injectV2IpcMocks(page);
    await page.goto("/");

    const testGeminiKey = "AIzaSyReusableKeyTest987654";

    // 1. Deploy OpenClaw locally with Google Gemini -> Gemini 4 Neon
    await page.getByTestId("btn-open-setup").click();
    await page.getByTestId("setup-platform-openclaw").click();
    await page.getByTestId("setup-target-local").click();
    await page.getByTestId("btn-target-next").click();
    await page.getByTestId("btn-preflight-next").click();

    await page.getByTestId("select-provider").click();
    await page.getByRole("option", { name: "Google Gemini" }).click();
    await expect(page.getByTestId("select-model")).toContainText("Gemini 4 Neon");
    await page.getByTestId("input-api-key").fill(testGeminiKey);
    await page.getByTestId("btn-start-deploy").click();
    await expect(page.getByTestId("btn-deploy-open-workspace")).toBeVisible();
    await page.getByTestId("btn-deploy-open-workspace").click();
    await expect(page.getByTestId("workspace-status-pill")).toHaveText("Connected");

    // 2. Now set up n8n Nod locally with Google Gemini -> Gemini 4 Neon WITHOUT re-entering the API key!
    await page.getByTestId("btn-open-setup").click();
    await page.getByTestId("setup-platform-nod").click();
    await page.getByTestId("setup-target-local").click();
    await page.getByTestId("btn-target-next").click();
    await page.getByTestId("btn-preflight-next").click();

    await page.getByTestId("select-provider").click();
    await page.getByRole("option", { name: "Google Gemini" }).click();
    await expect(page.getByTestId("select-model")).toContainText("Gemini 4 Neon");

    // Saved key from OpenClaw must be auto-selected & visible via themed selector
    await expect(page.getByTestId("saved-key-badge")).toContainText("OpenClaw");
    await expect(page.getByTestId("select-saved-api-key")).toContainText("AIza••••7654");

    // Deploy n8n Nod immediately without touching any API key input
    await page.getByTestId("btn-start-deploy").click();
    await expect(page.getByTestId("btn-deploy-open-workspace")).toBeVisible();
    await page.getByTestId("btn-deploy-open-workspace").click();
    await expect(page.getByTestId("workspace-status-pill")).toHaveText("Connected");

    // Verify n8n Nod received the exact reused key and google/gemini-4-neon
    const calls = await page.evaluate(
      () => (window as unknown as { __V2_INVOKED__: Array<{ cmd: string; args: any }> }).__V2_INVOKED__,
    );
    const nodConfigure = calls.find((c) => c.cmd === "env_configure" && c.args?.platform === "nod");
    expect(nodConfigure?.args?.config?.provider).toBe("google");
    expect(nodConfigure?.args?.config?.model).toBe("google/gemini-4-neon");
    expect(nodConfigure?.args?.config?.api_key).toBe(testGeminiKey);
  });
});
