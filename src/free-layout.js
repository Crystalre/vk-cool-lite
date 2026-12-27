// Free-layout canvas editor for the 480x480 cooler screen.
// The Rust compositor is authoritative for pixels; this module edits layout metadata,
// draws hit boxes over the live backend preview and persists changes through apply_config.

const CANVAS = 480;
const GRID = 4;
const MAX_WIDGETS = 64;

export const METRIC_DEFS = {
  cpu_usage: { label: 'CPU 占用', caption: 'CPU 占用', fill: [98, 232, 189], limit: 100 },
  cpu_temp: { label: 'CPU 温度', caption: 'CPU 温度', fill: [98, 232, 189], limit: 100 },
  cpu_power: { label: 'CPU 功耗', caption: 'CPU 功耗', fill: [98, 232, 189], limit: 150 },
  cpu_freq: { label: 'CPU 频率', caption: 'CPU 频率', fill: [98, 232, 189], limit: 6 },
  gpu_usage: { label: 'GPU 占用', caption: 'GPU 占用', fill: [122, 178, 255], limit: 100 },
  gpu_temp: { label: 'GPU 温度', caption: 'GPU 温度', fill: [122, 178, 255], limit: 100 },
  gpu_power: { label: 'GPU 功耗', caption: 'GPU 功耗', fill: [122, 178, 255], limit: 350 },
  gpu_freq: { label: 'GPU 频率', caption: 'GPU 频率', fill: [122, 178, 255], limit: 3000 },
  ram_usage: { label: '内存占用', caption: '内存占用', fill: [203, 165, 255], limit: 100 },
  clock: { label: '时钟（含秒）', caption: '', fill: [230, 240, 255], limit: 100 },
  clock_short: { label: '时钟（时:分）', caption: '', fill: [230, 240, 255], limit: 100 },
  date: { label: '日期', caption: '', fill: [230, 240, 255], limit: 100 },
  text: { label: '自定义文本', caption: '自定义文本', fill: [230, 240, 255], limit: 100 },
};

export const BACKGROUND_DEFS = [
  ['midnight', '午夜深蓝'],
  ['aurora', '极光'],
  ['ocean', '深海'],
  ['ember', '暖霞'],
  ['ice', '冰川白'],
  ['graphite', '石墨灰'],
];

const STYLE_LABELS = { text: '文字', bar: '进度条', gauge: '环形仪表' };
const TEXT_METRICS = new Set(['clock', 'clock_short', 'date', 'text']);

const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
const rgbToHex = (rgb) =>
  '#' + rgb.map((v) => clamp(Math.round(v), 0, 255).toString(16).padStart(2, '0')).join('');
const hexToRgb = (hex) => {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex || '');
  if (!m) return [230, 240, 255];
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
};

function defaultFreeLayout() {
  const white = [230, 240, 255];
  return {
    background: 'midnight',
    widgets: [
      { id: 'clock', metric: 'clock', style: 'text', x: 28, y: 24, width: 424, height: 100, size: 89, color: white, fill: white, align: 'center', alpha: 100, panel: 0, caption: '', show_label: false, limit: 100 },
      { id: 'cpu-gauge', metric: 'cpu_usage', style: 'gauge', x: 20, y: 143, width: 209, height: 197, size: 53, color: white, fill: [98, 232, 189], align: 'center', alpha: 100, panel: 0, caption: 'CPU 占用', show_label: true, limit: 100 },
      { id: 'gpu-gauge', metric: 'gpu_usage', style: 'gauge', x: 250, y: 143, width: 209, height: 197, size: 53, color: white, fill: [122, 178, 255], align: 'center', alpha: 100, panel: 0, caption: 'GPU 占用', show_label: true, limit: 100 },
      { id: 'ram-bar', metric: 'ram_usage', style: 'bar', x: 37, y: 361, width: 406, height: 88, size: 34, color: white, fill: [203, 165, 255], align: 'center', alpha: 100, panel: 0, caption: '内存占用', show_label: true, limit: 100 },
    ],
  };
}

