import { apiFetch, escHtml } from '../core/index.js';
import { loadRuntimeLogLevel } from './admin.js';

let cachedSections = [];
let savedSnapshots = new Map();
let unloadBound = false;
let configViewMode = 'category';

export function setConfigViewMode(mode) {
    configViewMode = mode === 'module' ? 'module' : 'category';
    renderAdminConfigs();
}

export function hasUnsavedConfigs() {
    return cachedSections.some(sec => sec.fields.some(f => isFieldDirty(sec.module, f)));
}

function isFieldDirty(mod, f) {
    if (f.env_locked) return false;
    const orig = savedSnapshots.get(`${mod}.${f.key}`);
    return orig !== undefined && JSON.stringify(f.value) !== orig;
}

function snapshotSections(sections) {
    savedSnapshots.clear();
    sections.forEach(s => s.fields.forEach(f => savedSnapshots.set(`${s.module}.${f.key}`, JSON.stringify(f.value))));
}

export async function loadAdminConfigs() {
    if (!unloadBound && typeof window !== 'undefined') {
        unloadBound = true;
        window.addEventListener('beforeunload', (e) => { if (hasUnsavedConfigs()) { e.preventDefault(); e.returnValue = ''; } });
    }
    const host = document.getElementById('adminConfigsContainer');
    if (!host) return;
    host.innerHTML = `<div class="text-xs text-slate-400">Loading module configurations...</div>`;
    const res = await apiFetch('/api/admin/configs');
    if (!res.ok) {
        const err = await res.json().catch(() => ({}));
        host.innerHTML = `<div class="text-xs text-red-400">${escHtml(err.error || 'Failed loading configurations')}</div>`;
        return;
    }
    cachedSections = await res.json();
    snapshotSections(cachedSections);
    renderAdminConfigs();
    await loadRuntimeLogLevel();
}
function effectiveVal(sec, key) {
    const f = sec.fields.find(x => x.key === key);
    if (!f) return undefined;
    if (!f.env_locked) return f.value;
    if (f.kind === 'bool') return String(f.env_value).toLowerCase() === 'true';
    if (f.kind === 'int' || f.kind === 'float') return Number(f.env_value);
    return f.env_value;
}

