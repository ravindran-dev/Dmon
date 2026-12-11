"use strict";

// Firefox emits state changes, but not byte-count changes. Sample only while
// there are downloads to track, and keep private downloads inside Firefox.
const trackedDownloads = new Set();
let downloadPort = null;
let downloadTimer = null;
let refreshingDownloads = false;
let downloadRetryAt = 0;
let disconnectTimer = null;

function sendDownload(update) {
  if (disconnectTimer !== null) {
    clearTimeout(disconnectTimer);
    disconnectTimer = null;
  }
  if (!downloadPort) {
    if (update.result || Date.now() < downloadRetryAt) return;
    const port = browser.runtime.connectNative("dmon_download_progress");
    downloadPort = port;
    port.onDisconnect.addListener(() => {
      if (downloadPort === port) {
        downloadPort = null;
        downloadRetryAt = Date.now() + 5000;
      }
    });
  }
  downloadPort.postMessage(update);
}

function scheduleDownloadRefresh(delay = 0) {
  if (downloadTimer !== null) clearTimeout(downloadTimer);
  downloadTimer = setTimeout(refreshDownloads, delay);
}

function sendActiveDownload(item) {
  const name = (item.filename || "").split(/[\\/]/).pop() || "Firefox download";
  const fraction = item.totalBytes > 0 ? Math.min(1, item.bytesReceived / item.totalBytes) : null;
  sendDownload({ id: item.id, name, fraction, paused: item.paused });
}

async function refreshDownloads() {
  downloadTimer = null;
  if (refreshingDownloads) return;
  refreshingDownloads = true;
  try {
    for (const id of trackedDownloads) {
      const [item] = await browser.downloads.search({ id });
      if (!item || item.incognito || item.state !== "in_progress") {
        trackedDownloads.delete(id);
        const result = item?.state === "complete" ? "complete"
          : !item || item.incognito || item.error === "USER_CANCELED" ? "cancelled" : "failed";
        sendDownload({ id, result });
        continue;
      }
      sendActiveDownload(item);
    }
  } catch (_) {
    // The browser or native host may be shutting down.
  } finally {
    refreshingDownloads = false;
    if (trackedDownloads.size) {
      scheduleDownloadRefresh(750);
    } else if (downloadPort && disconnectTimer === null) {
      const port = downloadPort;
      disconnectTimer = setTimeout(() => {
        disconnectTimer = null;
        if (downloadPort === port && !trackedDownloads.size) {
          downloadPort = null;
          port.disconnect();
        }
      }, 1500);
    }
  }
}

function trackDownload(item) {
  if (item.state === "in_progress" && !item.incognito) {
    trackedDownloads.add(item.id);
    sendActiveDownload(item);
    scheduleDownloadRefresh();
  }
}

browser.downloads.onCreated.addListener(trackDownload);
browser.downloads.onChanged.addListener(({ id, state }) => {
  if (state?.current === "in_progress") trackedDownloads.add(id);
  if (trackedDownloads.has(id)) scheduleDownloadRefresh();
});
browser.downloads.onErased.addListener(id => {
  if (trackedDownloads.has(id)) scheduleDownloadRefresh();
});
browser.downloads.search({ state: "in_progress" }).then(items => items.forEach(trackDownload)).catch(() => {});