function minimums(widget) {
  if (widget.style === 'gauge') return { w: 80, h: 80 };
  if (widget.style === 'bar') return { w: 100, h: 40 };
  return { w: 32, h: 24 };
}

function clampWidget(w) {
  const min = minimums(w);
  w.width = Math.round(clamp(Number(w.width) || min.w, min.w, CANVAS));
  w.height = Math.round(clamp(Number(w.height) || min.h, min.h, CANVAS));
  w.x = Math.round(clamp(Number(w.x) || 0, 0, CANVAS - w.width));
  w.y = Math.round(clamp(Number(w.y) || 0, 0, CANVAS - w.height));
  w.size = Math.round(clamp(Number(w.size) || 44, 10, 160));
  w.alpha = Math.round(clamp(Number(w.alpha) || 0, 0, 100));
  w.panel = Math.round(clamp(Number(w.panel) || 0, 0, 100));
  w.limit = Math.round(clamp(Number(w.limit) || 1, 1, 1000000));
  if (!TEXT_METRICS.has(w.metric)) w.caption = String(w.caption || '').slice(0, 120);
  else if (w.metric !== 'text') w.caption = String(w.caption || '').slice(0, 120);
  return w;
}

export function createFreeLayoutEditor({ state, scheduleApply, syncUi, pickMedia }) {
  const $ = (id) => document.getElementById(id);
  const el = {
    overlay: $('layout-overlay'),
    layers: $('fl-layers'),
    props: $('fl-props'),
    addMetric: $('fl-add-metric'),
    propMetric: $('fl-prop-metric'),
    propStyle: $('fl-prop-style'),
    caption: $('fl-prop-caption'),
    showLabel: $('fl-prop-show-label'),
    x: $('fl-prop-x'),
    y: $('fl-prop-y'),
    width: $('fl-prop-w'),
    height: $('fl-prop-h'),
    limit: $('fl-prop-limit'),
    size: $('fl-prop-size'),
    sizeVal: $('fl-size-val'),
    color: $('fl-prop-color'),
    fill: $('fl-prop-fill'),
    panel: $('fl-prop-panel'),
    panelVal: $('fl-panel-val'),
    bgPreset: $('fl-bg-preset'),
    bgFileLabel: $('fl-bg-file-label'),
    undo: $('fl-undo'),
    redo: $('fl-redo'),
    idCounter: 0,
  };

  for (const [value, def] of Object.entries(METRIC_DEFS)) {
    el.addMetric.add(new Option(def.label, value));
    el.propMetric.add(new Option(def.label, value));
  }
  for (const [value, label] of Object.entries(STYLE_LABELS)) {
    el.propStyle.add(new Option(label, value));
  }
  for (const [value, label] of BACKGROUND_DEFS) {
    el.bgPreset.add(new Option(label, value));
  }

  let selectedId = null;
  let history = [];
  let future = [];
  let drag = null;
  let looseBefore = null;

  const widgets = () => state.free_layout?.widgets || [];
  const selected = () => widgets().find((w) => w.id === selectedId) || null;
  const snapshot = () => JSON.stringify(state.free_layout);

  function ensureSelection() {
    if (!selected()) selectedId = widgets()[widgets().length - 1]?.id || null;
  }

  function remember(before) {
    if (!before || before === snapshot()) return;
    history.push(before);
    if (history.length > 60) history.shift();
    future = [];
    updateHistoryButtons();
  }

  function updateHistoryButtons() {
    el.undo.disabled = history.length === 0;
    el.redo.disabled = future.length === 0;
  }

  function commit(message = '同步自由布局...') {
    scheduleApply(0, message);
  }

  function metricLabel(widget) {
    return widget.metric === 'text'
      ? widget.caption || '自定义文本'
      : widget.caption || METRIC_DEFS[widget.metric]?.label || widget.metric;
  }

  function renderLayers() {
    el.layers.replaceChildren();
    widgets().forEach((w, index) => {
      const chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'fl-chip' + (w.id === selectedId ? ' active' : '');
      chip.title = `第 ${index + 1} 层：${metricLabel(w)}`;
      const dot = document.createElement('span');
      dot.className = 'fl-dot';
      dot.style.background = rgbToHex(w.fill);
      const text = document.createElement('span');
      text.textContent = metricLabel(w);
      chip.append(dot, text);
      chip.addEventListener('click', () => select(w.id));
      el.layers.append(chip);
    });
  }

  function renderOverlay() {
    if (state.layout_mode !== 'free') {
      el.overlay.hidden = true;
      el.overlay.replaceChildren();
      return;
    }
    el.overlay.hidden = false;
    el.overlay.replaceChildren();
    widgets().forEach((w) => {
      const box = document.createElement('div');
      box.className = 'fl-box' + (w.id === selectedId ? ' selected' : '');
      box.dataset.id = w.id;
      box.style.left = `${(w.x / CANVAS) * 100}%`;
      box.style.top = `${(w.y / CANVAS) * 100}%`;
      box.style.width = `${(w.width / CANVAS) * 100}%`;
      box.style.height = `${(w.height / CANVAS) * 100}%`;
      if (w.id === selectedId) {
        const tag = document.createElement('span');
        tag.className = 'fl-box-tag';
        tag.textContent = metricLabel(w);
        const handle = document.createElement('span');
        handle.className = 'fl-resize';
        handle.title = '拖动缩放（按住 Alt 可忽略网格吸附）';
        box.append(tag, handle);
        handle.addEventListener('pointerdown', (e) => startDrag(e, w.id, 'resize'));
      }
      box.addEventListener('pointerdown', (e) => startDrag(e, w.id, 'move'));
      el.overlay.append(box);
    });
  }

  function renderProps() {
    const w = selected();
    el.props.classList.toggle('disabled', !w);
    if (!w) return;
    el.propMetric.value = w.metric;
    el.propStyle.value = w.style;
    el.caption.value = w.caption || '';
    el.showLabel.checked = Boolean(w.show_label);
    el.x.value = w.x;
    el.y.value = w.y;
    el.width.value = w.width;
    el.height.value = w.height;
    el.limit.value = w.limit;
    el.size.value = w.size;
    el.sizeVal.textContent = `${w.size} px`;
    el.color.value = rgbToHex(w.color);
    el.fill.value = rgbToHex(w.fill);
    el.panel.value = w.panel;
    el.panelVal.textContent = `${w.panel}%`;
  }

  function refresh() {
    if (!state.free_layout || !Array.isArray(state.free_layout.widgets)) {
      state.free_layout = defaultFreeLayout();
    }
    if (!BACKGROUND_DEFS.some(([value]) => value === state.free_layout.background)) {
      state.free_layout.background = 'midnight';
    }
    ensureSelection();
    el.bgPreset.value = state.free_layout.background;
    const hasMedia = state.media_kind !== 'builtin' && state.media_path;
    el.bgFileLabel.textContent = hasMedia
      ? `自定义媒体背景：${String(state.media_path).split(/[/\\]/).pop()}`
      : '当前使用内置渐变背景（自定义媒体背景会显示在控件下方）';
    $('fl-bg-clear').disabled = !hasMedia;
    renderLayers();
    renderOverlay();
    renderProps();
    updateHistoryButtons();
  }

  function select(id) {
    selectedId = id;
    renderLayers();
    renderOverlay();
    renderProps();
  }

  function updateBoxDuringDrag(w) {
    const box = drag?.box;
    if (!box) return;
    box.style.left = `${(w.x / CANVAS) * 100}%`;
    box.style.top = `${(w.y / CANVAS) * 100}%`;
    box.style.width = `${(w.width / CANVAS) * 100}%`;
    box.style.height = `${(w.height / CANVAS) * 100}%`;
    el.x.value = w.x;
    el.y.value = w.y;
    el.width.value = w.width;
    el.height.value = w.height;
  }

  function startDrag(e, id, mode) {
    if (state.layout_mode !== 'free' || e.button > 0) return;
    e.preventDefault();
    e.stopPropagation();
    const w = widgets().find((item) => item.id === id);
    if (!w) return;
    const layerHadFocus = selectedId === id;
    selectedId = id;
    if (!layerHadFocus) {
      looseBefore = null;
    }
    renderLayers();
    renderOverlay();
    renderProps();
    const rect = el.overlay.getBoundingClientRect();
    drag = {
      id,
      mode,
      startX: e.clientX,
      startY: e.clientY,
      rect,
      orig: { x: w.x, y: w.y, width: w.width, height: w.height },
      before: snapshot(),
      moved: false,
      box: el.overlay.querySelector(`.fl-box[data-id="${id}"]`),
    };
    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', onPointerUp);
    window.addEventListener('pointercancel', onPointerUp);
  }

  function onPointerMove(e) {
    if (!drag) return;
    const w = widgets().find((item) => item.id === drag.id);
    if (!w) return;
    const dx = ((e.clientX - drag.startX) / Math.max(1, drag.rect.width)) * CANVAS;
    const dy = ((e.clientY - drag.startY) / Math.max(1, drag.rect.height)) * CANVAS;
    const snap = (v) => (e.altKey ? Math.round(v) : Math.round(v / GRID) * GRID);
    if (drag.mode === 'move') {
      w.x = clamp(snap(drag.orig.x + dx), 0, CANVAS - w.width);
      w.y = clamp(snap(drag.orig.y + dy), 0, CANVAS - w.height);
    } else {
      const min = minimums(w);
      const maxW = CANVAS - w.x;
      const maxH = CANVAS - w.y;
      w.width = clamp(snap(drag.orig.width + dx), min.w, maxW);
      w.height = clamp(snap(drag.orig.height + dy), min.h, maxH);
    }
    drag.moved = w.x !== drag.orig.x || w.y !== drag.orig.y || w.width !== drag.orig.width || w.height !== drag.orig.height;
    updateBoxDuringDrag(w);
  }

  function onPointerUp() {
    if (!drag) return;
    window.removeEventListener('pointermove', onPointerMove);
    window.removeEventListener('pointerup', onPointerUp);
    window.removeEventListener('pointercancel', onPointerUp);
    const finished = drag;
    drag = null;
    const w = widgets().find((item) => item.id === finished.id);
    if (w && finished.moved) {
      clampWidget(w);
      remember(finished.before);
      refresh();
      commit('同步控件位置...');
    } else {
      renderProps();
    }
  }

  function newId(metric) {
    el.idCounter += 1;
    return `${metric}-${Date.now().toString(36)}-${el.idCounter}`;
  }

  function addWidget() {
    if (widgets().length >= MAX_WIDGETS) return;
    const metric = el.addMetric.value;
    const def = METRIC_DEFS[metric] || METRIC_DEFS.cpu_usage;
    const before = snapshot();
    const n = widgets().length;
    const isText = TEXT_METRICS.has(metric);
    const w = clampWidget({
      id: newId(metric),
      metric,
      style: 'text',
      x: 56 + (n % 4) * 28,
      y: 72 + (n % 5) * 30,
      width: metric === 'clock' ? 360 : 260,
      height: metric === 'clock' ? 88 : 76,
      size: metric === 'clock' ? 56 : isText ? 40 : 46,
      color: [230, 240, 255],
      fill: [...def.fill],
      align: 'left',
      alpha: 100,
      panel: 0,
      caption: metric === 'text' ? '自定义文本' : def.caption,
      show_label: !isText,
      limit: def.limit,
    });
    widgets().push(w);
    selectedId = w.id;
    refresh();
    remember(before);
    commit('添加控件...');
  }

  function duplicateWidget() {
    const w = selected();
    if (!w || widgets().length >= MAX_WIDGETS) return;
    const before = snapshot();
    const copy = clampWidget({
      ...JSON.parse(JSON.stringify(w)),
      id: newId(w.metric),
      caption: w.metric === 'text' ? `${w.caption} 副本` : w.caption,
      x: w.x + 12,
      y: w.y + 12,
    });
    const index = widgets().findIndex((item) => item.id === w.id);
    widgets().splice(index + 1, 0, copy);
    selectedId = copy.id;
    refresh();
    remember(before);
    commit('复制控件...');
  }

  function deleteWidget() {
    const w = selected();
    if (!w) return;
    const before = snapshot();
    const index = widgets().findIndex((item) => item.id === w.id);
    widgets().splice(index, 1);
    selectedId = widgets()[Math.max(0, index - 1)]?.id || null;
    refresh();
    remember(before);
    commit('删除控件...');
  }

  function moveLayer(direction) {
    const w = selected();
    if (!w) return;
    const list = widgets();
    const from = list.findIndex((item) => item.id === w.id);
    const to = from + direction;
    if (to < 0 || to >= list.length) return;
    const before = snapshot();
    [list[from], list[to]] = [list[to], list[from]];
    refresh();
    remember(before);
    commit('调整图层顺序...');
  }

  function resetLayout() {
    if (!selected() && widgets().length === 0) {
      const before = snapshot();
      state.free_layout = defaultFreeLayout();
      selectedId = 'clock';
      refresh();
      remember(before);
      commit('恢复默认布局...');
      return;
    }
    const before = snapshot();
    state.free_layout = defaultFreeLayout();
    selectedId = 'clock';
    refresh();
    remember(before);
    commit('恢复默认布局...');
  }

  function undo() {
    if (!history.length) return;
    const before = snapshot();
    future.push(before);
    state.free_layout = JSON.parse(history.pop());
    selectedId = widgets().some((w) => w.id === selectedId) ? selectedId : null;
    ensureSelection();
    looseBefore = null;
    refresh();
    commit('撤销布局操作...');
  }

  function redo() {
    if (!future.length) return;
    history.push(snapshot());
    state.free_layout = JSON.parse(future.pop());
    ensureSelection();
    looseBefore = null;
    refresh();
    commit('重做布局操作...');
  }

  function changeProperty(mutator, message) {
    const w = selected();
    if (!w) return;
    const before = snapshot();
    mutator(w);
    clampWidget(w);
    refresh();
    remember(before);
    commit(message);
  }

  function beginLoose() {
    if (looseBefore === null) looseBefore = snapshot();
  }
  function finishLoose(message) {
    if (looseBefore !== null) {
      remember(looseBefore);
      looseBefore = null;
    }
    commit(message);
  }

  el.addMetric.value = 'cpu_temp';
  $('fl-add').addEventListener('click', addWidget);
  $('fl-duplicate').addEventListener('click', duplicateWidget);
  $('fl-delete').addEventListener('click', deleteWidget);
  $('fl-layer-up').addEventListener('click', () => moveLayer(1));
  $('fl-layer-down').addEventListener('click', () => moveLayer(-1));
  $('fl-reset').addEventListener('click', resetLayout);
  el.undo.addEventListener('click', undo);
  el.redo.addEventListener('click', redo);

  el.bgPreset.addEventListener('change', () => {
    const before = snapshot();
    state.free_layout.background = el.bgPreset.value;
    state.media_kind = 'builtin';
    state.media_path = null;
    syncUi();
    remember(before);
    commit('切换自由布局背景...');
  });
  $('fl-bg-file').addEventListener('click', () => pickMedia());
  $('fl-bg-clear').addEventListener('click', () => {
    const before = snapshot();
    state.media_kind = 'builtin';
    state.media_path = null;
    syncUi();
    remember(before);
    commit('清除自定义背景...');
  });

  el.propMetric.addEventListener('change', () => {
    const next = el.propMetric.value;
    const def = METRIC_DEFS[next];
    changeProperty((w) => {
      const previous = METRIC_DEFS[w.metric];
      w.metric = next;
      if (w.caption === previous?.caption || !w.caption) w.caption = def.caption;
      if (w.fill.join(',') === previous?.fill.join(',')) w.fill = [...def.fill];
      w.limit = def.limit;
      if (TEXT_METRICS.has(next) && next !== 'text') w.show_label = false;
      if (next === 'text') w.show_label = false;
    }, '切换控件指标...');
  });
  el.propStyle.addEventListener('change', () => {
    const next = el.propStyle.value;
    changeProperty((w) => {
      w.style = next;
      if (next === 'gauge') {
        w.width = Math.max(w.width, 120);
        w.height = Math.max(w.height, 140);
        w.align = 'center';
      } else if (next === 'bar') {
        w.width = Math.max(w.width, 160);
        w.height = Math.max(w.height, 72);
      }
    }, '切换控件样式...');
  });
  el.caption.addEventListener('change', () => {
    changeProperty((w) => { w.caption = el.caption.value.slice(0, 120); }, '修改控件文字...');
  });
  el.showLabel.addEventListener('change', () => {
    changeProperty((w) => { w.show_label = el.showLabel.checked; }, '切换标题显示...');
  });
  for (const [input, key] of [[el.x, 'x'], [el.y, 'y'], [el.width, 'width'], [el.height, 'height'], [el.limit, 'limit']]) {
    input.addEventListener('change', () => {
      changeProperty((w) => {
        const n = Number(input.value);
        if (Number.isFinite(n)) w[key] = n;
      }, '调整控件几何...');
    });
  }
  el.size.addEventListener('input', () => {
    const w = selected();
    if (!w) return;
    beginLoose();
    w.size = Number(el.size.value);
    el.sizeVal.textContent = `${w.size} px`;
    scheduleApply(120, '同步字号...');
  });
  el.size.addEventListener('change', () => finishLoose('同步字号...'));
  el.panel.addEventListener('input', () => {
    const w = selected();
    if (!w) return;
    beginLoose();
    w.panel = Number(el.panel.value);
    el.panelVal.textContent = `${w.panel}%`;
    scheduleApply(120, '同步底板透明度...');
  });
  el.panel.addEventListener('change', () => finishLoose('同步底板透明度...'));
  el.color.addEventListener('input', () => {
    const w = selected();
    if (!w) return;
    beginLoose();
    w.color = hexToRgb(el.color.value);
    scheduleApply(140, '同步文字颜色...');
  });
  el.color.addEventListener('change', () => finishLoose('同步文字颜色...'));
  el.fill.addEventListener('input', () => {
    const w = selected();
    if (!w) return;
    beginLoose();
    w.fill = hexToRgb(el.fill.value);
    renderLayers();
    scheduleApply(140, '同步图形颜色...');
  });
  el.fill.addEventListener('change', () => finishLoose('同步图形颜色...'));

  window.addEventListener('keydown', (e) => {
    if (state.layout_mode !== 'free') return;
    const tag = (e.target?.tagName || '').toLowerCase();
    const typing = ['input', 'select', 'textarea'].includes(tag);
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z' && !typing) {
      e.preventDefault();
      if (e.shiftKey) redo(); else undo();
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'y' && !typing) {
      e.preventDefault();
      redo();
      return;
    }
    if (typing) return;
    const w = selected();
    if (!w) return;
    const delta = e.shiftKey ? 10 : 1;
    let dx = 0, dy = 0;
    if (e.key === 'ArrowLeft') dx = -delta;
    else if (e.key === 'ArrowRight') dx = delta;
    else if (e.key === 'ArrowUp') dy = -delta;
    else if (e.key === 'ArrowDown') dy = delta;
    else return;
    e.preventDefault();
    const nx = clamp(w.x + dx, 0, CANVAS - w.width);
    const ny = clamp(w.y + dy, 0, CANVAS - w.height);
    if (nx === w.x && ny === w.y) return;
    const before = snapshot();
    w.x = nx;
    w.y = ny;
    refresh();
    remember(before);
    scheduleApply(120, '微调控件位置...');
  });

  return { refresh, select };
}
