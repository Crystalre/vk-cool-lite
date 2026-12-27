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
  gpu_hotspot: { label: 'GPU 热点温度', caption: 'GPU 热点温度', fill: [251, 146, 60], limit: 110 },
  gpu_vram_temp: { label: '显存温度', caption: '显存温度', fill: [250, 204, 21], limit: 110 },
  gpu_fan_rpm: { label: 'GPU 风扇转速', caption: 'GPU 风扇转速', fill: [244, 114, 182], limit: 4000 },
  cpu_fan_rpm: { label: 'CPU 风扇转速', caption: 'CPU 风扇转速', fill: [45, 212, 191], limit: 3000 },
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
export function normalizeRotation(value) {
  const angle = ((Math.round(Number(value) || 0) % 360) + 360) % 360;
  return [0, 90, 180, 270].includes(angle) ? angle : 0;
}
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
    multiNote: $('fl-multi-note'),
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
  let selectedIds = new Set();
  let history = [];
  let future = [];
  let drag = null;
  let looseBefore = null;

  const widgets = () => state.free_layout?.widgets || [];
  const selected = () => widgets().find((w) => w.id === selectedId) || null;
  const selectedWidgets = () => widgets().filter((w) => selectedIds.has(w.id));
  const snapshot = () => JSON.stringify(state.free_layout);

  function ensureSelection() {
    const existing = new Set(widgets().map((w) => w.id));
    for (const id of [...selectedIds]) {
      if (!existing.has(id)) selectedIds.delete(id);
    }
    if (selectedId && !existing.has(selectedId)) selectedId = null;
    if (selectedId && !selectedIds.has(selectedId)) selectedIds.add(selectedId);
    if (selectedIds.size === 0) {
      const fallback = widgets()[widgets().length - 1]?.id || null;
      if (fallback) selectedIds.add(fallback);
      selectedId = fallback;
    } else if (!selectedId) {
      selectedId = [...selectedIds][selectedIds.size - 1];
    }
  }

  function selectionBounds(list) {
    return list.reduce(
      (bounds, w) => ({
        minX: Math.min(bounds.minX, w.x),
        minY: Math.min(bounds.minY, w.y),
        maxX: Math.max(bounds.maxX, w.x + w.width),
        maxY: Math.max(bounds.maxY, w.y + w.height),
      }),
      { minX: CANVAS, minY: CANVAS, maxX: 0, maxY: 0 }
    );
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
      chip.className = 'fl-chip' + (selectedIds.has(w.id) ? ' active' : '');
      chip.title = `第 ${index + 1} 层：${metricLabel(w)}（按住 Shift 点击可多选）`;
      const dot = document.createElement('span');
      dot.className = 'fl-dot';
      dot.style.background = rgbToHex(w.fill);
      const text = document.createElement('span');
      text.textContent = metricLabel(w);
      chip.append(dot, text);
      chip.addEventListener('click', (e) => select(w.id, e.shiftKey));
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
      const isSelected = selectedIds.has(w.id);
      const isPrimary = w.id === selectedId;
      box.className = 'fl-box' + (isSelected ? ' selected' : '') + (isPrimary ? ' primary' : '');
      box.dataset.id = w.id;
      box.style.left = `${(w.x / CANVAS) * 100}%`;
      box.style.top = `${(w.y / CANVAS) * 100}%`;
      box.style.width = `${(w.width / CANVAS) * 100}%`;
      box.style.height = `${(w.height / CANVAS) * 100}%`;
      if (isSelected && isPrimary) {
        const tag = document.createElement('span');
        tag.className = 'fl-box-tag';
        tag.textContent = metricLabel(w);
        box.append(tag);
        if (selectedIds.size === 1) {
          const handle = document.createElement('span');
          handle.className = 'fl-resize';
          handle.title = '拖动缩放（按住 Alt 可忽略网格吸附）';
          box.append(handle);
          handle.addEventListener('pointerdown', (e) => startDrag(e, w.id, 'resize'));
        }
      }
      box.addEventListener('pointerdown', (e) => startDrag(e, w.id, 'move'));
      el.overlay.append(box);
    });
  }

  function renderProps() {
    const count = selectedIds.size;
    const multi = count > 1;
    const w = multi ? null : selected();
    el.multiNote.hidden = !multi;
    el.props.hidden = multi;
    el.props.classList.toggle('disabled', !w);
    if (multi) {
      el.multiNote.textContent = `已选 ${count} 个控件：拖动或方向键可整体移动，工具栏可批量复制、删除和调整层级；属性编辑请只选中一个控件。`;
      return;
    }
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

  function renderSelectionUi() {
    renderLayers();
    renderOverlay();
    renderProps();
  }

  function toggleSelection(id) {
    if (!widgets().some((w) => w.id === id)) return;
    if (selectedIds.has(id)) {
      if (selectedIds.size === 1) return;
      selectedIds.delete(id);
      if (selectedId === id) selectedId = [...selectedIds][selectedIds.size - 1];
    } else {
      selectedIds.add(id);
      selectedId = id;
    }
    looseBefore = null;
    renderSelectionUi();
  }

  function select(id, additive = false) {
    if (!widgets().some((w) => w.id === id)) return;
    if (additive) {
      toggleSelection(id);
      return;
    }
    selectedIds = new Set([id]);
    selectedId = id;
    looseBefore = null;
    renderSelectionUi();
  }

  function updateBoxesDuringDrag() {
    if (!drag) return;
    for (const origin of drag.origins) {
      const box = drag.boxes.get(origin.id);
      const w = widgets().find((item) => item.id === origin.id);
      if (!box || !w) continue;
      box.style.left = `${(w.x / CANVAS) * 100}%`;
      box.style.top = `${(w.y / CANVAS) * 100}%`;
      box.style.width = `${(w.width / CANVAS) * 100}%`;
      box.style.height = `${(w.height / CANVAS) * 100}%`;
    }
    const w = selected();
    if (w) {
      el.x.value = w.x;
      el.y.value = w.y;
      el.width.value = w.width;
      el.height.value = w.height;
    }
  }

  function startDrag(e, id, mode) {
    if (state.layout_mode !== 'free' || e.button > 0) return;
    e.preventDefault();
    e.stopPropagation();
    if (mode === 'move' && e.shiftKey) {
      toggleSelection(id);
      return;
    }
    const w = widgets().find((item) => item.id === id);
    if (!w) return;
    if (mode === 'move') {
      if (!selectedIds.has(id)) selectedIds = new Set([id]);
      selectedId = id;
    } else {
      selectedIds = new Set([id]);
      selectedId = id;
    }
    looseBefore = null;
    renderSelectionUi();
    const rect = el.overlay.getBoundingClientRect();
    const moving = mode === 'move' ? selectedWidgets() : [w];
    const origins = moving.map((item) => ({
      id: item.id,
      x: item.x,
      y: item.y,
      width: item.width,
      height: item.height,
    }));
    drag = {
      id,
      mode,
      startX: e.clientX,
      startY: e.clientY,
      rect,
      origins,
      bounds: selectionBounds(moving),
      before: snapshot(),
      moved: false,
      boxes: new Map(
        origins.map((origin) => [origin.id, el.overlay.querySelector(`.fl-box[data-id="${origin.id}"]`)])
      ),
    };
    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', onPointerUp);
    window.addEventListener('pointercancel', onPointerUp);
  }

  function onPointerMove(e) {
    if (!drag) return;
    const snap = (v) => (e.altKey ? Math.round(v) : Math.round(v / GRID) * GRID);
    const dx = ((e.clientX - drag.startX) / Math.max(1, drag.rect.width)) * CANVAS;
    const dy = ((e.clientY - drag.startY) / Math.max(1, drag.rect.height)) * CANVAS;
    if (drag.mode === 'move') {
      const primary = drag.origins.find((origin) => origin.id === drag.id) || drag.origins[0];
      const deltaX = clamp(snap(primary.x + dx) - primary.x, -drag.bounds.minX, CANVAS - drag.bounds.maxX);
      const deltaY = clamp(snap(primary.y + dy) - primary.y, -drag.bounds.minY, CANVAS - drag.bounds.maxY);
      let moved = false;
      for (const origin of drag.origins) {
        const w = widgets().find((item) => item.id === origin.id);
        if (!w) continue;
        w.x = origin.x + deltaX;
        w.y = origin.y + deltaY;
        moved = moved || w.x !== origin.x || w.y !== origin.y;
      }
      drag.moved = moved;
    } else {
      const w = widgets().find((item) => item.id === drag.id);
      const origin = drag.origins[0];
      if (!w || !origin) return;
      const min = minimums(w);
      const maxW = CANVAS - w.x;
      const maxH = CANVAS - w.y;
      w.width = clamp(snap(origin.width + dx), min.w, maxW);
      w.height = clamp(snap(origin.height + dy), min.h, maxH);
      drag.moved = w.width !== origin.width || w.height !== origin.height;
    }
    updateBoxesDuringDrag();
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
      for (const origin of finished.origins) {
        const item = widgets().find((entry) => entry.id === origin.id);
        if (item) clampWidget(item);
      }
      remember(finished.before);
      refresh();
      commit(finished.mode === 'move' ? '同步控件位置...' : '同步控件大小...');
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
    selectedIds = new Set([w.id]);
    selectedId = w.id;
    refresh();
    remember(before);
    commit('添加控件...');
  }

  function duplicateWidget() {
    const list = widgets();
    const capacity = MAX_WIDGETS - list.length;
    if (!selectedIds.size || capacity <= 0) return;
    const before = snapshot();
    const next = [];
    const copiedIds = [];
    for (const w of list) {
      next.push(w);
      if (!selectedIds.has(w.id) || copiedIds.length >= capacity) continue;
      const copy = clampWidget({
        ...JSON.parse(JSON.stringify(w)),
        id: newId(w.metric),
        caption: w.metric === 'text' ? `${w.caption} 副本` : w.caption,
        x: w.x + 12,
        y: w.y + 12,
      });
      next.push(copy);
      copiedIds.push(copy.id);
    }
    if (!copiedIds.length) return;
    state.free_layout.widgets = next;
    selectedIds = new Set(copiedIds);
    selectedId = copiedIds[copiedIds.length - 1];
    refresh();
    remember(before);
    commit('复制控件...');
  }

  function deleteWidget() {
    const list = widgets();
    if (!selectedIds.size) return;
    const firstIndex = list.findIndex((w) => selectedIds.has(w.id));
    if (firstIndex < 0) return;
    const before = snapshot();
    const remaining = list.filter((w) => !selectedIds.has(w.id));
    state.free_layout.widgets = remaining;
    const next = remaining[Math.min(firstIndex, remaining.length - 1)] || null;
    selectedIds = next ? new Set([next.id]) : new Set();
    selectedId = next?.id || null;
    refresh();
    remember(before);
    commit('删除控件...');
  }

  function moveLayer(direction) {
    const list = widgets();
    if (!selectedIds.size) return;
    const before = snapshot();
    let changed = false;
    if (direction > 0) {
      for (let i = list.length - 2; i >= 0; i--) {
        if (selectedIds.has(list[i].id) && !selectedIds.has(list[i + 1].id)) {
          [list[i], list[i + 1]] = [list[i + 1], list[i]];
          changed = true;
        }
      }
    } else {
      for (let i = 1; i < list.length; i++) {
        if (selectedIds.has(list[i].id) && !selectedIds.has(list[i - 1].id)) {
          [list[i], list[i - 1]] = [list[i - 1], list[i]];
          changed = true;
        }
      }
    }
    if (!changed) return;
    refresh();
    remember(before);
    commit('调整图层顺序...');
  }

  function resetLayout() {
    const before = snapshot();
    state.free_layout = defaultFreeLayout();
    selectedIds = new Set(['clock']);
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
    if (selectedIds.size !== 1) return;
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
    if (!w || selectedIds.size !== 1) return;
    beginLoose();
    w.size = Number(el.size.value);
    el.sizeVal.textContent = `${w.size} px`;
    scheduleApply(120, '同步字号...');
  });
  el.size.addEventListener('change', () => finishLoose('同步字号...'));
  el.panel.addEventListener('input', () => {
    const w = selected();
    if (!w || selectedIds.size !== 1) return;
    beginLoose();
    w.panel = Number(el.panel.value);
    el.panelVal.textContent = `${w.panel}%`;
    scheduleApply(120, '同步底板透明度...');
  });
  el.panel.addEventListener('change', () => finishLoose('同步底板透明度...'));
  el.color.addEventListener('input', () => {
    const w = selected();
    if (!w || selectedIds.size !== 1) return;
    beginLoose();
    w.color = hexToRgb(el.color.value);
    scheduleApply(140, '同步文字颜色...');
  });
  el.color.addEventListener('change', () => finishLoose('同步文字颜色...'));
  el.fill.addEventListener('input', () => {
    const w = selected();
    if (!w || selectedIds.size !== 1) return;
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
    if (e.key === 'Delete') {
      e.preventDefault();
      deleteWidget();
      return;
    }
    const moving = selectedWidgets();
    if (!moving.length) return;
    const delta = e.shiftKey ? 10 : 1;
    let dx = 0, dy = 0;
    if (e.key === 'ArrowLeft') dx = -delta;
    else if (e.key === 'ArrowRight') dx = delta;
    else if (e.key === 'ArrowUp') dy = -delta;
    else if (e.key === 'ArrowDown') dy = delta;
    else return;
    e.preventDefault();
    const bounds = selectionBounds(moving);
    dx = clamp(dx, -bounds.minX, CANVAS - bounds.maxX);
    dy = clamp(dy, -bounds.minY, CANVAS - bounds.maxY);
    if (dx === 0 && dy === 0) return;
    const before = snapshot();
    for (const w of moving) {
      w.x += dx;
      w.y += dy;
    }
    refresh();
    remember(before);
    scheduleApply(120, '微调控件位置...');
  });

  return { refresh, select };
}
