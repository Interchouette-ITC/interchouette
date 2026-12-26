const puppeteer = require(
  require.resolve("puppeteer-core", {
    paths: [
      process.env.NEWS_BROWSER_MODULE_DIR,
      process.cwd(),
      `${process.cwd()}/backend`,
    ].filter(Boolean),
  }),
);

async function closeBrowser(browser) {
  const chrome = browser.process();
  try {
    await Promise.race([
      browser.close(),
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error("browser close timed out")), 10000),
      ),
    ]);
  } catch (_) {
    // Fall through to SIGKILL below.
  }
  if (chrome && chrome.exitCode === null && !chrome.killed) {
    try {
      chrome.kill("SIGKILL");
    } catch (_) {
      // Already gone.
    }
  }
}

function sourceConfig(source) {
  if (source === "x") {
    return {
      label: "X",
      waitForPosts: () =>
        document.querySelector(
          '[role="article"][data-href*="/Interchouette/status/"]',
        ),
      missingPosts: "X page contains no posts",
    };
  }
  return {
    label: "LinkedIn",
    waitForPosts: () =>
      document.querySelector(
        '[data-urn^="urn:li:activity:"], .feed-shared-update-v2, article[data-activity-urn]',
      ) || /urn:li:activity:\d+/.test(document.documentElement.innerHTML),
    missingPosts: "LinkedIn page contains no posts",
  };
}

async function main() {
  let input = "";
  for await (const chunk of process.stdin) input += chunk;
  const {
    url,
    socksAddr,
    headless = true,
    userAgent,
    source = "linkedin",
  } = JSON.parse(input);
  const config = sourceConfig(source);
  const browser = await puppeteer.launch({
    executablePath:
      process.env.PUPPETEER_EXECUTABLE_PATH || "/usr/bin/chromium",
    headless: headless ? "shell" : false,
    timeout: 30000,
    args: [
      `--proxy-server=socks5://${socksAddr}`,
      "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
      "--disable-background-networking",
      "--disable-crash-reporter",
      "--disable-breakpad",
      "--disable-gpu",
      "--disable-dev-shm-usage",
      "--renderer-process-limit=1",
    ],
  });
  try {
    console.error("Puppeteer: Chromium launched");
    const page = await browser.newPage();
    if (userAgent) {
      await page.setUserAgent(userAgent);
    }
    let status;
    page.on("response", (response) => {
      if (
        response.request().isNavigationRequest() &&
        response.frame() === page.mainFrame()
      ) {
        status = response.status();
        console.error(
          `Puppeteer: ${config.label} navigation HTTP ${status}`,
        );
      }
    });
    await page.goto(url, { waitUntil: "domcontentloaded", timeout: 60000 });
    try {
      await page.waitForFunction(config.waitForPosts, { timeout: 20000 });
    } catch (error) {
      if (!(error instanceof puppeteer.TimeoutError)) throw error;
      throw new Error(
        `${config.missingPosts} (HTTP ${status ?? "unknown"}, title: ${await page.title()})`,
      );
    }
    console.error(`Puppeteer: ${config.label} post content detected`);
    process.stdout.write(await page.content());
  } finally {
    await closeBrowser(browser);
  }
}

main().catch((error) => {
  console.error(`News browser fetch failed: ${error.message}`);
  process.exitCode = 1;
});
