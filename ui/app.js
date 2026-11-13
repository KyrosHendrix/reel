const T = window.__TAURI__;
const invoke = T.core.invoke;
const win = T.window.getCurrentWindow();
const $ = (id) => document.getElementById(id);
const app = $('app');

const mpv = (...command) => invoke('mpv', { command }).catch(() => null);
const set = (name, value) => mpv('set_property', name, value);
const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const flag = (el, name, on) => el.toggleAttribute(name, !!on);
const setText = (el, text) => { if (el.textContent !== text) el.textContent = text; };

const SUBTITLE_FILE = /\.(srt|ass|ssa|vtt|sub|sup|idx)$/i;
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
const MEDIA_FILTERS = [
  { name: 'Media', extensions: ['mp4', 'mkv', 'webm', 'mov', 'avi', 'm4v', 'ts', 'flv', 'wmv', 'mpg', 'mpeg', 'mp3', 'flac', 'm4a', 'ogg', 'opus', 'wav', 'aac', 'wma'] },
  { name: 'All files', extensions: ['*'] },
];

const s = {
  path: null, time: 0, duration: 0, cache: 0, pause: true, idle: true, volume: 100, mute: false, speed: 1,
  tracks: [], chapters: [], playlist: [], loopFile: false, loopPlaylist: false,
  fullscreen: false, pinned: false, seeking: false, buffering: false,
};

function clock(seconds) {
  const t = Math.max(0, Math.floor(seconds || 0));
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const sec = String(t % 60).padStart(2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
}

function fileName(path) {
  return decodeURIComponent(String(path).split(/[\\/]/).pop() || path);
}

function el(tag, props, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('class', 'icon');
  const use = document.createElementNS(svg.namespaceURI, 'use');
  use.setAttribute('href', `#i-${name}`);
  svg.append(use);
  return svg;
}

/* ---------- Feedback ---------- */

let osdTimer;
function osd(text) {
  const node = $('osd');
  node.textContent = text;
  node.dataset.open = '';
  clearTimeout(osdTimer);
  osdTimer = setTimeout(() => delete node.dataset.open, 900);
}

/* ---------- Time and seeking ---------- */

const seek = $('seek');
const seekFill = seek.querySelector('.fill:not(.cache)');
const seekThumb = seek.querySelector('.thumb');
let scrub = null;
let showRemaining = localStorage.getItem('remaining') === '1';

function renderTime(time = s.time) {
  const fraction = s.duration ? clamp(time / s.duration, 0, 1) : 0;
  seekFill.style.transform = `translateX(${(fraction - 1) * 100}%)`;
  seekThumb.style.transform = `translateX(${fraction * 100}%)`;
  setText($('time-now'), clock(time));
  setText($('time-total'), showRemaining ? `-${clock(s.duration - time)}` : clock(s.duration));
  seek.setAttribute('aria-valuenow', Math.round(time));
  seek.setAttribute('aria-valuetext', `${clock(time)} of ${clock(s.duration)}`);
}

function renderCache() {
  const fraction = s.duration ? clamp(s.cache / s.duration, 0, 1) : 0;
  $('seek-cache').style.transform = `translateX(${(fraction - 1) * 100}%)`;
}

function renderChapters() {
  const marks = s.duration
    ? s.chapters.filter((c) => c.time > 0).map((c) => el('i', { style: `left:${(c.time / s.duration) * 100}%` }))
    : [];
  $('chapters').replaceChildren(...marks);
}

/** Pointer-captured slider. Reports a 0..1 fraction on every move, and once more on release. */
function slider(node, onInput) {
  const fraction = (e) => {
    const rect = node.getBoundingClientRect();
    return clamp((e.clientX - rect.left) / rect.width, 0, 1);
  };
  node.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    node.setPointerCapture(e.pointerId);
    node.dataset.dragging = '';
    onInput(fraction(e), false);
  });
  node.addEventListener('pointermove', (e) => {
    if ('dragging' in node.dataset) onInput(fraction(e), false);
  });
  const end = (e) => {
    if (!('dragging' in node.dataset)) return;
    delete node.dataset.dragging;
    onInput(fraction(e), true);
    wake();
  };
  node.addEventListener('pointerup', end);
  node.addEventListener('pointercancel', end);
  return fraction;
}