function renderFieldControl(mod, f, disableReason, activeCat = '') {
    const uid = `${mod}_${f.key}${activeCat ? '_' + activeCat.replace(/[^a-z0-9]/gi, '') : ''}`;
    const id = `cfg_${uid}`;
    const disAttr = (f.env_locked || Boolean(disableReason)) ? 'disabled' : '';
    const dimCls = (f.env_locked || Boolean(disableReason)) ? 'opacity-60' : '';
    const titleCls = isFieldDirty(mod, f) ? 'font-bold text-blue-400' : 'font-medium text-slate-100';
    const unitBadge = f.unit ? `<span class="ml-1.5 px-1.5 py-0.2 rounded bg-slate-800 text-slate-300 border border-border text-[10px]">${escHtml(f.unit)}</span>` : '';
    const others = (f.categories || []).filter(c => c !== activeCat);
    const sharedNote = (configViewMode === 'category' && others.length > 0) ? `<div class="text-[10px] text-indigo-300/90">Also appears in: <b>${escHtml(others.join(', '))}</b> — changes sync across all sections</div>` : '';
    const restartBadge = f.hot_reload === false ? `<span class="px-1.5 py-0.5 rounded bg-purple-500/15 text-purple-300 border border-purple-500/30 text-[10px]">Restart required</span>` : '';
    const lockBadge = f.env_locked ? `<span class="px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[10px]">Locked by .env (${escHtml(f.env_var)})</span>` : (disableReason ? `<span class="px-1.5 py-0.5 rounded bg-slate-800 text-amber-300 border border-amber-500/30 text-[10px]">${escHtml(disableReason)}</span>` : '');
    const activeVal = f.env_locked && f.env_value !== null ? f.env_value : f.value;
    const ev = `data-cfg-mod="${mod}" data-cfg-key="${f.key}"`;
    let inputHtml = '';
    if (f.kind === 'bool') {
        const chk = (f.env_locked ? String(activeVal).toLowerCase() === 'true' : Boolean(activeVal)) ? 'checked' : '';
        inputHtml = `<label class="inline-flex items-center gap-2 cursor-pointer select-none"><span class="relative inline-flex items-center"><input id="${id}" ${ev} type="checkbox" ${chk} ${disAttr} onchange="onConfigFieldPreview('${mod}','${f.key}',this)" class="sr-only peer" /><span class="w-9 h-5 bg-slate-700 peer-checked:bg-emerald-500 peer-disabled:opacity-50 rounded-full transition-colors after:content-[''] after:absolute after:top-0.5 after:left-0.5 after:w-4 after:h-4 after:bg-white after:rounded-full after:transition-transform peer-checked:after:translate-x-4"></span></span></label>`;
    } else if (f.kind === 'select' || f.kind === 'mode_select') {
        const list = Array.isArray(f.options) && f.options.length ? f.options : ['none', 'container', 'host', 'bundled'];
        const minor = new Set(['a', 'an', 'and', 'as', 'at', 'by', 'for', 'in', 'of', 'on', 'or', 'the', 'to', 'via', 'with']);
        const fmtOpt = (v) => String(v).replace(/[_-]+/g, ' ').split(/\s+/).map((w, i) => (i > 0 && minor.has(w.toLowerCase())) ? w.toLowerCase() : w.charAt(0).toUpperCase() + w.slice(1)).join(' ');
        const opts = list.map(m => `<option value="${escHtml(m)}" ${String(activeVal) === String(m) ? 'selected' : ''}>${escHtml(fmtOpt(m))}</option>`).join('');
        inputHtml = `<select id="${id}" ${ev} ${disAttr} onchange="onConfigFieldPreview('${mod}','${f.key}',this)" style="color-scheme: dark;" class="px-2.5 py-1.5 rounded-lg bg-card border border-border text-xs text-slate-100">${opts}</select>`;
    } else if (f.kind === 'multi_select') {
        const chosen = new Set(Array.isArray(activeVal) ? activeVal.map(String) : []);
        const opts = (Array.isArray(f.options) ? f.options : []).map(o => `<label class="inline-flex items-center gap-1.5 px-2 py-1 rounded-lg bg-card border border-border text-[11px] cursor-pointer"><input type="checkbox" value="${escHtml(o)}" ${chosen.has(String(o)) ? 'checked' : ''} ${disAttr} onchange="onConfigFieldPreview('${mod}','${f.key}',this.closest('[data-ms-box]'))" /><span>${escHtml(o)}</span></label>`).join('');
        inputHtml = `<div id="${id}" data-ms-box ${ev} class="flex flex-wrap gap-1.5 max-w-xs">${opts}</div>`;
    } else if (f.kind === 'json_array') {
        const str = JSON.stringify(Array.isArray(activeVal) ? activeVal : [], null, 2);
        inputHtml = `<textarea id="${id}" ${ev} rows="4" ${disAttr} oninput="onConfigFieldPreview('${mod}','${f.key}',this)" class="w-full sm:w-80 px-2.5 py-1.5 rounded-lg bg-card border border-border font-mono text-[11px] text-slate-100">${escHtml(str)}</textarea>`;
    } else if (f.kind === 'text' || f.kind.endsWith('_array')) {
        const str = Array.isArray(activeVal) ? activeVal.join(', ') : String(activeVal ?? '');
        inputHtml = `<textarea id="${id}" ${ev} rows="2" ${disAttr} oninput="onConfigFieldPreview('${mod}','${f.key}',this)" class="w-full sm:w-72 px-2.5 py-1.5 rounded-lg bg-card border border-border ${f.kind === 'text' ? 'text-xs' : 'font-mono text-[11px]'} text-slate-100">${escHtml(str)}</textarea>`;
    } else {
        const typeMap = { int: 'number', float: 'number', date: 'date', time: 'time', email: 'email', url: 'url' };
        const modeMap = { int: 'numeric', float: 'decimal', email: 'email', url: 'url' };
        const typ = f.secret ? 'password' : (typeMap[f.kind] || 'text');
        const imode = modeMap[f.kind] ? `inputmode="${modeMap[f.kind]}"` : '';
        const step = f.kind === 'float' ? 'step="any"' : (f.kind === 'int' ? 'step="1"' : '');
        const bnd = `${f.min != null ? `min="${f.min}"` : ''} ${f.max != null ? `max="${f.max}"` : ''}`;
        const ph = f.example ? `placeholder="${escHtml(f.example)}"` : '';
        const darkStyle = (typ === 'date' || typ === 'time') ? 'style="color-scheme: dark;"' : '';
        const eye = f.secret ? `<button type="button" onclick="togglePassVisibility('${id}', this)" class="text-[10px] text-blue-400 hover:underline ml-1.5">Show</button>` : '';
        inputHtml = `<div class="flex items-center"><input id="${id}" ${ev} type="${typ}" ${imode} ${step} ${bnd} ${ph} ${darkStyle} value="${escHtml(activeVal ?? '')}" ${disAttr} oninput="onConfigFieldPreview('${mod}','${f.key}',this)" class="w-full sm:w-64 px-2.5 py-1.5 rounded-lg bg-card border border-border text-xs text-slate-100" />${eye}</div>`;
    }
    const rowLayout = f.kind === 'bool' ? 'flex-row items-center justify-between gap-3' : 'flex-col sm:flex-row sm:items-center justify-between gap-2';
    return `<div class="py-2.5 flex ${rowLayout} ${dimCls}"><div class="space-y-0.5 min-w-0"><div data-cfg-lbl="${mod}.${f.key}" class="${titleCls}">${escHtml(f.label)}${unitBadge}</div>${f.description ? `<div class="text-[11px] text-slate-400 leading-snug">${escHtml(f.description)}</div>` : ''}${sharedNote}<div class="flex flex-wrap items-center gap-1.5 text-[11px] text-slate-400"><span>Default: <code class="text-slate-300">${escHtml(JSON.stringify(f.default_value))}</code></span>${restartBadge}${lockBadge}</div><div class="text-[10px] text-slate-500 font-mono">${escHtml(mod)}.${escHtml(f.key)}</div></div><div class="shrink-0">${inputHtml}</div></div>`;
}

