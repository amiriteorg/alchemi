// Build links from the visible sections once the report has rendered.
(() => {
  const menu = document.getElementById("menu");
  const links = document.getElementById("jump");
  const expanded = () => menu.getAttribute("aria-expanded") === "true";
  const toggle = open => menu.setAttribute("aria-expanded", String(open));

  for (const section of document.querySelectorAll("main [data-jump]:not([hidden])")) {
    const id = section.id;
    const link = document.createElement("a");
    link.href = "#" + id;
    link.textContent = section.dataset.jump;
    link.onclick = event => {
      event.preventDefault();
      toggle(false);
      // The audit recreates project checks when the Requirements tab is selected.
      if (id === "project-checks" && !document.getElementById(id)) {
        document.getElementById("section-0").click();
      }
      const target = document.getElementById(id);
      if (target.matches("details")) target.open = true;
      const focus = target.querySelector(":scope > summary") || target;
      if (focus === target) focus.tabIndex = -1;
      focus.focus({preventScroll:true});
      if (id === "report-top") window.scrollTo(0,0);
      else if (id === "toolbar" && getComputedStyle(target).position === "sticky") document.getElementById("content").scrollIntoView({block:"start"});
      else target.scrollIntoView({block:"start"});
    };
    links.append(link);
  }

  menu.onclick = () => toggle(!expanded());
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && expanded()) {
      toggle(false);
      menu.focus();
    }
  });
  const dismiss = event => {
    if (!menu.contains(event.target) && !links.contains(event.target)) toggle(false);
  };
  document.addEventListener("pointerdown", dismiss);
  document.addEventListener("focusin", dismiss);
  new ResizeObserver(() => {
    if (!menu.offsetWidth) toggle(false);
  }).observe(menu);
})();