// Only the newest seek is sent: fast keyframe seeks while dragging, one exact seek on release.
let pendingSeek = null;
let seekRunning = false;
async function seekToFraction(fraction, exact) {
  pendingSeek = [fraction, exact];
  if (seekRunning) return;
  seekRunning = true;
  while (pendingSeek) {
    const [f, precise] = pendingSeek;
    pendingSeek = null;
    await mpv('seek', f * 100, precise ? 'absolute-percent+exact' : 'absolute-percent+keyframes');
  }
  seekRunning = false;
}

const seekFraction = slider(seek, (fraction, done) => {
  scrub = fraction;
  renderTime(fraction * s.duration);
  seekToFraction(fraction, done);
});

function seekBy(seconds) {
  if (s.idle) return;
  mpv('seek', seconds, 'relative+exact');
  // Predict the landing time so repeated presses add up before mpv reports back.
  s.time = clamp(s.time + seconds, 0, s.duration);
  osd(`${clock(s.time)} / ${clock(s.duration)}`);
}

seek.addEventListener('pointermove', (e) => {
  if (!s.duration) return;
  const tip = $('seek-tip');
  const time = seekFraction(e) * s.duration;
  const chapter = s.chapters.findLast((c) => c.time <= time);
  tip.replaceChildren(clock(time), ...(chapter?.title ? [el('span', { textContent: chapter.title })] : []));
  tip.dataset.open = '';
  const rect = seek.getBoundingClientRect();
  const half = tip.offsetWidth / 2;
  const x = clamp(e.clientX, half + 8, innerWidth - half - 8);
  tip.style.transform = `translate(${x - half}px, ${rect.top - innerHeight - 6}px)`;
});
seek.addEventListener('pointerleave', () => delete $('seek-tip').dataset.open);

$('time-total').addEventListener('click', () => {
  showRemaining = !showRemaining;
  localStorage.setItem('remaining', showRemaining ? '1' : '0');
  renderTime();
});

/* ---------- Volume ---------- */

const volume = $('volume');
function renderVolume(value = s.volume) {
  const fraction = clamp(value / 100, 0, 1);
  volume.querySelector('.fill').style.transform = `translateX(${((s.mute ? 0 : fraction) - 1) * 100}%)`;
  volume.querySelector('.thumb').style.transform = `translateX(${(s.mute ? 0 : fraction) * 100}%)`;
  volume.setAttribute('aria-valuenow', Math.round(value));
  flag($('mute'), 'data-on', !s.mute && value > 0);
  $('mute').dataset.tip = s.mute ? 'Unmute' : 'Mute';
}

function setVolume(value) {
  s.volume = clamp(Math.round(value), 0, 150);
  if (s.mute) { s.mute = false; set('mute', false); }
  set('volume', s.volume);
  renderVolume();
}

function changeVolume(delta) {
  setVolume(Math.round(s.volume / 5) * 5 + delta);
  osd(`Volume ${s.volume}%`);
}

function toggleMute(announce) {
  set('mute', !s.mute);
  if (announce) osd(s.mute ? 'Unmuted' : 'Muted');
}

slider(volume, (fraction) => setVolume(fraction * 100));

/* ---------- Playback actions ---------- */

function togglePause() {
  if (s.idle) return;
  // At the end of a file, play means play again.
  if (s.pause && s.duration && s.time >= s.duration - 0.25) mpv('seek', 0, 'absolute');
  set('pause', !s.pause);
}

function previous() {
  if (s.time > 3 || s.playlist.length < 2) mpv('seek', 0, 'absolute');
  else mpv('playlist-prev');
}

function setSpeed(value) {
  set('speed', value);
  osd(`${value}×`);
}

function stepSpeed(direction) {
  const steps = [0.25, ...SPEEDS, 3, 4];
  const next = direction > 0 ? steps.find((v) => v > s.speed + 0.001) : steps.findLast((v) => v < s.speed - 0.001);
  if (next) setSpeed(next);
}

const tracksOf = (type) => s.tracks.filter((t) => t.type === type);
const languages = new Intl.DisplayNames(['en'], { type: 'language' });
function trackName(track) {
  if (track.title) return track.title;
  try { if (track.lang) return languages.of(track.lang); } catch { /* unknown code: fall through */ }
  return track.lang || `Track ${track.id}`;
}