export function onConfigFieldPreview(mod, key, srcEl) {
    const sec = cachedSections.find(s => s.module === mod);
    if (!sec) return;
    const f = sec.fields.find(x => x.key === key);
    const el = srcEl || document.querySelector(`[data-cfg-mod="${mod}"][data-cfg-key="${key}"]`);
    if (f && el && !f.env_locked) {
        f.value = parseInputVal(el, f.kind);
        document.querySelectorAll(`[data-cfg-mod="${mod}"][data-cfg-key="${key}"]`).forEach(other => {
            if (other !== el) { if (f.kind === 'bool') other.checked = Boolean(f.value); else other.value = el.value; }
        });
    }
    if (f && (f.kind === 'bool' || f.kind === 'select' || f.kind === 'mode_select')) {
        renderAdminConfigs();
        if (document.getElementById('activeLogBadge')) loadRuntimeLogLevel();
    } else {
        document.querySelectorAll(`[data-cfg-lbl="${mod}.${key}"]`).forEach(lbl => {
            if (f) lbl.className = isFieldDirty(mod, f) ? 'font-bold text-blue-400' : 'font-medium text-slate-100';
        });
        const dirtyCnt = sec.fields.filter(x => isFieldDirty(mod, x)).length;
        document.querySelectorAll(`[data-cfg-dirty="${mod}"]`).forEach(b => { b.textContent = `${dirtyCnt} unsaved`; b.classList.toggle('hidden', dirtyCnt === 0); });
    }
}
function childDisableReason(mod, f, parentOff, bMode) {
    if (parentOff) return mod === 'browser_auto' ? 'Disabled: Enable Browser Automation first' : 'Disabled: Enable Background IMAP Polling first';
    if (mod !== 'browser_auto') return '';
    if (f.group === 'child_cdp' && !['container', 'host'].includes(bMode)) return 'Disabled: Select container or host mode';
    if (f.group === 'child_bundled' && bMode !== 'bundled') return 'Disabled: Select bundled mode';
    if (bMode === 'none' && f.key !== 'mode') return 'Disabled: Select a browser mode first';
    return '';
}

