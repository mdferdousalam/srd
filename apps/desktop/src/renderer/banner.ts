const viewer = new URLSearchParams(location.search).get("viewer");
document.getElementById("viewer")!.textContent = `${viewer} is connected`;
document.getElementById("disconnect")!.onclick = () =>
  (window as unknown as { disconnect: () => void }).disconnect();
export {};