async function cycleTrack(property, type, label) {
  if (!tracksOf(type).length) return osd(`No ${label} tracks`);
  await mpv('cycle', property);
  const id = await mpv('get_property', property);
  const track = tracksOf(type).find((t) => t.id === id);
  osd(`${label[0].toUpperCase()}${label.slice(1)}: ${track ? trackName(track) : 'Off'}`);
}

async function shiftSubtitles(delta) {
  const delay = Math.round(((await mpv('get_property', 'sub-delay')) + delta) * 10) / 10;
  set('sub-delay', delay);
  osd(`Subtitle delay ${delay > 0 ? '+' : ''}${delay.toFixed(1)}s`);
}

async function screenshot() {
  if (s.idle) return;
  osd((await invoke('mpv', { command: ['screenshot'] }).then(() => true, () => false))
    ? 'Screenshot saved to Pictures'
    : 'Screenshot failed');
}

function cycleRepeat() {
  const [file, list] = s.loopPlaylist ? [true, false] : s.loopFile ? [false, false] : [false, true];
  set('loop-file', file ? 'inf' : 'no');
  set('loop-playlist', list ? 'inf' : 'no');
}

/* ---------- Opening media ---------- */

async function rememberPosition() {
  // Mirrors the quit rule in main.rs, so replacing a film midway keeps its place.
  if (s.duration >= 120 && s.time >= 10 && s.time <= s.duration - 10) await mpv('write-watch-later-config');
}

async function openPaths(paths, { append = false } = {}) {
  const media = paths.filter((p) => !SUBTITLE_FILE.test(p));
  const subtitles = paths.filter((p) => SUBTITLE_FILE.test(p));
  if (media.length) {
    if (!append) await rememberPosition();
    for (const [i, path] of media.entries()) {
      await mpv('loadfile', path, i === 0 && !append ? 'replace' : 'append-play');
    }
    if (!append) set('pause', false);
  }
  for (const path of subtitles) {
    if ((await mpv('sub-add', path, 'select')) === null && !media.length) osd('Open a video before adding subtitles');
  }
}

async function openDialog(options = {}) {
  const picked = await invoke('plugin:dialog|open', { options: { multiple: true, filters: MEDIA_FILTERS, ...options } });
  return picked ? [picked].flat() : [];
}

async function openFiles() {
  const paths = await openDialog();
  if (paths.length) openPaths(paths);
}

document.addEventListener('paste', (e) => {
  const text = e.clipboardData.getData('text').trim().replace(/^"|"$/g, '');
  if (/^(https?:\/\/|[a-z]:[\\/]|\\\\)/i.test(text)) openPaths([text]);
});

T.event.listen('tauri://drag-enter', () => flag(app, 'data-dropping', true));
T.event.listen('tauri://drag-leave', () => flag(app, 'data-dropping', false));
T.event.listen('tauri://drag-drop', ({ payload }) => {
  flag(app, 'data-dropping', false);
  const queue = $('queue');
  const overQueue = 'open' in queue.dataset && payload.position.x / devicePixelRatio >= queue.getBoundingClientRect().left;
  openPaths(payload.paths, { append: overQueue });
});

/* ---------- Chrome visibility ---------- */

let hideTimer;
let floating = null;

// Lift subtitles clear of the control panel while it is on screen.
let subtitleMargin = 36;
function liftSubtitles() {
  const shown = app.dataset.chrome !== 'hidden' && tracksOf('sub').some((t) => t.selected);
  const margin = shown ? Math.round((($('controls').offsetHeight + 40) / innerHeight) * 720) : 36;
  if (margin !== subtitleMargin) set('sub-margin-y', (subtitleMargin = margin));
}

function setChrome(shown) {
  if ((app.dataset.chrome !== 'hidden') === shown) return;
  app.dataset.chrome = shown ? 'shown' : 'hidden';
  liftSubtitles();
}

function canHide() {
  return !s.pause && !s.idle && !floating
    && !('open' in $('shortcuts').dataset)
    && !document.querySelector('.chrome:hover, [data-dragging]');
}