function runtimeLogBlockHtml() {
    return `<div class="pt-2 space-y-2.5 border-t border-border/70">
        <div class="flex flex-wrap items-center justify-between gap-2"><span class="font-semibold text-slate-100">Live Runtime Log Verbosity (Hot-Reload)</span><span id="activeLogBadge" class="px-2 py-0.5 rounded bg-blue-600/20 text-blue-300 border border-blue-500/30 font-mono text-[10px]">loading...</span></div>
        <div class="grid grid-cols-1 lg:grid-cols-2 gap-2.5">
            <div class="bg-bg border border-border rounded-xl p-3 space-y-2">
                <div class="font-semibold text-slate-200">Backend Rust Filter (<code>RUST_LOG</code>)</div>
                <div class="flex flex-wrap gap-1">
                    <button type="button" onclick="applyBackendLogLevel('mf_tracker=trace,tower_http=debug')" class="px-2 py-1 rounded bg-purple-600/20 hover:bg-purple-600/30 text-purple-300 border border-purple-500/30 font-semibold">TRACE</button>
                    <button type="button" onclick="applyBackendLogLevel('mf_tracker=debug,tower_http=debug')" class="px-2 py-1 rounded bg-blue-600/20 hover:bg-blue-600/30 text-blue-300 border border-blue-500/30 font-semibold">DEBUG</button>
                    <button type="button" onclick="applyBackendLogLevel('mf_tracker=info,tower_http=info')" class="px-2 py-1 rounded bg-emerald-600/20 hover:bg-emerald-600/30 text-emerald-300 border border-emerald-500/30 font-semibold">INFO</button>
                    <button type="button" onclick="applyBackendLogLevel('mf_tracker=warn,tower_http=warn')" class="px-2 py-1 rounded bg-amber-600/20 hover:bg-amber-600/30 text-amber-300 border border-amber-500/30 font-semibold">WARN</button>
                </div>
                <div class="flex gap-1.5"><input id="customRustLogInput" type="text" class="flex-1 px-2.5 py-1 rounded-lg bg-card border border-border font-mono text-[11px]" /><button type="button" onclick="applyBackendLogLevel(document.getElementById('customRustLogInput').value)" class="px-2.5 py-1 rounded-lg bg-blue-600 hover:bg-blue-500 font-semibold text-white">Apply</button></div>
            </div>
            <div class="bg-bg border border-border rounded-xl p-3 space-y-2">
                <div class="font-semibold text-slate-200">Browser DevTools Console (<code>mfLog</code>)</div>
                <div class="flex flex-wrap gap-1">${['debug', 'info', 'warn', 'error', 'silent'].map(l => `<button type="button" data-fe-lvl="${l}" onclick="setFrontendLogLevel('${l}')" class="fe-lvl-btn px-2 py-1 rounded border border-border bg-card text-slate-300 font-semibold">${l.toUpperCase()}</button>`).join('')}</div>
            </div>
        </div>
        <div id="logLevelStatusMsg" class="hidden rounded-xl p-2 text-xs border"></div>
    </div>`;
}

