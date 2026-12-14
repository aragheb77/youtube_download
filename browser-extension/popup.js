const $ = id => document.getElementById(id);
let currentUrl = "";
let previewReady = false;
let downloadRunning = false;
let lastState = null;

function message(text, error = false) {
  $("message").textContent = text || "";
  $("message").classList.toggle("error", error);
}
function connected(ok) {
  $("status").textContent = ok ? "Connected" : "Offline";
  $("status").style.color = ok ? "#16803d" : "#b42318";
}
function qualities(items) {
  $("quality").replaceChildren();
  for (const item of items || ["Best"]) {
    const option = document.createElement("option");
    option.value = item;
    option.textContent = item === "Best" ? "Best available" : item;
    $("quality").append(option);
  }
}
function renderState(state) {
  if (!state) return;
  lastState = state;
  if (state.video?.qualities) {
    previewReady = true;
    qualities(state.video.qualities);
    $("title").textContent = state.video.title || "YouTube video";
    $("channel").textContent = state.video.channel || "";
    $("videoInfo").classList.remove("hidden");
    connected(true);
  }
  if (state.status === "downloading") {
    downloadRunning = true;
    $("download").disabled = true;
    $("progressBlock").classList.remove("hidden");
    $("progressBar").style.width = Math.max(2, Math.min(100, state.percent || 0)) + "%";
    $("progressText").textContent = state.message || "Downloading…";
    message("Download continues in the background. You can close this popup.");
  } else if (state.status === "complete") {
    downloadRunning = false;
    $("download").disabled = !previewReady;
    $("progressBlock").classList.remove("hidden");
    $("progressBar").style.width = "100%";
    $("progressText").textContent = "Download complete";
    message(state.message || "Download complete.");
  } else if (state.status === "error") {
    downloadRunning = false;
    $("download").disabled = !previewReady;
    message(state.message || "ClipNest request failed.", true);
  } else if (state.status === "ready") {
    downloadRunning = false;
    $("download").disabled = !previewReady;
    message(state.message || "Video details loaded.");
  }
}
chrome.runtime.onMessage.addListener(message => {
  if (message?.type === "clipnest-state") renderState(message.state);
});

chrome.tabs.query({ active: true, currentWindow: true }, tabs => {
  const url = tabs?.[0]?.url || "";
  if (!/^https?:\\/\\/(www\\.|m\\.|music\\.)?(youtube\\.com|youtu\\.be)\\//i.test(url)) {
    $("url").value = url;
    connected(false);
    message("Open a YouTube video tab first.", true);
    return;
  }
  currentUrl = url;
  $("url").value = url;
  chrome.runtime.sendMessage({ type: "clipnest-get-state" }, response => {
    if (chrome.runtime.lastError) {
      connected(false);
      message("ClipNest background service is unavailable. Reload the extension.", true);
      return;
    }
    const state = response?.state;
    if (state?.status === "downloading") {
      renderState(state);
      return;
    }
    chrome.runtime.sendMessage({ type: "clipnest-preview", url: currentUrl }, result => {
      if (chrome.runtime.lastError) {
        connected(false);
        message("Could not request video details from ClipNest background.", true);
      } else if (result?.accepted === false) renderState(result.state);
    });
  });
});

$("format").addEventListener("change", () => {
  $("qualityBlock").classList.toggle("hidden", $("format").value === "MP3");
});
$("download").addEventListener("click", () => {
  if (!previewReady || downloadRunning) return;
  downloadRunning = true;
  $("download").disabled = true;
  $("progressBlock").classList.remove("hidden");
  $("progressBar").style.width = "2%";
  $("progressText").textContent = "Starting download…";
  message("");
  chrome.runtime.sendMessage({
    type: "clipnest-download",
    url: currentUrl,
    quality: $("format").value === "MP3" ? "MP3" : $("quality").value
  }, response => {
    if (chrome.runtime.lastError) {
      downloadRunning = false;
      $("download").disabled = !previewReady;
      message("Could not start background download.", true);
    } else if (response?.accepted === false) renderState(response.state);
  });
});
