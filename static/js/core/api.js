export const state = {
    token: localStorage.getItem('mf_token') || '',
    user: { user_id: '', role: 'user', display_name: '', email: '', preferred_timezone: localStorage.getItem('mf_preferred_tz') || '' },
    viewingOwner: sessionStorage.getItem('mf_viewing_owner') || '',
    sharedWithMe: [],
    uiConfig: {},
};

export function activeDisplayTimeZone() {
    const pref = (state.user?.preferred_timezone || localStorage.getItem('mf_preferred_tz') || '').trim();
    if (pref) return pref;
    try { return Intl.DateTimeFormat().resolvedOptions().timeZone || undefined; } catch { return undefined; }
}

export async function loadUiConfig() {
    try {
        const res = await fetch('/api/ui-config');
        if (res.ok) state.uiConfig = await res.json();
    } catch { }
}

export function isReadOnlyView() {
    return Boolean(state.viewingOwner && state.viewingOwner !== state.user.user_id);
}

const inrFmt = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 2 });
const inrWholeFmt = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0 });
export const inrCompact = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', notation: 'compact', maximumFractionDigits: 2 });

export function fmtINR(v) { return inrFmt.format(v || 0); }
export function fmtINRWhole(v) { return inrWholeFmt.format(Math.round(v || 0)); }
export function signClass(v) { return v > 0 ? 'text-gain' : (v < 0 ? 'text-loss' : 'text-slate-300'); }
export function escHtml(s) {
    return String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

export function formatIsoToDdMmmYyyy(isoInput) {
    const clean = String(isoInput || '').trim();
    if (!clean) return '';
    const dt = /^\d{4}-\d{2}-\d{2}$/.test(clean) ? new Date(`${clean}T00:00:00Z`) : new Date(clean);
    if (isNaN(dt.getTime())) return clean;
    const tz = activeDisplayTimeZone();
    try {
        const parts = new Intl.DateTimeFormat('en-GB', {
            timeZone: tz, day: '2-digit', month: 'short', year: 'numeric', timeZoneName: 'short',
        }).formatToParts(dt);
        const get = (t) => parts.find(p => p.type === t)?.value || '';
        const dd = get('day'), mon = get('month'), yyyy = get('year'), zn = get('timeZoneName');
        return zn ? `${dd}-${mon}-${yyyy} ${zn}` : `${dd}-${mon}-${yyyy}`;
    } catch {
        return dt.toISOString().slice(0, 10);
    }
}

export function localTodayIso() {
    const d = new Date();
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

/** @param {ParentNode} [root] */
export function syncDatePickerBounds(root = document) {
    const today = localTodayIso();
    const minBound = state.uiConfig?.min_from_date || '';
    root?.querySelectorAll?.('input[type="date"]').forEach(el => {
        if (minBound && (!el.min || el.min === '1970-01-01')) el.min = minBound;
        if (!el.dataset?.allowFuture) el.max = today;
    });
}

export function formatBytes(bytes) {
    if (!bytes) return '0 B';
    const units = ['B', 'KB', 'MB', 'GB'];
    let idx = 0, val = bytes;
    while (val >= 1024 && idx < units.length - 1) { val /= 1024; idx++; }
    return `${val.toFixed(1)} ${units[idx]}`;
}

export function formatUtcToLocal(utcStr) {
    if (!utcStr) return '';
    const iso = utcStr.includes('T') ? utcStr : utcStr.replace(' ', 'T') + 'Z';
    const dt = new Date(iso);
    const tz = activeDisplayTimeZone();
    return isNaN(dt.getTime())
        ? `${utcStr} UTC`
        : dt.toLocaleString([], { timeZone: tz, year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', timeZoneName: 'short' });
}

export function formatServerWallClockToLocal(hour, minute, serverTz = 'Asia/Kolkata') {
    const hh = String(hour ?? 8).padStart(2, '0');
    const mm = String(minute ?? 0).padStart(2, '0');
    try {
        const now = new Date();
        const ymd = new Intl.DateTimeFormat('en-CA', { timeZone: serverTz, year: 'numeric', month: '2-digit', day: '2-digit' }).format(now);
        const utcGuess = new Date(`${ymd}T${hh}:${mm}:00Z`);
        const parts = new Intl.DateTimeFormat('en-US', { timeZone: serverTz, timeZoneName: 'shortOffset' }).formatToParts(utcGuess);
        const offStr = parts.find(p => p.type === 'timeZoneName')?.value || 'GMT+05:30';
        const m = offStr.match(/GMT([+-])(\d{1,2})(?::(\d{2}))?/);
        const sign = m?.[1] === '-' ? -1 : 1;
        const offMins = m ? sign * (parseInt(m[2], 10) * 60 + parseInt(m[3] || '0', 10)) : 330;
        const localDt = new Date(utcGuess.getTime() - offMins * 60000);
        const viewerTz = activeDisplayTimeZone();
        const localTxt = localDt.toLocaleTimeString([], { timeZone: viewerTz, hour: '2-digit', minute: '2-digit', timeZoneName: 'short' });
        return viewerTz && viewerTz !== serverTz ? `${localTxt} (${hh}:${mm} ${serverTz})` : localTxt;
    } catch {
        return `${hh}:${mm} (${serverTz})`;
    }
}

const LOG_LEVELS = { debug: 0, info: 1, warn: 2, error: 3, silent: 4 };
function getLogLevel() {
    const raw = (localStorage.getItem('mf_log_level') || 'debug').toLowerCase();
    return LOG_LEVELS[raw] ?? 0;
}

/** @type {{ debug: (tag: string, msg: string, data?: any) => void, info: (tag: string, msg: string, data?: any) => void, warn: (tag: string, msg: string, data?: any) => void, error: (tag: string, msg: string, data?: any) => void }} */
export const mfLog = {
    debug: (tag, msg, data = '') => { if (getLogLevel() <= 0) console.debug(`[${new Date().toISOString()}] [DEBUG] [${tag}] ${msg}`, data); },
    info: (tag, msg, data = '') => { if (getLogLevel() <= 1) console.info(`[${new Date().toISOString()}] [INFO] [${tag}] ${msg}`, data); },
    warn: (tag, msg, data = '') => { if (getLogLevel() <= 2) console.warn(`[${new Date().toISOString()}] [WARN] [${tag}] ${msg}`, data); },
    error: (tag, msg, data = '') => { if (getLogLevel() <= 3) console.error(`[${new Date().toISOString()}] [ERROR] [${tag}] ${msg}`, data); },
};

export async function apiFetch(url, options = {}) {
    const method = (options.method || 'GET').toUpperCase();
    const t0 = performance.now();
    mfLog.debug('API', `→ ${method} ${url}`);
    const headers = options.headers || {};
    if (state.token) headers['Authorization'] = `Bearer ${state.token}`;
    if (isReadOnlyView()) headers['X-Portfolio-Owner'] = state.viewingOwner;
    try {
        const res = await fetch(url, { ...options, headers });
        const ms = (performance.now() - t0).toFixed(1);
        if (res.status === 401 && window.logout) {
            mfLog.warn('API', `← 401 Unauthorized on ${method} ${url} (${ms}ms); locking vault`);
            window.logout();
            throw new Error('Session expired');
        }
        if (!res.ok) mfLog.warn('API', `← ${res.status} ${method} ${url} (${ms}ms)`);
        else mfLog.debug('API', `← ${res.status} ${method} ${url} (${ms}ms)`);
        return res;
    } catch (err) {
        const ms = (performance.now() - t0).toFixed(1);
        mfLog.error('API', `✖ ${method} ${url} failed after ${ms}ms`, err);
        throw err;
    }
}
