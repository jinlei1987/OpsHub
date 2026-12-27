// 曲线仅用作页面背景，产品预览始终直接加载完整 PNG。
const waves = document.querySelector("#waves");
for (let i = 0; i < 56; i++) {
  const t = i / 55;
  const line = document.createElementNS(waves.namespaceURI, "path");
  line.setAttribute(
    "d",
    [
      "M -80",
      125 + 245 * t,
      "C 315",
      125 - 145 * t,
      "250",
      545 + 40 * t,
      "775",
      520 - 60 * t,
      "S 1330",
      100 + 460 * t,
      "1680",
      120 + 100 * t,
    ].join(" "),
  );
  line.setAttribute("opacity", 0.15 + 0.23 * Math.pow(Math.cos(t * 4), 2));
  waves.append(line);
}

const views = [...document.querySelectorAll("[data-view]")];
const screen = document.querySelector(".screen");
const shot = screen.querySelector("img");
const dialog = document.querySelector("dialog");
const large = dialog.querySelector("img");
const [previous, next, closeButton] = dialog.querySelectorAll("button");
let current = views.findIndex((view) => view.classList.contains("selected"));

function show(index) {
  current = (index + views.length) % views.length;
  const selected = views[current];
  views.forEach((view, i) => {
    view.classList.toggle("selected", i === current);
    view.setAttribute("aria-current", String(i === current));
  });
  screen.href = shot.src = selected.href;
  shot.alt = selected.dataset.alt;
  if (dialog.open) {
    large.src = selected.href;
    large.alt = shot.alt;
    dialog.querySelector("a").href = selected.href;
    dialog.querySelector("span").textContent = selected.textContent.trim();
  }
}

show(current);
views.forEach((view, i) => {
  view.addEventListener("click", (event) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey) return;
    event.preventDefault();
    show(i);
  });
});
document.querySelectorAll("[data-show]").forEach((link) => {
  link.addEventListener("click", () =>
    show(views.findIndex((view) => view.dataset.view === link.dataset.show)),
  );
});
screen.addEventListener("click", (event) => {
  if (!dialog.showModal || event.metaKey || event.ctrlKey || event.shiftKey)
    return;
  event.preventDefault();
  dialog.showModal();
  show(current);
});
previous.onclick = () => show(current - 1);
next.onclick = () => show(current + 1);
closeButton.onclick = () => dialog.close();
dialog.onclick = (event) => {
  if (event.target === dialog) dialog.close();
};
for (const target of [dialog, document.querySelector("#preview")]) {
  target.addEventListener("keydown", (event) => {
    if (!["ArrowLeft", "ArrowRight"].includes(event.key)) return;
    event.preventDefault();
    show(current + (event.key === "ArrowRight" ? 1 : -1));
    if (event.target.matches("[data-view]")) views[current].focus();
  });
}
