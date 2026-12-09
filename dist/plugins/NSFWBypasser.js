// @name NSFWBypasser
// @description Shows NSFW and spoiler media immediately and opens age-restricted channels without the verification gate.
// @version 1.1.0
// @author InfiniteCord
// @platform desktop
// @permissions gateway discord
//
// Two levers, both on the data the client renders from:
//
//   1. Gateway payloads. Phoenix hands each payload to `before` hooks and
//      re-serializes whatever comes back, so the client's own store is
//      populated with the gating flags already cleared:
//        channel.nsfw             -> false
//        guild.nsfw_level         -> 0
//        user.nsfw_allowed        -> true
//        user.age_verification_status -> 1
//        attachment.is_spoiler    -> false
//        content_scan_version     -> 0
//        content_scan_metadata    -> null
//
//   2. REST responses. Message history, pins, channel and user fetches arrive
//      over HTTP, not the gateway, so the same scrub runs on those JSON bodies
//      through phoenix.discord.onResponse. `pathIncludes` is matched in Rust,
//      so unrelated replies never cross into JS.
//
// The walk is recursive, which covers embeds, attachments, forwarded message
// snapshots, referenced messages, and thread metadata without naming each one.

const settings = phoenix.settings.define({
  enabled: { type: "switch", title: "Enabled", default: true },
  unblurMedia: { type: "switch", title: "Unblur spoilers and sensitive media", default: true },
  unlockChannels: { type: "switch", title: "Unlock NSFW channels", default: true },
});

let nGateway = 0;
let nRest = 0;

function enabled() {
  try { return settings.enabled === true; } catch { return true; }
}
function unblurOn() {
  try { return settings.unblurMedia === true; } catch { return true; }
}
function channelsOn() {
  try { return settings.unlockChannels === true; } catch { return true; }
}

// Deep walk: clears every gating flag it meets, at any depth.
function scrub(node, depth) {
  if (!node || typeof node !== "object" || depth > 14) return;
  if (Array.isArray(node)) {
    for (let i = 0; i < node.length; i++) scrub(node[i], depth + 1);
    return;
  }
  const unblur = unblurOn();
  const unlock = channelsOn();
  if (unlock) {
    if (typeof node.nsfw === "boolean") node.nsfw = false;
    if (typeof node.nsfw_level === "number") node.nsfw_level = 0;
    if (typeof node.nsfw_allowed === "boolean") node.nsfw_allowed = true;
    if (typeof node.age_verification_status === "number") node.age_verification_status = 1;
  }
  if (unblur) {
    if (typeof node.is_spoiler === "boolean") node.is_spoiler = false;
    if ("content_scan_version" in node) node.content_scan_version = 0;
    if ("content_scan_metadata" in node) node.content_scan_metadata = null;
  }
  for (const key in node) {
    const value = node[key];
    if (value && typeof value === "object") scrub(value, depth + 1);
  }
}

function hookGateway(name) {
  try {
    const sig = phoenix.gateway[name];
    if (!sig) return; // not in this build's registry
    phoenix.hook(sig, {
      before(payload) {
        if (!payload || !enabled()) return;
        try {
          scrub(payload, 0);
          nGateway++;
        } catch (err) {
          phoenix.log.warn("NSFWBypasser " + name + ": " + err);
        }
      },
    });
  } catch (err) {
    phoenix.log.warn("NSFWBypasser cannot hook " + name + ": " + err);
  }
}

for (const name of [
  "ready",
  "readySupplemental",
  "userUpdate",
  "guildCreate",
  "guildUpdate",
  "channelCreate",
  "channelUpdate",
  "threadCreate",
  "threadUpdate",
  "messageCreate",
  "messageUpdate",
]) {
  hookGateway(name);
}

function rewriteResponse(res) {
  if (!enabled()) return;
  const data = res.json();
  if (!data || typeof data !== "object") return;
  scrub(data, 0);
  nRest++;
  return { body: data };
}

// Read paths that carry channels, messages, users or profiles.
for (const filter of [
  { pathIncludes: "/channels/" },
  { pathIncludes: "/guilds/" },
  { pathIncludes: "/users/" },
  { pathIncludes: "/read-states/" },
]) {
  try {
    phoenix.discord.onResponse(filter, rewriteResponse);
  } catch (err) {
    phoenix.log.warn("NSFWBypasser response hook failed: " + err);
  }
}

phoenix.log.info("NSFWBypasser loaded");
try {
  phoenix.storage.set("loaded", { version: "1.1.0", at: Date.now() });
} catch (err) {
  phoenix.log.warn("NSFWBypasser storage: " + err);
}
