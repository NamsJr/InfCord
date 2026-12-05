// @description InfCord update check — shows a toast when a newer release exists
// @version 1.0.0
// @author InfCord
// @permissions http

// ===== EDIT THESE TWO LINES =====
const REPO    = "yourname/InfCord";   // GitHub owner/repo that hosts the releases
const CURRENT = "0.1.0";              // InfCord version this build is
// ================================

function vcmp(a, b) {
  const pa = String(a).replace(/^v/i, "").split(".").map(Number);
  const pb = String(b).replace(/^v/i, "").split(".").map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] || 0, y = pb[i] || 0;
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

(async () => {
  try {
    const res = await phoenix.fetch(
      `https://api.github.com/repos/${REPO}/releases/latest`,
      { headers: { "User-Agent": "InfCord-Updater", "Accept": "application/vnd.github+json" } }
    );
    if (!res || !res.ok) return;
    const rel = await res.json();
    const latest = (rel.tag_name || "").trim();
    if (!latest) return;

    if (vcmp(CURRENT, latest) < 0) {
      const clean = latest.replace(/^v/i, "");
      phoenix.log && phoenix.log.info && phoenix.log.info(`InfCord updater: ${CURRENT} -> ${latest}`);
      phoenix.ui.notify({
        title: "InfCord update available",
        body: `v${clean} is out — click to update.`,
        durationMs: 0,                       // stay until dismissed
        onPress: () => {
          const url = rel.html_url || `https://github.com/${REPO}/releases/latest`;
          if (phoenix.ui.openUrl) phoenix.ui.openUrl(url);
        },
      });
    }
  } catch (e) {
    phoenix.log && phoenix.log.warn && phoenix.log.warn("InfCord updater: " + e);
  }
})();
