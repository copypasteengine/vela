// Independent interaction proposal. All nodes and connection states are samples.
const regions = designData.regions;
const orderedRegions = [...regions].sort((a, b) =>
  a[0] === 'unknown' ? 1 : b[0] === 'unknown' ? -1 : a[1].localeCompare(b[1], 'zh-CN'));
const $ = id => document.getElementById(id);
const escapeText = text => String(text).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const params = new URLSearchParams(location.search);
let selected = regions.some(r => r[0] === params.get('region')) ? params.get('region') : 'all';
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
  $('region-trigger').title = region ? `筛选地区：${region[1]}` : '筛选节点地区';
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

function sizeMenu() {
  const edge = document.querySelector('.dock').getBoundingClientRect().top;
  const bottom = $('search-control').getBoundingClientRect().bottom;
  $('region-menu').style.setProperty('--menu-height', Math.max(150, Math.min(360, edge - bottom - 20)) + 'px');
}

function revealOption(button) {
  if (!button) return;
  const list = $('region-options');
  const top = button.offsetTop - list.offsetTop;
  if (top < list.scrollTop) list.scrollTop = top;
  else if (top + button.offsetHeight > list.scrollTop + list.clientHeight)
    list.scrollTop = top + button.offsetHeight - list.clientHeight;
}

function renderOptions() {
  const query = $('region-search').value.trim().toLowerCase();
  const found = orderedRegions.filter(r => [r[0], r[1], r[3]].join(' ').toLowerCase().includes(query));
  $('all-option').setAttribute('aria-pressed', selected === 'all');
  $('all-check').textContent = selected === 'all' ? '✓' : '';
  $('region-options').innerHTML = found.length ? found.map(([code, name, count]) =>
    `<button class="region-option" role="radio" aria-checked="${selected === code}" data-select="${code}" title="${escapeText(name)}"><span class="name">${escapeText(name)}</span><span class="count">${count}</span><span class="check" aria-hidden="true">${selected === code ? '✓' : ''}</span></button>`).join('')
    : '<p style="padding:16px 8px">没有匹配的地区</p>';
}

function openPanel() {
  open = true;
  $('region-search').value = '';
  renderOptions();
  $('region-menu').hidden = false;
  $('region-trigger').setAttribute('aria-expanded', 'true');
  sizeMenu();
  $('region-search').focus({preventScroll:true});
  revealOption($('region-options').querySelector('[aria-checked="true"]'));
}

function closePanel(restoreFocus = false) {
  if (!open) return;
  open = false;
  if (restoreFocus) $('region-trigger').focus({preventScroll:true});
  $('region-menu').hidden = true;
  $('region-trigger').setAttribute('aria-expanded', 'false');
}

$('region-trigger').onclick = () => open ? closePanel(true) : openPanel();
$('all-option').onclick = () => choose('all');
$('region-search').oninput = renderOptions;
$('node-search').oninput = renderNodes;
$('node-search').onfocus = () => closePanel(false);
$('region-options').onclick = e => {const button = e.target.closest('[data-select]'); if (button) choose(button.dataset.select);};
$('theme').onclick = () => {
  const light = document.documentElement.dataset.theme !== 'light';
  document.documentElement.dataset.theme = light ? 'light' : 'dark';
  $('theme').textContent = light ? '深色主题' : '浅色主题';
};
const withinMenu = target => $('region-menu').contains(target) || $('region-trigger').contains(target);
document.addEventListener('pointerdown', e => {if (open && !withinMenu(e.target)) closePanel(false);});
document.addEventListener('focusin', e => {if (open && !withinMenu(e.target)) closePanel(false);});
document.addEventListener('click', e => {
  const group = e.target.closest('[data-expand]');
  if (group) {const code = group.dataset.expand; expanded.has(code) ? expanded.delete(code) : expanded.add(code); renderNodes(); $('content').querySelector(`[data-expand="${code}"]`)?.focus({preventScroll:true});}
  if (e.target.closest('[data-clear]')) {$('node-search').value = ''; renderNodes(); $('node-search').focus({preventScroll:true});}
  if (e.target.closest('[data-reset]')) {$('node-search').value = ''; selected = 'all'; renderNodes(); $('region-trigger').focus({preventScroll:true});}
});
document.addEventListener('keydown', e => {
  if (!open || e.isComposing) return;
  if (e.key === 'Escape') {e.preventDefault(); closePanel(true); return;}
  const inSearch = document.activeElement === $('region-search');
  const buttons = [$('all-option'), ...$('region-options').querySelectorAll('button')];
  if (['ArrowDown','ArrowUp','Home','End'].includes(e.key) && !(inSearch && ['Home','End'].includes(e.key))) {
    e.preventDefault();
    const current = buttons.indexOf(document.activeElement);
    let next = current < 0 ? 0 : current + (e.key === 'ArrowUp' ? -1 : 1);
    if (e.key === 'Home') next = 0;
    if (e.key === 'End') next = buttons.length - 1;
    const target = buttons[Math.max(0, Math.min(buttons.length - 1, next))];
    target?.focus({preventScroll:true});
    if (target !== $('all-option')) revealOption(target);
  }
  if (e.key === 'Enter' && inSearch) {
    const first = $('region-options').querySelector('button');
    if (first && $('region-search').value.trim()) {e.preventDefault(); choose(first.dataset.select);}
  }
});
addEventListener('resize', () => {if (open) sizeMenu();});
addEventListener('scroll', () => {if (open) closePanel(false);}, {passive:true});
renderNodes();
if (params.get('open') === '1') setTimeout(openPanel, 120);

