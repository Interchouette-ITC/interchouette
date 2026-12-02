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

async function main() {
  let input = "";
  for await (const chunk of process.stdin) input += chunk;
  const { url, socksAddr, cookie, headless = true } = JSON.parse(input);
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
    if (cookie) {
      await browser.setCookie({
        name: "li_at",
        value: cookie,
        domain: ".linkedin.com",
        path: "/",
        secure: true,
      });
    }
    let status;
    page.on("response", (response) => {
      if (
        response.request().isNavigationRequest() &&
        response.frame() === page.mainFrame()
      ) {
        status = response.status();
        console.error(`Puppeteer: LinkedIn navigation HTTP ${status}`);
      }
    });
    await page.goto(url, { waitUntil: "domcontentloaded", timeout: 60000 });
    try {
      await page.waitForFunction(
        () =>
          document.querySelector(
            '[data-urn^="urn:li:activity:"], .feed-shared-update-v2, article[data-activity-urn]',
          ) || /urn:li:activity:\d+/.test(document.documentElement.innerHTML),
        { timeout: 20000 },
      );
    } catch (error) {
      if (!(error instanceof puppeteer.TimeoutError)) throw error;
      throw new Error(
        `LinkedIn page contains no posts (HTTP ${status ?? "unknown"}, title: ${await page.title()})`,
      );
    }
    console.error("Puppeteer: LinkedIn post content detected");
    process.stdout.write(await page.content());
  } finally {
    await closeBrowser(browser);
  }
}

main().catch((error) => {
  console.error(`LinkedIn browser fetch failed: ${error.message}`);
  process.exitCode = 1;
});