function wake(delay = 2200) {
  setChrome(true);
  clearTimeout(hideTimer);
  hideTimer = setTimeout(() => { if (canHide()) setChrome(false); }, delay);
}

let lastPointer = '';
document.addEventListener('pointermove', (e) => {
  // The webview re-sends a move when content changes under a still cursor; that is not the user.
  const at = `${e.screenX},${e.screenY}`;
  if (at === lastPointer) return;
  lastPointer = at;
  wake();
});
document.addEventListener('pointerdown', () => wake());
document.documentElement.addEventListener('pointerleave', () => wake(500));

/* ---------- Popovers ---------- */

function closeFloating(instant) {
  if (!floating) return false;
  floating.menu.classList.toggle('instant', !!instant);
  delete floating.menu.dataset.open;
  floating.trigger.setAttribute('aria-expanded', 'false');
  floating = null;
  wake();
  return true;
}

function toggleMenu(menu, trigger) {
  const reopen = floating?.menu !== menu;
  closeFloating();
  if (!reopen) return;
  hideTip();
  const rect = trigger.getBoundingClientRect();
  const right = Math.max(8, innerWidth - rect.right - 4);
  menu.style.right = `${right}px`;
  menu.style.bottom = `${innerHeight - rect.top + 12}px`;
  menu.style.transformOrigin = `calc(100% - ${innerWidth - right - rect.left - rect.width / 2}px) 100%`;
  menu.classList.remove('instant');
  menu.dataset.open = '';
  trigger.setAttribute('aria-expanded', 'true');
  floating = { menu, trigger };
}

document.addEventListener('pointerdown', (e) => {
  if (floating && !floating.menu.contains(e.target) && !floating.trigger.contains(e.target) && e.target !== $('surface')) {
    closeFloating();
  }
});

function menuItem(label, detail, checked, run) {
  const item = el('button', { className: 'item', role: 'menuitemradio' },
    icon('check'), el('span', { className: 'label', textContent: label }), el('span', { className: 'detail', textContent: detail }));
  item.setAttribute('aria-checked', String(checked));
  item.addEventListener('click', () => { run(); closeFloating(); });
  return item;
}

function renderTracks() {
  const subs = tracksOf('sub');
  const audio = tracksOf('audio');
  const detail = (t) => (t.title && t.lang ? t.lang.toUpperCase() : '');
  $('tracks-menu').replaceChildren(
    el('h3', { textContent: 'Subtitles' }),
    menuItem('Off', '', !subs.some((t) => t.selected), () => set('sid', 'no')),
    ...subs.map((t) => menuItem(trackName(t), detail(t), t.selected, () => set('sid', t.id))),
    menuItem('Add subtitle file…', '', false, async () => {
      const filters = [{ name: 'Subtitles', extensions: ['srt', 'ass', 'ssa', 'vtt', 'sub', 'sup', 'idx'] }];
      openPaths(await openDialog({ filters }));
    }),
    ...(audio.length > 1
      ? [el('hr'), el('h3', { textContent: 'Audio' }), ...audio.map((t) => menuItem(trackName(t), detail(t), t.selected, () => set('aid', t.id)))]
      : []),
  );
  flag(app, 'data-audio', !tracksOf('video').length);
}

function renderSpeed() {
  $('speed-btn').textContent = `${s.speed}×`;
  $('speed-menu').replaceChildren(
    ...SPEEDS.map((v) => menuItem(v === 1 ? 'Normal' : `${v}×`, '', Math.abs(v - s.speed) < 0.001, () => set('speed', v))),
  );
}

/* ---------- Queue ---------- */

function renderQueue() {
  const rows = s.playlist.map((entry, index) => {
    const open = el('button', { className: 'entry', textContent: entry.title || fileName(entry.filename) });
    open.addEventListener('click', () => set('playlist-pos', index));
    const remove = el('button', { className: 'remove', ariaLabel: 'Remove from queue' }, icon('x'));
    remove.addEventListener('click', () => mpv('playlist-remove', index));
    const row = el('li', {}, open, remove);
    if (entry.current) row.setAttribute('aria-current', 'true');
    return row;
  });
  $('queue-list').replaceChildren(...(rows.length ? rows : [el('li', { id: 'queue-empty', textContent: 'Drop files here to queue them' })]));
  const last = s.playlist.findIndex((e) => e.current) >= s.playlist.length - 1;
  $('next').setAttribute('aria-disabled', String(last && !s.loopPlaylist));
}

