// What the page shows while the app loads, and if it cannot run. Trunk calls what this gives.

const at = (id) => document.getElementById(id);

/** Covers the page with why the app does not run. The first reason stays, as others follow. */
function stop(title, message) {
  if (at("progress").hidden) return;
  at("title").textContent = title;
  at("message").textContent = message;
  at("progress").hidden = true;
  at("cover").hidden = false;
}

async function checkGpu() {
  if (await navigator.gpu?.requestAdapter()) return;
  stop(
    "This browser gives no access to the GPU",
    "distill needs WebGPU. A recent Chrome or Edge has it. In Brave or Chrome on Linux, turn " +
      "on Vulkan at brave://flags/#enable-vulkan or chrome://flags/#enable-vulkan, then " +
      "restart the browser.",
  );
}

// A panic in the app ends as one of these. Others are not the app stopping.
function onError(error) {
  if (error instanceof WebAssembly.RuntimeError) {
    stop("distill stopped", "Something went wrong. Reload the page to start again.");
  }
}
addEventListener("error", (event) => onError(event.error));
addEventListener("unhandledrejection", (event) => onError(event.reason));

export default () => ({
  onStart: checkGpu,
  onProgress({ current, total }) {
    // `total` is the compressed size where the server compresses, and `current` never is.
    const size = Number(at("progress").dataset.size) || total;
    if (size) at("progress").value = current / size;
  },
  onSuccess() {
    // Unless it says why the app does not run.
    if (!at("progress").hidden) at("cover").hidden = true;
  },
  onFailure() {
    stop("distill could not be loaded", "Check the connection and reload the page.");
  },
});
