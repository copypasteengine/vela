// Independent interaction proposal. All nodes and connection states are samples.
const regions = designData.regions;
const orderedRegions = [...regions].sort((a, b) =>
  a[0] === 'unknown' ? 1 : b[0] === 'unknown' ? -1 : a[1].localeCompare(b[1], 'zh-CN'));
const $ = id => document.getElementById(id);
const escapeText = text => String(text).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const params = new URLSearchParams(location.search);
let selected = regions.some(r => r[0] === params.get('region')) ? params.get('region') : 'all';
let preview = selected;
let open = false;
const expanded = new Set();
const nodes = regions.flatMap(([code, name, count, english]) => Array.from({length: count}, (_, i) => ({
  code, name: `${name}线路 ${String(i + 1).padStart(2, '0')}`, english,
  city: ({HK:'香港',JP:'东京',SG:'新加坡',US:'洛杉矶',TW:'台北'})[code] || name,
  latency: code === 'unknown' ? null : 38 + i * 7,
  protocol: i % 3 ? 'Trojan' : 'VLESS',
})));
const glyph = kind => `<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true"><path d="${kind === 'pin' ? 'M6 2h8l-2 5v3l2 2H6l2-2V7ZM10 12v5' : 'M15 5A7 7 0 1 0 16 12M15 1v4h-4'}"/></svg>`;

function choose(code) {
  selected = code;
  renderNodes();
  closePanel(true);
}

function renderNodes() {
  const query = $('node-search').value.trim().toLowerCase();
  const region = regions.find(r => r[0] === selected);
  $('selected-label').textContent = region ? region[1] : '全部地区';
  $('selected-count').textContent = region ? `${region[2]} 条` : `${regions.length - 1} 个地区`;
  const found = nodes.filter(n => (selected === 'all' || n.code === selected) &&
    [n.name, n.city, n.code, n.english].join(' ').toLowerCase().includes(query));
  $('total').textContent = `${found.length} / ${nodes.length} 个节点`;
  if (!found.length) {
    $('content').innerHTML = `<div class="empty"><strong>没有匹配的节点</strong><p>当前范围：${region ? region[1] : '全部地区'}。</p><button data-clear>清空关键词</button><button data-reset>查看全部地区</button></div>`;
    return;
  }
  $('content').innerHTML = regions.filter(r => found.some(n => n.code === r[0])).map(([code, name]) => {
    const list = found.filter(n => n.code === code);
    const show = selected !== 'all' || expanded.has(code) || !!query;
    const heading = selected === 'all'
      ? `<button class="region-summary" data-expand="${code}" aria-expanded="${show}"><span aria-hidden="true">${show ? '⌄' : '›'}</span><span class="code">${code === 'unknown' ? '—' : code}</span>${name}<span class="count">${list.length} 条</span></button>`
      : `<span class="node-region-label">${name}<span class="count">${list.length} 条线路</span></span>`;
    return `<div class="scope"><strong>${heading}</strong>${selected !== 'all' ? '<button disabled>核验此地区</button>' : ''}</div>` + (show ?
      `<div class="table-head"><span>节点名称</span><span>地区 / 城市</span><span>延迟</span><span>协议</span><span>操作</span></div>` + list.map((n, i) =>
        `<div class="node"><div><strong>${escapeText(n.name)}${i === 2 ? '<span class="badge">已固定（示例）</span>' : ''}</strong><small>${code === 'unknown' ? '等待核验真实地区' : '示例订阅 / 最近核验 2 分钟前'}</small></div><span class="muted">${escapeText(n.city)}</span><span class="latency ${n.latency && n.latency < 100 ? 'fast' : ''}">${n.latency ? n.latency + ' ms' : '待核验'}</span><span class="muted">${n.protocol}</span><div class="row-actions"><button disabled aria-label="核验此节点">${glyph('refresh')}</button><button disabled aria-label="固定此节点">${glyph('pin')}</button></div></div>`).join('') : '');
  }).join('');
}

function point(code) {
  const coordinates = designData.coordinates[code];
  return coordinates ? [(coordinates[1] + 180) / 360 * 960, (85 - coordinates[0]) / 360 * 960] : null;
}

function previewRegion(code) {
  preview = code;
  const region = regions.find(r => r[0] === code);
  $('map-caption').textContent = code === selected ? '当前筛选地区' : '预览地区';
  $('map-title').textContent = region ? region[1] : '全部地区';
  $('map-count').textContent = region ? `${region[2]} 个节点` : `${regions.length - 1} 个已识别地区，另有 3 个未识别节点`;
  const p = point(code);
  $('map-markers').innerHTML = p
    ? `<circle class="map-halo" cx="${p[0]}" cy="${p[1]}" r="32"/><circle class="map-ring" cx="${p[0]}" cy="${p[1]}" r="17"/><circle class="map-dot active-dot" cx="${p[0]}" cy="${p[1]}" r="6"/>`
    : code === 'all' ? regions.flatMap(r => {const pos = point(r[0]); return pos ? [`<circle class="map-dot" cx="${pos[0]}" cy="${pos[1]}" r="4"/>`] : []}).join('') : '';
  $('map-note').textContent = code === 'unknown' ? '未核验节点不标注地理位置' : '地区位置示意，不代表节点地址';
  $('map').setAttribute('aria-label', region ? `${region[1]}的地理参考位置` : '节点地区分布参考');
  for (const button of $('options').querySelectorAll('button')) button.classList.toggle('previewing', button.dataset.select === code);
}