function renderRepeat() {
  $('repeat').textContent = s.loopFile ? 'Repeat one' : s.loopPlaylist ? 'Repeat all' : 'Repeat off';
}

function toggleQueue(instant) {
  const queue = $('queue');
  queue.classList.toggle('instant', !!instant);
  flag(queue, 'data-open', !('open' in queue.dataset));
  $('queue-btn').setAttribute('aria-expanded', String('open' in queue.dataset));
}

/* ---------- Window ---------- */

async function toggleFullscreen() {
  s.fullscreen = !s.fullscreen;
  flag(app, 'data-fullscreen', s.fullscreen);
  flag($('full'), 'data-on', s.fullscreen);
  $('full').dataset.tip = s.fullscreen ? 'Exit full screen' : 'Full screen';
  await win.setFullscreen(s.fullscreen);
}

function togglePin() {
  s.pinned = !s.pinned;
  win.setAlwaysOnTop(s.pinned);
  osd(s.pinned ? 'Pinned on top' : 'Unpinned');
}

let fitted = null;
async function fitWindow(params) {
  if (!params?.dw || !params.dh || fitted === s.path || s.fullscreen || (await win.isMaximized())) return;
  fitted = s.path;
  const maxWidth = screen.availWidth * 0.92;
  const maxHeight = screen.availHeight * 0.92;
  const aspect = params.dw / params.dh;
  let width = Math.min(Math.max(innerWidth, 640), maxWidth);
  let height = width / aspect;
  if (height > maxHeight) { height = maxHeight; width = height * aspect; }
  win.setSize(new T.dpi.LogicalSize(Math.round(width), Math.round(height)));
}

function toggleShortcuts(instant) {
  const modal = $('shortcuts');
  modal.classList.toggle('instant', !!instant);
  flag(modal, 'data-open', !('open' in modal.dataset));
  wake();
}

/* ---------- Surface: click to pause, double-click for full screen, drag to move ---------- */

const surface = $('surface');
let press = null;
surface.addEventListener('pointerdown', (e) => {
  if (e.button !== 0) return;
  // A click that dismisses a menu does nothing else.
  press = closeFloating() ? null : { x: e.clientX, y: e.clientY };
});
surface.addEventListener('pointermove', (e) => {
  if (press && !s.fullscreen && Math.hypot(e.clientX - press.x, e.clientY - press.y) > 6) {
    press = null;
    win.startDragging();
  }
});
surface.addEventListener('click', () => {
  if (press) togglePause();
  press = null;
});
surface.addEventListener('dblclick', toggleFullscreen);
document.addEventListener('wheel', (e) => {
  if (!e.target.closest('.popover, #queue, .sheet')) changeVolume(e.deltaY < 0 ? 5 : -5);
}, { passive: true });
document.addEventListener('contextmenu', (e) => e.preventDefault());

/* ---------- Buttons ---------- */

const clicks = {
  play: togglePause,
  prev: previous,
  next: () => mpv('playlist-next'),
  back: () => mpv('seek', -10, 'relative+exact'),
  forward: () => mpv('seek', 10, 'relative+exact'),
  mute: () => toggleMute(false),
  full: toggleFullscreen,
  open: openFiles,
  repeat: cycleRepeat,
  'queue-btn': () => toggleQueue(false),
  'queue-add': async () => openPaths(await openDialog(), { append: true }),
  'tracks-btn': () => toggleMenu($('tracks-menu'), $('tracks-btn')),
  'speed-btn': () => toggleMenu($('speed-menu'), $('speed-btn')),
  'win-min': () => win.minimize(),
  'win-max': () => win.toggleMaximize(),
  'win-close': () => win.close(),
};
for (const [id, run] of Object.entries(clicks)) {
  $(id).addEventListener('click', (e) => {
    run();
    // A mouse click must not leave focus behind, or Space would press this button instead of pausing.
    if (e.detail > 0) e.currentTarget.blur();
  });
}
$('shortcuts').addEventListener('click', (e) => { if (e.target === e.currentTarget) toggleShortcuts(false); });

