const HOST = "com.ragheb.clipnest.browser";
let nativePort = null;
let activeRequest = null;
let state = {
  status: "idle",
  percent: 0,
  message: "",
  error: false,
  file: "",
  video: null,
  url: ""
};

function publish() {
  chrome.storage.local.set({ clipnestDownloadState: state });
  chrome.runtime.sendMessage({ type: "clipnest-state", state }).catch(() => {});
}

function connectNative() {
  if (nativePort) return nativePort;
  nativePort = chrome.runtime.connectNative(HOST);
  nativePort.onMessage.addListener(handleNativeMessage);
  nativePort.onDisconnect.addListener(() => {
    const reason = chrome.runtime.lastError?.message || "Native Host connection closed.";
    nativePort = null;
    if (activeRequest) {
      activeRequest = null;
      state.status = "error";
      state.error = true;
      state.message = reason;
      publish();
    }
  });
  return nativePort;
}

function handleNativeMessage(message) {
  if (!activeRequest || message.id !== activeRequest.id) return;
  if (message.type === "progress") {
    state.status = "downloading";
    state.percent = Math.max(0, Math.min(100, Number(message.percent) || 0));
    state.message = "Downloading… " + Math.round(state.percent) + "%";
    publish();
    return;
  }
  if (message.type !== "result") return;
  const request = activeRequest;
  activeRequest = null;
  if (!message.ok) {
    state.status = "error";
    state.error = true;
    state.message = message.error || "ClipNest request failed.";
    state.percent = 0;
    publish();
    return;
  }
  if (message.data?.qualities) {
    state.video = message.data;
    state.url = request.url;
    state.status = state.status === "downloading" ? state.status : "ready";
    state.error = false;
    state.message = "Video details and available qualities loaded.";
    publish();
    return;
  }
  if (message.data?.file) {
    state.status = "complete";
    state.percent = 100;
    state.file = message.data.file;
    state.message = "Download complete. Saved: " + message.data.file;
    state.error = false;
    publish();
  }
}

function startNative(action, url, quality) {
  if (activeRequest) {
    state.message = "A ClipNest request is already running.";
    publish();
    return;
  }
  const port = connectNative();
  const id = Date.now() + Math.floor(Math.random() * 100000);
  activeRequest = { id, action, url };
  state.url = url;
  state.error = false;
  if (action === "download") {
    state.status = "downloading";
    state.percent = 0;
    state.file = "";
    state.message = "Starting download…";
  } else {
    state.status = "loading";
    state.message = "Loading video details…";
  }
  publish();
  port.postMessage({ id, action, url, ...(quality ? { quality } : {}) });
}

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message?.type === "clipnest-get-state") {
    sendResponse({ state });
    return;
  }
  if (message?.type === "clipnest-preview") {
    if (state.status === "downloading") {
      sendResponse({ accepted: false, state });
      return;
    }
    startNative("preview", message.url);
    sendResponse({ accepted: true });
    return;
  }
  if (message?.type === "clipnest-download") {
    if (state.status === "downloading" || activeRequest) {
      sendResponse({ accepted: false, state });
      return;
    }
    startNative("download", message.url, message.quality || "Best");
    sendResponse({ accepted: true });
  }
});