function renderAdminConfigs() {
    const host = document.getElementById('adminConfigsContainer');
    if (!host) return;
    const isCat = configViewMode === 'category';
    const bar = `<div class="flex flex-wrap items-center justify-between gap-2 bg-card border border-border rounded-2xl px-4 py-2.5 text-xs"><span class="text-slate-400">Group Settings By:</span><div class="flex items-center gap-1 bg-bg border border-border p-0.5 rounded-xl"><button type="button" onclick="setConfigViewMode('category')" class="px-3 py-1 rounded-lg font-semibold ${isCat ? 'bg-blue-600 text-white' : 'text-slate-400 hover:text-white'}">Functional Category</button><button type="button" onclick="setConfigViewMode('module')" class="px-3 py-1 rounded-lg font-semibold ${!isCat ? 'bg-blue-600 text-white' : 'text-slate-400 hover:text-white'}">Module File (*.json)</button></div></div>`;
    const disReasonFor = (sec, f) => {
        const mod = sec.module;
        const parentOff = (mod === 'browser_auto' || mod === 'cams_automation') && !effectiveVal(sec, 'enabled');
        const bMode = mod === 'browser_auto' ? String(effectiveVal(sec, 'mode') || 'none') : '';
        if (f.group.startsWith('child')) return childDisableReason(mod, f, parentOff, bMode);
        return parentOff ? (mod === 'browser_auto' ? 'Disabled: Enable Browser Automation first' : 'Disabled: Enable Background IMAP Polling first') : (mod === 'browser_auto' && bMode === 'none' ? 'Disabled: Select a browser mode first' : '');
    };
    if (isCat) {
        const catNames = Array.from(new Set(cachedSections.flatMap(s => s.fields.flatMap(f => f.categories || ['General']))));
        host.innerHTML = bar + catNames.map(cat => {
            const entries = cachedSections.flatMap(s => s.fields.filter(f => (f.categories || []).includes(cat)).map(f => ({ sec: s, f })));
            const mods = Array.from(new Set(entries.map(e => e.sec.module)));
            const dirtyCnt = cachedSections.filter(s => mods.includes(s.module)).reduce((n, s) => n + s.fields.filter(x => isFieldDirty(s.module, x)).length, 0);
            const reg = entries.filter(e => e.f.tier !== 'advanced');
            const adv = entries.filter(e => e.f.tier === 'advanced');
            const saveCalls = mods.map(m => `saveModuleConfig('${m}')`).join('; ');
            const advHtml = adv.length ? `<details class="pt-2"><summary class="cursor-pointer text-[11px] font-semibold text-slate-400 hover:text-slate-200 select-none">Advanced Settings (${adv.length})</summary><div class="mt-2 pl-3 border-l border-border divide-y divide-border/50">${adv.map(({ sec, f }) => renderFieldControl(sec.module, f, disReasonFor(sec, f), cat)).join('')}</div></details>` : '';
            const extra = cat === 'System & Diagnostics' ? runtimeLogBlockHtml() : '';
            return `<div class="bg-card border border-border rounded-2xl p-4 sm:p-5 space-y-3 text-xs"><div class="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-border/80"><div><h3 class="text-sm sm:text-base font-bold">${escHtml(cat)}</h3><div class="text-[11px] text-slate-400">Modules: ${mods.map(m => `<code>${escHtml(m)}.json</code>`).join(', ')}</div></div><div class="flex items-center gap-1.5"><span data-cfg-dirty="${mods[0]}" class="${dirtyCnt ? '' : 'hidden '}px-2 py-0.5 rounded-full bg-blue-500/20 text-blue-300 border border-blue-500/40 text-[10px] font-semibold">${dirtyCnt} unsaved</span><button type="button" onclick="${saveCalls}" class="px-3.5 py-1.5 rounded-xl bg-blue-600 hover:bg-blue-500 font-semibold text-[11px] text-white">Save</button></div></div><div class="divide-y divide-border/50">${reg.map(({ sec, f }) => renderFieldControl(sec.module, f, disReasonFor(sec, f), cat)).join('')}</div>${extra}${advHtml}${mods.map(m => `<div id="cfgMsg_${m}" class="hidden rounded-xl p-2.5 text-xs border"></div>`).join('')}</div>`;
        }).join('');
        return;
    }
    host.innerHTML = bar + cachedSections.map(sec => {
        const mod = sec.module;
        const primary = sec.fields.filter(f => f.group === 'primary');
        const children = sec.fields.filter(f => f.group.startsWith('child'));
        const advanced = sec.fields.filter(f => f.group === 'advanced');
        const dirtyCnt = sec.fields.filter(f => isFieldDirty(mod, f)).length;
        const warnHtml = sec.diagnostics.length ? `<div class="rounded-xl bg-amber-950/40 border border-amber-500/40 p-2.5 text-[11px] text-amber-200 space-y-1">${sec.diagnostics.map(w => `<div>⚠️ ${escHtml(w)}</div>`).join('')}</div>` : '';
        const childHtml = children.length ? `<div class="ml-2 pl-3 border-l-2 border-blue-500/40 space-y-0.5 divide-y divide-border/50">${children.map(f => renderFieldControl(mod, f, disReasonFor(sec, f))).join('')}</div>` : '';
        const advHtml = advanced.length ? `<details class="pt-2"><summary class="cursor-pointer text-[11px] font-semibold text-slate-400 hover:text-slate-200 select-none">Advanced Settings (${advanced.length})</summary><div class="mt-2 pl-3 border-l border-border divide-y divide-border/50">${advanced.map(f => renderFieldControl(mod, f, disReasonFor(sec, f))).join('')}</div></details>` : '';
        return `<div class="bg-card border border-border rounded-2xl p-4 sm:p-5 space-y-3 text-xs"><div class="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-border/80"><div><div class="flex items-center gap-2"><h3 class="text-sm sm:text-base font-bold">${escHtml(sec.title)}</h3><code class="px-2 py-0.5 rounded bg-bg border border-border text-[10px] text-slate-300">${escHtml(sec.file_name)}</code></div><p class="text-[11px] text-slate-400 mt-0.5">${escHtml(sec.description)}</p></div><div class="flex items-center gap-1.5"><span data-cfg-dirty="${mod}" class="${dirtyCnt ? '' : 'hidden '}px-2 py-0.5 rounded-full bg-blue-500/20 text-blue-300 border border-blue-500/40 text-[10px] font-semibold">${dirtyCnt} unsaved</span><button type="button" onclick="resetModuleConfigDefaults('${mod}')" class="px-2.5 py-1.5 rounded-xl bg-bg hover:bg-cardHover border border-border text-[11px] text-slate-300">Reset Defaults</button><button type="button" id="btnSaveCfg_${mod}" onclick="saveModuleConfig('${mod}')" class="px-3.5 py-1.5 rounded-xl bg-blue-600 hover:bg-blue-500 font-semibold text-[11px] text-white">Save</button></div></div>${warnHtml}<div class="divide-y divide-border/50">${primary.map(f => renderFieldControl(mod, f, '')).join('')}</div>${childHtml}${mod === 'admin_ops' ? runtimeLogBlockHtml() : ''}${advHtml}<div id="cfgMsg_${mod}" class="hidden rounded-xl p-2.5 text-xs border"></div></div>`;
    }).join('');
}
function parseInputVal(el, kind) {
    if (kind === 'bool') return Boolean(el.checked);
    if (kind === 'int') return parseInt(el.value, 10);
    if (kind === 'float') return parseFloat(el.value);
    if (kind === 'multi_select') return Array.from(el.querySelectorAll('input[type="checkbox"]:checked')).map(c => c.value);
    if (kind === 'json_array') {
        try { const parsed = JSON.parse(el.value); return Array.isArray(parsed) ? parsed : null; } catch { return null; }
    }
    if (kind === 'string_array') return el.value.split(',').map(s => s.trim()).filter(Boolean);
    if (kind === 'int_array') return el.value.split(',').map(s => parseInt(s.trim(), 10)).filter(n => !Number.isNaN(n));
    if (kind === 'float_array') return el.value.split(',').map(s => parseFloat(s.trim())).filter(n => !Number.isNaN(n));
    return String(el.value ?? '');
}