/* ---------- Tooltips ---------- */

const tip = $('tip');
let tipTimer;
let tipWarmUntil = 0;

function showTip(target, instant) {
  tip.replaceChildren(target.dataset.tip, ...(target.dataset.key ? [el('kbd', { textContent: target.dataset.key })] : []));
  tip.classList.toggle('instant', instant);
  const rect = target.getBoundingClientRect();
  const x = clamp(rect.left + rect.width / 2 - tip.offsetWidth / 2, 8, innerWidth - tip.offsetWidth - 8);
  const y = rect.top > 80 ? rect.top - tip.offsetHeight - 10 : rect.bottom + 10;
  tip.style.translate = `${Math.round(x)}px ${Math.round(y)}px`;
  tip.style.transformOrigin = rect.top > 80 ? 'center bottom' : 'center top';
  tip.dataset.open = '';
}

function hideTip() {
  clearTimeout(tipTimer);
  if ('open' in tip.dataset) tipWarmUntil = performance.now() + 400;
  delete tip.dataset.open;
}

document.addEventListener('pointerover', (e) => {
  const target = e.target.closest?.('[data-tip]');
  if (!target || target.getAttribute('aria-expanded') === 'true') return;
  clearTimeout(tipTimer);
  const warm = 'open' in tip.dataset || performance.now() < tipWarmUntil;
  tipTimer = setTimeout(() => showTip(target, warm), warm ? 0 : 550);
});
document.addEventListener('pointerout', (e) => { if (e.target.closest?.('[data-tip]')) hideTip(); });
document.addEventListener('pointerdown', () => { hideTip(); tipWarmUntil = 0; });

/* ---------- Keyboard ---------- */

const shortcuts = [
  ['Play or pause', ['Space', 'K'], togglePause],
  ['Seek 5 seconds', ['←', '→'], [() => seekBy(-5), () => seekBy(5)]],
  ['Seek 10 seconds', ['J', 'L'], [() => seekBy(-10), () => seekBy(10)]],
  ['Jump to 0–90%', ['0', '9'], null],
  ['Step one frame', [',', '.'], [() => mpv('frame-back-step'), () => mpv('frame-step')]],
  ['Volume', ['↓', '↑'], [() => changeVolume(-5), () => changeVolume(5)]],
  ['Mute', ['M'], () => toggleMute(true)],
  ['Speed', ['[', ']'], [() => stepSpeed(-1), () => stepSpeed(1)]],
  ['Previous or next', ['P', 'N'], [previous, () => mpv('playlist-next')]],
  ['Cycle subtitles', ['C'], () => cycleTrack('sid', 'sub', 'subtitles')],
  ['Cycle audio track', ['A'], () => cycleTrack('aid', 'audio', 'audio')],
  ['Subtitle delay', ['Z', 'X'], [() => shiftSubtitles(-0.1), () => shiftSubtitles(0.1)]],
  ['Full screen', ['F'], toggleFullscreen],
  ['Queue', ['Q'], () => toggleQueue(true)],
  ['Screenshot', ['S'], screenshot],
  ['Keep on top', ['T'], togglePin],
  ['Open file', ['Ctrl+O'], openFiles],
  ['Shortcuts', ['?'], () => toggleShortcuts(true)],
];

const keymap = new Map();
for (const [, keys, run] of shortcuts) {
  if (run) keys.forEach((key, i) => keymap.set(key, Array.isArray(run) ? run[i] : run));
}

$('shortcut-list').replaceChildren(...shortcuts.map(([label, keys]) =>
  el('div', {}, el('dt', { textContent: label }), el('dd', {}, ...keys.map((key) => el('kbd', { textContent: key }))))));

const KEY_NAMES = { ' ': 'Space', ArrowLeft: '←', ArrowRight: '→', ArrowUp: '↑', ArrowDown: '↓' };
function keyName(e) {
  const key = KEY_NAMES[e.key] ?? (e.key.length === 1 ? e.key.toUpperCase() : e.key);
  return (e.ctrlKey ? 'Ctrl+' : '') + key;
}

