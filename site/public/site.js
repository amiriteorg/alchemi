const options = document.querySelector('.options');
const buttons = document.querySelectorAll('.options button');

function selectProject(selected) {
  for (const button of buttons) {
    const active = selected === button;
    button.setAttribute('aria-pressed', String(active));
    document.getElementById(button.getAttribute('aria-controls')).hidden = !active;
  }
}

for (const button of buttons) {
  button.addEventListener('click', () => selectProject(button));
}
if (options) {
  selectProject(buttons[0]);
  options.hidden = false;
}

if (navigator.clipboard?.writeText) {
  for (const pre of document.querySelectorAll('.guide-body pre, .shell pre')) {
    if (!pre.closest('.shell')) {
      const shell = document.createElement('div');
      shell.className = 'shell';
      const bar = document.createElement('div');
      bar.className = 'file';
      bar.textContent = 'Terminal';
      pre.replaceWith(shell);
      shell.append(bar, pre);
    }
    const bar = pre.previousElementSibling;
    const copy = document.createElement('button');
    copy.type = 'button';
    const quick = pre.closest('.quick');
    if (quick) {
      copy.setAttribute('aria-label', 'Copy review command');
      copy.title = 'Copy review command';
    } else {
      copy.textContent = 'Copy commands';
    }
    const feedback = document.createElement('span');
    feedback.setAttribute('role', 'status');
    bar.append(feedback, copy);
    let timeout;
    copy.addEventListener('click', async () => {
      clearTimeout(timeout);
      feedback.textContent = '';
      try {
        await navigator.clipboard.writeText(pre.textContent);
        feedback.textContent = 'Copied';
        timeout = setTimeout(() => { feedback.textContent = ''; }, 2000);
      } catch {
        const range = document.createRange();
        range.selectNodeContents(pre);
        window.getSelection().removeAllRanges();
        window.getSelection().addRange(range);
        feedback.textContent = 'Use your device’s Copy command.';
      }
    });
  }
}

// WebKit can resolve the fragment but leave a fresh guide navigation at the top.
if (location.hash) {
  window.addEventListener('load', () => requestAnimationFrame(() => {
    if (performance.getEntriesByType('navigation')[0]?.type !== 'navigate') return;
    const target = document.getElementById(location.hash.slice(1));
    if (scrollY === 0 && target?.matches('.guide-body section') &&
        target.getBoundingClientRect().top >= innerHeight) {
      target.scrollIntoView();
    }
  }));
}
