(async () => {
  const app = document.querySelector('#app');
  const toggle = document.querySelector('#cinema-toggle');
  const queue = () => document.querySelector('button[aria-label="Queue"]');
  const frame = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  let checks = 0;
  const check = (value, message) => {
    if (!value) throw new Error(message);
    checks++;
  };
  const controls = () => [...app.querySelectorAll('button, input')].filter(el => el !== toggle);
  const disabled = () => controls().map(el => el.matches(':disabled'));
  const press = async (target, key, ctrlKey = false) => {
    const event = new KeyboardEvent('keydown', { key, ctrlKey, bubbles: true, cancelable: true });
    target.dispatchEvent(event);
    await frame();
    return event.defaultPrevented;
  };

  check(toggle && toggle.getAttribute('aria-pressed') === 'false', 'Start with cinema mode unlocked');
  check(!document.querySelector('#queue, #menu, #appearance, dialog[open]'), 'Start with panels closed');
  const rect = toggle.getBoundingClientRect();
  const fullscreenButton = document.querySelector('button[aria-label="Full screen"], button[aria-label="Exit full screen"]');
  const fullscreenRect = fullscreenButton.getBoundingClientRect();
  check(rect.left - fullscreenRect.right >= 0 && rect.left - fullscreenRect.right <= 8 && rect.top === fullscreenRect.top,
    'Cinema toggle must sit next to Full screen');
  const baseline = disabled();
  queue().click();
  await frame();
  check(document.querySelector('#queue'), 'Queue opens normally before locking');

  toggle.click();
  await frame();
  check(toggle.getAttribute('aria-pressed') === 'true', 'Cinema toggle enters the locked state');
  check([...document.querySelectorAll('#topbar, #playback-title, #controls fieldset')].every(el => el.getClientRects().length === 0),
    'Cinema mode must hide the title and other playback and window controls immediately');
  const progress = document.querySelector('#cinema-progress');
  check(progress && getComputedStyle(progress).opacity === '0' && getComputedStyle(progress).pointerEvents === 'none',
    'Cinema progress must stay hidden and unclickable until the unlock button is hovered');
  const lockedRect = toggle.getBoundingClientRect();
  check(Math.abs(rect.left - lockedRect.left) <= 1 && Math.abs(rect.top - lockedRect.top) <= 1,
    'The unlock button must stay in the same place');
  check(toggle.contains(document.elementFromPoint(lockedRect.left + lockedRect.width / 2, lockedRect.top + lockedRect.height / 2)),
    'The unlock button must stay clickable');
  check(!document.querySelector('#queue, #menu, #appearance'), 'Locking closes panels');
  check(controls().every(el => el.matches(':disabled')), 'All other buttons and sliders must be disabled');
  check(!toggle.matches(':disabled') && document.activeElement === toggle, 'Unlock button must remain enabled and focused');
  for (const key of [' ', 'm', 'ArrowRight', 'f', 'q', '?']) {
    check(await press(app, key), `Player shortcut ${key} must be blocked while locked`);
  }
  check(await press(toggle, 'o', true), 'Ctrl+O must be blocked even with the unlock button focused');
  check(!(await press(toggle, 'Enter')) && !(await press(toggle, ' ')), 'Unlock button must retain native keyboard activation');
  check(!(await press(toggle, 'Tab')), 'Tab navigation must remain available');

  const notice = document.querySelector('#osd').textContent;
  queue().dispatchEvent(new MouseEvent('click', { bubbles: true }));
  app.dispatchEvent(new WheelEvent('wheel', { deltaY: -120, bubbles: true }));
  const surface = document.querySelector('#surface');
  surface.dispatchEvent(new PointerEvent('pointerdown', { button: 0, bubbles: true }));
  surface.dispatchEvent(new MouseEvent('click', { bubbles: true }));
  surface.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
  const clipboardData = new DataTransfer();
  clipboardData.setData('text', 'https://example.invalid/locked.mp4');
  app.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true }));
  await frame();
  check(!document.querySelector('#queue') && document.querySelector('#osd').textContent === notice, 'Locked clicks, wheel, paste, and surface gestures must not issue commands');

  toggle.click();
  await frame();
  check(toggle.getAttribute('aria-pressed') === 'false', 'Unlock button must exit cinema mode');
  check(!document.querySelector('#cinema-progress'), 'Unlocking must remove the cinema progress line');
  check(document.querySelector('#seek-area').getClientRects().length > 0, 'Unlocking must restore the playback bar');
  check(JSON.stringify(disabled()) === JSON.stringify(baseline), 'Unlocking must restore the original enabled states');
  queue().click();
  await frame();
  check(document.querySelector('#queue'), 'Buttons must work after unlocking');
  queue().click();
  await frame();
  toggle.click();
  await frame();
  check(await press(toggle, 'Escape'), 'Escape must be handled while locked');
  await frame();
  check(toggle.getAttribute('aria-pressed') === 'false', 'Escape must unlock cinema mode');
  check(JSON.stringify(disabled()) === JSON.stringify(baseline), 'Escape must restore the original enabled states');
  return { passed: checks, failed: 0 };
})()
