// @name InfCord Updater
// @description Checks GitHub for a newer InfCord release on launch and every 30 minutes while open; offers update
// @version 1.0.0
// @author InfCord
// @permissions http

// ---------------------------------------------------------------------------
// 1) checks immediately when Phoenix starts (this file loads at launch)
// 2) then re-checks every INTERVAL while Phoenix stays open
// On a newer release it shows a toast; "restart Phoenix to update" applies it
// (the launcher stages + swaps the DLL on restart), and the click opens the
// release page.
// ---------------------------------------------------------------------------

// ===== CONFIG =====
const REPO     = "NamsJr/InfCord";   // owner/repo hosting the releases
const CURRENT  = "0.1.0";            // version THIS build is (bump per release)
const INTERVAL = 30 * 60 * 1000;     // 30 min (phoenix.sleep caps at 1h)
// ==================

let stopped = false;
phoenix.onUnload(() => { stopped = true; });

function cmp(a, b) {
  const pa = String(a).replace(/^v/i, "").split(".").map(Number);
  const pb = String(b).replace(/^v/i, "").split(".").map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] || 0, y = pb[i] || 0;
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

async function check() {
  try {
    const res = await phoenix.fetch(
      "https://api.github.com/repos/" + REPO + "/releases/latest",
      { headers: { "Accept": "application/vnd.github+json", "User-Agent": "InfCord-Updater" } }
    );
    if (!res || !res.ok) return;
    const rel = res.json();
    const latest = String((rel && rel.tag_name) || "").trim();
    if (!latest) return;
    if (cmp(CURRENT, latest) >= 0) return;                    // already current
    if (phoenix.storage.get("notified") === latest) return;   // already told for this version
    phoenix.storage.set("notified", latest);

    const clean = latest.replace(/^v/i, "");
    const url = (rel && rel.html_url) || ("https://github.com/" + REPO + "/releases/latest");
    phoenix.ui.notify({
      title: "InfCord update available",
      body: "v" + clean + " is out — restart Phoenix to update, or click to open the release.",
      durationMs: 0,
      onPress: () => { if (phoenix.ui.openUrl) phoenix.ui.openUrl(url); },
    });
  } catch (e) {
    if (phoenix.log && phoenix.log.warn) phoenix.log.warn("InfCord updater: " + e);
  }
}

(async () => {
  await check();                 // 1) on launch
  while (!stopped) {             // 2) every INTERVAL while open
    await phoenix.sleep(INTERVAL);
    if (!stopped) await check();
  }
})();
