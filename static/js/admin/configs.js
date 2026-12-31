import { apiFetch, escHtml } from '../core/index.js';
import { loadRuntimeLogLevel } from './admin.js';

let cachedSections = [];
let savedSnapshots = new Map();
let unloadBound = false;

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

function renderFieldControl(mod, f, disableReason) {
    const id = `cfg_${mod}_${f.key}`;
    const disAttr = (f.env_locked || Boolean(disableReason)) ? 'disabled' : '';
    const dimCls = (f.env_locked || Boolean(disableReason)) ? 'opacity-60' : '';
    const dirty = isFieldDirty(mod, f);
    const titleCls = dirty ? 'font-bold text-blue-400' : 'font-medium text-slate-100';
    const lockBadge = f.env_locked
        ? `<span class="px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-300 border border-amber-500/30 text-[10px]" title="Comment out ${escHtml(f.env_var)} in .env to edit live">Locked by .env (${escHtml(f.env_var)})</span>`
        : (disableReason ? `<span class="px-1.5 py-0.5 rounded bg-slate-800 text-amber-300 border border-amber-500/30 text-[10px]">${escHtml(disableReason)}</span>` : '');
    const activeVal = f.env_locked && f.env_value !== null ? f.env_value : f.value;
    let inputHtml = '';
    if (f.kind === 'bool') {
        const chk = (f.env_locked ? String(activeVal).toLowerCase() === 'true' : Boolean(activeVal)) ? 'checked' : '';
        inputHtml = `<label class="inline-flex items-center gap-2 cursor-pointer select-none"><span class="relative inline-flex items-center"><input id="${id}" type="checkbox" ${chk} ${disAttr} onchange="onConfigFieldPreview('${mod}','${f.key}')" class="sr-only peer" /><span class="w-9 h-5 bg-slate-700 peer-checked:bg-emerald-500 peer-disabled:opacity-50 rounded-full transition-colors after:content-[''] after:absolute after:top-0.5 after:left-0.5 after:w-4 after:h-4 after:bg-white after:rounded-full after:transition-transform peer-checked:after:translate-x-4"></span></span></label>`;
    } else if (f.kind === 'mode_select') {
        const opts = ['none', 'container', 'host', 'bundled'].map(m => `<option value="${m}" ${String(activeVal) === m ? 'selected' : ''}>${m}</option>`).join('');
        inputHtml = `<select id="${id}" ${disAttr} onchange="onConfigFieldPreview('${mod}','${f.key}')" style="color-scheme: dark;" class="px-2.5 py-1.5 rounded-lg bg-card border border-border text-xs text-slate-100">${opts}</select>`;
    } else if (f.kind === 'json_array') {
        const str = JSON.stringify(Array.isArray(activeVal) ? activeVal : [], null, 2);
        inputHtml = `<textarea id="${id}" rows="4" ${disAttr} oninput="onConfigFieldPreview('${mod}','${f.key}')" class="w-full sm:w-80 px-2.5 py-1.5 rounded-lg bg-card border border-border font-mono text-[11px] text-slate-100">${escHtml(str)}</textarea>`;
    } else if (f.kind.endsWith('_array')) {
        const str = Array.isArray(activeVal) ? activeVal.join(', ') : String(activeVal ?? '');
        inputHtml = `<textarea id="${id}" rows="2" ${disAttr} oninput="onConfigFieldPreview('${mod}','${f.key}')" class="w-full px-2.5 py-1.5 rounded-lg bg-card border border-border font-mono text-[11px] text-slate-100">${escHtml(str)}</textarea>`;
    } else {
        const typ = (f.kind === 'int' || f.kind === 'float') ? 'number' : 'text';
        const step = f.kind === 'float' ? 'step="any"' : '';
        inputHtml = `<input id="${id}" type="${typ}" ${step} value="${escHtml(activeVal ?? '')}" ${disAttr} oninput="onConfigFieldPreview('${mod}','${f.key}')" class="w-full sm:w-64 px-2.5 py-1.5 rounded-lg bg-card border border-border text-xs text-slate-100" />`;
    }
    const rowLayout = f.kind === 'bool' ? 'flex-row items-center justify-between gap-3' : 'flex-col sm:flex-row sm:items-center justify-between gap-2';
    return `<div class="py-2.5 flex ${rowLayout} ${dimCls}"><div class="space-y-0.5 min-w-0"><div id="cfgLbl_${mod}_${f.key}" class="${titleCls}">${escHtml(f.label)}</div><div class="flex flex-wrap items-center gap-1.5 text-[11px] text-slate-400"><span>Default: <code class="text-slate-300">${escHtml(JSON.stringify(f.default_value))}</code></span>${lockBadge}</div><div class="text-[10px] text-slate-500 font-mono">${escHtml(f.key)}</div></div><div class="shrink-0">${inputHtml}</div></div>`;
}

