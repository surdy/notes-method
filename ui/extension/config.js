// Shared config helpers for the Notesmith Web Clipper.
//
// The daemon base URL and default vault are stored in chrome.storage.sync so
// they persist across the popup and options pages.

export const DEFAULT_BASE_URL = "http://127.0.0.1:27183";

export async function loadConfig() {
  const { baseUrl, defaultVault } = await chrome.storage.sync.get([
    "baseUrl",
    "defaultVault",
  ]);
  return {
    baseUrl: (baseUrl || DEFAULT_BASE_URL).replace(/\/+$/, ""),
    defaultVault: defaultVault || "",
  };
}

export async function saveConfig({ baseUrl, defaultVault }) {
  await chrome.storage.sync.set({
    baseUrl: (baseUrl || DEFAULT_BASE_URL).replace(/\/+$/, ""),
    defaultVault: defaultVault || "",
  });
}

// Request host permission for the daemon origin so cross-origin fetches from the
// extension are allowed. Returns true when granted.
export async function ensureHostPermission(baseUrl) {
  let origin;
  try {
    origin = new URL(baseUrl).origin + "/*";
  } catch {
    return false;
  }
  const has = await chrome.permissions.contains({ origins: [origin] });
  if (has) return true;
  return chrome.permissions.request({ origins: [origin] });
}

// The daemon says in `message` which setting is missing, for example when this
// extension is not listed in `allowed_origins`.
async function daemonError(res, fallback) {
  const body = await res.json().catch(() => ({}));
  return new DaemonError(
    body.message || body.error || `${fallback} (${res.status})`,
  );
}

// The daemon answered, and refused.
export class DaemonError extends Error {}

// A daemon on another computer wants to see this header, with any value.
const CLIENT_HEADER = {
  "X-Notesmith-Client-Version": chrome.runtime.getManifest().version,
};

export async function fetchVaults(baseUrl) {
  const res = await fetch(`${baseUrl}/api/app/vaults`, {
    headers: CLIENT_HEADER,
  });
  if (!res.ok) {
    throw await daemonError(res, "vault list failed");
  }
  const vaults = await res.json();
  return Array.isArray(vaults) ? vaults : [];
}

// Calls `onWait` with the reason while the daemon still loads the vault. It does nothing with
// the clip until then, so the clip can be sent again.
export async function clipUrl(baseUrl, vault, url, tags, onWait) {
  for (;;) {
    const res = await sendClip(baseUrl, vault, url, tags);
    if (res.ok) return res.json();
    const body = await res.clone().json().catch(() => ({}));
    if (res.status !== 503 || body.error !== "vault_loading") {
      throw await daemonError(res, "clip failed");
    }
    onWait(body.message);
    await new Promise((resolve) => setTimeout(resolve, 2000));
  }
}

function sendClip(baseUrl, vault, url, tags) {
  return fetch(
    `${baseUrl}/api/v/${encodeURIComponent(vault)}/clip`,
    {
      method: "POST",
      headers: { ...CLIENT_HEADER, "Content-Type": "application/json" },
      body: JSON.stringify({ url, tags }),
    },
  );
}