function renderOptions() {
  const q = $('region-search').value.trim().toLowerCase();
  const found = orderedRegions.filter(r => [r[0], r[1], r[3]].join(' ').toLowerCase().includes(q));
  $('all-option').setAttribute('aria-pressed', selected === 'all');
  $('all-check').textContent = selected === 'all' ? '✓' : '';
  $('options').innerHTML = found.length ? found.map(([code, name, count]) =>
    `<button class="option" role="radio" aria-checked="${selected === code}" data-select="${code}" title="${escapeText(name)}"><span class="code">${code === 'unknown' ? '—' : code}</span><span class="name">${escapeText(name)}</span><span class="count">${count} 条</span><span class="check" aria-hidden="true">${selected === code ? '✓' : ''}</span></button>`).join('')
    : '<p style="grid-column:1/-1;padding:16px">没有匹配的地区，试试名称或地区代码。</p>';
  previewRegion(found.some(r => r[0] === preview) ? preview : q && found[0] ? found[0][0] : selected);
}

function openPanel() {
  open = true;
  preview = selected;
  $('region-search').value = '';
  renderOptions();
  $('region-shell').classList.add('open');
  $('region-trigger').setAttribute('aria-expanded', 'true');
  $('region-panel').inert = false;
  $('region-panel').setAttribute('aria-hidden', 'false');
  $('region-search').focus({preventScroll: true});
}

function closePanel(restoreFocus = false) {
  if (!open) return;
  open = false;
  if (restoreFocus) $('region-trigger').focus({preventScroll: true});
  $('region-panel').inert = true;
  $('region-panel').setAttribute('aria-hidden', 'true');
  $('region-shell').classList.remove('open');
  $('region-trigger').setAttribute('aria-expanded', 'false');
}

$('land').setAttribute('d', designData.land);
$('region-trigger').onclick = () => open ? closePanel(true) : openPanel();
$('close-panel').onclick = () => closePanel(true);
$('all-option').onclick = () => choose('all');
$('all-option').onfocus = () => previewRegion('all');
$('all-option').onpointerenter = () => previewRegion('all');
$('region-search').oninput = renderOptions;
$('node-search').oninput = renderNodes;
$('node-search').onfocus = () => closePanel(false);
$('options').onpointerover = e => {const button = e.target.closest('[data-select]'); if (button) previewRegion(button.dataset.select);};
$('options').onfocusin = e => {const button = e.target.closest('[data-select]'); if (button) previewRegion(button.dataset.select);};
$('options').onclick = e => {const button = e.target.closest('[data-select]'); if (button) choose(button.dataset.select);};
$('theme').onclick = () => {
  const light = document.documentElement.dataset.theme !== 'light';
  document.documentElement.dataset.theme = light ? 'light' : 'dark';
  $('theme').textContent = light ? '深色主题' : '浅色主题';
};
$('replay').onclick = () => {
  closePanel(false);
  setTimeout(openPanel, matchMedia('(prefers-reduced-motion:reduce)').matches ? 0 : 260);
};
document.addEventListener('pointerdown', e => {if (open && !$('region-shell').contains(e.target)) closePanel(false);});
document.addEventListener('focusin', e => {if (open && !$('region-shell').contains(e.target)) closePanel(false);});
document.addEventListener('click', e => {
  const group = e.target.closest('[data-expand]');
  if (group) {const code = group.dataset.expand; expanded.has(code) ? expanded.delete(code) : expanded.add(code); renderNodes(); $('content').querySelector(`[data-expand="${code}"]`)?.focus({preventScroll:true});}
  if (e.target.closest('[data-clear]')) {$('node-search').value = ''; renderNodes(); $('node-search').focus({preventScroll:true});}
  if (e.target.closest('[data-reset]')) {$('node-search').value = ''; selected = 'all'; renderNodes(); $('region-trigger').focus({preventScroll:true});}
});
document.addEventListener('keydown', e => {
  if (e.isComposing || !open) return;
  if (e.key === 'Escape') {e.preventDefault(); closePanel(true); return;}
  const buttons = [...$('options').querySelectorAll('button')];
  const current = buttons.indexOf(document.activeElement);
  const inSearch = document.activeElement === $('region-search');
  if (['ArrowDown','ArrowUp','ArrowLeft','ArrowRight','Home','End'].includes(e.key) && !(inSearch && ['ArrowLeft','ArrowRight','Home','End'].includes(e.key))) {
    e.preventDefault();
    let next = current < 0 ? 0 : current + ({ArrowDown:2,ArrowUp:-2,ArrowLeft:-1,ArrowRight:1}[e.key] || 0);
    if (e.key === 'Home') next = 0;
    if (e.key === 'End') next = buttons.length - 1;
    const target = buttons[Math.max(0, Math.min(buttons.length - 1, next))];
    if (target) {
      target.focus({preventScroll:true});
      const list = $('options'), top = target.offsetTop - list.offsetTop;
      if (top < list.scrollTop) list.scrollTop = top;
      else if (top + target.offsetHeight > list.scrollTop + list.clientHeight) list.scrollTop = top + target.offsetHeight - list.clientHeight;
    }
  }
  if (e.key === 'Enter' && inSearch && buttons[0]) {e.preventDefault(); choose(buttons[0].dataset.select);}
});
renderNodes();
if (params.get('open') === '1') setTimeout(openPanel, 120);
