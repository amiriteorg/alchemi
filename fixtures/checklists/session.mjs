const title = document.querySelector("input");
const state = document.querySelector("output");
const save = document.querySelector("button");
const drafts = sessionStorage;
title.value = drafts.getItem("draft-title") ?? "";
title.addEventListener("input", () => {
  state.textContent = "Unsaved";
});
save.addEventListener("click", () => {
  drafts.setItem("draft-title", title.value);
  state.textContent = "Saved";
});