document.addEventListener('keydown', (e) => {
  if (e.altKey || e.metaKey) return;
  const focused = document.activeElement;
  if (e.key === 'Tab') return wake();
  if (e.key === 'Escape') {
    if ('open' in $('shortcuts').dataset) toggleShortcuts(true);
    else if (!closeFloating(true) && s.fullscreen) toggleFullscreen();
    return;
  }
  if (e.key === 'F11' || (e.key === 'Enter' && focused === document.body)) { e.preventDefault(); return toggleFullscreen(); }
  // Space and Enter belong to a keyboard-focused button.
  if ((e.key === ' ' || e.key === 'Enter') && focused?.tagName === 'BUTTON') return;
  if (focused === volume && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
    e.preventDefault();
    return changeVolume(e.key === 'ArrowRight' ? 5 : -5);
  }
  if (/^[0-9]$/.test(e.key) && !e.ctrlKey) return void (s.duration && mpv('seek', Number(e.key) * 10, 'absolute-percent'));
  const run = keymap.get(keyName(e));
  if (!run) return;
  e.preventDefault();
  run();
});

/* ---------- mpv state ---------- */

const onProperty = {
  path: (v) => { s.path = v; },
  'media-title': (v) => {
    const title = v || '';
    setText($('title'), title || 'Reel');
    setText($('audio-title'), title);
    win.setTitle(title ? `${title} - Reel` : 'Reel');
  },
  duration: (v) => {
    s.duration = v || 0;
    seek.setAttribute('aria-valuemax', Math.round(s.duration));
    renderTime(); renderCache(); renderChapters();
  },
  'time-pos': (v) => { s.time = v || 0; if (scrub === null) renderTime(); },
  'demuxer-cache-time': (v) => { s.cache = v || 0; renderCache(); },
  pause: (v) => {
    s.pause = !!v;
    flag(app, 'data-paused', s.pause);
    flag($('play'), 'data-on', !s.pause);
    $('play').dataset.tip = s.pause ? 'Play' : 'Pause';
    $('play').setAttribute('aria-label', $('play').dataset.tip);
    wake();
  },
  'idle-active': (v) => {
    s.idle = !!v;
    flag(app, 'data-idle', s.idle);
    if (s.idle) { fitted = null; closeFloating(); }
    wake();
  },
  volume: (v) => {
    s.volume = v ?? 100;
    localStorage.setItem('volume', String(s.volume));
    if (!('dragging' in volume.dataset)) renderVolume();
  },
  mute: (v) => { s.mute = !!v; renderVolume(); },
  speed: (v) => { s.speed = Math.round((v || 1) * 100) / 100; renderSpeed(); },
  'track-list': (v) => { s.tracks = v || []; renderTracks(); liftSubtitles(); },
  'chapter-list': (v) => { s.chapters = v || []; renderChapters(); },
  playlist: (v) => { s.playlist = v || []; renderQueue(); },
  'loop-file': (v) => { s.loopFile = !!v && v !== 'no'; renderRepeat(); },
  'loop-playlist': (v) => { s.loopPlaylist = !!v && v !== 'no'; renderRepeat(); renderQueue(); },
  seeking: (v) => { s.seeking = !!v; flag(app, 'data-waiting', s.seeking || s.buffering); },
  'paused-for-cache': (v) => { s.buffering = !!v; flag(app, 'data-waiting', s.seeking || s.buffering); },
  'video-params': fitWindow,
};

function onMpv({ payload }) {
  if (payload.event === 'property-change') onProperty[payload.name]?.(payload.data);
  else if (payload.event === 'playback-restart' && !('dragging' in seek.dataset)) scrub = null;
  else if (payload.event === 'end-file' && payload.reason === 'error') osd('This file cannot be played');
  else if (payload.event === 'engine-exit') osd('The playback engine stopped. Restart Reel.');
}

async function init() {
  await T.event.listen('mpv', onMpv);
  const snapshot = await invoke('snapshot');
  for (const [name, value] of Object.entries(snapshot)) onProperty[name]?.(value);
  const savedVolume = Number(localStorage.getItem('volume'));
  if (savedVolume) set('volume', savedVolume);
  const files = await invoke('initial_files');
  if (files.length) openPaths(files);
}

init();