export async function saveModuleConfig(mod) {
    const sec = cachedSections.find(s => s.module === mod);
    const msg = document.getElementById(`cfgMsg_${mod}`);
    if (!sec || !msg) return;
    const values = {};
    for (const f of sec.fields) {
        if (f.env_locked) continue;
        const el = document.querySelector(`[data-cfg-mod="${mod}"][data-cfg-key="${f.key}"]`);
        if (el) values[f.key] = parseInputVal(el, f.kind);
    }
    const res = await apiFetch(`/api/admin/configs/${encodeURIComponent(mod)}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ values }) });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) { msg.className = 'rounded-xl p-2.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300'; msg.textContent = data.error || 'Failed saving configuration'; msg.classList.remove('hidden'); return; }
    const idx = cachedSections.findIndex(s => s.module === mod);
    if (idx >= 0) cachedSections[idx] = data;
    snapshotSections(cachedSections);
    renderAdminConfigs();
    if (mod === 'admin_ops') await loadRuntimeLogLevel();
    const freshMsg = document.getElementById(`cfgMsg_${mod}`);
    if (freshMsg) { freshMsg.className = 'rounded-xl p-2.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300'; freshMsg.textContent = `Saved ${data.file_name} and hot-reloaded live.`; freshMsg.classList.remove('hidden'); }
}

export async function resetModuleConfigDefaults(mod) {
    const sec = cachedSections.find(s => s.module === mod);
    if (!sec || !confirm(`Reset all unlocked settings in ${sec.file_name} back to built-in defaults?`)) return;
    const values = {};
    sec.fields.forEach(f => { if (!f.env_locked) values[f.key] = f.default_value; });
    const res = await apiFetch(`/api/admin/configs/${encodeURIComponent(mod)}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ values }) });
    if (res.ok) {
        const data = await res.json();
        const idx = cachedSections.findIndex(s => s.module === mod);
        if (idx >= 0) cachedSections[idx] = data;
        snapshotSections(cachedSections);
        renderAdminConfigs();
        if (mod === 'admin_ops') await loadRuntimeLogLevel();
    }
}