export function onConfigFieldPreview(mod, key) {
    const sec = cachedSections.find(s => s.module === mod);
    if (!sec) return;
    const f = sec.fields.find(x => x.key === key);
    const el = document.getElementById(`cfg_${mod}_${key}`);
    if (f && el && !f.env_locked) f.value = parseInputVal(el, f.kind);
    if (f && (f.kind === 'bool' || f.kind === 'mode_select')) {
        renderAdminConfigs();
        if (document.getElementById('activeLogBadge')) loadRuntimeLogLevel();
    } else {
        const lbl = document.getElementById(`cfgLbl_${mod}_${key}`);
        if (lbl && f) lbl.className = isFieldDirty(mod, f) ? 'font-bold text-blue-400' : 'font-medium text-slate-100';
        const dirtyCnt = sec.fields.filter(x => isFieldDirty(mod, x)).length;
        const badge = document.getElementById(`cfgDirtyBadge_${mod}`);
        if (badge) { badge.textContent = `${dirtyCnt} unsaved`; badge.classList.toggle('hidden', dirtyCnt === 0); }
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
    host.innerHTML = cachedSections.map(sec => {
        const mod = sec.module;
        const primary = sec.fields.filter(f => f.group === 'primary');
        const children = sec.fields.filter(f => f.group.startsWith('child'));
        const advanced = sec.fields.filter(f => f.group === 'advanced');
        const parentOff = (mod === 'browser_auto' || mod === 'cams_automation') && !effectiveVal(sec, 'enabled');
        const bMode = mod === 'browser_auto' ? String(effectiveVal(sec, 'mode') || 'none') : '';
        const dirtyCnt = sec.fields.filter(f => isFieldDirty(mod, f)).length;
        const warnHtml = sec.diagnostics.length ? `<div class="rounded-xl bg-amber-950/40 border border-amber-500/40 p-2.5 text-[11px] text-amber-200 space-y-1">${sec.diagnostics.map(w => `<div>⚠️ ${escHtml(w)}</div>`).join('')}</div>` : '';
        const childHtml = children.length ? `<div class="ml-2 pl-3 border-l-2 border-blue-500/40 space-y-0.5 divide-y divide-border/50">${children.map(f => renderFieldControl(mod, f, childDisableReason(mod, f, parentOff, bMode))).join('')}</div>` : '';
        const advReason = parentOff ? (mod === 'browser_auto' ? 'Disabled: Enable Browser Automation first' : 'Disabled: Enable Background IMAP Polling first') : (mod === 'browser_auto' && bMode === 'none' ? 'Disabled: Select a browser mode first' : '');
        const advHtml = advanced.length ? `<details class="pt-2"><summary class="cursor-pointer text-[11px] font-semibold text-slate-400 hover:text-slate-200 select-none">Advanced Settings (${advanced.length})</summary><div class="mt-2 pl-3 border-l border-border divide-y divide-border/50">${advanced.map(f => renderFieldControl(mod, f, advReason)).join('')}</div></details>` : '';
        const extraHtml = mod === 'admin_ops' ? runtimeLogBlockHtml() : '';
        return `<div class="bg-card border border-border rounded-2xl p-4 sm:p-5 space-y-3 text-xs"><div class="flex flex-wrap items-center justify-between gap-2 pb-2 border-b border-border/80"><div><div class="flex items-center gap-2"><h3 class="text-sm sm:text-base font-bold">${escHtml(sec.title)}</h3><code class="px-2 py-0.5 rounded bg-bg border border-border text-[10px] text-slate-300">${escHtml(sec.file_name)}</code></div><p class="text-[11px] text-slate-400 mt-0.5">${escHtml(sec.description)}</p></div><div class="flex items-center gap-1.5"><span id="cfgDirtyBadge_${mod}" class="${dirtyCnt ? '' : 'hidden '}px-2 py-0.5 rounded-full bg-blue-500/20 text-blue-300 border border-blue-500/40 text-[10px] font-semibold">${dirtyCnt} unsaved</span><button type="button" onclick="resetModuleConfigDefaults('${mod}')" class="px-2.5 py-1.5 rounded-xl bg-bg hover:bg-cardHover border border-border text-[11px] text-slate-300">Reset Defaults</button><button type="button" id="btnSaveCfg_${mod}" onclick="saveModuleConfig('${mod}')" class="px-3.5 py-1.5 rounded-xl bg-blue-600 hover:bg-blue-500 font-semibold text-[11px] text-white">Save</button></div></div>${warnHtml}<div class="divide-y divide-border/50">${primary.map(f => renderFieldControl(mod, f, '')).join('')}</div>${childHtml}${extraHtml}${advHtml}<div id="cfgMsg_${mod}" class="hidden rounded-xl p-2.5 text-xs border"></div></div>`;
    }).join('');
}
function parseInputVal(el, kind) {
    if (kind === 'bool') return Boolean(el.checked);
    if (kind === 'int') return parseInt(el.value, 10);
    if (kind === 'float') return parseFloat(el.value);
    if (kind === 'json_array') {
        try { const parsed = JSON.parse(el.value); return Array.isArray(parsed) ? parsed : null; } catch { return null; }
    }
    if (kind === 'string_array') return el.value.split(',').map(s => s.trim()).filter(Boolean);
    if (kind === 'int_array') return el.value.split(',').map(s => parseInt(s.trim(), 10)).filter(n => !Number.isNaN(n));
    if (kind === 'float_array') return el.value.split(',').map(s => parseFloat(s.trim())).filter(n => !Number.isNaN(n));
    return el.value;
}

export async function saveModuleConfig(mod) {
    const sec = cachedSections.find(s => s.module === mod);
    const msg = document.getElementById(`cfgMsg_${mod}`);
    if (!sec || !msg) return;
    const values = {};
    for (const f of sec.fields) {
        if (f.env_locked) continue;
        const el = document.getElementById(`cfg_${mod}_${f.key}`);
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
